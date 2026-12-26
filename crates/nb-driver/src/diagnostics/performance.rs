use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use nb_api::ApiError;
use serde::Deserialize;

use super::{Page, moved, redact, unavailable};
use crate::script::Script;
use crate::{Cancel, Inner};

const RECENT_ACTIVITY: Duration = Duration::from_millis(300);

#[derive(Deserialize)]
struct Snapshot {
    origin: String,
    state: String,
    navigation: Option<String>,
    elements: u32,
    count: usize,
    metrics: BTreeMap<String, Option<f64>>,
    slowest: Vec<Resource>,
    stalls: Option<Stalls>,
}
#[derive(Deserialize)]
struct Resource {
    name: String,
    duration: f64,
    wait: Option<f64>,
    transfer: u64,
    initiator: String,
}

#[derive(Deserialize)]
struct Stalls {
    count: usize,
    rows: Vec<SlowFrame>,
}

#[derive(Deserialize)]
struct SlowFrame {
    start: f64,
    total: f64,
    blocking: f64,
    render: Option<f64>,
    script: Option<LongScript>,
}

#[derive(Deserialize)]
struct LongScript {
    url: String,
    duration: f64,
    forced: Option<f64>,
}

fn write_stalls(out: &mut String, stalls: Option<&Stalls>, origin: &str) {
    let Some(stalls) = stalls else {
        out.push_str("- long animation frames unavailable\n");
        return;
    };
    let _ = writeln!(
        out,
        "- {} long animation frames buffered · highest blocking first · document clock",
        stalls.count,
    );
    for frame in stalls.rows.iter().take(5) {
        let _ = write!(
            out,
            "- frame +{:.1}ms total={:.1}ms blocking={:.1}ms",
            frame.start, frame.total, frame.blocking
        );
        if let Some(render) = frame.render {
            let _ = write!(out, " render={render:.1}ms");
        }
        if let Some(script) = &frame.script {
            let _ = write!(out, " longest_script={:.1}ms", script.duration);
            if let Some(forced) = script.forced {
                let _ = write!(out, " forced_layout={forced:.1}ms");
            }
            if !script.url.is_empty() {
                let _ = write!(out, " {}", redact::address(&script.url, origin));
            }
        }
        out.push('\n');
    }
}

fn write_navigation(
    out: &mut String,
    navigation: Option<&str>,
    metrics: &BTreeMap<String, Option<f64>>,
) {
    let kind = navigation
        .filter(|&kind| matches!(kind, "navigate" | "reload" | "back_forward" | "prerender"))
        .unwrap_or("unknown");
    let _ = write!(out, "- navigation type={kind}");
    for key in [
        "ttfb",
        "response_end",
        "dom_interactive",
        "dom_content_loaded",
        "load",
        "first_paint",
        "first_contentful_paint",
    ] {
        if let Some(Some(ms)) = metrics.get(key) {
            let _ = write!(out, " {key}={ms:.1}ms");
        }
    }
    out.push('\n');
    let mut begun = false;
    for key in ["dns", "connect", "tls", "request_wait", "download"] {
        if let Some(Some(ms)) = metrics.get(key) {
            if !begun {
                out.push_str("- phases");
                begun = true;
            }
            let _ = write!(out, " {key}={ms:.1}ms");
        }
    }
    if begun {
        out.push('\n');
    }
}

pub(super) async fn read(page: &Page, inner: &Inner, cancel: &Cancel) -> Result<String, ApiError> {
    let script = Script {
        world: "budeul-timing",
        source: include_str!("timings.js"),
        await_promise: true,
    };
    let reply = script
        .call(
            &page.cdp,
            &page.session,
            &page.frame,
            "performance",
            serde_json::json!(page.activity.elapsed() < RECENT_ACTIVITY),
        )
        .await
        .map_err(|_| unavailable())?;
    if reply.exception_details.is_some() {
        return Err(unavailable());
    }
    let raw = reply.result.value.ok_or_else(unavailable)?;
    let data: Snapshot = serde_json::from_str(raw.get()).map_err(|_| unavailable())?;
    if data.origin != page.url.origin().ascii_serialization() {
        return Err(moved());
    }
    let mut out = format!(
        "- {} · {} · {} elements · {} resource timings available\n",
        data.origin,
        redact::line(&data.state, 16),
        data.elements,
        data.count
    );
    write_navigation(&mut out, data.navigation.as_deref(), &data.metrics);
    if data.navigation.as_deref() == Some("reload") {
        page.with_tab(inner, cancel, |tab| {
            if let Some(series) = &mut tab.reloads {
                let measured = data.metrics.get("response_end").copied().flatten();
                series.write_measurement(&mut out, measured);
            }
        })?;
    }
    super::latency::write_note(&mut out, page.simulated_latency_ms);
    write_stalls(&mut out, data.stalls.as_ref(), &data.origin);
    out.push_str("- slowest resources · unavailable fields omitted\n");
    for r in data.slowest {
        let _ = write!(
            out,
            "- {:.1}ms · {} · {}",
            r.duration,
            redact::line(&r.initiator, 32),
            redact::address(&r.name, &data.origin)
        );
        if let Some(ms) = r.wait {
            let _ = write!(out, " wait={ms:.1}ms");
        }
        if r.transfer > 0 {
            let _ = write!(out, " {}B", r.transfer);
        }
        out.push('\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_metrics_keep_visit_and_reload_distinct_without_inventing_values() {
        let mut text = String::new();
        let metrics = BTreeMap::from([
            ("response_end".to_owned(), Some(351.25)),
            ("ttfb".to_owned(), Some(2.7)),
            ("download".to_owned(), Some(348.55)),
            ("load".to_owned(), None),
        ]);
        write_navigation(&mut text, Some("reload"), &metrics);
        assert!(text.starts_with("- navigation type=reload ttfb=2.7ms response_end=351."));
        assert!(text.contains("\n- phases download=348."));
        assert!(!text.contains(" load="));
        for unrecognized in [None, Some("private text")] {
            text.clear();
            write_navigation(&mut text, unrecognized, &BTreeMap::new());
            assert_eq!(text, "- navigation type=unknown\n");
        }
    }

    #[test]
    fn frame_timings_distinguish_missing_data_and_scrub_script_urls() {
        let mut text = String::new();
        let origin = "https://app.example";
        write_stalls(&mut text, None, origin);
        assert_eq!(text, "- long animation frames unavailable\n");
        text.clear();
        let data: Stalls = serde_json::from_value(serde_json::json!({
            "count":2, "rows":[
                {"start":100.0, "total":120.0, "blocking":70.0,
                 "script":{"url":"https://app.example/calc.js?q=private","duration":112.0}},
                {"start":280.0, "total":80.0, "blocking":10.0,
                 "script":{"url":"https://cdn.example/private.js","duration":40.0}}
            ]
        }))
        .unwrap();
        write_stalls(&mut text, Some(&data), origin);
        assert!(text.contains("blocking=70.0ms longest_script=112.0ms"));
        assert!(text.contains("/calc.js"));
        assert!(!text.contains("private") && !text.contains("forced_layout"));
    }
}
