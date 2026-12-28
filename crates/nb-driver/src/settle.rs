//! Knowing what an action did to the page: the barrier of design §5.6, and the wait for the
//! page to be ready for the next step (design §4.3).
//!
//! Before an action the caller notes the model's event number ([`Inner::begin`]). After it,
//! [`Inner::barrier`] makes one more round trip on the tab's session, and on the session of
//! the frame that got the input when that is another, and waits until the dispatcher has
//! passed the answers: every event the action caused before the renderer answered is then in
//! the model. [`Inner::settle`] reads what the top frame's navigation did from the noted
//! number on. A navigation of the top frame holds the wait until it commits, fails or is
//! given up. A new document needs `load` and, ordinarily, 500 ms of quiet. Without one the
//! page gets the quiet its place in the batch asks for ([`Pace`]), 3 s at most. The frames
//! inside the page hold nothing and fail nothing: what they load is activity like any other.
//! Nothing here polls: the wait looks again when an event changes the model or when the quiet
//! window can first be over.

mod readiness;

use std::sync::Arc;
use std::time::Duration;

use nb_api::TabId;
use nb_cdp::SessionId;
use nb_cdp::protocol::runtime::ReleaseObjectGroup;
use tokio::time::Instant;

use crate::model::{Commit, State};
use crate::wait::{Check, Waited};
use crate::{Cancel, Inner};

/// How long a new document must be quiet after `load`.
pub(crate) const QUIET_AFTER_NAVIGATION: Duration = Duration::from_millis(500);
/// How long a page must be quiet after an action that loaded no document, when the page is
/// read or handed back next.
pub(crate) const QUIET: Duration = Duration::from_millis(300);
/// The same in the middle of a batch, for a page that did something after the action.
pub(crate) const QUIET_BETWEEN: Duration = Duration::from_millis(100);
/// How long after the barrier a step in the middle of a batch looks at the page once more:
/// what the action started in a later task (a timer, a frame, an answer that was on its way)
/// has shown by then.
pub(crate) const SECOND_LOOK: Duration = Duration::from_millis(50);
/// The longest wait for that quiet.
pub(crate) const QUIET_LIMIT: Duration = Duration::from_secs(3);
/// Time for a silent click/Enter or a route transition to start drawing its result.
const RESPONSE_GRACE: Duration = Duration::from_secs(1);
/// The handles one step holds on page objects; the barrier's round trip releases them.
pub(crate) const HANDLES: &str = "budeul-browser-step";

/// How much quiet a step waits for when it brought no new document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pace {
    /// Explicit first look after a navigation. No wait for background activity.
    Load,
    /// The last step of a call: the page is read or handed back next. [`QUIET`].
    Full,
    /// Final observation with no explicit condition. Only a result-producing input (a
    /// button click or Enter) waits a full grace period when no content has answered.
    Adaptive { wait_for_answer: bool },
    /// A step in the middle of a batch that can start anything (a click, a key, a choice).
    /// The caller looks twice, [`SECOND_LOOK`] apart; a page that did nothing since the
    /// action is ready, one that did gets [`QUIET_BETWEEN`].
    Brief,
    /// A step in the middle of a batch that writes or moves and starts nothing by itself
    /// (`fill`, `type` without Enter, `hover`, `scroll`): the barrier and no wait.
    Skip,
}

/// How the wait after an action ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum End {
    /// The page went quiet.
    Quiet,
    /// Ready for a fresh look. No claim about full-page quiet.
    Observable,
    /// The page was still loading or changing at the limit.
    Busy,
    /// The top frame's navigation had not committed at the limit.
    Pending,
    /// The top frame's navigation failed: the address, and why.
    Failed {
        url: String,
        reason: String,
    },
    /// The top frame committed a document at an address this browser does not open, and the
    /// tab was sent to `about:blank`: the address, and why it is refused.
    Refused {
        url: String,
        why: String,
    },
    /// A JavaScript dialog opened.
    Dialog,
    /// The tab closed.
    Closed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settled {
    pub end: End,
    /// The navigation the action caused, when it caused one.
    pub commit: Option<Commit>,
    /// From the action to the end of the wait.
    pub after: Duration,
    /// Whether the page was seen to do anything of its own since the action: a request, a
    /// change of what it shows, a new address, a tab, a dialog, a download.
    pub answered: bool,
}

/// The moment before an action.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Begun {
    /// The model's event number: what the action causes has a higher one.
    pub mark: u64,
    /// How often the tab's network and DOM had done something.
    stirs: u64,
    /// How often of those the page had done something of its own, and how many events of
    /// the browser were noted.
    changes: u64,
    content: u64,
    native_values: u64,
    plain: u64,
    pub noted: u64,
    pub at: Instant,
}

impl Begun {
    fn from_state(state: &State, id: TabId) -> Self {
        let tab = state.tabs.get(&id);
        Self {
            mark: state.seq,
            stirs: tab.map_or(0, |t| t.stirs),
            changes: tab.map_or(0, |t| t.changes),
            content: tab.map_or(0, |t| t.content_updates),
            native_values: tab.map_or(0, |t| t.native_values),
            plain: tab.map_or(0, |t| t.plain_updates),
            noted: state.noted,
            at: Instant::now(),
        }
    }
}

impl Inner {
    /// Notes the moment before an action on `tab`, and that the agent acts now.
    pub(crate) fn begin(&self, tab: TabId) -> Begun {
        let mut state = self.lock();
        if let Some(tab) = state.tabs.get_mut(&tab) {
            tab.acted();
        }
        Begun::from_state(&state, tab)
    }

    /// Notes the moment before a wait on `tab` that does nothing to the page.
    pub(crate) fn begin_watching(&self, tab: TabId) -> Begun {
        Begun::from_state(&self.lock(), tab)
    }

    /// Returns once the model holds every event the tab's renderer sent before it answered
    /// one more command; and the same for `also`, the frame that got the input and its
    /// session, when that is another process. Gives up at `deadline`, when the call is
    /// cancelled, and when a dialog opens, since a page with an open dialog answers nothing.
    /// A frame that the input sent elsewhere answers nothing either until it is there: it is
    /// not waited for.
    pub(crate) async fn barrier(
        &self,
        tab: TabId,
        also: Option<(&Arc<str>, &SessionId)>,
        deadline: Instant,
        cancel: &Cancel,
    ) {
        let (cdp, top) = {
            let state = self.lock();
            let (Some(cdp), Some(tab)) = (state.cdp.clone(), state.tabs.get(&tab)) else {
                return;
            };
            (cdp, tab.session.clone())
        };
        let release = ReleaseObjectGroup {
            object_group: HANDLES,
        };
        let frame_answer = async {
            let (frame, session) = also.filter(|(_, session)| **session != top)?;
            let held = self.wait(Some(deadline), cancel, |state| {
                let answers = state.tabs.get(&tab).is_some_and(|tab| {
                    let there = tab
                        .frames
                        .get(frame)
                        .is_some_and(|frame| frame.session == *session);
                    there && !tab.session_held(session)
                });
                if answers {
                    Check::<()>::Later
                } else {
                    Check::Done(())
                }
            });
            tokio::select! {
                mark = cdp.round_trip(Some(session), &release) => mark,
                _ = held => None,
            }
        };
        let answers = async { tokio::join!(cdp.round_trip(Some(&top), &release), frame_answer) };
        let stuck = self.wait(Some(deadline), cancel, |state| match state.tabs.get(&tab) {
            Some(tab) if tab.dialog.is_none() => Check::<()>::Later,
            _ => Check::Done(()),
        });
        let marks = tokio::select! {
            (top, frame) = answers => [top, frame],
            _ = stuck => return,
        };
        // The answers reached this task through their own channels; the events sent before
        // them are in the dispatcher's queue, and so are the marks.
        let passed = |state: &mut State| {
            let open = state.tabs.get(&tab).is_some_and(|tab| tab.dialog.is_none());
            if !open || marks.iter().flatten().all(|&mark| state.passed(mark)) {
                Check::Done(())
            } else {
                Check::Later
            }
        };
        let _ = self.wait(Some(deadline), cancel, passed).await;
    }

    /// Waits until the tab is ready for the next step after the action begun at `begun`, at
    /// most until `deadline`. See the module's documentation for what ready means.
    pub(crate) async fn settle(
        &self,
        tab: TabId,
        begun: Begun,
        pace: Pace,
        deadline: Instant,
        cancel: &Cancel,
    ) -> Settled {
        let look = |state: &mut State| -> Check<End> {
            let Some(tab) = state.tabs.get(&tab) else {
                return Check::Done(End::Closed);
            };
            if tab.dialog.is_some() {
                return Check::Done(End::Dialog);
            }
            let nav = tab.nav_since(begun.mark);
            if nav.pending {
                return Check::Later;
            }
            // The empty page the tab was sent to is there: nothing more to wait for.
            if let Some((url, why)) = nav.refused {
                return Check::Done(End::Refused { url, why });
            }
            if let Some((url, reason)) = nav.failed {
                return Check::Done(End::Failed { url, reason });
            }
            if pace == Pace::Load {
                return if nav.commit.is_some() && tab.main_frame().is_some_and(|frame| frame.loaded)
                {
                    Check::Done(End::Observable)
                } else {
                    Check::Later
                };
            }
            if let Pace::Adaptive { wait_for_answer } = pace {
                return readiness::observable(
                    tab,
                    begun,
                    nav.commit.as_ref(),
                    wait_for_answer,
                    state.noted == begun.noted,
                );
            }
            let now = Instant::now();
            if nav.commit.is_some_and(|commit| !commit.within) {
                if !tab.loaded() {
                    return Check::Later;
                }
                return match tab.busy_until(now, QUIET_AFTER_NAVIGATION) {
                    Some(at) => Check::At(at),
                    None => Check::Done(End::Quiet),
                };
            }
            let window = match pace {
                Pace::Full | Pace::Load | Pace::Adaptive { .. } => QUIET,
                Pace::Brief if tab.stirs != begun.stirs => QUIET_BETWEEN,
                Pace::Brief | Pace::Skip => return Check::Done(End::Quiet),
            };
            let limit = begun.at + QUIET_LIMIT;
            if now >= limit {
                return Check::Done(End::Busy);
            }
            match tab.busy_until(now, window) {
                Some(at) => Check::At(at.min(limit)),
                None => Check::Done(End::Quiet),
            }
        };
        let end = match self.wait(Some(deadline), cancel, look).await {
            // A call that was cancelled before this wait began has not waited for the page.
            Ok(Waited::Done(End::Quiet | End::Busy | End::Observable)) if cancel.is_cancelled() => {
                End::Cancelled
            }
            Ok(Waited::Done(end)) => end,
            Ok(Waited::TimedOut) => {
                let state = self.lock();
                match state.tabs.get(&tab).map(|tab| tab.nav_since(begun.mark)) {
                    Some(nav) if nav.pending => End::Pending,
                    Some(_) => End::Busy,
                    None => End::Closed,
                }
            }
            Err(_) => End::Cancelled,
        };
        let (commit, answered) = {
            let state = self.lock();
            let tab = state.tabs.get(&tab);
            let commit = tab.and_then(|tab| tab.nav_since(begun.mark).commit);
            let answered = commit.is_some()
                || state.noted != begun.noted
                || tab.is_none_or(|tab| {
                    if matches!(pace, Pace::Adaptive { .. }) {
                        tab.content_updates != begun.content
                            || tab.plain_updates != begun.plain
                            || readiness::native_response(tab, begun)
                    } else {
                        tab.changes != begun.changes
                    }
                });
            (commit, answered)
        };
        Settled {
            end,
            commit,
            after: begun.at.elapsed(),
            answered,
        }
    }
}

#[cfg(test)]
mod tests {
    use nb_cdp::fake::{Answer, FakeEvent};
    use serde_json::{Value, json};

    use super::*;
    use crate::testkit::Recorded;

    /// The step limit the waits below run against.
    const LIMIT: Duration = Duration::from_secs(10);
    const NEXT: &str = "https://example.com/next";

    fn commit(url: &str, within: bool) -> Commit {
        Commit {
            url: url.to_owned(),
            within,
        }
    }

    /// The recorded form page in a tab that is set up, and the browser's side of it.
    struct Page {
        recorded: Recorded,
        tab: TabId,
        frame: String,
    }

    impl Page {
        async fn open() -> Self {
            let recorded = Recorded::open("form-post").await;
            let tab = recorded
                .driver
                .inner
                .ready_tab(None, &Cancel::new())
                .await
                .unwrap();
            let frame = recorded.page["sessions"]["page"]["frameTree"]["frame"]["id"]
                .as_str()
                .unwrap()
                .to_owned();
            let page = Self {
                recorded,
                tab,
                frame,
            };
            world(&page, &page.frame, 1);
            page
        }

        fn inner(&self) -> &Inner {
            &self.recorded.driver.inner
        }

        fn emit(&self, method: &str, params: Value) {
            self.recorded.browser.emit(Some("page"), method, params);
        }

        fn started(&self, url: &str) {
            let started = json!({"frameId": self.frame, "url": url, "loaderId": "L2", "navigationType": "differentDocument"});
            self.emit("Page.frameStartedNavigating", started);
        }

        fn committed(&self, url: &str) {
            self.emit("Page.frameNavigated", json!({"frame": {"id": self.frame, "loaderId": "L2", "url": url}, "type": "Navigation"}));
        }

        fn loaded(&self) {
            self.emit(
                "Page.lifecycleEvent",
                json!({"frameId": self.frame, "loaderId": "L2", "name": "load"}),
            );
        }

        /// The wait after the last action of a call that begins now, while `browser` plays
        /// the browser's part.
        async fn settled(&self, browser: impl Future<Output = ()>) -> Settled {
            self.settled_for(Pace::Full, &Cancel::new(), browser).await
        }

        /// The same after an action in the middle of a batch.
        async fn between(&self, pace: Pace, browser: impl Future<Output = ()>) -> Settled {
            self.settled_for(pace, &Cancel::new(), browser).await
        }

        async fn settled_for(
            &self,
            pace: Pace,
            cancel: &Cancel,
            browser: impl Future<Output = ()>,
        ) -> Settled {
            let begun = self.inner().begin(self.tab);
            let waited = async {
                self.inner()
                    .barrier(self.tab, None, begun.at + LIMIT, cancel)
                    .await;
                self.inner()
                    .settle(self.tab, begun, pace, begun.at + LIMIT, cancel)
                    .await
            };
            tokio::join!(waited, browser).0
        }

        /// A request that starts now and is answered at once.
        fn fetches(&self, id: &str) {
            self.emit(
                "Network.requestWillBeSent",
                json!({"requestId": id, "loaderId": "L1", "frameId": self.frame, "type": "Fetch"}),
            );
            self.emit("Network.loadingFinished", json!({"requestId": id}));
        }

        /// A frame inside the page that is asked to load `url` and gets no answer.
        fn frame_hangs(&self, id: &str, url: &str) {
            self.emit(
                "Page.frameAttached",
                json!({"frameId": id, "parentFrameId": self.frame}),
            );
            let loader = format!("L-{id}");
            let started = json!({"frameId": id, "url": url, "loaderId": loader, "navigationType": "differentDocument"});
            self.emit("Page.frameStartedNavigating", started);
            self.emit(
                "Network.requestWillBeSent",
                json!({"requestId": loader, "loaderId": loader, "frameId": id, "type": "Document"}),
            );
        }
    }

    async fn after(ms: u64) {
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn pending_page_data_is_bound_to_the_time_frame_and_loader() {
        let page = Page::open().await;
        let loader = page.inner().lock().tabs[&page.tab]
            .main_frame()
            .unwrap()
            .loader
            .clone();
        let send = |id: &str, kind: &str, frame: &str, document: &str| {
            page.emit(
                "Network.requestWillBeSent",
                json!({
                    "requestId": id, "type": kind, "frameId": frame, "loaderId": document
                }),
            );
        };
        send("earlier", "Fetch", &page.frame, &loader);
        crate::testkit::settle().await;
        after(1).await;
        let selected = Instant::now();
        let pending = || page.inner().lock().tabs[&page.tab].waits_for_main_data_since(selected);
        page.emit(
            "Page.frameAttached",
            json!({"frameId":"other","parentFrameId":page.frame}),
        );
        send("tile", "Image", &page.frame, &loader);
        send("old", "XHR", &page.frame, "past");
        send("child", "Fetch", "other", &loader);
        crate::testkit::settle().await;
        assert!(!pending());
        for kind in ["Fetch", "XHR"] {
            send(kind, kind, &page.frame, &loader);
            crate::testkit::settle().await;
            assert!(pending(), "{kind}");
            page.emit("Network.loadingFinished", json!({"requestId": kind}));
            crate::testkit::settle().await;
            assert!(!pending());
        }
    }

    /// How a wait ended, without whether the page answered: the tests of that say so.
    #[derive(Debug)]
    struct Ended {
        end: End,
        commit: Option<Commit>,
        after: Duration,
    }

    impl PartialEq<Ended> for Settled {
        fn eq(&self, other: &Ended) -> bool {
            self.end == other.end && self.commit == other.commit && self.after == other.after
        }
    }

    fn ended(end: End, commit: Option<Commit>, after_ms: u64) -> Ended {
        Ended {
            end,
            commit,
            after: Duration::from_millis(after_ms),
        }
    }

    fn reports(page: &Page, payload: &str) {
        page.emit(
            "Runtime.bindingCalled",
            json!({"name": crate::model::BINDING, "payload": payload, "executionContextId": 1}),
        );
    }

    #[tokio::test(start_paused = true)]
    async fn explicit_load_needs_the_new_document_and_ignores_unrelated_activity() {
        let page = Page::open().await;
        let result = page
            .between(Pace::Load, async {
                after(100).await;
                page.started(NEXT);
                after(120).await;
                page.committed(NEXT);
                page.fetches("R1");
                after(200).await;
                page.loaded();
            })
            .await;
        assert_eq!(
            result,
            ended(End::Observable, Some(commit(NEXT, false)), 420)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_commit_without_load_does_not_satisfy_the_condition() {
        let page = Page::open().await;
        let result = page
            .between(Pace::Load, async {
                page.started(NEXT);
                page.committed(NEXT);
            })
            .await;
        assert_eq!(result, ended(End::Busy, Some(commit(NEXT, false)), 10_000));
    }

    const RESULT: Pace = Pace::Adaptive {
        wait_for_answer: true,
    };

    #[tokio::test(start_paused = true)]
    async fn only_a_checked_current_document_can_shorten_the_implicit_read() {
        for (pace, context, flags, expected) in [
            (RESULT, 2, 3080, 40),  // classified, UI checked, initial page
            (RESULT, 1, 3080, 500), // previous world
            (RESULT, 2, 2056, 500), // unchecked
            (RESULT, 2, 3144, 500), // uncertain
            (Pace::Full, 2, 3080, 500),
            (Pace::Brief, 2, 3080, 500),
        ] {
            let page = Page::open().await;
            let result = page
                .between(pace, async {
                    page.started(NEXT);
                    page.committed(NEXT);
                    world(&page, &page.frame, 2);
                    page.loaded();
                    report_in(&page, context, flags);
                })
                .await;
            assert_eq!(
                result.after.as_millis(),
                expected,
                "{pace:?} {context} {flags}"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn late_static_evidence_does_not_cancel_parse_uncertainty() {
        let page = Page::open().await;
        let initial = page
            .between(RESULT, async {
                page.started(NEXT);
                page.committed(NEXT);
                world(&page, &page.frame, 2);
                page.loaded();
                report_in(&page, 2, 585); // uncertain parser batch, checking UI
                after(20).await;
                report_in(&page, 2, 3080); // complete scan of the unchanged document
            })
            .await;
        assert!(initial.after >= QUIET_AFTER_NAVIGATION);
        let toggle = page
            .between(RESULT, async {
                report_in(&page, 2, 5129);
            })
            .await;
        assert_eq!(toggle, ended(End::Observable, None, 20));
    }

    #[tokio::test(start_paused = true)]
    async fn a_native_change_needs_a_static_document_and_a_new_checked_report_for_each_action() {
        let page = Page::open().await;
        report_in(&page, 1, 3080); // classified, checked, static
        let toggle = page
            .between(RESULT, async {
                after(15).await;
                report_in(&page, 1, 5129); // classified, checked, native change
            })
            .await;
        assert_eq!(toggle, ended(End::Observable, None, 35));
        assert!(toggle.answered);
        let next = page.between(RESULT, async {}).await;
        assert_eq!(next.after.as_millis(), 1_000);
        assert!(!next.answered);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stale_unchecked_or_revoked_toggle_cannot_stand_in_for_an_answer() {
        for (id, initial, change, revoke) in [
            (2, 3080, 5129, false),
            (1, 1032, 5129, false),
            (1, 3080, 4105, false),
            (1, 3080, 5193, false),
            (1, 3080, 5129, true),
        ] {
            let page = Page::open().await;
            report_in(&page, 1, initial);
            let result = page
                .between(RESULT, async {
                    after(10).await;
                    report_in(&page, id, change);
                    if revoke {
                        after(5).await;
                        report_in(&page, 1, 1097); // uncertain
                    }
                    after(250).await;
                    report_in(&page, 1, 1049);
                })
                .await;
            assert!(
                result.after.as_millis() >= 360,
                "{id} {initial} {change} {revoke}"
            );
            assert!(result.answered);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn large_capture_never_releases_the_wait_or_skips_verification() {
        for case in ["stable", "changed", "cancelled", "request", "old-world"] {
            let page = Page::open().await;
            let inner = page.inner();
            let begun = inner.begin(page.tab);
            let cancel = Cancel::new();
            let deadline = begun.at + LIMIT;
            let browser = async {
                page.started(NEXT);
                page.committed(NEXT);
                world(&page, &page.frame, 2);
                page.loaded();
                report_in(&page, if case == "old-world" { 1 } else { 2 }, 9224);
                if case == "request" {
                    page.fetches("data");
                }
                if case == "changed" {
                    after(380).await;
                    report_in(&page, 2, 1049);
                }
            };
            let wait = inner.settle(page.tab, begun, RESULT, deadline, &cancel);
            tokio::pin!(wait);
            let ((settled, prepared), ()) = tokio::join!(
                inner.prepare_during_wait(page.tab, begun, &cancel, wait),
                browser,
            );
            assert!(
                settled.after >= QUIET_AFTER_NAVIGATION,
                "{case}: {settled:?}"
            );
            assert_eq!(settled.end, End::Quiet);
            let eligible = !matches!(case, "request" | "old-world");
            assert_eq!(prepared.is_some(), eligible, "{case}");
            if let Some(prepared) = prepared {
                if case == "cancelled" {
                    assert!(cancel.cancel());
                }
                let usable = prepared
                    .revalidate(inner, page.tab, &cancel, deadline)
                    .await;
                assert_eq!(usable.is_some(), case == "stable", "{case}");
            }
            assert!(inner.lock().tabs[&page.tab].capture.is_none());
            let count = |method| {
                page.recorded
                    .browser
                    .requests()
                    .iter()
                    .filter(|r| r.method == method)
                    .count()
            };
            assert_eq!(
                count("Accessibility.getFullAXTree"),
                usize::from(eligible),
                "{case}"
            );
            assert_eq!(
                count("DOMSnapshot.captureSnapshot"),
                usize::from(eligible) + usize::from(case == "stable"),
                "{case}"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_completed_data_request_can_still_have_pending_render_work() {
        let page = Page::open().await;
        let result = page
            .between(RESULT, async {
                page.started(NEXT);
                page.committed(NEXT);
                world(&page, &page.frame, 2);
                page.loaded();
                report_in(&page, 2, 3080);
                after(20).await;
                page.fetches("R1");
                after(140).await;
                report_in(&page, 2, 1049);
            })
            .await;
        assert_eq!(result, ended(End::Quiet, Some(commit(NEXT, false)), 660));
    }

    #[tokio::test(start_paused = true)]
    async fn late_content_revokes_early_read_and_loading_keeps_its_gate() {
        let page = Page::open().await;
        let result = page
            .between(RESULT, async {
                page.started(NEXT);
                page.committed(NEXT);
                world(&page, &page.frame, 2);
                page.loaded();
                report_in(&page, 2, 3080);
                after(20).await;
                report_in(&page, 2, 1065); // loading
                after(660).await;
                report_in(&page, 2, 1049); // finished with new content
            })
            .await;
        assert_eq!(result, ended(End::Quiet, Some(commit(NEXT, false)), 1180));
    }

    #[tokio::test(start_paused = true)]
    async fn a_finished_indicator_scan_can_clear_a_loading_cue_in_an_uncertain_mutation_batch() {
        let page = Page::open().await;
        let result = page
            .between(RESULT, async {
                reports(&page, "1065,0"); // DOM changed, checked, loading
                after(150).await;
                reports(&page, "1097,0"); // DOM change uncertain, UI independently checked and clear
            })
            .await;
        assert_ne!(result.end, End::Busy, "{result:?}");
        assert!(result.after <= RESPONSE_GRACE);
    }

    #[tokio::test(start_paused = true)]
    async fn pending_validation_gates_the_read_without_restarting_content_quiet() {
        let page = Page::open().await;
        let result = page
            .between(RESULT, async {
                reports(&page, "537,0"); // new content, validation still running
                after(800).await;
                reports(&page, "1032,0"); // validation finished, no new page activity
            })
            .await;
        assert_eq!(result, ended(End::Observable, None, 800));
    }

    fn world(page: &Page, frame: &str, id: i64) {
        page.emit(
            "Runtime.executionContextCreated",
            json!({"context":{
                "id": id, "name": crate::dispatch::WORLD, "auxData":{"frameId":frame}
            }}),
        );
    }

    fn report_in(page: &Page, id: i64, bits: u32) {
        page.emit(
            "Runtime.bindingCalled",
            json!({"name":crate::model::BINDING,
            "payload":format!("{bits},0"),"executionContextId":id}),
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_late_binding_from_the_replaced_document_cannot_confirm_a_current_answer() {
        let page = Page::open().await;
        page.started("https://new.test/");
        page.committed("https://new.test/");
        page.loaded();
        world(&page, &page.frame, 2);
        page.inner()
            .until(Some(Instant::now() + LIMIT), &Cancel::new(), |state| {
                if state.tabs[&page.tab]
                    .main_frame()
                    .is_some_and(|frame| frame.world == Some(2))
                {
                    Check::Done(())
                } else {
                    Check::Later
                }
            })
            .await
            .unwrap()
            .unwrap();
        let result = page
            .between(RESULT, async {
                after(40).await;
                report_in(&page, 1, 25);
                after(610).await;
                report_in(&page, 2, 25);
            })
            .await;
        assert_eq!(result, ended(End::Observable, None, 750));
    }

    #[tokio::test(start_paused = true)]
    async fn a_cached_world_of_the_previous_loader_cannot_mark_the_new_document_busy() {
        let page = Page::open().await;
        page.started("https://new.test/");
        page.committed("https://new.test/");
        page.loaded();
        // The handle cache may still hold context 1, but its observer was retired at commit.
        page.inner()
            .until(Some(Instant::now() + LIMIT), &Cancel::new(), |state| {
                let frame = state.tabs[&page.tab].main_frame().unwrap();
                if frame.loaded && &*frame.loader == "L2" {
                    Check::Done(())
                } else {
                    Check::Later
                }
            })
            .await
            .unwrap()
            .unwrap();
        let original = page.inner().lock().tabs[&page.tab].stamp.dom;
        let result = page
            .between(RESULT, async {
                after(40).await;
                report_in(&page, 1, 57);
                after(610).await;
                world(&page, &page.frame, 2);
                report_in(&page, 2, 25);
            })
            .await;
        assert_eq!(result, ended(End::Observable, None, 750));
        assert!(page.inner().lock().tabs[&page.tab].stamp.dom >= original + 2);
    }

    #[tokio::test(start_paused = true)]
    async fn value_entry_without_a_result_still_uses_the_normal_300ms() {
        let page = Page::open().await;
        let got = page
            .between(
                Pace::Adaptive {
                    wait_for_answer: false,
                },
                async {},
            )
            .await;
        assert_eq!(got, ended(End::Quiet, None, 300));
    }

    #[tokio::test(start_paused = true)]
    async fn decoration_after_an_over_budget_parse_does_not_extend_its_uncertainty() {
        let page = Page::open().await;
        let url = "https://example.test/spinner";
        let result = page
            .between(RESULT, async {
                page.started(url);
                page.committed(url);
                world(&page, &page.frame, 2);
                page.loaded();
                report_in(&page, 2, 73);
                for _ in 0..5 {
                    after(100).await;
                    report_in(&page, 2, 9);
                }
            })
            .await;
        assert_eq!(
            result,
            ended(End::Observable, Some(commit(url, false)), 500)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_sparse_region_replaced_in_the_same_document_releases_the_default_wait() {
        let page = Page::open().await;
        let result = page
            .between(RESULT, async {
                after(25).await;
                reports(&page, "393,0,2000"); // newly visible sparse text
                after(1_650).await;
                reports(&page, "25,0"); // a real result replaced the message
            })
            .await;
        assert_eq!(result, ended(End::Observable, None, 1_775));
    }

    #[tokio::test(start_paused = true)]
    async fn a_sparse_region_in_a_new_document_waits_for_its_own_later_result() {
        let page = Page::open().await;
        let url = "https://example.test/collection";
        let result = page.between(RESULT, async {
            page.started(url);page.committed(url);world(&page,&page.frame,2);page.loaded();
            page.emit("Runtime.bindingCalled", json!({"name":crate::model::BINDING,"payload":"393,0,2000","executionContextId":2}));
            after(1_650).await;
            report_in(&page,2,137);
        }).await;
        assert_eq!(result, ended(End::Quiet, Some(commit(url, false)), 2_150));
    }

    #[tokio::test(start_paused = true)]
    async fn reports_cannot_rearm_an_unchanged_region_or_hold_an_unrelated_action() {
        let page = Page::open().await;
        let result = page
            .between(RESULT, async {
                reports(&page, "393,0,2000");
                for _ in 0..5 {
                    after(250).await;
                    reports(&page, "9,0,2000");
                }
            })
            .await;
        assert_eq!(result, ended(End::Observable, None, 2_000));
        let next = page
            .between(RESULT, async {
                reports(&page, "9,0,1500");
            })
            .await;
        assert_eq!(next, ended(End::Observable, None, 1_000));
    }

    #[tokio::test(start_paused = true)]
    async fn decorative_mutations_invalidate_the_capture_without_claiming_an_answer() {
        let page = Page::open().await;
        let stamp = page.inner().lock().tabs[&page.tab].stamp.dom;
        let result = page
            .between(RESULT, async {
                for _ in 0..9 {
                    after(100).await;
                    reports(&page, "9,0");
                }
            })
            .await;
        assert_eq!(result, ended(End::Observable, None, 1_000));
        assert!(!result.answered);
        assert!(page.inner().lock().tabs[&page.tab].stamp.dom >= stamp + 9);
    }

    #[tokio::test(start_paused = true)]
    async fn a_late_visible_answer_beats_the_silent_grace_then_gets_a_short_quiet_window() {
        let page = Page::open().await;
        let result = page
            .between(RESULT, async {
                after(100).await;
                reports(&page, "12,0"); // browser focus
                after(300).await;
                reports(&page, "9,0"); // control disabled, or decoration
                after(450).await;
                reports(&page, "25,0"); // renderer shows the result
            })
            .await;
        assert_eq!(result, ended(End::Observable, None, 950));
        assert!(result.answered);
    }

    #[tokio::test(start_paused = true)]
    async fn stable_plain_text_uses_normal_quiet_but_weak_churn_does_not_delay_a_strong_result() {
        let page = Page::open().await;
        let plain = page
            .between(RESULT, async {
                reports(&page, "137,0");
            })
            .await;
        assert_eq!(plain, ended(End::Quiet, None, 300));
        assert!(plain.answered);
        let churn = page
            .between(RESULT, async {
                for _ in 0..4 {
                    after(150).await;
                    reports(&page, "137,0");
                }
                after(50).await;
                reports(&page, "25,0"); // actual status
                after(60).await;
                reports(&page, "137,0"); // unrelated weak change
            })
            .await;
        assert_eq!(churn, ended(End::Observable, None, 750));
    }

    #[tokio::test(start_paused = true)]
    async fn post_input_plain_updates_can_outlast_the_first_response_grace() {
        let page = Page::open().await;
        let rendering = page
            .between(RESULT, async {
                after(200).await;
                reports(&page, "137,0");
                for _ in 1..10 {
                    after(150).await;
                    reports(&page, "137,0");
                }
            })
            .await;
        assert_eq!(rendering, ended(End::Quiet, None, 1_850));
        let endless = page
            .between(RESULT, async {
                for _ in 0..21 {
                    after(150).await;
                    reports(&page, "137,0");
                }
            })
            .await;
        assert_eq!(endless, ended(End::Busy, None, 3_000));
    }

    #[tokio::test(start_paused = true)]
    async fn a_status_before_or_with_a_route_is_not_the_new_panel() {
        let url = "https://example.test/collection";
        for before in [true, false] {
            let page = Page::open().await;
            let result = page
                .between(RESULT, async {
                    if before {
                        reports(&page, "1049,0");
                    }
                    after(30).await;
                    page.emit(
                        "Page.navigatedWithinDocument",
                        json!({"frameId":page.frame,"url":url}),
                    );
                    if !before {
                        reports(&page, "1049,0");
                    }
                    after(if before { 680 } else { 340 }).await;
                    reports(&page, "1049,0");
                })
                .await;
            let at = if before { 810 } else { 470 };
            assert_eq!(result, ended(End::Observable, Some(commit(url, true)), at));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn disabled_button_protects_interim_text_for_only_its_own_action() {
        let page = Page::open().await;
        let held = page
            .between(RESULT, async {
                reports(&page, "17433,0"); // disabled initiating button and live status
            })
            .await;
        assert_eq!(held.after.as_millis(), 500);
        let other = page
            .between(RESULT, async {
                reports(&page, "1049,0");
            })
            .await;
        assert_eq!(other.after.as_millis(), 100);
        let ready = page
            .between(RESULT, async {
                reports(&page, "17433,0");
                after(230).await;
                reports(&page, "1049,0");
            })
            .await;
        assert_eq!(ready.after.as_millis(), 330);
    }

    #[tokio::test(start_paused = true)]
    async fn a_route_alone_does_not_beat_its_later_panel() {
        let page = Page::open().await;
        let url = "https://example.test/new";
        let result = page
            .between(RESULT, async {
                after(320).await;
                page.emit(
                    "Page.navigatedWithinDocument",
                    json!({"frameId":page.frame,"url":url}),
                );
                after(150).await;
                reports(&page, "25,0");
            })
            .await;
        assert_eq!(result, ended(End::Observable, Some(commit(url, true)), 570));
    }

    #[tokio::test(start_paused = true)]
    async fn another_frames_updates_cannot_clear_a_pending_status() {
        let page = Page::open().await;
        let result = page
            .between(RESULT, async {
                page.emit(
                    "Page.frameAttached",
                    json!({"frameId":"child","parentFrameId":page.frame}),
                );
                world(&page, &page.frame, 1);
                world(&page, "child", 2);
                report_in(&page, 2, 57); // this child shows a loading message
                after(140).await;
                report_in(&page, 1, 25); // unrelated content in main
                after(560).await;
                report_in(&page, 2, 25); // child is done
            })
            .await;
        assert_eq!(result, ended(End::Observable, None, 800));
        assert!(result.answered);
    }

    #[tokio::test(start_paused = true)]
    async fn pending_network_and_new_document_load_still_gate_adaptive_reads() {
        let page = Page::open().await;
        let first=page.between(RESULT,async {
            reports(&page,"25,0");
            page.emit("Network.requestWillBeSent",json!({"requestId":"fetch","loaderId":"L1","frameId":page.frame,"type":"Fetch"}));
            after(750).await;
            page.emit("Network.loadingFinished",json!({"requestId":"fetch"}));
        }).await;
        assert_eq!(first, ended(End::Observable, None, 850));
        let url = "https://example.test/new";
        let second = page
            .between(RESULT, async {
                page.started(url);
                after(100).await;
                page.committed(url);
                world(&page, &page.frame, 2);
                report_in(&page, 2, 25);
                after(500).await;
                page.loaded();
                after(400).await;
                report_in(&page, 2, 9);
            })
            .await;
        assert_eq!(
            second,
            ended(End::Observable, Some(commit(url, false)), 1_100)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_action_that_changes_nothing_gets_its_quiet_and_no_more() {
        let page = Page::open().await;
        let settled = page.settled(async {}).await;
        assert_eq!(settled, ended(End::Quiet, None, 300));
    }

    #[tokio::test(start_paused = true)]
    async fn quiet_counts_from_the_last_thing_the_page_did() {
        let page = Page::open().await;
        let settled = page
            .settled(async {
                after(200).await;
                page.emit("Network.requestWillBeSent", json!({"requestId": "R1", "loaderId": "L1", "frameId": page.frame, "type": "Fetch"}));
                after(150).await;
                page.emit("Network.loadingFinished", json!({"requestId": "R1"}));
            })
            .await;
        assert_eq!(settled, ended(End::Quiet, None, 650));
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_that_never_rests_is_left_after_three_seconds() {
        let page = Page::open().await;
        let settled = page
            .settled(async {
                for request in 0..40 {
                    after(100).await;
                    let id = format!("R{request}");
                    page.emit("Network.requestWillBeSent", json!({"requestId": id, "loaderId": "L1", "frameId": page.frame, "type": "XHR"}));
                    page.emit("Network.loadingFinished", json!({"requestId": id}));
                }
            })
            .await;
        assert_eq!(settled, ended(End::Busy, None, 3_000));
    }

    /// A route of a single-page site (Naver Map's, for one) is a new address first and what
    /// belongs to it a moment later. The new address is activity: the wait goes on from it,
    /// and from what the page draws next.
    #[tokio::test(start_paused = true)]
    async fn a_new_address_within_the_document_holds_the_wait_for_what_it_draws() {
        let page = Page::open().await;
        let url = "http://127.0.0.1:18080/forms/form-post.html?directions=transit";
        let settled = page
            .settled(async {
                after(250).await;
                page.emit(
                    "Page.navigatedWithinDocument",
                    json!({"frameId": page.frame, "url": url}),
                );
                after(150).await;
                reports(&page, "1,0");
            })
            .await;
        assert_eq!(settled, ended(End::Quiet, Some(commit(url, true)), 700));
        assert!(settled.answered);
    }

    /// Whether the page was seen to do anything about the action. The focus that moves and a
    /// style that runs out are the browser's doing: they hold the wait and are no answer.
    #[tokio::test(start_paused = true)]
    async fn what_the_browser_does_about_input_is_not_the_page_s_answer() {
        let page = Page::open().await;
        let settled = page.settled(async {}).await;
        assert!(!settled.answered);

        let settled = page
            .settled(async {
                after(100).await;
                reports(&page, "4,0");
            })
            .await;
        assert_eq!(settled, ended(End::Quiet, None, 400));
        assert!(!settled.answered);
        let settled = page.between(Pace::Brief, async {}).await;
        assert!(!settled.answered);

        for payload in ["1,0", "2,0", "5,0"] {
            let settled = page.settled(async { reports(&page, payload) }).await;
            assert!(settled.answered, "{payload}");
        }
        let settled = page.settled(async { page.fetches("R1") }).await;
        assert!(settled.answered);
        let url = "http://127.0.0.1:18080/forms/form-post.html#contact";
        let moved = json!({"frameId": page.frame, "url": url});
        let settled = page
            .settled(async { page.emit("Page.navigatedWithinDocument", moved) })
            .await;
        assert!(settled.answered);
        let settled = page
            .settled(async { page.emit("Page.fileChooserOpened", json!({"mode": "selectSingle"})) })
            .await;
        assert!(settled.answered);
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_address_of_the_same_document_is_a_navigation_without_a_load() {
        let page = Page::open().await;
        let url = "http://127.0.0.1:18080/forms/form-post.html#contact";
        let settled = page
            .settled(async {
                page.emit(
                    "Page.navigatedWithinDocument",
                    json!({"frameId": page.frame, "url": url}),
                );
            })
            .await;
        assert_eq!(settled, ended(End::Quiet, Some(commit(url, true)), 300));
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_document_is_waited_for_until_load_and_half_a_second_of_quiet() {
        let page = Page::open().await;
        let settled = page
            .settled(async {
                page.started(NEXT);
                after(400).await;
                page.committed(NEXT);
                after(250).await;
                page.loaded();
            })
            .await;
        // Asked at 0, there at 400, loaded at 650, and nothing since the commit.
        assert_eq!(settled, ended(End::Quiet, Some(commit(NEXT, false)), 900));
    }

    /// The document the tab had when the driver met it counts as loaded on the frame tree's
    /// word. That word says nothing about the document that comes after it.
    #[tokio::test(start_paused = true)]
    async fn the_load_of_the_document_before_does_not_end_the_wait_for_the_new_one() {
        let page = Page::open().await;
        assert!(
            page.inner()
                .lock()
                .tabs
                .values()
                .all(crate::model::Tab::loaded)
        );
        let settled = page
            .settled(async {
                page.started(NEXT);
                after(400).await;
                page.committed(NEXT);
                after(100).await;
                // What Chromium replays for the document before, or sends late.
                page.emit(
                    "Page.lifecycleEvent",
                    json!({"frameId": page.frame, "loaderId": "L1", "name": "load"}),
                );
                after(2_000).await;
                page.loaded();
            })
            .await;
        // Asked at 0, there at 400, loaded at 2,500, and long quiet by then.
        assert_eq!(settled, ended(End::Quiet, Some(commit(NEXT, false)), 2_500));
    }

    #[tokio::test(start_paused = true)]
    async fn a_navigation_that_gets_no_answer_is_still_pending_at_the_limit() {
        let page = Page::open().await;
        let settled = page.settled(async { page.started(NEXT) }).await;
        assert_eq!(settled, ended(End::Pending, None, 10_000));
        assert_eq!(
            page.inner().lock().tabs[&page.tab].waiting_for(),
            Some(NEXT)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_document_that_never_finishes_loading_is_busy_at_the_limit() {
        let page = Page::open().await;
        let settled = page
            .settled(async {
                page.started(NEXT);
                page.committed(NEXT);
            })
            .await;
        assert_eq!(settled, ended(End::Busy, Some(commit(NEXT, false)), 10_000));
    }

    #[tokio::test(start_paused = true)]
    async fn a_navigation_that_is_given_up_leaves_the_page_it_was() {
        let page = Page::open().await;
        let settled = page
            .settled(async {
                page.started(NEXT);
                after(700).await;
                page.emit("Page.frameStoppedLoading", json!({"frameId": page.frame}));
            })
            .await;
        // The quiet of an action without a navigation, which was over long before.
        assert_eq!(settled, ended(End::Quiet, None, 700));
        assert_eq!(page.inner().lock().tabs[&page.tab].waiting_for(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_navigation_that_fails_says_which_address_and_why() {
        let page = Page::open().await;
        let down = "https://example.com/down";
        let settled = page
            .settled(async {
                page.started(down);
                page.emit("Network.requestWillBeSent", json!({"requestId": "L2", "loaderId": "L2", "frameId": page.frame, "type": "Document"}));
                after(120).await;
                page.emit("Network.loadingFailed", json!({"requestId": "L2", "errorText": "net::ERR_CONNECTION_REFUSED", "type": "Document"}));
                page.emit(
                    "Page.frameNavigated",
                    json!({
                        "frame": {"id": page.frame, "loaderId": "L2", "url": "chrome-error://chromewebdata/", "unreachableUrl": down},
                        "type": "Navigation",
                    }),
                );
            })
            .await;
        let failed = End::Failed {
            url: down.to_owned(),
            reason: "net::ERR_CONNECTION_REFUSED".to_owned(),
        };
        assert_eq!(settled, ended(failed, None, 120));
    }

    #[tokio::test(start_paused = true)]
    async fn a_dialog_ends_the_wait_at_once() {
        let page = Page::open().await;
        let settled = page
            .settled(async {
                page.started(NEXT);
                after(80).await;
                page.emit(
                    "Page.javascriptDialogOpening",
                    json!({"message": "떠나시겠습니까?", "type": "beforeunload"}),
                );
            })
            .await;
        assert_eq!(settled, ended(End::Dialog, None, 80));
    }

    #[tokio::test(start_paused = true)]
    async fn a_tab_that_closes_ends_the_wait() {
        let page = Page::open().await;
        let settled = page
            .settled(async {
                after(50).await;
                page.recorded.browser.emit(
                    None,
                    "Target.detachedFromTarget",
                    json!({"sessionId": "page"}),
                );
            })
            .await;
        assert_eq!(settled, ended(End::Closed, None, 50));
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_call_does_not_wait_for_the_page() {
        let page = Page::open().await;
        let cancel = Cancel::new();
        let settled = page
            .settled_for(Pace::Full, &cancel, async {
                page.started(NEXT);
                after(1_500).await;
                assert!(cancel.cancel());
            })
            .await;
        assert_eq!(settled, ended(End::Cancelled, None, 1_500));
    }

    /// In the middle of a batch (design §5.6): a step that writes or moves is not waited
    /// for at all, and a step that can start anything is waited for only when the page did
    /// something about it.
    #[tokio::test(start_paused = true)]
    async fn a_step_in_the_middle_of_a_batch_does_not_wait_for_a_page_that_did_nothing() {
        let page = Page::open().await;
        let settled = page.between(Pace::Skip, async {}).await;
        assert_eq!(settled, ended(End::Quiet, None, 0));
        let settled = page.between(Pace::Brief, async {}).await;
        assert_eq!(settled, ended(End::Quiet, None, 0));
        // A page that did something is not waited for either after a step that only wrote:
        // the page's answer to a `fill` is not what the next step depends on.
        let settled = page.between(Pace::Skip, async { page.fetches("R1") }).await;
        assert_eq!(settled, ended(End::Quiet, None, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_that_did_something_gets_a_tenth_of_a_second_of_quiet_between_steps() {
        let page = Page::open().await;
        let settled = page
            .between(Pace::Brief, async {
                page.fetches("R1");
                after(60).await;
                page.fetches("R2");
            })
            .await;
        // Quiet counts from the last thing the page did, at 60 ms.
        assert_eq!(settled, ended(End::Quiet, None, 160));

        // A change the page's observer reports counts like a request, from when it happened.
        let settled = page
            .between(Pace::Brief, async {
                page.fetches("R3");
                after(20).await;
                reports(&page, "1,15");
            })
            .await;
        assert_eq!(settled, ended(End::Quiet, None, 105));
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_that_never_rests_between_steps_is_left_after_three_seconds() {
        let page = Page::open().await;
        let settled = page
            .between(Pace::Brief, async {
                for request in 0..80 {
                    page.fetches(&format!("R{request}"));
                    after(50).await;
                }
            })
            .await;
        assert_eq!(settled, ended(End::Busy, None, 3_000));
    }

    /// A navigation is waited for in the middle of a batch as at its end: the next step is
    /// for the page it leads to.
    #[tokio::test(start_paused = true)]
    async fn a_new_document_between_steps_gets_the_wait_of_a_new_document() {
        for pace in [Pace::Brief, Pace::Skip] {
            let page = Page::open().await;
            let settled = page
                .between(pace, async {
                    page.started(NEXT);
                    after(400).await;
                    page.committed(NEXT);
                    after(250).await;
                    page.loaded();
                })
                .await;
            assert_eq!(
                settled,
                ended(End::Quiet, Some(commit(NEXT, false)), 900),
                "{pace:?}"
            );
        }
    }

    /// A frame inside the page that is still loading holds no step and fails none. Its
    /// request is activity like any other request in flight: the page counts as busy until
    /// the request is old enough to be a stream, and a step without a navigation of its own
    /// leaves after the limit of the quiet window.
    #[tokio::test(start_paused = true)]
    async fn a_frame_that_is_still_loading_holds_nothing() {
        let page = Page::open().await;
        let settled = page
            .settled(async {
                page.started(NEXT);
                page.committed(NEXT);
                after(100).await;
                page.frame_hangs("C1", "https://ads.example/slow");
                after(150).await;
                page.loaded();
            })
            .await;
        // Loaded at 250; the frame's request began at 100 and is taken for a stream 5 s later.
        assert_eq!(settled, ended(End::Quiet, Some(commit(NEXT, false)), 5_100));
        assert!(page.inner().lock().tabs[&page.tab].frames["C1"].pending);

        // And without a navigation of the page itself.
        let page = Page::open().await;
        let settled = page
            .settled(async { page.frame_hangs("C1", "https://ads.example/slow") })
            .await;
        assert_eq!(settled, ended(End::Busy, None, 3_000));
    }

    /// The top frame's commit is not in a log that the frames' events could push it out of:
    /// a page with many frames, or one that changes its address on a timer, still says where
    /// the tab went.
    #[tokio::test(start_paused = true)]
    async fn many_frames_do_not_hide_where_the_tab_went() {
        let page = Page::open().await;
        let settled = page
            .settled(async {
                page.started(NEXT);
                page.committed(NEXT);
                for frame in 0..200 {
                    let id = format!("C{frame}");
                    let loader = format!("L-{id}");
                    page.frame_hangs(&id, "https://ads.example/x");
                    page.emit("Page.frameNavigated", json!({"frame": {"id": id, "parentId": page.frame, "loaderId": loader, "url": "https://ads.example/x"}, "type": "Navigation"}));
                    page.emit("Network.loadingFinished", json!({"requestId": loader}));
                    page.emit(
                        "Page.navigatedWithinDocument",
                        json!({"frameId": page.frame, "url": format!("{NEXT}#{frame}")}),
                    );
                }
                page.loaded();
            })
            .await;
        assert_eq!(settled, ended(End::Quiet, Some(commit(NEXT, false)), 500));
    }

    /// What the barrier is for: an event the renderer sent before it answered is in the model
    /// when the barrier returns, although nothing has waited for it.
    #[tokio::test(start_paused = true)]
    async fn the_barrier_returns_with_every_event_sent_before_the_answer() {
        let page = Page::open().await;
        let started = json!({"frameId": page.frame, "url": NEXT, "loaderId": "L2", "navigationType": "differentDocument"});
        let event = FakeEvent::new(Some("page"), "Page.frameStartedNavigating", started);
        page.recorded.browser.answer_after(
            "Runtime.releaseObjectGroup",
            vec![event],
            Answer::Result(json!({})),
        );
        let begun = page.inner().begin(page.tab);
        assert!(
            !page.inner().lock().tabs[&page.tab]
                .nav_since(begun.mark)
                .pending
        );
        page.inner()
            .barrier(page.tab, None, begun.at + LIMIT, &Cancel::new())
            .await;
        assert!(
            page.inner().lock().tabs[&page.tab]
                .nav_since(begun.mark)
                .pending
        );
        assert_eq!(begun.at.elapsed(), Duration::ZERO);
    }

    /// A cancelled call does not wait for a renderer that does not answer.
    #[tokio::test(start_paused = true)]
    async fn the_barrier_ends_when_the_call_is_cancelled() {
        let page = Page::open().await;
        page.recorded
            .browser
            .answer("Runtime.releaseObjectGroup", Answer::Silent);
        let begun = page.inner().begin(page.tab);
        let cancel = Cancel::new();
        let caller = async {
            after(40).await;
            assert!(cancel.cancel());
        };
        tokio::join!(
            page.inner()
                .barrier(page.tab, None, begun.at + LIMIT, &cancel),
            caller
        );
        assert_eq!(begun.at.elapsed(), Duration::from_millis(40));
    }

    #[tokio::test(start_paused = true)]
    async fn the_barrier_does_not_wait_for_a_page_that_a_dialog_holds() {
        let page = Page::open().await;
        page.recorded
            .browser
            .answer("Runtime.releaseObjectGroup", Answer::Silent);
        let begun = page.inner().begin(page.tab);
        let browser = async {
            after(30).await;
            page.emit(
                "Page.javascriptDialogOpening",
                json!({"message": "저장되었습니다", "type": "alert"}),
            );
        };
        let never = Cancel::new();
        tokio::join!(
            page.inner()
                .barrier(page.tab, None, begun.at + LIMIT, &never),
            browser
        );
        assert_eq!(begun.at.elapsed(), Duration::from_millis(30));

        // And without a dialog, a renderer that does not answer costs the step's time, no more.
        let page = Page::open().await;
        page.recorded
            .browser
            .answer("Runtime.releaseObjectGroup", Answer::Silent);
        let begun = page.inner().begin(page.tab);
        page.inner()
            .barrier(page.tab, None, begun.at + LIMIT, &never)
            .await;
        assert_eq!(begun.at.elapsed(), LIMIT);
    }
}
