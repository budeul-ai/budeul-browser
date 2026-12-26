//! A latency rule lives for exactly one guarded reload, never a recording.
use std::fmt::Write as _;
use std::time::Duration;

use nb_api::tools::{DiagnosticOp, Receipt, Step};
use nb_api::{ErrorCode, TabId};
use nb_cdp::SessionId;
use nb_cdp::protocol::network::Latency;

use super::{Page, error, moved};
use crate::act::{Halt, Run, Stepped, Stop};

pub(super) fn write_note(text: &mut String, latency: Option<u16>) {
    if let Some(ms) = latency {
        let _ = writeln!(
            text,
            "- simulated {ms}ms minimum latency configured for this reload · check response_end, delay may appear in wait or download"
        );
    }
}

pub(crate) struct SlowReload {
    page: Page,
    ms: u16,
    armed: bool,
}

impl Drop for SlowReload {
    fn drop(&mut self) {
        // Enqueue synchronously even if the call future was dropped before
        // Chrome acknowledged the rule. Use the original connection and
        // session so this cannot clear a newer tab's rule.
        if self.armed {
            let _ = self
                .page
                .cdp
                .send(Some(&self.page.session), &Latency::default());
        }
    }
}

impl SlowReload {
    // Chrome versions account for this delay in different timing phases.
    // Mark a committed document before awaiting the reset. A failed reload
    // or a later navigation while resetting must not label another document.
    fn mark_load(&self, run: &Run<'_>, result: &Stepped) {
        let Ok(receipts) = result else { return };
        let mut state = run.inner.lock();
        if !run.cancel.is_cancelled()
            && let Some(tab) = state.tabs.get_mut(&self.page.tab)
            && tab.session == self.page.session
            && tab.main_frame().is_some_and(|f| f.doc != self.page.doc)
            && receipts.iter().any(|r| matches!(r, Receipt::Navigation {url, within_document:false} if url == tab.url()))
            && crate::origin(tab.url()) == self.page.url.origin().ascii_serialization()
        {
            tab.simulated_latency_ms = Some(self.ms);
        }
    }

    pub(crate) async fn restore(mut self, run: &Run<'_>, result: Stepped) -> Stepped {
        self.mark_load(run, &result);
        let clear = Latency::default();
        let reply = self.page.cdp.call(Some(&self.page.session), &clear);
        if matches!(tokio::time::timeout(Duration::from_secs(1), reply).await,
            Ok(Ok(rules)) if rules.ids.is_empty())
        {
            self.armed = false;
            return result;
        }
        // Drop queues another reset. Preserve both the navigation receipts
        // and an existing error if the page failed or the tab was closed.
        let receipts = result?;
        Err(Stop::after(
            error(
                ErrorCode::Internal,
                "reload ran but the latency reset is unconfirmed; check this tab before continuing",
            ),
            receipts,
        ))
    }
}

impl Run<'_> {
    pub(crate) async fn delay_reload(
        &self,
        tab: TabId,
        step: &Step,
        session: &SessionId,
        doc: u64,
    ) -> Result<Option<SlowReload>, Stop> {
        let Step::Diagnostics {
            op: DiagnosticOp::ReloadSlow,
            latency_ms,
        } = step
        else {
            return Ok(None);
        };
        let page = Page::read(self.inner, tab)?;
        if page.doc != doc || page.session != *session {
            return Err(moved().into());
        }
        let ms = latency_ms.unwrap_or(DiagnosticOp::DEFAULT_LATENCY_MS);
        let rule =
            Latency::for_origin(&page.url.origin().ascii_serialization(), ms).ok_or_else(|| {
                error(
                    ErrorCode::InvalidArgument,
                    "latency needs a literal web origin",
                )
            })?;
        let guard = SlowReload {
            page,
            ms,
            armed: true,
        };
        let reply = self
            .raced(Some(tab), true, self.cdp.call(Some(session), &rule))
            .await;
        match reply {
            Ok(applied) if applied.ids.len() == 1 => {
                guard.page.check(self.inner, self.cancel)?;
                Ok(Some(guard))
            }
            Ok(_) | Err(Halt::Cdp(_)) => Err(error(
                ErrorCode::Internal,
                "the browser could not apply same-origin latency; no reload was sent",
            )
            .into()),
            Err(halt) => Err(self.halted(tab, halt).into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Cancel,
        testkit::{Recorded, settle},
    };
    use nb_cdp::fake::{Answer, FakeEvent, Request};
    use nb_cdp::protocol::Command;
    use serde_json::{Value, json};

    fn call() -> Value {
        json!({"steps":[{"do":"diagnostics","op":"reload_slow"}],"observe":"none"})
    }
    fn accepts(recorded: &Recorded) {
        recorded.browser.respond(Latency::METHOD, |request| {
            let clear = request.params["matchedNetworkConditions"] == json!([]);
            let ids = if clear { json!([]) } else { json!(["fixture"]) };
            (Vec::new(), Answer::Result(json!({"ruleIds":ids})))
        });
    }
    fn changes(recorded: &Recorded) -> Vec<Request> {
        recorded
            .browser
            .requests()
            .into_iter()
            .filter(|r| r.method == Latency::METHOD || r.method == "Page.reload")
            .collect()
    }
    fn reset(r: &Request) {
        assert_eq!(r.method, Latency::METHOD);
        assert_eq!(r.session_id.as_deref(), Some("page"));
        assert_eq!(
            r.params,
            json!({"offline":false, "matchedNetworkConditions":[]})
        );
    }

    #[tokio::test(start_paused = true)]
    async fn slow_reload_checks_the_original_loader_and_restores_on_navigation_error() {
        let recorded = Recorded::open("form-post").await;
        accepts(&recorded);
        let mut frame = recorded.page["sessions"]["page"]["frameTree"]["frame"].clone();
        frame["loaderId"] = json!("RACING");
        recorded.browser.answer_after(
            "Page.reload",
            vec![FakeEvent::new(
                Some("page"),
                "Page.frameNavigated",
                json!({"frame":frame,"type":"Navigation"}),
            )],
            Answer::Error {
                code: -32000,
                message: "Reload was discarded because the page already navigated".into(),
            },
        );
        let response = recorded.act(call(), &Cancel::new()).await;
        assert_eq!(response.error.unwrap().code, ErrorCode::PageChanged);
        settle().await;
        assert!(
            recorded
                .driver
                .inner
                .lock()
                .tabs
                .values()
                .all(|tab| tab.simulated_latency_ms.is_none())
        );
        let requests = changes(&recorded);
        let [set, reload, clear] = requests.as_slice() else {
            panic!("{requests:?}")
        };
        assert_eq!(
            set.params["matchedNetworkConditions"][0]["urlPattern"],
            "http://127.0.0.1:18080/*"
        );
        assert_eq!(set.params["matchedNetworkConditions"][0]["latency"], 200);
        assert_eq!(reload.method, "Page.reload");
        assert_eq!(reload.params["ignoreCache"], true);
        let loader = &recorded.page["sessions"]["page"]["frameTree"]["frame"]["loaderId"];
        assert_eq!(&reload.params["loaderId"], loader);
        reset(clear);
    }

    #[tokio::test(start_paused = true)]
    async fn a_lost_reset_acknowledgment_never_repeats_a_slow_reload() {
        let recorded = Recorded::open("form-post").await;
        recorded.browser.respond(Latency::METHOD, |request| {
            let clear = request.params["matchedNetworkConditions"] == json!([]);
            (
                Vec::new(),
                if clear {
                    Answer::Silent
                } else {
                    Answer::Result(json!({"ruleIds":["one"]}))
                },
            )
        });
        let response = recorded.act(call(), &Cancel::new()).await;
        settle().await;
        assert!(
            response.text.contains("reset is unconfirmed"),
            "{}",
            response.text
        );
        let requests = changes(&recorded);
        assert_eq!(requests.len(), 4);
        assert_eq!(recorded.sent("Page.reload"), 1);
        reset(&requests[2]);
        reset(&requests[3]);
    }

    #[tokio::test(start_paused = true)]
    async fn slow_reload_never_runs_on_unacknowledged_rules() {
        let recorded = Recorded::open("form-post").await;
        recorded
            .browser
            .answer(Latency::METHOD, Answer::Result(json!({"ruleIds":[]})));
        let response = recorded.act(call(), &Cancel::new()).await;
        assert!(
            response.text.contains("no reload was sent"),
            "{}",
            response.text
        );
        settle().await;
        let requests = changes(&recorded);
        assert_eq!(requests.len(), 2);
        reset(&requests[1]);
    }

    #[tokio::test(start_paused = true)]
    async fn slow_reload_restores_on_cancellation_even_during_a_silent_cdp_call() {
        for method in [Latency::METHOD, "Page.reload"] {
            let recorded = Recorded::open("form-post").await;
            accepts(&recorded);
            recorded.browser.answer(method, Answer::Silent);
            let cancel = Cancel::new();
            let start = tokio::time::Instant::now();
            let interrupt = async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                assert_eq!(recorded.sent(method), 1);
                assert!(cancel.cancel());
            };
            let (response, ()) = tokio::join!(recorded.act(call(), &cancel), interrupt);
            settle().await;
            assert!(
                start.elapsed() < Duration::from_secs(1),
                "{method}: {:?}",
                start.elapsed()
            );
            assert_eq!(response.error.unwrap().code, ErrorCode::Cancelled);
            assert_eq!(
                recorded.sent("Page.reload"),
                usize::from(method == "Page.reload")
            );
            reset(changes(&recorded).last().unwrap());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn dropping_a_slow_reload_still_resets_the_bound_session() {
        let recorded = Recorded::open("form-post").await;
        recorded.browser.answer(Latency::METHOD, Answer::Silent);
        let cancel = Cancel::new();
        tokio::select! {
            _ = recorded.act(call(), &cancel) => panic!("must still be waiting"),
            () = tokio::time::sleep(Duration::from_millis(50)) => {}
        }
        settle().await;
        let requests = changes(&recorded);
        assert_eq!(requests.len(), 2);
        reset(&requests[1]);
    }
}
