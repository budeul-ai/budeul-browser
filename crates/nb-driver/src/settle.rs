//! Knowing what an action did to the page: the barrier of design §5.6, and the wait for the
//! page to be ready for the next step (design §4.3).
//!
//! Before an action the caller notes the model's event number ([`Inner::begin`]). After it,
//! [`Inner::barrier`] makes one more round trip on the tab's session, and on the session of
//! the frame that got the input when that is another, and waits until the dispatcher has
//! passed the answers: every event the action caused before the renderer answered is then in
//! the model. [`Inner::settle`] reads what the top frame's navigation did from the noted
//! number on. A navigation of the top frame holds the wait until it commits, fails or is
//! given up; a new document is waited for until `load` and 500 ms of quiet. Without one the
//! page gets the quiet its place in the batch asks for ([`Pace`]), 3 s at most. The frames
//! inside the page hold nothing and fail nothing: what they load is activity like any other.
//! Nothing here polls: the wait looks again when an event changes the model or when the quiet
//! window can first be over.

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
/// The handles one step holds on page objects; the barrier's round trip releases them.
pub(crate) const HANDLES: &str = "nodeul-browser-step";

/// How much quiet a step waits for when it brought no new document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pace {
    /// The last step of a call: the page is read or handed back next. [`QUIET`].
    Full,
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
    noted: u64,
    pub at: Instant,
}

impl Inner {
    /// Notes the moment before an action on `tab`, and that the agent acts now.
    pub(crate) fn begin(&self, tab: TabId) -> Begun {
        let mut state = self.lock();
        let (mark, noted) = (state.seq, state.noted);
        let (stirs, changes) = state.tabs.get_mut(&tab).map_or((0, 0), |tab| {
            tab.acted();
            (tab.stirs, tab.changes)
        });
        Begun {
            mark,
            stirs,
            changes,
            noted,
            at: Instant::now(),
        }
    }

    /// Notes the moment before a wait on `tab` that does nothing to the page.
    pub(crate) fn begin_watching(&self, tab: TabId) -> Begun {
        let state = self.lock();
        let tab = state.tabs.get(&tab);
        Begun {
            mark: state.seq,
            stirs: tab.map_or(0, |tab| tab.stirs),
            changes: tab.map_or(0, |tab| tab.changes),
            noted: state.noted,
            at: Instant::now(),
        }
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
                Pace::Full => QUIET,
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
            Ok(Waited::Done(End::Quiet | End::Busy)) if cancel.is_cancelled() => End::Cancelled,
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
                || tab.is_none_or(|tab| tab.changes != begun.changes);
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
            Self {
                recorded,
                tab,
                frame,
            }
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
