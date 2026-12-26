use std::collections::BTreeMap;
use std::fmt::Write as _;

use nb_api::ApiError;
use serde::Deserialize;

use super::{Page, moved, redact, unavailable};
use crate::script::Script;

#[derive(Deserialize)]
struct Snapshot {
    origin: String,
    state: String,
    elements: u32,
    count: usize,
    metrics: BTreeMap<String, Option<f64>>,
    slowest: Vec<Resource>,
}
#[derive(Deserialize)]
struct Resource {
    name: String,
    duration: f64,
    wait: Option<f64>,
    transfer: u64,
    initiator: String,
}

pub(super) async fn read(page: &Page) -> Result<String, ApiError> {
    let script = Script {
        world: "budeul-timing",
        source: include_str!("timings.js"),
    };
    let reply = script
        .call(
            &page.cdp,
            &page.session,
            &page.frame,
            "performance",
            serde_json::Value::Null,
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
        "- {} · {} · {} elements · {} resource timings available\n- navigation",
        data.origin,
        redact::line(&data.state, 16),
        data.elements,
        data.count
    );
    for (label, ms) in data.metrics {
        if let Some(ms) = ms {
            let _ = write!(out, " {label}={ms:.1}ms");
        }
    }
    out.push_str("\n- slowest resources · unavailable fields omitted\n");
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
