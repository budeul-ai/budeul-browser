//! Runtime.enable can replay earlier entries. Use the renderer timestamp,
//! current default context and session, not just the arrival time.
use std::collections::VecDeque;
use std::fmt::Write as _;

use nb_cdp::Event;
use serde::Deserialize;
use serde_json::Value;

use super::redact;

const LIMIT: usize = 100;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Called {
    timestamp: f64,
    execution_context_id: i64,
    #[serde(rename = "type")]
    kind: String,
    args: Vec<Argument>,
    stack_trace: Option<Stack>,
}
#[derive(Deserialize)]
struct Argument {
    #[serde(rename = "type")]
    kind: String,
    value: Option<Value>,
    subtype: Option<String>,
    description: Option<String>,
}

impl Argument {
    fn show(&self) -> String {
        if self.subtype.as_deref() == Some("error") {
            return self
                .description
                .as_deref()
                .unwrap_or("Error")
                .lines()
                .next()
                .unwrap_or("Error")
                .to_owned();
        }
        match &self.value {
            Some(Value::String(v)) => v.clone(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Bool(b)) => b.to_string(),
            _ => format!("[{}]", redact::line(&self.kind, 20)),
        }
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thrown {
    timestamp: f64,
    exception_details: Details,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Details {
    execution_context_id: Option<i64>,
    text: String,
    exception: Option<Argument>,
    url: Option<String>,
    line_number: u32,
    column_number: u32,
    stack_trace: Option<Stack>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stack {
    call_frames: Vec<Frame>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Frame {
    url: String,
    line_number: u32,
    column_number: u32,
    function_name: String,
}

fn entry(kind: &str, message: &str, stack: Option<Stack>, origin: &str) -> String {
    let mut out = format!("{kind} · {}", redact::message(message, origin));
    if let Some(stack) = stack {
        for frame in stack.call_frames.iter().take(5) {
            if frame.url.is_empty() {
                continue;
            }
            let url = redact::address(&frame.url, origin);
            let _ = write!(out, " · {url}");
            if url.starts_with(&format!("{origin}/")) {
                let _ = write!(
                    out,
                    ":{}:{}",
                    frame.line_number.saturating_add(1),
                    frame.column_number.saturating_add(1)
                );
                if !frame.function_name.is_empty() {
                    let _ = write!(out, " {}", redact::message(&frame.function_name, origin));
                }
            }
        }
    }
    out
}

#[derive(Default)]
pub(super) struct Console {
    rows: VecDeque<(String, u64)>,
    dropped: u64,
}
impl Console {
    pub(super) fn event(
        &mut self,
        event: &Event,
        world: i64,
        origin: &str,
        since: f64,
        verbose: bool,
    ) {
        let text = match event.method() {
            "Runtime.consoleAPICalled" => {
                let Ok(call) = event.params::<Called>() else {
                    return;
                };
                let accepted = matches!(call.kind.as_str(), "warning" | "error" | "assert")
                    || (verbose && matches!(call.kind.as_str(), "log" | "info" | "debug"));
                if call.timestamp < since || call.execution_context_id != world || !accepted {
                    return;
                }
                let message = call
                    .args
                    .iter()
                    .take(12)
                    .map(Argument::show)
                    .collect::<Vec<_>>()
                    .join(" ");
                entry(&call.kind, &message, call.stack_trace, origin)
            }
            "Runtime.exceptionThrown" => {
                let Ok(thrown) = event.params::<Thrown>() else {
                    return;
                };
                let info = thrown.exception_details;
                if thrown.timestamp < since || info.execution_context_id != Some(world) {
                    return;
                }
                let message = info.exception.as_ref().map_or(info.text, Argument::show);
                let stack = info.stack_trace.or_else(|| {
                    info.url.map(|url| Stack {
                        call_frames: vec![Frame {
                            url,
                            line_number: info.line_number,
                            column_number: info.column_number,
                            function_name: String::new(),
                        }],
                    })
                });
                entry("exception", &message, stack, origin)
            }
            _ => return,
        };
        if let Some((previous, n)) = self.rows.back_mut()
            && *previous == text
        {
            *n += 1;
            return;
        }
        if self.rows.len() == LIMIT {
            self.rows.pop_front();
            self.dropped += 1;
        }
        self.rows.push_back((text, 1));
    }

    pub(super) fn write(&self, out: &mut String) {
        let _ = writeln!(
            out,
            "- {} console groups · {} dropped",
            self.rows.len(),
            self.dropped
        );
        for (text, n) in self.rows.iter().rev() {
            let _ = writeln!(out, "- {text} ×{n}");
        }
    }
}
