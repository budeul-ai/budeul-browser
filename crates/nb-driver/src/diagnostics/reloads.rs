//! Measured document responses from consecutive diagnostic reloads of one URL.
//! No retained URLs, resource records or extra reads of the renderer.

use std::collections::VecDeque;
use std::fmt::Write as _;

use nb_api::TabId;
use nb_api::tools::Receipt;
use nb_cdp::SessionId;

use super::latency::SlowReload;
use crate::act::{Run, Stepped};
use crate::model::Tab;

const RETAINED: usize = 5;

#[derive(Clone)]
struct Sample {
    number: u64,
    slow: bool,
    response_end: Option<f64>,
}

#[derive(Default, Clone)]
pub(crate) struct ReloadSeries(VecDeque<Sample>);

impl ReloadSeries {
    fn advance(&mut self, slow: bool) {
        let number = self.0.back().map_or(1, |s| s.number.saturating_add(1));
        if self.0.len() == RETAINED {
            self.0.pop_front();
        }
        self.0.push_back(Sample {
            number,
            slow,
            response_end: None,
        });
    }

    /// Sampling twice describes the same document. Never substitute the
    /// configured latency for a reading that Chromium did not supply.
    pub(super) fn write_measurement(&mut self, out: &mut String, ms: Option<f64>) {
        let Some(last) = self.0.back_mut() else {
            return;
        };
        if let Some(value) = ms.filter(|value| value.is_finite() && *value > 0.0) {
            last.response_end = Some(value);
        }
        out.push_str("- diagnostic reloads · measured response_end");
        for sample in &self.0 {
            let kind = if sample.slow { "slow" } else { "normal" };
            let _ = write!(out, " · #{} {kind} ", sample.number);
            if let Some(ms) = sample.response_end {
                let _ = write!(out, "{ms:.1}ms");
            } else {
                out.push_str("unmeasured");
            }
        }
        out.push('\n');
    }
}

/// Lives only during the step. Every top-level navigation clears the
/// tab's comparison. Only a matching reload can carry it forward.
pub(crate) struct ReloadTarget {
    tab: TabId,
    session: SessionId,
    location: u64,
    url: String,
    latency_ms: Option<u16>,
    prior: Option<Box<ReloadSeries>>,
}

impl ReloadTarget {
    pub(crate) fn new(tab: &Tab, slow: Option<&SlowReload>) -> Self {
        Self {
            tab: tab.id,
            session: tab.session.clone(),
            location: tab.location_id(),
            url: tab.url().to_owned(),
            latency_ms: slow.map(|rule| rule.ms),
            prior: tab.reloads.clone(),
        }
    }

    /// Mark the document before awaiting the network reset. A subsequent
    /// navigation while resetting must never inherit this measurement.
    pub(crate) fn mark(self, run: &Run<'_>, result: &Stepped) {
        let Ok(receipts) = result else { return };
        let mut state = run.inner.lock();
        let Some(tab) = state.tabs.get_mut(&self.tab) else {
            return;
        };
        if run.cancel.is_cancelled()
            || self.session != tab.session
            || !tab.replaced_location(self.location)
            || !receipts.iter().any(|r| matches!(r, Receipt::Navigation { url, within_document: false } if url == tab.url()))
            || super::web(tab).is_err()
        {
            return;
        }
        if crate::origin(tab.url()) == crate::origin(&self.url) {
            tab.simulated_latency_ms = self.latency_ms;
        }
        // Include the query and fragment in the equality check only.
        if tab.url() == self.url {
            let mut series = self.prior.unwrap_or_default();
            series.advance(self.latency_ms.is_some());
            tab.reloads = Some(series);
        }
    }
}

#[cfg(test)]
mod tests {
    use nb_cdp::fake::{Answer, FakeEvent};
    use serde_json::json;

    use super::*;
    use crate::Cancel;
    use crate::testkit::{Recorded, settle};

    #[test]
    fn retain_five_measured_or_skipped_reloads_with_their_original_numbers() {
        let mut series = ReloadSeries::default();
        for n in 1..=7 {
            series.advance(n % 2 == 0);
            if n != 4 {
                series.write_measurement(&mut String::new(), Some(f64::from(n) + 0.4));
            }
        }
        let mut text = String::new();
        series.write_measurement(&mut text, Some(7.4));
        assert_eq!(
            text,
            "- diagnostic reloads · measured response_end · #3 normal 3.4ms · #4 slow unmeasured · #5 normal 5.4ms · #6 slow 6.4ms · #7 normal 7.4ms\n"
        );
        let mut again = String::new();
        series.write_measurement(&mut again, None);
        assert_eq!(again, text);
        series.advance(true);
        for ms in [None, Some(0.0), Some(f64::INFINITY), Some(-1.0)] {
            let mut missing = String::new();
            series.write_measurement(&mut missing, ms);
            assert!(missing.ends_with("#8 slow unmeasured\n"));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_direct_replacement_of_the_exact_address_can_carry_measurements() {
        for case in ["same", "query", "fragment", "other", "twice", "route"] {
            let page = Recorded::open_with(
                "form-post",
                crate::Options {
                    allow_loopback: true,
                    ..crate::Options::default()
                },
            )
            .await;
            let mut frame = page.page["sessions"]["page"]["frameTree"]["frame"].clone();
            let url = frame["url"].as_str().unwrap().to_owned();
            let mut events = Vec::new();
            if case == "twice" {
                frame["loaderId"] = json!("redirected");
                events.push(FakeEvent::new(
                    Some("page"),
                    "Page.frameNavigated",
                    json!({"frame":frame}),
                ));
            }
            if case == "route" {
                events.push(FakeEvent::new(
                    Some("page"),
                    "Page.navigatedWithinDocument",
                    json!({"frameId":page.frame(),"url":url}),
                ));
            }
            frame["loaderId"] = json!("fresh");
            match case {
                "query" => frame["url"] = json!(format!("{url}?other=1")),
                "fragment" => frame["urlFragment"] = json!("#section"),
                "other" => frame["url"] = json!("https://example.com/elsewhere"),
                _ => {}
            }
            events.push(FakeEvent::new(
                Some("page"),
                "Page.frameNavigated",
                json!({"frame":frame}),
            ));
            events.push(FakeEvent::new(
                Some("page"),
                "Page.frameStoppedLoading",
                json!({"frameId":page.frame()}),
            ));
            page.browser
                .answer_after("Page.reload", events, Answer::Result(json!({})));
            let reply = page
                .act(
                    json!({"steps":[{"do":"diagnostics","op":"reload_no_cache"}],"observe":"none"}),
                    &Cancel::new(),
                )
                .await;
            assert!(reply.error.is_none(), "{case} {}", reply.text);
            settle().await;
            let present = || page.driver.inner.lock().tabs[&TabId(1)].reloads.is_some();
            assert_eq!(present(), case == "same", "{case}");
            assert_eq!(page.sent("Page.reload"), 1);
            if case == "same" {
                page.browser.emit(
                    Some("page"),
                    "Page.navigatedWithinDocument",
                    json!({"frameId":page.frame(),"url":format!("{url}?later")}),
                );
                settle().await;
                assert!(!present());
            }
        }
    }
}
