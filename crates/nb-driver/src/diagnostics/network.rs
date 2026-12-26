//! CDP keeps request IDs across redirects. Keep each hop as a row, with
//! completion only on the most recent unfinished hop in the same session.
use std::collections::VecDeque;
use std::fmt::Write as _;

use nb_cdp::Event;
use serde::Deserialize;
use tokio::time::Instant;

use super::redact;

const MAX_ROWS: usize = 256;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Sent<'a> {
    request_id: &'a str,
    timestamp: f64,
    wall_time: f64,
    request: Request,
    #[serde(rename = "type")]
    kind: Option<&'a str>,
    redirect_response: Option<Response>,
}

#[derive(Deserialize)]
struct Request {
    url: String,
    method: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Response {
    status: u16,
    mime_type: String,
    from_disk_cache: bool,
    from_service_worker: bool,
    from_prefetch_cache: bool,
    timing: Option<Timing>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Timing {
    request_time: Option<f64>,
    dns_start: Option<f64>,
    dns_end: Option<f64>,
    connect_start: Option<f64>,
    connect_end: Option<f64>,
    ssl_start: Option<f64>,
    ssl_end: Option<f64>,
    send_end: Option<f64>,
    receive_headers_start: Option<f64>,
    receive_headers_end: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Update<'a> {
    request_id: &'a str,
    timestamp: Option<f64>,
    response: Option<Response>,
    encoded_data_length: Option<f64>,
    #[serde(default)]
    canceled: bool,
    error_text: Option<String>,
    blocked_reason: Option<&'a str>,
    cors_error_status: Option<Cors<'a>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cors<'a> {
    cors_error: &'a str,
}

struct Entry {
    number: u64,
    redirected_from: Option<u64>,
    start_ms: f64,
    session: String,
    id: String,
    url: String,
    method: String,
    kind: String,
    status: Option<u16>,
    cache: &'static str,
    details: String,
    start: f64,
    at: Instant,
    headers_ms: Option<f64>,
    elapsed: Option<f64>,
    bytes: Option<f64>,
    failure: Option<String>,
    cancelled: bool,
}

fn span(start: Option<f64>, end: Option<f64>) -> Option<f64> {
    let (start, end) = (start?, end?);
    (start >= 0.0 && end >= start).then_some(end - start)
}

fn identifier(value: &str) -> String {
    if value.len() <= 80
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/+_.:-".contains(&b))
    {
        value.into()
    } else {
        "other".into()
    }
}

impl Entry {
    fn response(&mut self, meta: Response, stamp: Option<f64>) {
        self.status = Some(meta.status);
        self.headers_ms = span(Some(self.start), stamp).map(|s| s * 1000.);
        if meta.from_disk_cache {
            self.cache = "disk-cache";
        }
        if meta.from_prefetch_cache {
            self.cache = "prefetch";
        }
        if meta.from_service_worker {
            self.cache = "service-worker";
        }
        if !meta.mime_type.is_empty() {
            self.details.push(' ');
            self.details.push_str(&identifier(&meta.mime_type));
        }
        if let Some(t) = meta.timing {
            // CDP can enqueue responseReceived after Chrome finished a small
            // resource. Use its timing offsets before the event timestamp.
            if let (Some(base), Some(end)) = (t.request_time, t.receive_headers_end)
                && end >= 0.0
            {
                self.headers_ms =
                    span(Some(self.start), Some(base + end / 1000.0)).map(|s| s * 1000.0);
            }
            for (label, ms) in [
                ("dns", span(t.dns_start, t.dns_end)),
                ("connect", span(t.connect_start, t.connect_end)),
                ("tls", span(t.ssl_start, t.ssl_end)),
                (
                    "wait",
                    span(
                        t.send_end,
                        t.receive_headers_start
                            .filter(|v| *v >= 0.0)
                            .or(t.receive_headers_end),
                    ),
                ),
            ] {
                if let Some(ms) = ms {
                    let _ = write!(self.details, " {label}={ms:.1}ms");
                }
            }
        }
    }
    fn failed(&self) -> bool {
        !self.cancelled && (self.failure.is_some() || self.status.is_some_and(|n| n >= 400))
    }
    fn duration(&self) -> f64 {
        self.elapsed
            .unwrap_or_else(|| self.at.elapsed().as_secs_f64() * 1000.)
    }
    fn finish(&mut self, stamp: Option<f64>) {
        self.elapsed =
            Some(span(Some(self.start), stamp).map_or_else(|| self.duration(), |s| s * 1000.));
    }
}

#[derive(Default)]
pub(super) struct Requests {
    rows: VecDeque<Entry>,
    dropped: u64,
    sequence: u64,
}

impl Requests {
    fn pending(&mut self, session: &str, id: &str) -> Option<&mut Entry> {
        self.rows
            .iter_mut()
            .rev()
            .find(|r| r.elapsed.is_none() && r.id == id && r.session == session)
    }

    pub(super) fn event(&mut self, event: &Event, session: &str, origin: &str, since: f64) {
        let method = event.method();
        if method == "Network.requestWillBeSent" {
            if let Ok(sent) = event.params::<Sent<'_>>()
                && sent.wall_time * 1000. >= since
            {
                self.sent(session, origin, sent, since);
            }
            return;
        }
        if !matches!(
            method,
            "Network.responseReceived"
                | "Network.loadingFinished"
                | "Network.loadingFailed"
                | "Network.requestServedFromCache"
        ) {
            return;
        }
        let Ok(update) = event.params::<Update<'_>>() else {
            return;
        };
        let Some(entry) = self.pending(session, update.request_id) else {
            return;
        };
        match method {
            "Network.requestServedFromCache" => entry.cache = "cache",
            "Network.responseReceived" => {
                if let Some(response) = update.response {
                    entry.response(response, update.timestamp);
                }
            }
            "Network.loadingFinished" => {
                entry.finish(update.timestamp);
                entry.bytes = update.encoded_data_length;
            }
            _ => {
                entry.finish(update.timestamp);
                entry.cancelled = update.canceled;
                if !entry.cancelled {
                    let why = update
                        .blocked_reason
                        .or_else(|| update.cors_error_status.map(|e| e.cors_error))
                        .or(update.error_text.as_deref())
                        .unwrap_or("failed");
                    entry.failure = Some(identifier(why));
                }
            }
        }
    }

    fn sent(&mut self, session: &str, origin: &str, sent: Sent<'_>, since: f64) {
        let mut redirected_from = None;
        if let Some(prior) = self.pending(session, sent.request_id) {
            if let Some(meta) = sent.redirect_response {
                prior.response(meta, Some(sent.timestamp));
                redirected_from = Some(prior.number);
            }
            prior.finish(Some(sent.timestamp));
        }
        if self.rows.len() == MAX_ROWS {
            let remove = self
                .rows
                .iter()
                .position(|r| r.elapsed.is_some() && !r.failed())
                .unwrap_or(0);
            self.rows.remove(remove);
            self.dropped += 1;
        }
        let method = match sent.request.method.as_str() {
            m @ ("GET" | "PUT" | "POST" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS" | "CONNECT"
            | "TRACE") => m,
            _ => "OTHER",
        };
        self.sequence += 1;
        self.rows.push_back(Entry {
            number: self.sequence,
            redirected_from,
            start_ms: sent.wall_time * 1000.0 - since,
            id: sent.request_id.into(),
            session: session.into(),
            url: redact::address(&sent.request.url, origin),
            kind: identifier(sent.kind.unwrap_or("Other")),
            method: method.into(),
            status: None,
            details: String::new(),
            start: sent.timestamp,
            at: Instant::now(),
            headers_ms: None,
            elapsed: None,
            bytes: None,
            cache: "",
            cancelled: false,
            failure: None,
        });
    }

    pub(super) fn write(&self, out: &mut String) {
        let mut rows: Vec<_> = self.rows.iter().map(|r| (r, r.duration())).collect();
        let failed = rows.iter().filter(|(r, _)| r.failed()).count();
        let pending = rows.iter().filter(|(r, _)| r.elapsed.is_none()).count();
        let _ = writeln!(
            out,
            "- {} requests · {failed} failed · {pending} in flight · {} dropped · failures first, then slowest",
            rows.len(),
            self.dropped
        );
        rows.sort_by(|(a, ms_a), (b, ms_b)| {
            b.failed()
                .cmp(&a.failed())
                .then_with(|| ms_b.total_cmp(ms_a))
        });
        for (r, ms) in rows {
            let _ = write!(out, "- #{} +{:.1}ms", r.number, r.start_ms);
            if let Some(previous) = r.redirected_from {
                let _ = write!(out, " from=#{previous}");
            }
            let _ = write!(out, " {} {} · {}", r.method, r.url, r.kind);
            if let Some(status) = r.status {
                let _ = write!(out, " · HTTP {status}");
            }
            if let Some(why) = &r.failure {
                let _ = write!(out, " · failed {why}");
            }
            if r.cancelled {
                out.push_str(" · cancelled");
            }
            if r.elapsed.is_none() {
                out.push_str(" · pending");
            }
            let _ = write!(out, " · total={ms:.1}ms");
            if let Some(headers) = r.headers_ms.filter(|v| *v <= ms) {
                let _ = write!(out, " headers={headers:.1}ms");
                if r.elapsed.is_some() && !r.cancelled && r.failure.is_none() {
                    let _ = write!(out, " download={:.1}ms", ms - headers);
                }
            }
            if let Some(bytes) = r.bytes {
                let _ = write!(out, " {bytes:.0}B");
            }
            if !r.cache.is_empty() {
                let _ = write!(out, " {}", r.cache);
            }
            let _ = writeln!(out, "{}", r.details);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(id: &str, start: f64, status: Option<u16>) -> Sent<'_> {
        Sent {
            request_id: id,
            timestamp: start,
            wall_time: 100.,
            request: Request {
                url: "https://store.example/catalogue?user=private".into(),
                method: "GET".into(),
            },
            kind: Some("Fetch"),
            redirect_response: status.map(|status| Response {
                status,
                ..Response::default()
            }),
        }
    }

    #[test]
    fn a_redirect_keeps_both_hops_and_cannot_complete_a_sibling_session() {
        let origin = "https://store.example";
        let mut rows = Requests::default();
        rows.sent("a", origin, sent("one", 11., None), 99_999.);
        rows.sent("b", origin, sent("one", 11.2, None), 99_999.);
        rows.sent("a", origin, sent("one", 11.5, Some(302)), 99_999.);
        let last = rows.pending("a", "one").unwrap();
        last.response(
            Response {
                status: 503,
                ..Response::default()
            },
            Some(11.6),
        );
        last.finish(Some(11.7));
        let mut out = String::new();
        rows.write(&mut out);
        for text in [
            "3 requests",
            "#3 +1.0ms from=#1 GET",
            "#2 +1.0ms GET",
            "1 failed",
            "1 in flight",
            "HTTP 302",
            "HTTP 503",
            "500.0ms",
            "headers=100.0ms",
        ] {
            assert!(out.contains(text), "{out}");
        }
        assert!(out.find("HTTP 503").unwrap() < out.find("HTTP 302").unwrap());
        assert!(!out.contains("private"));
        assert!(rows.pending("b", "one").is_some());
    }

    #[test]
    fn a_late_event_is_not_a_negative_download_time() {
        let mut rows = Requests::default();
        for (id, timing) in [
            (
                "a",
                Some(Timing {
                    request_time: Some(10.0),
                    receive_headers_end: Some(2.5),
                    ..Timing::default()
                }),
            ),
            ("b", None),
        ] {
            rows.sent("main", "https://store.example", sent(id, 10., None), 0.);
            let row = rows.pending("main", id).unwrap();
            row.response(
                Response {
                    status: 200,
                    timing,
                    ..Response::default()
                },
                Some(10.010),
            );
            row.finish(Some(10.004));
        }
        let mut text = String::new();
        rows.write(&mut text);
        assert!(text.contains("headers=2.5ms download=1.5ms"), "{text}");
        assert_eq!(text.matches("headers=").count(), 1);
    }

    #[test]
    fn bounds_the_ring_and_prefers_to_keep_failures() {
        let mut rows = Requests::default();
        for i in 0..MAX_ROWS + 10 {
            let id = i.to_string();
            rows.sent("a", "https://store.example", sent(&id, 1., None), 0.);
            let row = rows.pending("a", &id).unwrap();
            row.status = Some(if i == 0 { 500 } else { 200 });
            row.finish(Some(1.1));
        }
        assert_eq!(rows.rows.len(), MAX_ROWS);
        assert_eq!(rows.dropped, 10);
        assert_eq!(rows.rows.front().unwrap().status, Some(500));
        assert_eq!(
            rows.rows.back().unwrap().number,
            u64::try_from(MAX_ROWS + 10).unwrap()
        );
    }
}
