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

use std::sync::Arc;

use nb_api::ToolName;
use nb_cdp::protocol::network;
use nb_cdp::protocol::page::{
    self, AddScriptToEvaluateOnNewDocument, GetFrameTree, SetInterceptFileChooserDialog,
    SetLifecycleEventsEnabled,
};
use nb_cdp::protocol::runtime::{self, AddBinding, RunIfWaitingForDebugger};
use nb_cdp::protocol::target::SetAutoAttach;
use nb_cdp::{Cdp, CdpError, Events, SessionId};

use crate::model::{BINDING, FollowUp};
use crate::{Inner, address};

/// The JavaScript world the observer script and the driver's own functions run in, apart from
/// the page's scripts.
pub(crate) const WORLD: &str = "nodeul-browser";
/// Reports DOM changes, value changes and scrolling through the binding, at most ten times a
/// second.
const OBSERVER: &str = include_str!("page.js");

pub(crate) async fn run(inner: Arc<Inner>, cdp: Cdp, mut events: Events, generation: u64) {
    while let Some(event) = events.next().await {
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
                tokio::spawn(set_up(
                    Arc::clone(&inner),
                    cdp.clone(),
                    session,
                    waiting,
                    generation,
                ));
            }
            FollowUp::Resume(session) => {
                let cdp = cdp.clone();
                tokio::spawn(async move { resume(&cdp, &session).await });
            }
            FollowUp::Blank(session) => {
                let cdp = cdp.clone();
                tokio::spawn(async move {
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
    // The pipe closed: the browser is gone. Calls in flight see their commands fail.
    let mut state = inner.lock();
    if state.generation == generation {
        state.detach();
    }
    drop(state);
    inner.changed.notify_waiters();
}

/// Makes a new session report what the model needs, then lets its target run.
///
/// The command that lets the target run goes out behind the others without waiting for their
/// answers. A tab a page opened without an opener has no renderer until its first navigation
/// goes on, and the commands before it are answered only then: waiting for them first would
/// wait forever (seen on Chromium 156 with a `target=_blank rel=noopener` link). The browser
/// handles a session's commands in the order they were sent, so the target still runs set up.
async fn set_up(inner: Arc<Inner>, cdp: Cdp, session: SessionId, waiting: bool, generation: u64) {
    let to = Some(&session);
    let resumed = async {
        if waiting {
            resume(&cdp, &session).await;
        }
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
        cdp.call(
            to,
            &AddScriptToEvaluateOnNewDocument {
                source: OBSERVER,
                world_name: WORLD,
                run_immediately: true,
            }
        ),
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

async fn resume(cdp: &Cdp, session: &SessionId) {
    let resumed: Result<_, CdpError> = cdp.call(Some(session), &RunIfWaitingForDebugger {}).await;
    if let Err(error) = resumed {
        tracing::debug!(%error, "Runtime.runIfWaitingForDebugger");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
