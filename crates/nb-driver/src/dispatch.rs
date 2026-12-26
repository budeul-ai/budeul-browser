//! The one task that reads the browser's events and keeps the model current, and the set-up of
//! each new session.
//!
//! One subscriber to every session (`Cdp::subscribe_all`) sees events in the order the browser
//! sent them, also across sessions, and sees a new session's events from its first one: a tab
//! that waits for the debugger is set up and only then let run, so nothing it does is missed.
//!
//! The queue from the connection's reader is unbounded because the reader must never wait (it
//! also carries command answers). It stays short because this task only updates the model, in
//! microseconds per event and without awaiting; what the model keeps is capped (see
//! `crate::model`).

use std::sync::{LazyLock, Weak};

use nb_cdp::protocol::browser::GetWindowForTarget;

use nb_api::ToolName;
use nb_cdp::protocol::network;
use nb_cdp::protocol::page::{
    self, AddScriptToEvaluateOnNewDocument, GetFrameTree, SetInterceptFileChooserDialog,
    SetLifecycleEventsEnabled,
};
use nb_cdp::protocol::runtime::{self, AddBinding, RunIfWaitingForDebugger};
use nb_cdp::protocol::target::SetAutoAttach;
use nb_cdp::{Cdp, CdpError, Events, SessionId};
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use crate::model::{BINDING, FollowUp};
use crate::{Inner, address};

/// The JavaScript world the observer script and the driver's own functions run in, apart from
/// the page's scripts.
pub(crate) const WORLD: &str = "budeul-browser";
/// Reports DOM changes, value changes and scrolling through the binding, at most ten times a
/// second.
const OBSERVER: &str = include_str!("page.js");
// An embedded view is visible because the driver selected it. Its DOM focus or
// visibility must never select a different tab. Its menus are drawn by Chromium.
static NATIVE_OBSERVER: LazyLock<String> =
    LazyLock::new(|| [OBSERVER, include_str!("desktop.js")].concat());
static DESKTOP_OBSERVER: LazyLock<String> = LazyLock::new(|| {
    [
        NATIVE_OBSERVER.as_str(),
        include_str!("desktop/external.js"),
    ]
    .concat()
});

pub(crate) async fn run(
    driver: Weak<Inner>,
    cdp: Cdp,
    mut events: Events,
    generation: u64,
    mut retired: oneshot::Receiver<()>,
) {
    // Session setup can itself be blocked waiting for this peer. Dropping
    // the set cancels those tasks along with their event subscription.
    let mut jobs = JoinSet::new();
    loop {
        let event = tokio::select! {
            biased;
            _ = &mut retired => return,
            _ = jobs.join_next(), if !jobs.is_empty() => continue,
            event = events.next() => event,
        };
        let Some(inner) = driver.upgrade() else {
            return;
        };
        let Some(event) = event else {
            // A superseded transport must never tear down its replacement.
            let mut state = inner.lock();
            if state.generation == generation {
                state.detach();
            }
            drop(state);
            inner.changed.notify_waiters();
            return;
        };
        tracing::trace!(method = event.method(), session = event.session(), "event");
        let (follow_up, changed, releases) = {
            let mut state = inner.lock();
            if state.generation != generation {
                return;
            }
            let (follow_up, changed) = state.apply(&event);
            (follow_up, changed, state.take_releases())
        };
        // A dialog closed: the press that opened it is released now, ahead of whatever the
        // call that answered the dialog sends next. Not while a person has the browser:
        // nothing of the agent's reaches a page then, and their own next click releases it.
        if let Some((session, releases)) = releases
            && inner.policy.admit(ToolName::Act).is_ok()
        {
            for release in &releases {
                release.send(&cdp, &session);
            }
        }
        match follow_up {
            FollowUp::None => {}
            FollowUp::SetUp { session, waiting } => {
                jobs.spawn(set_up(
                    driver.clone(),
                    cdp.clone(),
                    session,
                    waiting,
                    generation,
                ));
            }
            FollowUp::Resume(session) => {
                let cdp = cdp.clone();
                jobs.spawn(async move { resume(&cdp, &session).await });
            }
            FollowUp::Blank(session) => {
                let cdp = cdp.clone();
                jobs.spawn(async move {
                    let url = address::BLANK;
                    let blank = cdp.call(Some(&session), &page::Navigate { url }).await;
                    if let Err(error) = blank {
                        tracing::warn!(%error, "a tab at a refused address did not go to about:blank");
                    }
                });
            }
        }
        if changed {
            inner.changed.notify_waiters();
        }
    }
}

/// Makes a new session report what the model needs, then lets its target run.
///
/// The command that lets the target run goes out behind the others without waiting for their
/// answers. A tab a page opened without an opener has no renderer until its first navigation
/// goes on, and the commands before it are answered only then: waiting for them first would
/// wait forever (seen on Chromium 156 with a `target=_blank rel=noopener` link). The browser
/// handles a session's commands in the order they were sent, so the target still runs set up.
async fn set_up(driver: Weak<Inner>, cdp: Cdp, session: SessionId, waiting: bool, generation: u64) {
    // No task waiting on the browser should keep the owner of its stop
    // signal alive after the last Driver drops.
    let Some((desktop, native)) = driver
        .upgrade()
        .map(|d| (d.options.desktop, d.options.native))
    else {
        return;
    };
    let to = Some(&session);
    let resumed = async {
        if waiting {
            resume(&cdp, &session).await;
        }
    };
    if desktop && !native {
        record_window(&driver, &cdp, &session, generation).await;
    }
    let observer = AddScriptToEvaluateOnNewDocument {
        source: if native {
            &NATIVE_OBSERVER
        } else if desktop {
            &DESKTOP_OBSERVER
        } else {
            OBSERVER
        },
        world_name: WORLD,
        run_immediately: true,
    };
    // Sent together, in this order; the answers are awaited together.
    let (page, worlds, lifecycle, network, binding, script, chooser, frames, tree, ()) = tokio::join!(
        cdp.call(to, &page::Enable {}),
        // Without it the binding below does not reach the worlds of later documents.
        cdp.call(to, &runtime::Enable {}),
        cdp.call(to, &SetLifecycleEventsEnabled { enabled: true }),
        // No buffers: the driver never reads response bodies.
        cdp.call(
            to,
            &network::Enable {
                max_total_buffer_size: 0,
                max_resource_buffer_size: 0,
                max_post_data_size: 0,
            }
        ),
        cdp.call(
            to,
            &AddBinding {
                name: BINDING,
                execution_context_name: WORLD,
            }
        ),
        cdp.call(to, &observer),
        cdp.call(to, &SetInterceptFileChooserDialog { enabled: true }),
        // Frames of other sites run in their own processes and become sessions of their own.
        cdp.call(
            to,
            &SetAutoAttach {
                auto_attach: true,
                wait_for_debugger_on_start: true,
                flatten: true,
            }
        ),
        cdp.call(to, &GetFrameTree {}),
        resumed,
    );
    let failures = [
        page.err(),
        worlds.err(),
        lifecycle.err(),
        network.err(),
        binding.err(),
        script.err(),
        chooser.err(),
        frames.err(),
    ];
    for error in failures.into_iter().flatten() {
        // A target that closed in the meantime answers with errors, and that is fine.
        tracing::debug!(%error, session = session.as_str(), "session set-up");
    }
    let Some(inner) = driver.upgrade() else {
        return;
    };
    match tree {
        Ok(tree) => {
            let mut state = inner.lock();
            if state.generation == generation {
                state.apply_frame_tree(&session, &tree.frame_tree);
            }
        }
        Err(error) => tracing::debug!(%error, "Page.getFrameTree"),
    }
    let mut state = inner.lock();
    if state.generation == generation
        && let Some(tab) = state.tab_of_session(session.as_str())
        && let Some(tab) = state.tabs.get_mut(&tab)
        && tab.session == session
    {
        tab.ready = true;
    }
    drop(state);
    inner.changed.notify_waiters();
}

/// Window identity is available on Chromium's browser process before a new
/// renderer is resumed. A subframe does not own a browser window.
async fn record_window(driver: &Weak<Inner>, cdp: &Cdp, session: &SessionId, generation: u64) {
    let target = {
        let Some(inner) = driver.upgrade() else {
            return;
        };
        let state = inner.lock();
        if state.generation != generation {
            return;
        }
        state
            .tab_of_session(session.as_str())
            .and_then(|id| state.tabs.get(&id))
            .filter(|tab| &tab.session == session)
            .map(|tab| tab.target.clone())
    };
    if let Some(target) = target
        && let Ok(window) = cdp
            .call(None, &GetWindowForTarget { target_id: &target })
            .await
        && let Some(inner) = driver.upgrade()
    {
        let mut state = inner.lock();
        if state.generation == generation
            && let Some(tab) = state
                .tab_of_target(&target)
                .and_then(|id| state.tabs.get_mut(&id))
        {
            tab.window = Some(window.window_id);
        }
    }
}

async fn resume(cdp: &Cdp, session: &SessionId) {
    let resumed: Result<_, CdpError> = cdp.call(Some(session), &RunIfWaitingForDebugger {}).await;
    if let Err(error) = resumed {
        tracing::debug!(%error, "Runtime.runIfWaitingForDebugger");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn retiring_a_generation_releases_a_silent_dispatcher_and_unanswered_setup() {
        use std::sync::Arc;
        use std::time::Duration;

        use nb_cdp::CdpOptions;
        use nb_cdp::fake::{Answer, FakeBrowser};
        use serde_json::json;
        use tokio::time::timeout;

        use crate::{AgentOnly, Counters, Driver, Options};

        let driver = Driver::new(Options::default(), Arc::new(AgentOnly), Counters::default());
        let owner = Arc::downgrade(&driver.inner);
        let mut peers = Vec::new();
        for index in 0..24 {
            let (cdp, browser) = FakeBrowser::connect(&CdpOptions::default());
            browser.answer_the_rest(Answer::Result(json!({})));
            driver.attach(&cdp).await.unwrap();
            if index % 2 == 1 {
                browser.answer("Page.getFrameTree", Answer::Silent);
                browser.emit(
                    None,
                    "Target.attachedToTarget",
                    json!({
                        "sessionId":"page","waitingForDebugger":false,
                        "targetInfo":{"targetId":"tab","type":"page","url":"about:blank","title":""}
                    }),
                );
                timeout(Duration::from_secs(1), async {
                    while !browser
                        .requests()
                        .iter()
                        .any(|r| r.method == "Page.getFrameTree")
                    {
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                })
                .await
                .unwrap();
            }
            // Keep the peer alive: neither retirement nor setup cancellation
            // may depend on a final event, EOF, or the 30-second CDP timeout.
            peers.push((browser, cdp.subscribe_all()));
            if index % 3 == 0 {
                driver.detach();
            }
        }
        drop(driver);
        timeout(Duration::from_secs(1), async {
            for (_, events) in &mut peers {
                assert!(events.next().await.is_none());
            }
        })
        .await
        .expect("dispatcher still owns a retired CDP connection");
        assert!(owner.upgrade().is_none());
    }

    #[tokio::test]
    async fn a_visible_background_window_cannot_take_the_selected_native_tab() {
        use nb_cdp::CdpOptions;
        use nb_cdp::fake::FakeBrowser;
        use serde_json::json;

        let (cdp, browser) = FakeBrowser::connect(&CdpOptions::default());
        let mut events = cdp.subscribe_all();
        let mut state = crate::model::State::new(1, 1, 1, false, crate::Intranet::default());
        for (session, window) in [("left", 1), ("right", 2), ("right-new-tab", 2)] {
            browser.emit(None, "Target.attachedToTarget", json!({
                "sessionId": session, "waitingForDebugger": false,
                "targetInfo": {"type":"page","targetId":session,"url":"about:blank","title":session}
            }));
            state.apply(&events.next().await.unwrap());
            let id = state.tab_of_session(session).unwrap();
            state.tabs.get_mut(&id).unwrap().window = Some(window);
            browser.emit(
                Some(session),
                "Runtime.executionContextCreated",
                json!({
                    "context":{"id":71, "name":WORLD, "auxData":{"frameId":session}}
                }),
            );
            state.apply(&events.next().await.unwrap());
        }
        for (session, signal, context, expected) in [
            ("right", "focused", 71, "right"),
            ("left", "visible", 71, "right"), // background document reloaded
            ("right-new-tab", "visible", 71, "right-new-tab"), // caret in the omnibox
            ("left", "focused", 42, "right-new-tab"), // other JS world
            ("left", "focused", 71, "left"),  // genuine change of window
        ] {
            browser.emit(
                Some(session),
                "Runtime.bindingCalled",
                json!({
                    "name":BINDING, "executionContextId":context, "payload":signal
                }),
            );
            state.apply(&events.next().await.unwrap());
            assert_eq!(state.active, state.tab_of_session(expected));
        }
    }

    #[test]
    fn the_observer_reports_through_the_binding() {
        assert!(OBSERVER.contains(&format!("globalThis.{BINDING}")));
    }

    /// The script is one function body: a name declared twice in it is a syntax error, and a
    /// script that does not parse leaves every page without the driver's helpers. No test
    /// here runs JavaScript, so this much of it is checked by reading.
    #[test]
    fn the_page_script_declares_each_of_its_names_once() {
        let mut names: Vec<&str> = OBSERVER
            .lines()
            .filter_map(|line| {
                line.strip_prefix("  const ")
                    .or_else(|| line.strip_prefix("  let "))
            })
            .filter_map(|rest| rest.split([' ', ';', '=']).next())
            .collect();
        assert!(names.len() > 40, "{names:?}");
        names.sort_unstable();
        let twice: Vec<&&str> = names
            .windows(2)
            .filter(|pair| pair[0] == pair[1])
            .map(|pair| &pair[0])
            .collect();
        assert!(twice.is_empty(), "declared twice: {twice:?}");
    }
}
