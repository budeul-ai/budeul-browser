//! `budeul-browser mcp`: workspace tools over MCP on stdio, newline-delimited JSON-RPC 2.0.
//!
//! Each `tools/call` becomes one `POST /v1/tools/{tool}` on the agent socket and runs on its own
//! task, so calls may overlap. The result is the daemon's `text` as one text item, with `isError`
//! when `ok` is false or the daemon refused the call. Public site tools also return verified
//! fields in `structuredContent`. Raw page `data` stays out of MCP responses. `request_help`
//! has no time limit here (the daemon's help timeout ends it); the other tools have
//! [`crate::client::CALL_LIMIT`]. `notifications/cancelled` drops the call,
//! which closes its connection; the daemon cancels a call whose connection closes (design §8.2),
//! the only way to cancel that the agent scope has. A `tools/call` whose id is already running is
//! refused. When stdin ends, the client is gone and answers have nowhere to go: the calls still
//! running are dropped the same way, which cancels them, and the server stops at once.

use nb_api::mcp as protocol;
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
    fn catalog(
        &self,
    ) -> impl Future<Output = Result<Option<protocol::PluginCatalog>, String>> + Send {
        std::future::ready(Ok(None))
    }
    fn call(
        &self,
        tool: ToolName,
        call_id: CallId,
        arguments: Value,
    ) -> impl Future<Output = Result<Answer, ClientError>> + Send;
}

impl Daemon for Endpoint {
    async fn catalog(&self) -> Result<Option<protocol::PluginCatalog>, String> {
        let reply = self
            .get("/v1/tools/_catalog")
            .await
            .map_err(|e| e.to_string())?;
        if reply.status != hyper::StatusCode::OK {
            return Err("workspace tool list unavailable".into());
        }
        serde_json::from_slice(&reply.body).map_err(|e| e.to_string())
    }
    fn call(
        &self,
        tool: ToolName,
        call_id: CallId,
        arguments: Value,
    ) -> impl Future<Output = Result<Answer, ClientError>> + Send {
        self.call_tool(tool, call_id, CALLER, arguments)
    }
}

/// A stdio connection has a single authority for its entire lifetime. The
/// owner service does not have a workspace endpoint or forward browser calls.
pub trait Service: Send + Sync + 'static {
    fn catalog(
        &self,
    ) -> impl Future<Output = Result<Option<protocol::PluginCatalog>, String>> + Send;
    fn handshake(&self, result: Value, tools: &protocol::PluginCatalog) -> Value;
    fn invoke(
        &self,
        tool: ToolName,
        call_id: CallId,
        arguments: Value,
    ) -> impl Future<Output = Result<protocol::ToolReply, String>> + Send;
}

impl<D: Daemon> Service for D {
    fn catalog(
        &self,
    ) -> impl Future<Output = Result<Option<protocol::PluginCatalog>, String>> + Send {
        Daemon::catalog(self)
    }
    fn handshake(&self, result: Value, tools: &protocol::PluginCatalog) -> Value {
        protocol::site_handshake(result, tools)
    }
    fn invoke(
        &self,
        tool: ToolName,
        call_id: CallId,
        arguments: Value,
    ) -> impl Future<Output = Result<protocol::ToolReply, String>> + Send {
        run(self, tool, call_id, arguments)
    }
}

/// Serves until `input` ends, then cancels the calls still running.
pub async fn serve<D, R, W>(daemon: D, mut input: R, output: W) -> io::Result<()>
where
    D: Service,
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
    let input_result = loop {
        line.clear();
        let read = tokio::select! {
            () = session.out.closed() => break Ok(()),
            read = input.read_until(b'\n', &mut line) => read,
        };
        match read {
            Ok(0) => break Ok(()),
            Err(error) => break Err(error),
            Ok(_) => {
                let message = line.trim_ascii();
                if !message.is_empty() {
                    session.receive(message).await;
                }
            }
        }
    };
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
        .map_err(|error| io::Error::other(format!("the output task failed: {error}")))??;
    input_result
}

type Calls = Arc<Mutex<HashMap<String, JoinHandle<()>>>>;

struct Session<D> {
    daemon: Arc<D>,
    out: mpsc::UnboundedSender<String>,
    /// Running `tools/call`s by request id, as JSON text.
    calls: Calls,
}

impl<D: Service> Session<D> {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, JoinHandle<()>>> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, line: String) {
        // Fails only when the writer stopped because stdout is gone; nothing can be told then.
        let _ = self.out.send(line);
    }

    async fn receive(&self, message: &[u8]) {
        let message: Value = match serde_json::from_slice(message) {
            Ok(message) => message,
            Err(error) => {
                return self.send(protocol::failure(
                    &Value::Null,
                    &RpcError::new(protocol::PARSE_ERROR, format!("Parse error: {error}")),
                ));
            }
        };
        match protocol::Incoming::read(&message) {
            Ok(protocol::Incoming::Method {
                id: Some(id),
                method,
                params,
            }) => self.request(id, method, params).await,
            Ok(protocol::Incoming::Method {
                id: None,
                method,
                params,
            }) => self.notification(method, params),
            // This server sends no requests for a legacy response to match.
            Ok(protocol::Incoming::Response) => {}
            Err(error) => self.send(protocol::failure(protocol::error_id(&message), &error)),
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

    async fn request(&self, id: &Value, method: &str, params: Option<&Value>) {
        let era = match Era::of(params, protocol::LEGACY_VERSIONS) {
            Ok(era) => era,
            // Legacy peers can still negotiate an older revision by initialize.
            Err(_) if method == "initialize" => Era::Legacy,
            Err(err) => return self.send(protocol::failure(id, &err)),
        };
        if method == "tools/list" {
            match self.daemon.catalog().await {
                Ok(Some(names)) => {
                    return self.send(protocol::success(id, &protocol::site_list(era, &names)));
                }
                Ok(None) => (),
                Err(e) => return self.send(protocol::failure(id, &RpcError::new(-32603, e))),
            }
        }
        match protocol::request(era, method, params, protocol::LEGACY_VERSIONS) {
            Ok(protocol::Reply::Result(mut result)) => {
                if matches!(method, "initialize" | "server/discover")
                    && let Ok(Some(names)) = self.daemon.catalog().await
                {
                    result = self.daemon.handshake(result, &names);
                }
                self.send(protocol::success(id, &result));
            }
            Ok(protocol::Reply::Call { tool, arguments }) => {
                match protocol::site_call_id(tool, params) {
                    Ok(stable) => self.tool_call(id, era, tool, arguments, stable),
                    Err(e) => self.send(protocol::failure(id, &e)),
                }
            }
            Err(error) => self.send(protocol::failure(id, &error)),
        }
    }

    fn tool_call(
        &self,
        id: &Value,
        era: Era,
        tool: ToolName,
        arguments: Value,
        stable: Option<CallId>,
    ) {
        let key = id.to_string();
        // Held while spawning, so the task cannot remove its entry before it is inserted.
        let mut running = self.lock();
        if running.contains_key(&key) {
            drop(running);
            return self.send(protocol::failure(
                id,
                &RpcError::new(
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
            let response = match stable.map_or_else(|| new_call_id(CALLER), Ok) {
                Ok(call_id) => daemon.invoke(tool, call_id, arguments).await,
                Err(error) => Err(error),
            };
            // An abort racing with completion may already have released this JSON-RPC
            // id for another call. Only its current owner can send and retire an answer.
            let result = match response {
                Ok(reply) => reply.content(era),
                Err(text) => protocol::tool_result(era, &text, true),
            };
            let answer = protocol::success(&id, &result);
            let mut running = calls.lock().unwrap_or_else(PoisonError::into_inner);
            if running
                .get(&task_key)
                .is_some_and(|task| task.id() == tokio::task::id())
            {
                running.remove(&task_key);
                let _ = out.send(answer);
            }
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
) -> Result<protocol::ToolReply, String> {
    // The model's own arguments, checked before they are wrapped: the daemon's error would
    // name a column of the request built here.
    if let Err(error) = shape::arguments(tool, &arguments) {
        return Err(error.to_string());
    }
    let path = format!("/v1/tools/{}", tool.as_str());
    match daemon.call(tool, call_id, arguments).await {
        Ok(answer) => match Outcome::of(&answer, &path) {
            Outcome::Tool(reply) => Ok(reply),
            Outcome::Invalid(text) | Outcome::Refused(text) => Err(text),
        },
        Err(error) => Err(error.to_string()),
    }
}
