//! `nodeul-browser mcp`: the five tools over MCP on stdio, newline-delimited JSON-RPC 2.0.
//!
//! Each `tools/call` becomes one `POST /v1/tools/{tool}` on the agent socket and runs on its own
//! task, so calls may overlap. The result is the daemon's `text` as one text item, with `isError`
//! when `ok` is false or the daemon refused the call; `data` is never shown, since it keeps the
//! page's strings as they are and only `text` and `error` are made safe to read. `request_help`
//! has no time limit here (the daemon's help timeout ends it); the other tools have
//! [`crate::client::CALL_LIMIT`]. `notifications/cancelled` drops the call,
//! which closes its connection; the daemon cancels a call whose connection closes (design §8.2),
//! the only way to cancel that the agent scope has. A `tools/call` whose id is already running is
//! refused. When stdin ends, the client is gone and answers have nowhere to go: the calls still
//! running are dropped the same way, which cancels them, and the server stops at once.

mod protocol;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use nb_api::{CallId, ToolName};
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::client::{Answer, ClientError, Endpoint};
use crate::reply::{Outcome, new_call_id};
use crate::shape;
use protocol::{Era, RpcError};

/// The caller label the daemon logs for calls made here.
const CALLER: &str = "mcp";

/// Where tool calls go: the daemon, or a fake in tests.
pub trait Daemon: Send + Sync + 'static {
    fn call(
        &self,
        tool: ToolName,
        call_id: CallId,
        arguments: Value,
    ) -> impl Future<Output = Result<Answer, ClientError>> + Send;
}

impl Daemon for Endpoint {
    fn call(
        &self,
        tool: ToolName,
        call_id: CallId,
        arguments: Value,
    ) -> impl Future<Output = Result<Answer, ClientError>> + Send {
        self.call_tool(tool, call_id, CALLER, arguments)
    }
}

/// Serves until `input` ends, then cancels the calls still running.
pub async fn serve<D, R, W>(daemon: D, mut input: R, output: W) -> io::Result<()>
where
    D: Daemon,
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (lines, mut outgoing) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        let mut output = output;
        while let Some(line) = outgoing.recv().await {
            output.write_all(line.as_bytes()).await?;
            output.write_all(b"\n").await?;
            output.flush().await?;
        }
        Ok::<(), io::Error>(())
    });
    let session = Session {
        daemon: Arc::new(daemon),
        out: lines,
        calls: Arc::default(),
    };
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.read_until(b'\n', &mut line).await? == 0 {
            break;
        }
        let message = line.trim_ascii();
        if !message.is_empty() {
            session.receive(message);
        }
    }
    let running: Vec<_> = session.lock().drain().map(|(_, call)| call).collect();
    for call in &running {
        call.abort();
    }
    for call in running {
        // Each ends cancelled (its daemon connection closed), finished or panicked; none has
        // anything left to say.
        let _ = call.await;
    }
    drop(session);
    writer
        .await
        .map_err(|error| io::Error::other(format!("the output task failed: {error}")))?
}

type Calls = Arc<Mutex<HashMap<String, JoinHandle<()>>>>;

struct Session<D> {
    daemon: Arc<D>,
    out: mpsc::UnboundedSender<String>,
    /// Running `tools/call`s by request id, as JSON text.
    calls: Calls,
}

impl<D: Daemon> Session<D> {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, JoinHandle<()>>> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, line: String) {
        // Fails only when the writer stopped because stdout is gone; nothing can be told then.
        let _ = self.out.send(line);
    }

    fn receive(&self, message: &[u8]) {
        let message: Value = match serde_json::from_slice(message) {
            Ok(message) => message,
            Err(error) => {
                return self.send(protocol::failure(
                    &Value::Null,
                    RpcError::new(protocol::PARSE_ERROR, format!("Parse error: {error}")),
                ));
            }
        };
        let method = message.get("method").and_then(Value::as_str);
        let params = message.get("params");
        match (message.get("id"), method) {
            (Some(id @ (Value::String(_) | Value::Number(_))), Some(method)) => {
                self.request(id, method, params);
            }
            (None, Some(method)) => self.notification(method, params),
            // A response: this server sends no requests, so there is nothing to match it to.
            (Some(_), None)
                if message.get("result").is_some() || message.get("error").is_some() => {}
            (id, _) => self.send(protocol::failure(
                id.unwrap_or(&Value::Null),
                RpcError::new(protocol::INVALID_REQUEST, "Invalid Request"),
            )),
        }
    }

    fn notification(&self, method: &str, params: Option<&Value>) {
        // `notifications/initialized` and anything unknown need nothing.
        if method == "notifications/cancelled"
            && let Some(id) = params.and_then(|params| params.get("requestId"))
            && let Some(call) = self.lock().remove(&id.to_string())
        {
            call.abort();
        }
    }

    fn request(&self, id: &Value, method: &str, params: Option<&Value>) {
        let era = match Era::of(params) {
            Ok(era) => era,
            Err(error) if method != "initialize" => {
                return self.send(protocol::failure(id, error));
            }
            Err(_) => Era::Legacy,
        };
        let result = match method {
            "initialize" => Ok(protocol::initialize(params)),
            "ping" => Ok(era.result(serde_json::Map::new())),
            "server/discover" => Ok(protocol::discover()),
            "tools/list" => Ok(protocol::tools_list(era)),
            "tools/call" => return self.tool_call(id, era, params),
            _ => Err(RpcError::new(
                protocol::METHOD_NOT_FOUND,
                format!("Method not found: {method}"),
            )),
        };
        self.send(match result {
            Ok(result) => protocol::success(id, &result),
            Err(error) => protocol::failure(id, error),
        });
    }

    fn tool_call(&self, id: &Value, era: Era, params: Option<&Value>) {
        let (tool, arguments) = match protocol::tool_call(params) {
            Ok(call) => call,
            Err(error) => return self.send(protocol::failure(id, error)),
        };
        let key = id.to_string();
        // Held while spawning, so the task cannot remove its entry before it is inserted.
        let mut running = self.lock();
        if running.contains_key(&key) {
            drop(running);
            return self.send(protocol::failure(
                id,
                RpcError::new(
                    protocol::INVALID_REQUEST,
                    format!("Invalid Request: a tools/call with id {key} is still running"),
                ),
            ));
        }
        let id = id.clone();
        let daemon = Arc::clone(&self.daemon);
        let out = self.out.clone();
        let calls = Arc::clone(&self.calls);
        let task_key = key.clone();
        let task = tokio::spawn(async move {
            let (text, is_error) = match new_call_id(CALLER) {
                Ok(call_id) => run(&*daemon, tool, call_id, arguments).await,
                Err(error) => (error, true),
            };
            calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&task_key);
            let _ = out.send(protocol::success(
                &id,
                &protocol::tool_result(era, &text, is_error),
            ));
        });
        running.insert(key, task);
    }
}

/// The text of a call's result and whether it is an error.
async fn run<D: Daemon>(
    daemon: &D,
    tool: ToolName,
    call_id: CallId,
    arguments: Value,
) -> (String, bool) {
    // The model's own arguments, checked before they are wrapped: the daemon's error would
    // name a column of the request built here.
    if let Err(error) = shape::arguments(tool, &arguments) {
        return (error.to_string(), true);
    }
    let path = format!("/v1/tools/{}", tool.as_str());
    match daemon.call(tool, call_id, arguments).await {
        Ok(answer) => match Outcome::of(&answer, &path) {
            Outcome::Tool(reply) => (reply.text, !reply.ok),
            Outcome::Invalid(text) | Outcome::Refused(text) => (text, true),
        },
        Err(error) => (error.to_string(), true),
    }
}
