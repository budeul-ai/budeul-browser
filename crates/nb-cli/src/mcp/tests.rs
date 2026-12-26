//! Scripted MCP sessions over in-memory pipes against a fake daemon.

use std::sync::Mutex;
use std::time::Duration;

use bytes::Bytes;
use hyper::StatusCode;
use nb_api::tool_specs;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use super::*;

/// What the fake daemon saw for one call.
#[derive(Debug, Clone)]
struct Seen {
    tool: ToolName,
    call_id: CallId,
    arguments: Value,
}

/// Answers every call with one status and body, or never answers and reports when the call is
/// dropped.
struct Fake {
    status: StatusCode,
    body: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    hang: Mutex<Option<Hang>>,
}

/// For a call that never ends: `started` is sent when it runs, `dropped` is dropped with it.
struct Hang {
    started: oneshot::Sender<()>,
    dropped: oneshot::Sender<()>,
}

impl Fake {
    fn answering(status: StatusCode, body: &str) -> Self {
        Self {
            status,
            body: body.to_owned(),
            seen: Arc::default(),
            hang: Mutex::new(None),
        }
    }

    /// A daemon whose first call never ends. The receivers resolve when the call starts and
    /// when it is dropped.
    fn hanging() -> (Self, oneshot::Receiver<()>, oneshot::Receiver<()>) {
        let (started, started_rx) = oneshot::channel();
        let (dropped, dropped_rx) = oneshot::channel();
        let fake = Self::answering(StatusCode::OK, "");
        *fake.hang.lock().unwrap() = Some(Hang { started, dropped });
        (fake, started_rx, dropped_rx)
    }
}

impl Daemon for Fake {
    fn call(
        &self,
        tool: ToolName,
        call_id: CallId,
        arguments: Value,
    ) -> impl Future<Output = Result<Answer, ClientError>> + Send {
        self.seen.lock().unwrap().push(Seen {
            tool,
            call_id,
            arguments,
        });
        let hang = self.hang.lock().unwrap().take();
        let answer = Answer {
            status: self.status,
            body: Bytes::from(self.body.clone()),
        };
        async move {
            if let Some(Hang { started, dropped }) = hang {
                started.send(()).unwrap();
                // Sends nothing; dropping the sender with the future is the signal.
                let _guard = dropped;
                std::future::pending::<()>().await;
            }
            Ok(answer)
        }
    }
}

struct Client {
    to_server: DuplexStream,
    from_server: BufReader<DuplexStream>,
    server: JoinHandle<io::Result<()>>,
}

impl Client {
    fn start(daemon: Fake) -> Self {
        let (to_server, server_in) = tokio::io::duplex(1 << 16);
        let (server_out, from_server) = tokio::io::duplex(1 << 16);
        let server = tokio::spawn(serve(daemon, BufReader::new(server_in), server_out));
        Self {
            to_server,
            from_server: BufReader::new(from_server),
            server,
        }
    }

    async fn send(&mut self, message: Value) {
        let mut line = message.to_string();
        line.push('\n');
        self.to_server.write_all(line.as_bytes()).await.unwrap();
    }

    async fn send_raw(&mut self, line: &str) {
        self.to_server.write_all(line.as_bytes()).await.unwrap();
    }

    async fn receive(&mut self) -> Value {
        let mut line = String::new();
        self.from_server.read_line(&mut line).await.unwrap();
        assert!(line.ends_with('\n'), "{line:?}");
        assert_eq!(line.matches('\n').count(), 1, "{line:?}");
        serde_json::from_str(&line).unwrap()
    }

    async fn ask(&mut self, message: Value) -> Value {
        self.send(message).await;
        self.receive().await
    }

    /// Closes stdin and returns how the server ended.
    async fn finish(self) -> io::Result<()> {
        drop(self.to_server);
        self.server.await.unwrap()
    }
}

fn modern_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
        "io.modelcontextprotocol/clientCapabilities": {}
    })
}

const OK_REPLY: &str =
    r#"{"ok":true,"text":"[browser] tab t1 of 1 · about:blank · \"\"\n","data":{},"error":null}"#;

#[tokio::test]
async fn a_legacy_client_initializes_lists_and_calls() {
    let fake = Fake::answering(StatusCode::OK, OK_REPLY);
    let seen = Arc::clone(&fake.seen);
    let mut client = Client::start(fake);

    let init = client
        .ask(
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "claude-code", "version": "9"}
            }}),
        )
        .await;
    assert_eq!(
        init,
        json!({"jsonrpc": "2.0", "id": 1, "result": {
            "protocolVersion": "2025-06-18",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "budeul-browser", "version": env!("CARGO_PKG_VERSION")}
        }})
    );
    client
        .send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .await;
    let ping = client
        .ask(json!({"jsonrpc": "2.0", "id": "p", "method": "ping"}))
        .await;
    assert_eq!(ping, json!({"jsonrpc": "2.0", "id": "p", "result": {}}));

    let list = client
        .ask(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}))
        .await;
    let tools = list["result"]["tools"].as_array().unwrap();
    let specs = tool_specs();
    assert_eq!(tools.len(), specs.len());
    for (tool, spec) in tools.iter().zip(&specs) {
        assert_eq!(tool["name"], spec.name.as_str());
        assert_eq!(tool["description"], spec.description);
        assert_eq!(tool["inputSchema"], spec.input_schema);
    }
    assert!(list["result"].get("resultType").is_none());

    let call = client
        .ask(
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
                "name": "snapshot", "arguments": {"mode": "full"}
            }}),
        )
        .await;
    assert_eq!(
        call,
        json!({"jsonrpc": "2.0", "id": 3, "result": {
            "content": [{"type": "text", "text": "[browser] tab t1 of 1 · about:blank · \"\"\n"}],
            "isError": false
        }})
    );
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].tool, ToolName::Snapshot);
    assert_eq!(seen[0].arguments, json!({"mode": "full"}));
    assert!(seen[0].call_id.as_str().starts_with("mcp-"));
    client.finish().await.unwrap();
}

#[tokio::test]
async fn initialize_offers_the_newest_legacy_version_it_has() {
    let mut client = Client::start(Fake::answering(StatusCode::OK, OK_REPLY));
    let init = client
        .ask(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2099-01-01", "capabilities": {}, "clientInfo": {"name": "x", "version": "1"}
        }}))
        .await;
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    // 2025-03-26 requires JSON-RPC batches, which this server refuses.
    let init = client
        .ask(json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {
            "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "x", "version": "1"}
        }}))
        .await;
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    let batch = client
        .ask(json!([{"jsonrpc": "2.0", "id": 3, "method": "ping"}]))
        .await;
    assert_eq!(batch["error"]["code"], -32600);
    client.finish().await.unwrap();
}

#[tokio::test]
async fn a_modern_client_discovers_and_calls_with_meta() {
    let mut client = Client::start(Fake::answering(StatusCode::OK, OK_REPLY));
    let discover = client
        .ask(
            json!({"jsonrpc": "2.0", "id": "d", "method": "server/discover",
            "params": {"_meta": modern_meta()}}),
        )
        .await;
    let info = &discover["result"]["_meta"]["io.modelcontextprotocol/serverInfo"];
    assert_eq!(info["name"], "budeul-browser");
    assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(info["title"], "budeul Browser");
    assert_eq!(info["icons"][0]["mimeType"], "image/png");
    assert_eq!(
        discover["result"],
        json!({
            "resultType": "complete",
            "supportedVersions": ["2026-07-28"],
            "capabilities": {"tools": {}},
            "ttlMs": 3_600_000,
            "cacheScope": "public",
            "_meta": {"io.modelcontextprotocol/serverInfo": info}
        })
    );
    let list = client
        .ask(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list",
            "params": {"_meta": modern_meta()}}))
        .await;
    assert_eq!(list["result"]["resultType"], "complete");
    assert_eq!(list["result"]["cacheScope"], "public");
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 5);
    let call = client
        .ask(
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
                "name": "find", "arguments": {"text": "로그인"}, "_meta": modern_meta()
            }}),
        )
        .await;
    assert_eq!(call["result"]["resultType"], "complete");
    assert_eq!(call["result"]["isError"], false);
    client.finish().await.unwrap();
}

#[tokio::test]
async fn modern_requests_with_a_bad_meta_are_refused() {
    let mut client = Client::start(Fake::answering(StatusCode::OK, OK_REPLY));
    let old = client
        .ask(
            json!({"jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {"_meta": {
                "io.modelcontextprotocol/protocolVersion": "1900-01-01",
                "io.modelcontextprotocol/clientCapabilities": {}
            }}}),
        )
        .await;
    assert_eq!(
        old["error"],
        json!({"code": -32022, "message": "Unsupported protocol version",
            "data": {"supported": ["2026-07-28", "2025-11-25", "2025-06-18", "2024-11-05"],
                "requested": "1900-01-01"}})
    );
    let no_capabilities = client
        .ask(
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {"_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28"
            }}}),
        )
        .await;
    assert_eq!(no_capabilities["error"]["code"], -32602);
    client.finish().await.unwrap();
}

#[tokio::test]
async fn tool_failures_are_tool_results_and_protocol_mistakes_are_errors() {
    let failed = r#"{"ok":false,"text":"[act] stopped at step 1 of 1\n1 click e99 failed: stale_ref\n","data":null,"error":{"code":"stale_ref","message":"x"}}"#;
    let mut client = Client::start(Fake::answering(StatusCode::OK, failed));
    let call = client
        .ask(
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
                "name": "act", "arguments": {"steps": [{"do": "click", "ref": "e99"}]}
            }}),
        )
        .await;
    assert_eq!(call["result"]["isError"], true);
    assert_eq!(
        call["result"]["content"][0]["text"],
        "[act] stopped at step 1 of 1\n1 click e99 failed: stale_ref\n"
    );
    let unknown = client
        .ask(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "screenshot"}}))
        .await;
    assert_eq!(
        unknown["error"],
        json!({"code": -32602, "message": "Unknown tool: screenshot"})
    );
    let method = client
        .ask(json!({"jsonrpc": "2.0", "id": 3, "method": "resources/list"}))
        .await;
    assert_eq!(method["error"]["code"], -32601);
    client.send_raw("{not json\n").await;
    let parse = client.receive().await;
    assert_eq!(parse["id"], Value::Null);
    assert_eq!(parse["error"]["code"], -32700);
    let invalid = client
        .ask(json!({"jsonrpc": "2.0", "id": null, "method": "ping"}))
        .await;
    assert_eq!(invalid["error"]["code"], -32600);
    client.finish().await.unwrap();
}

#[tokio::test]
async fn refusals_by_the_daemon_carry_its_error_text() {
    let invalid = r#"{"ok":false,"error":{"code":"invalid_argument","message":"step 1: wait exceeds this browser's step limit"}}"#;
    let mut client = Client::start(Fake::answering(StatusCode::BAD_REQUEST, invalid));
    let call = client
        .ask(
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
                "name": "act", "arguments": {"steps": [{"do": "wait", "ms": 10000}]}
            }}),
        )
        .await;
    assert_eq!(call["result"]["isError"], true);
    assert_eq!(
        call["result"]["content"][0]["text"],
        "invalid_argument: step 1: wait exceeds this browser's step limit. The arguments are \
         not valid; fix what the message names and call again."
    );
    client.finish().await.unwrap();

    let mut client = Client::start(Fake::answering(StatusCode::NOT_FOUND, ""));
    let call = client
        .ask(
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
                "name": "find", "arguments": {"text": "로그인"}
            }}),
        )
        .await;
    assert_eq!(call["result"]["isError"], true);
    assert_eq!(
        call["result"]["content"][0]["text"],
        "the daemon answered 404 Not Found to /v1/tools/find"
    );
    client.finish().await.unwrap();
}

/// The model's arguments are read as the daemon's types before they are wrapped, so the error
/// names its step and no column of a request it never saw; the daemon is not called.
#[tokio::test]
async fn arguments_the_daemon_would_refuse_are_named_without_calling_it() {
    let fake = Fake::answering(StatusCode::OK, r#"{"ok":true,"text":"x"}"#);
    let seen = Arc::clone(&fake.seen);
    let mut client = Client::start(fake);
    for (name, arguments, text) in [
        (
            "act",
            json!({"tab":"t7","steps":[]}),
            r#"invalid_argument: act needs at least one step. To read the tab, call snapshot with {"tab":"t7"}. 0 steps executed. The arguments are not valid; fix what the message names and call again."#,
        ),
        (
            "act",
            json!({"steps": [{"do": "wait", "ms": 10}, {"do": "dialog", "action": "accept"}]}),
            "invalid_argument: step 2: unknown field `action`, expected `op` or `text`. 0 steps executed. The \
             arguments are not valid; fix what the message names and call again.",
        ),
        (
            "snapshot",
            json!({"mode": "everything"}),
            "invalid_argument: unknown variant `everything`, expected one of `viewport`, `full`, \
             `interactive`. The arguments are not valid; fix what the message names and call \
             again.",
        ),
    ] {
        let call = client
            .ask(
                json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
                    "name": name, "arguments": arguments
                }}),
            )
            .await;
        assert_eq!(call["result"]["isError"], true, "{call}");
        assert_eq!(call["result"]["content"][0]["text"], text, "{call}");
    }
    client.finish().await.unwrap();
    assert!(seen.lock().unwrap().is_empty(), "the daemon was called");
}

#[tokio::test]
async fn request_help_waits_for_the_daemon_and_says_how_it_went() {
    let handed_back = json!({"ok": true,
        "text": "[help] 김철수 handed the browser back after 13 s · note: \"로그인했어요\"\nEvery ref is gone; take a new snapshot before acting.\n",
        "data": {"outcome": "handed_back", "by": "김철수\u{1b}[2J", "waited_ms": 13_000, "note": "로그인했어요"},
        "error": null});
    let fake = Fake::answering(StatusCode::OK, &handed_back.to_string());
    let seen = Arc::clone(&fake.seen);
    let mut client = Client::start(fake);
    let call = client
        .ask(
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
                "name": "request_help",
                "arguments": {"reason": "sign_in", "message": "네이버에 로그인해 주세요"}
            }}),
        )
        .await;
    // The text, as the daemon wrote it; nothing of `data` is shown, so its raw strings (here an
    // escape sequence in the name) never reach the model.
    assert_eq!(call["result"]["isError"], false);
    assert_eq!(
        call["result"]["content"],
        json!([{"type": "text", "text": handed_back["text"]}])
    );
    assert!(!call.to_string().contains("\\u001b"), "{call}");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen[0].tool, ToolName::RequestHelp);
    assert_eq!(
        seen[0].arguments,
        json!({"reason": "sign_in", "message": "네이버에 로그인해 주세요"})
    );
    client.finish().await.unwrap();
}

#[tokio::test]
async fn the_guard_and_the_person_answer_as_tool_errors_and_approval_passes_through() {
    for (code, text) in [
        (
            "approval_required",
            "[act] stopped at step 1 of 1 · 12 ms\n1 click e9 failed: approval_required: step 1 is payment (\"결제하기\" in the target's name) and needs a person's approval. This step needs a person's approval; wait for it and do not look for another way around it.\n[approval] a7 waits for a person: payment · button \"결제하기\" · page \"주문/결제\" · http://127.0.0.1:18080\n",
        ),
        ("page_changed", "[act] stopped at step 1 of 1\n"),
        ("denied_by_policy", "[act] stopped at step 1 of 1\n"),
        ("human_in_control", "[act] 0 of 1 steps ok\n"),
        ("paused", "[act] 0 of 1 steps ok\n"),
    ] {
        let body = json!({"ok": false, "text": text, "data": null,
            "error": {"code": code, "message": "m"}});
        let fake = Fake::answering(StatusCode::OK, &body.to_string());
        let seen = Arc::clone(&fake.seen);
        let mut client = Client::start(fake);
        let arguments = json!({"steps": [{"do": "click", "ref": "e9"}], "approval": "nbt_00"});
        let call = client
            .ask(
                json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
                    "name": "act", "arguments": arguments
                }}),
            )
            .await;
        assert_eq!(call["result"]["isError"], true, "{code}");
        assert_eq!(call["result"]["content"][0]["text"], text, "{code}");
        assert_eq!(seen.lock().unwrap()[0].arguments, arguments);
        client.finish().await.unwrap();
    }
}

#[tokio::test]
async fn cancelling_a_call_drops_it_and_sends_nothing_for_it() {
    let (fake, started, dropped) = Fake::hanging();
    let mut client = Client::start(fake);
    client
        .send(
            json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {
                "name": "act", "arguments": {"steps": [{"do": "wait", "ms": 9000}]}
            }}),
        )
        .await;
    started.await.unwrap();
    client
        .send(
            json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
            "params": {"requestId": 7, "reason": "user"}}),
        )
        .await;
    // The daemon's future is dropped, which closes its connection in the real client.
    assert!(dropped.await.is_err());
    let ping = client
        .ask(json!({"jsonrpc": "2.0", "id": 8, "method": "ping"}))
        .await;
    assert_eq!(ping["id"], 8);
    // Unknown and repeated cancellations are ignored.
    client
        .send(json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 7}}))
        .await;
    client.finish().await.unwrap();
}

#[tokio::test]
async fn a_tools_call_with_the_id_of_a_running_call_is_refused() {
    let (fake, started, dropped) = Fake::hanging();
    let mut client = Client::start(fake);
    let call =
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "snapshot"}});
    client.send(call.clone()).await;
    started.await.unwrap();
    let again = client.ask(call).await;
    assert_eq!(again["id"], 5);
    assert_eq!(again["error"]["code"], -32600, "{again}");
    // The first call is still the one a cancellation of id 5 reaches.
    client
        .send(json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 5}}))
        .await;
    assert!(dropped.await.is_err());
    client.finish().await.unwrap();
}

#[tokio::test]
async fn closing_stdin_cancels_the_calls_in_flight_and_stops_at_once() {
    let (fake, started, dropped) = Fake::hanging();
    let mut client = Client::start(fake);
    client
        .send(
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
                "name": "act", "arguments": {"steps": [{"do": "wait", "ms": 9000}]}
            }}),
        )
        .await;
    started.await.unwrap();
    drop(client.to_server);
    tokio::time::timeout(Duration::from_secs(5), client.server)
        .await
        .expect("the server stops without waiting for the call")
        .unwrap()
        .unwrap();
    // The call's future was dropped, which closes its connection in the real client.
    assert!(dropped.await.is_err());
    let mut rest = String::new();
    client.from_server.read_to_string(&mut rest).await.unwrap();
    assert_eq!(rest, "", "nothing is answered for a cancelled call");
}

#[tokio::test]
async fn losing_stdout_cancels_running_calls_without_waiting_for_stdin() {
    let (fake, started, dropped) = Fake::hanging();
    let mut client = Client::start(fake);
    client
        .send(json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{"name":"snapshot"}}))
        .await;
    started.await.unwrap();
    drop(client.from_server);
    client
        .to_server
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n")
        .await
        .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), client.server)
        .await
        .expect("no reader remains")
        .unwrap();
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    assert!(dropped.await.is_err());
}
