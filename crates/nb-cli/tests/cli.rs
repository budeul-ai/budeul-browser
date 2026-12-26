//! The `budeul-browser` binary against a fake daemon on Unix sockets and TCP: what it sends,
//! what it prints and how it exits.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, UnixListener};
use tokio::process::Command;

const TOKEN: &str = "test-agent-token-0123456789abcdef0123456789";

/// One request the fake daemon received.
#[derive(Debug, Clone)]
struct Seen {
    listener: &'static str,
    method: String,
    path: String,
    query: Option<String>,
    authorization: Option<String>,
    body: Value,
}

/// An answer the fake gives on one path instead of its usual one.
#[derive(Clone)]
struct Route {
    status: StatusCode,
    content_type: &'static str,
    body: Vec<u8>,
}

#[derive(Clone)]
struct Daemon {
    listener: &'static str,
    status: StatusCode,
    body: Arc<str>,
    routes: Arc<HashMap<String, Route>>,
    seen: Arc<Mutex<Vec<Seen>>>,
}

async fn answer(State(daemon): State<Daemon>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let bytes = to_bytes(body, 1 << 20).await.expect("the request body");
    daemon.seen.lock().expect("the log").push(Seen {
        listener: daemon.listener,
        method: parts.method.to_string(),
        path: parts.uri.path().to_owned(),
        query: parts.uri.query().map(str::to_owned),
        authorization: parts
            .headers
            .get(header::AUTHORIZATION)
            .map(|value| value.to_str().expect("an ASCII header").to_owned()),
        body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    });
    if let Some(route) = daemon.routes.get(parts.uri.path()) {
        return Response::builder()
            .status(route.status)
            .header(header::CONTENT_TYPE, route.content_type)
            .body(Body::from(route.body.clone()))
            .expect("a response");
    }
    Response::builder()
        .status(daemon.status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(daemon.body.to_string()))
        .expect("a response")
}

/// A fake daemon answering every request on `agent.sock`, `control.sock` and a TCP port with
/// one status and body, in a directory of its own.
struct Fake {
    dir: PathBuf,
    tcp: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Fake {
    async fn start(status: StatusCode, body: &str) -> Self {
        Self::with_routes(status, body, HashMap::new()).await
    }

    /// A fake that answers the paths in `routes` as they say, and every other one with
    /// `status` and `body`.
    async fn with_routes(status: StatusCode, body: &str, answers: HashMap<String, Route>) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "nb-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        let seen = Arc::default();
        let answers = Arc::new(answers);
        let daemon = |listener| Daemon {
            listener,
            status,
            body: Arc::from(body),
            routes: Arc::clone(&answers),
            seen: Arc::clone(&seen),
        };
        for name in ["agent", "control"] {
            let socket = UnixListener::bind(dir.join(format!("{name}.sock"))).expect("a socket");
            let router = Router::new().fallback(answer).with_state(daemon(name));
            tokio::spawn(async move { axum::serve(socket, router).await });
        }
        let tcp = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let address = tcp.local_addr().expect("an address").to_string();
        let router = Router::new().fallback(answer).with_state(daemon("tcp"));
        tokio::spawn(async move { axum::serve(tcp, router).await });
        Self {
            dir,
            tcp: address,
            seen,
        }
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().expect("the log").clone()
    }

    fn only(&self) -> Seen {
        let seen = self.seen();
        assert_eq!(seen.len(), 1, "{seen:#?}");
        seen[0].clone()
    }

    fn command(&self, args: &[&str]) -> Command {
        command(&self.dir, args)
    }

    async fn run(&self, args: &[&str]) -> Run {
        Run::of(self.command(args)).await
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn command(run_dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_budeul-browser"));
    for (name, _) in std::env::vars() {
        if name.starts_with("BUDEUL_BROWSER_") {
            command.env_remove(name);
        }
    }
    command
        .arg("--run-dir")
        .arg(run_dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    command
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    async fn of(mut command: Command) -> Self {
        let output = command.output().await.expect("the binary runs");
        Self {
            code: output.status.code().expect("an exit code"),
            stdout: String::from_utf8(output.stdout).expect("UTF-8 output"),
            stderr: String::from_utf8(output.stderr).expect("UTF-8 errors"),
        }
    }
}

fn tool_reply(ok: bool, text: &str) -> String {
    let error = if ok {
        Value::Null
    } else {
        json!({"code": "stale_ref", "message": "e9 belongs to a document that is gone"})
    };
    json!({"ok": ok, "text": text, "data": {"total": 0, "matches": []}, "error": error}).to_string()
}

#[tokio::test]
async fn a_tool_prints_the_daemons_text_unchanged() {
    let text = "[find] 1 match for \"제출\"\n- button \"제출\" [ref=e31] in view\n";
    let fake = Fake::start(StatusCode::OK, &tool_reply(true, text)).await;
    let run = fake
        .run(&["find", "제출", "--role", "button", "--ref", "e5"])
        .await;
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (0, text, "")
    );
    let seen = fake.only();
    assert_eq!(
        (seen.listener, seen.method.as_str(), seen.path.as_str()),
        ("agent", "POST", "/v1/tools/find")
    );
    assert_eq!(seen.body["caller"], "cli");
    assert_eq!(
        seen.body["arguments"],
        json!({"text": "제출", "role": "button", "ref":"e5"})
    );
    let call_id = seen.body["call_id"].as_str().unwrap();
    assert!(call_id.starts_with("cli-"), "{call_id}");
}

#[tokio::test]
async fn find_forwards_roles_outside_the_shell_suggestions() {
    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "[find] 0 matches")).await;
    let run = fake.run(&["find", "--role", "treeitem"]).await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(fake.only().body["arguments"], json!({"role": "treeitem"}));
}

#[tokio::test]
async fn named_action_sends_one_act_and_never_a_separate_find() {
    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "done")).await;
    let run = fake
        .run(&[
            "act",
            "--tab",
            "t2",
            "click",
            "--role",
            "button",
            "--name",
            "상품 선택",
        ])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    let sent = fake.only();
    assert_eq!(sent.path, "/v1/tools/act");
    assert_eq!(
        sent.body["arguments"],
        json!({"tab":"t2","steps":[{"do":"click","role":"button","name":"상품 선택"}]})
    );
}

#[tokio::test]
async fn a_text_without_a_final_line_break_gets_one() {
    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "[browser] tab t1")).await;
    let run = fake
        .run(&[
            "snapshot",
            "--ref",
            "e9",
            "--mode",
            "full",
            "--max-chars",
            "5000",
        ])
        .await;
    assert_eq!((run.code, run.stdout.as_str()), (0, "[browser] tab t1\n"));
    assert_eq!(
        fake.only().body["arguments"],
        json!({"ref": "e9", "mode": "full", "max_chars": 5000})
    );
}

#[tokio::test]
async fn a_failed_tool_prints_its_text_and_exits_1() {
    let text = "[act] stopped at step 1 of 1\n1 click e9 failed: stale_ref.\n";
    let fake = Fake::start(StatusCode::OK, &tool_reply(false, text)).await;
    let run = fake.run(&["act", "click", "e9"]).await;
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (1, text, "")
    );
    assert_eq!(
        fake.only().body["arguments"],
        json!({"steps": [{"do": "click", "ref": "e9"}]})
    );
}

/// `--observe` takes every mode of `snapshot`, and `none`.
#[tokio::test]
async fn act_observe_takes_full() {
    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "ok\n")).await;
    let run = fake.run(&["act", "--observe", "full", "back"]).await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        fake.only().body["arguments"],
        json!({"steps": [{"do": "back"}], "observe": "full"})
    );
}

#[tokio::test]
async fn request_help_asks_a_person_or_follows_an_earlier_request() {
    for (args, sent) in [
        (
            vec!["request-help", "sign_in", "로그인해 주세요"],
            json!({"reason": "sign_in", "message": "로그인해 주세요"}),
        ),
        (
            vec!["request-help", "--status", "help-9c1f22ab-3"],
            json!({"request_id": "help-9c1f22ab-3"}),
        ),
    ] {
        let fake = Fake::start(StatusCode::OK, &tool_reply(true, "ok\n")).await;
        let run = fake.run(&args).await;
        assert_eq!(run.code, 0, "{}", run.stderr);
        assert_eq!(fake.only().body["arguments"], sent);
    }
    // Both, or neither, is no request.
    for args in [
        vec!["request-help", "--status", "help-9c1f22ab-3", "sign_in"],
        vec!["request-help"],
    ] {
        let fake = Fake::start(StatusCode::OK, &tool_reply(true, "ok\n")).await;
        assert_eq!(fake.run(&args).await.code, 2, "{args:?}");
        assert_eq!(fake.seen().len(), 0);
    }
}

#[tokio::test]
async fn act_takes_short_forms_json_words_and_stdin() {
    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "ok\n")).await;
    let run = fake
        .run(&[
            "act",
            "--until-text",
            "전송 결과",
            "--observe",
            "none",
            "--call-id",
            "fill-1",
            "fill",
            "e7",
            "홍 길동",
        ])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    let seen = fake.only();
    assert_eq!(seen.body["call_id"], "fill-1");
    assert_eq!(
        seen.body["arguments"],
        json!({
            "steps": [{"do": "fill", "ref": "e7", "text": "홍 길동"}],
            "until": {"text": "전송 결과"},
            "observe": "none"
        })
    );

    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "ok\n")).await;
    let run = fake
        .run(&[
            "act",
            r#"{"do":"click","ref":"e1"}"#,
            r#"[{"do":"press","key":"Enter"}]"#,
        ])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        fake.only().body["arguments"],
        json!({"steps": [{"do": "click", "ref": "e1"}, {"do": "press", "key": "Enter"}]})
    );

    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "ok\n")).await;
    let mut command = fake.command(&["act", "--tab", "t2", "-"]);
    command.stdin(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(br#"{"steps":[{"do":"back"}],"observe":"interactive","tab":"t1"}"#)
        .await
        .unwrap();
    drop(stdin);
    let output = child.wait_with_output().await.unwrap();
    assert!(output.status.success(), "{output:?}");
    // A flag wins over the same key of the JSON.
    assert_eq!(
        fake.only().body["arguments"],
        json!({"steps": [{"do": "back"}], "observe": "interactive", "tab": "t2"})
    );
}

#[tokio::test]
async fn wait_and_until_share_named_steps_with_mcp() {
    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "ok\n")).await;
    let run = fake
        .run(&[
            "act",
            "--until-role",
            "link",
            "--until-name",
            "다음",
            "wait",
            "--role",
            "button",
            "--name",
            "상세 보기",
        ])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        fake.only().body["arguments"],
        json!({
            "steps":[{"do":"wait","role":"button","name":"상세 보기"}],
            "until":{"role":"link","name":"다음"}
        })
    );
}

#[tokio::test]
async fn json_prints_the_whole_answer() {
    let body = tool_reply(true, "[find] 0 matches\n");
    let fake = Fake::start(StatusCode::OK, &body).await;
    let run = fake.run(&["--json", "find", "고래"]).await;
    assert_eq!(run.code, 0);
    let printed: Value = serde_json::from_str(&run.stdout).unwrap();
    assert_eq!(printed, serde_json::from_str::<Value>(&body).unwrap());
}

#[tokio::test]
async fn bad_arguments_exit_2_without_calling() {
    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "")).await;
    for args in [
        &["act", "fill", "e7"][..],
        &["act", "fly", "e1"],
        &["act", "--until-load", "tab", "new"],
        &["act", "--until-load", "click", "e7"],
        &[
            "act",
            "--until-load",
            "--until-text",
            "x",
            "goto",
            "https://example.com",
        ],
        &["act", "--until-role", "button", "back"],
        &[
            "act",
            "--until-name",
            "ok",
            "--until-role",
            "button",
            "--until-text",
            "ok",
            "back",
        ],
        &["act", "wait", "--role", "button", "--name", "  "],
        &["act", "--until-text", "a", "--until-url", "b", "back"],
        &["find", "x", "--call-id", "not a call id"],
        &["snapshot", "--mode", "everything"],
        &["extract", "pictures"],
    ] {
        let run = fake.run(args).await;
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
        assert!(!run.stderr.is_empty(), "{args:?}");
        assert!(run.stdout.is_empty(), "{args:?}: {}", run.stdout);
    }
    assert!(fake.seen().is_empty());
}

/// An error in what the caller wrote names the step and no place in the request this client
/// built, and nothing is sent.
#[tokio::test]
async fn a_step_the_daemon_would_refuse_is_named_without_calling() {
    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "")).await;
    for (args, says) in [
        (
            &[
                "act",
                r#"{"steps":[{"do":"click","ref":"e7"}],"until":"Results"}"#,
            ][..],
            r#"{"until":{"text":"Results"}}. 0 steps executed"#,
        ),
        (
            &["act", r#"[{"do":"dialog","action":"accept"}]"#][..],
            "invalid_argument: step 1: unknown field `action`, expected `op` or `text`. ",
        ),
        (
            &["act", r#"{"do":"wait","ms":10}"#, r#"{"do":"jump"}"#],
            "invalid_argument: step 2: unknown variant `jump`",
        ),
        (
            &["preflight", r#"[{"do":"click","reff":"e1"}]"#],
            "invalid_argument: step 1: supply either ref or both role and name",
        ),
        (
            &["preflight", r#"[{"do":"click","ref":"e1","reff":"e1"}]"#],
            "invalid_argument: step 1: unknown field `reff`",
        ),
        (
            &["approve", "1", "--by", "김철수"],
            "invalid_argument: `1` is not an approval id",
        ),
    ] {
        let run = fake.run(args).await;
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
        assert!(run.stderr.contains(says), "{args:?}: {}", run.stderr);
        assert!(
            !run.stderr.contains(" at line "),
            "{args:?}: {}",
            run.stderr
        );
        assert_eq!(run.stdout, "", "{args:?}");
    }
    assert!(fake.seen().is_empty());
}

#[tokio::test]
async fn act_without_steps_reads_json_from_stdin() {
    // stdin is not a terminal here, so `act` with no step reads it, and empty is not JSON.
    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "")).await;
    let run = fake.run(&["act"]).await;
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("stdin is not JSON"), "{}", run.stderr);
}

#[tokio::test]
async fn a_400_exits_2_and_says_why() {
    let body = json!({"ok": false, "error": {"code": "invalid_argument",
        "message": "wait exceeds this browser's step limit"}})
    .to_string();
    let fake = Fake::start(StatusCode::BAD_REQUEST, &body).await;
    let run = fake.run(&["act", "wait", "10000"]).await;
    assert_eq!(run.code, 2);
    assert_eq!(run.stdout, "");
    assert!(
        run.stderr.contains("invalid_argument") && run.stderr.contains("step limit"),
        "{}",
        run.stderr
    );
}

#[tokio::test]
async fn refusals_and_missing_daemons_exit_3() {
    let body = json!({"ok": false, "error": {"code": "forbidden",
        "message": "the agent scope calls the tools only"}})
    .to_string();
    let fake = Fake::start(StatusCode::FORBIDDEN, &body).await;
    let run = fake.run(&["info"]).await;
    assert_eq!(run.code, 3);
    assert!(run.stderr.contains("forbidden"), "{}", run.stderr);
    assert_eq!(fake.only().listener, "control");

    let nowhere = std::env::temp_dir().join("nb-cli-no-such-dir");
    let run = Run::of(command(&nowhere, &["snapshot"])).await;
    assert_eq!(run.code, 3);
    assert!(run.stderr.contains("agent.sock"), "{}", run.stderr);
}

#[tokio::test]
async fn cancel_goes_to_the_control_socket() {
    let fake = Fake::start(StatusCode::OK, r#"{"cancelled":["slow-1"]}"#).await;
    let run = fake.run(&["cancel", "slow-1"]).await;
    assert_eq!((run.code, run.stdout.as_str()), (0, "cancelled slow-1\n"));
    let seen = fake.only();
    assert_eq!(
        (seen.listener, seen.path.as_str(), seen.body),
        ("control", "/v1/cancel", json!({"call_id": "slow-1"}))
    );

    let fake = Fake::start(StatusCode::OK, r#"{"cancelled":[]}"#).await;
    let run = fake.run(&["cancel"]).await;
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "nothing was running\n")
    );
    assert_eq!(fake.only().body, json!({}));
}

#[tokio::test]
async fn health_ready_follows_readyz() {
    let fake = Fake::start(StatusCode::OK, r#"{"ok":true,"browser":"running"}"#).await;
    let run = fake.run(&["health"]).await;
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "ok, browser running\n")
    );
    let run = fake.run(&["health", "--ready"]).await;
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "ready, browser running\n")
    );
    let paths: Vec<_> = fake.seen().into_iter().map(|seen| seen.path).collect();
    assert_eq!(paths, ["/healthz", "/readyz"]);

    let fake = Fake::start(
        StatusCode::SERVICE_UNAVAILABLE,
        r#"{"ok":false,"browser":"starting"}"#,
    )
    .await;
    let run = fake.run(&["health", "--ready"]).await;
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (1, "not ready, browser starting\n")
    );
    let run = fake.run(&["health", "--ready", "--json"]).await;
    assert_eq!(run.code, 1);
    assert_eq!(run.stdout, "{\"ok\":false,\"browser\":\"starting\"}\n");
    let run = fake.run(&["health"]).await;
    assert_eq!(run.code, 3, "a 503 from /healthz is not an answer");
}

#[tokio::test]
async fn health_rejects_unreadable_or_inconsistent_probe_answers() {
    let starting = r#"{"ok":true,"browser":"starting"}"#;
    let fake = Fake::start(StatusCode::OK, starting).await;
    let run = fake.run(&["health"]).await;
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "ok, browser starting\n")
    );

    for (status, body, ready) in [
        (StatusCode::OK, "<html>proxy error</html>", false),
        (StatusCode::OK, "{}", true),
        (StatusCode::OK, starting, true),
        (StatusCode::OK, r#"{"ok":false,"browser":"running"}"#, false),
        (StatusCode::OK, r#"{"ok":false,"browser":"starting"}"#, true),
        (
            StatusCode::ACCEPTED,
            r#"{"ok":true,"browser":"running"}"#,
            true,
        ),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            r#"{"ok":false,"browser":"running"}"#,
            true,
        ),
    ] {
        let fake = Fake::start(status, body).await;
        for mut args in [vec!["health"], vec!["health", "--json"]] {
            if ready {
                args.push("--ready");
            }
            let run = fake.run(&args).await;
            assert_eq!(run.code, 3, "{args:?}: {status} {body}");
            assert!(run.stdout.is_empty(), "{}", run.stdout);
            assert!(
                run.stderr
                    .contains(if ready { "/readyz" } else { "/healthz" })
            );
        }
    }
}

#[tokio::test]
async fn tcp_sends_the_token_and_never_prints_it() {
    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "ok\n")).await;
    let token_file = fake.dir.join("token");
    std::fs::write(&token_file, format!("{TOKEN}\n")).unwrap();
    let token_file = token_file.to_str().unwrap();
    let run = fake
        .run(&["--tcp", &fake.tcp, "--token-file", token_file, "find", "x"])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    let seen = fake.only();
    assert_eq!(seen.listener, "tcp");
    assert_eq!(seen.authorization, Some(format!("Bearer {TOKEN}")));

    let body = json!({"ok": false, "error": {"code": "unauthorized", "message": "no such token"}})
        .to_string();
    let fake = Fake::start(StatusCode::UNAUTHORIZED, &body).await;
    let mut command = fake.command(&["--tcp", &format!("http://{}/", fake.tcp), "info"]);
    command.env("BUDEUL_BROWSER_TOKEN", TOKEN);
    let run = Run::of(command).await;
    assert_eq!(run.code, 3);
    assert_eq!(fake.only().authorization, Some(format!("Bearer {TOKEN}")));
    assert!(!run.stdout.contains(TOKEN) && !run.stderr.contains(TOKEN));

    let run = fake.run(&["--tcp", "https://127.0.0.1:1", "info"]).await;
    assert_eq!(run.code, 2, "{}", run.stderr);
}

#[tokio::test]
async fn a_token_that_cannot_be_a_header_exits_2_without_calling() {
    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "ok\n")).await;
    let broken = format!("{TOKEN}\u{1}x");
    let mut command = fake.command(&["--tcp", &fake.tcp, "info"]);
    command.env("BUDEUL_BROWSER_TOKEN", &broken);
    let run = Run::of(command).await;
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert!(run.stderr.contains("token"), "{}", run.stderr);
    assert!(!run.stderr.contains(TOKEN) && !run.stdout.contains(TOKEN));

    let token_file = fake.dir.join("two-lines");
    std::fs::write(&token_file, format!("{TOKEN}\n{TOKEN}\n")).unwrap();
    let run = fake
        .run(&[
            "--tcp",
            &fake.tcp,
            "--token-file",
            token_file.to_str().unwrap(),
            "find",
            "x",
        ])
        .await;
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert!(!run.stderr.contains(TOKEN) && !run.stdout.contains(TOKEN));
    assert!(fake.seen().is_empty());
}

#[tokio::test]
async fn mcp_serves_the_tools_through_the_agent_socket() {
    let text = "[browser] tab t1 of 1 · about:blank · \"\"\n";
    let catalog = Route {
        status: StatusCode::OK,
        content_type: "application/json",
        body: b"null".to_vec(),
    };
    let fake = Fake::with_routes(
        StatusCode::OK,
        &tool_reply(true, text),
        HashMap::from([("/v1/tools/_catalog".into(), catalog)]),
    )
    .await;
    let mut command = fake.command(&["--color", "always", "mcp"]);
    command.stdin(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut lines = Vec::new();
    for message in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "snapshot", "arguments": {"mode": "full"}}}),
    ] {
        stdin
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
        if message.get("id").is_some() {
            let mut line = String::new();
            stdout.read_line(&mut line).await.unwrap();
            lines.push(serde_json::from_str::<Value>(&line).unwrap());
        }
    }
    drop(stdin);
    let status = child.wait().await.unwrap();
    assert!(status.success());
    assert_eq!(lines[0]["result"]["protocolVersion"], "2025-11-25");
    let names: Vec<_> = lines[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        names,
        ["snapshot", "act", "find", "extract", "request_help"]
    );
    assert_eq!(
        lines[2]["result"]["content"],
        json!([{"type": "text", "text": text}])
    );
    assert_eq!(lines[2]["result"]["isError"], false);
    let calls = fake.seen();
    // Discovery and the actual list must each see current permissions.
    assert!(lines[0]["result"].get("instructions").is_none());
    assert_eq!(calls.len(), 3);
    for lookup in &calls[..2] {
        assert_eq!(
            (
                lookup.listener,
                lookup.method.as_str(),
                lookup.path.as_str()
            ),
            ("agent", "GET", "/v1/tools/_catalog")
        );
    }
    let seen = &calls[2];
    assert_eq!(
        (seen.listener, seen.path.as_str(), &seen.body["caller"]),
        ("agent", "/v1/tools/snapshot", &json!("mcp"))
    );
    assert_eq!(seen.body["arguments"], json!({"mode": "full"}));
}

#[tokio::test]
async fn mcp_exits_after_a_broken_output_pipe_while_stdin_is_still_open() {
    // Close the read end before spawning. With a piped child stdout, another
    // concurrent spawn can briefly keep a reader alive through the only ping.
    // A successful write would leave the server correctly waiting for input.
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let mut command = command(&std::env::temp_dir(), &["mcp"]);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(writer)
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n")
        .await
        .unwrap();
    let output = tokio::time::timeout(std::time::Duration::from_secs(5), child.wait_with_output())
        .await
        .expect("the MCP process must not wait for stdin EOF")
        .unwrap();
    drop(stdin);
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stderr).contains("mcp stopped"));
}

#[tokio::test]
async fn mcp_refuses_tcp() {
    let fake = Fake::start(StatusCode::OK, "{}").await;
    let run = fake.run(&["--tcp", &fake.tcp, "mcp"]).await;
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("agent socket"), "{}", run.stderr);
    let mut command = fake.command(&["mcp"]);
    command.env("BUDEUL_BROWSER_TCP", &fake.tcp);
    let run = Run::of(command).await;
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("BUDEUL_BROWSER_TCP"), "{}", run.stderr);
    assert!(fake.seen().is_empty());
}

const STATE: &str = r#"{"control":"human","since_ms":1796360590250,"holder":"김철수","browser":"running",
    "tabs":[{"id":"t1","url":"http://127.0.0.1:18080/","title":"목록","active":true}]}"#;

#[tokio::test]
async fn state_and_control_go_to_the_control_socket() {
    let fake = Fake::start(StatusCode::OK, STATE).await;
    let run = fake.run(&["state"]).await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "control    human, held by 김철수 since 2026-12-04 05:03:10 UTC\n\
         browser    running\n\
         tabs       t1 (active) \"목록\" · http://127.0.0.1:18080/\n"
    );
    let seen = fake.only();
    assert_eq!(
        (seen.listener, seen.method.as_str(), seen.path.as_str()),
        ("control", "GET", "/v1/state")
    );

    let fake = Fake::start(StatusCode::OK, STATE).await;
    for args in [
        &["control", "take", "--by", "김철수", "--live-token", "3"][..],
        &["control", "release", "--note", "로그인했어요"],
        &["control", "pause"],
        &["--json", "control", "resume", "--by", "운영자"],
    ] {
        let run = fake.run(args).await;
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
        assert!(
            run.stdout.starts_with('{') == args.contains(&"--json"),
            "{}",
            run.stdout
        );
    }
    let seen: Vec<_> = fake
        .seen()
        .into_iter()
        .map(|seen| (seen.listener, seen.path, seen.body))
        .collect();
    assert_eq!(
        seen,
        [
            (
                "control",
                "/v1/control/take".to_owned(),
                json!({"by": "김철수", "live_token": 3})
            ),
            (
                "control",
                "/v1/control/release".to_owned(),
                json!({"note": "로그인했어요"})
            ),
            ("control", "/v1/control/pause".to_owned(), json!({})),
            (
                "control",
                "/v1/control/resume".to_owned(),
                json!({"by": "운영자"})
            ),
        ]
    );
}

#[tokio::test]
async fn a_transition_the_state_does_not_allow_exits_1() {
    let body = json!({"ok": false, "error": {"code": "wrong_state",
        "message": "nobody has the browser to hand it back (the state is agent)"}})
    .to_string();
    let fake = Fake::start(StatusCode::CONFLICT, &body).await;
    let run = fake.run(&["control", "release"]).await;
    assert_eq!((run.code, run.stdout.as_str()), (1, ""));
    assert!(
        run.stderr.contains("wrong_state: nobody has the browser"),
        "{}",
        run.stderr
    );
    for args in [
        &["control", "take", "--note", "x"][..],
        &["control", "release", "--live-token", "3"],
        &["control", "grab"],
    ] {
        let run = fake.run(args).await;
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
    }
    assert_eq!(fake.seen().len(), 1, "bad flags call nothing");
}

const LIVE_TOKEN: &str = "nbl_0123456789abcdef0123456789abcdef";

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path)
        .expect("the file is there")
        .permissions()
        .mode()
        & 0o777
}

#[tokio::test]
async fn a_live_token_goes_to_stdout_alone_or_to_a_private_file() {
    let body = json!({"token": LIVE_TOKEN, "id": 3, "role": "controller", "label": "김철수",
        "expires_at_ms": 1_796_360_590_250_u64})
    .to_string();
    let fake = Fake::start(StatusCode::OK, &body).await;
    let run = fake
        .run(&[
            "live-token",
            "controller",
            "--label",
            "김철수",
            "--ttl",
            "60",
        ])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stdout, format!("{LIVE_TOKEN}\n"));
    assert_eq!(
        run.stderr,
        "live token 3 · controller · \"김철수\" · opens connections until 2026-12-04 05:03:10 \
         UTC\n"
    );
    let seen = fake.only();
    assert_eq!(
        (seen.listener, seen.path.as_str(), seen.body),
        (
            "control",
            "/v1/live-tokens",
            json!({"role": "controller", "label": "김철수", "ttl_s": 60})
        )
    );

    let out = fake.dir.join("live.token");
    let out_arg = out.to_str().unwrap();
    let run = fake
        .run(&["live-token", "viewer", "--label", "a", "--out", out_arg])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        format!("{LIVE_TOKEN}\n")
    );
    assert_eq!(mode(&out), 0o600);
    assert!(!run.stdout.contains(LIVE_TOKEN) && !run.stderr.contains(LIVE_TOKEN));
    assert!(
        run.stdout
            .ends_with(&format!("the token is in {out_arg}\n")),
        "{}",
        run.stdout
    );

    // The file is never overwritten, and the daemon is not asked when it cannot be written.
    let calls = fake.seen().len();
    let run = fake
        .run(&["live-token", "viewer", "--label", "a", "--out", out_arg])
        .await;
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert_eq!(fake.seen().len(), calls);

    let json_out = fake.dir.join("json.token");
    let run = fake
        .run(&[
            "--json",
            "live-token",
            "viewer",
            "--label",
            "a",
            "--out",
            json_out.to_str().unwrap(),
        ])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    let printed: Value = serde_json::from_str(&run.stdout).unwrap();
    assert_eq!(printed["id"], 3);
    assert!(printed.get("token").is_none(), "{printed}");
}

#[tokio::test]
async fn approve_binds_the_token_and_act_takes_it_from_a_file() {
    let token = "nbt_".to_owned() + &"ab".repeat(32);
    let body = json!({"token": token, "expires_at_ms": 1_796_360_590_250_u64}).to_string();
    let fake = Fake::start(StatusCode::OK, &body).await;
    let out = fake.dir.join("approval");
    let run = fake
        .run(&[
            "approve",
            "a3",
            "--by",
            "김철수",
            "--call-id",
            "pay-2",
            "--step",
            "2",
            "--out",
            out.to_str().unwrap(),
        ])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        format!(
            "approval a3 by \"김철수\" for step 2 of pay-2 · the token opens one step once, until \
             2026-12-04 05:03:10 UTC · the token is in {}\n",
            out.display()
        )
    );
    assert_eq!(mode(&out), 0o600);
    assert!(!run.stdout.contains(&token));
    assert_eq!(
        fake.only().body,
        json!({"approval_id": "a3", "approved_by": "김철수", "call_id": "pay-2", "step": 2})
    );

    let fake = Fake::start(StatusCode::OK, &tool_reply(true, "ok\n")).await;
    let run = fake
        .run(&[
            "act",
            "--approval-file",
            out.to_str().unwrap(),
            "--call-id",
            "pay-2",
            "click",
            "e9",
        ])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        fake.only().body["arguments"],
        json!({"steps": [{"do": "click", "ref": "e9"}], "approval": token})
    );
    for args in [
        &["act", "--approval", "x", "--approval-file", "y", "back"][..],
        &["approve", "a3", "--by", "x", "--step", "2"],
        &["approve", "a3", "--by", "x", "--call-id", "c"],
    ] {
        let run = fake.run(args).await;
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
    }
}

#[tokio::test]
async fn an_approval_that_is_not_there_exits_1_and_leaves_no_file() {
    let body = json!({"ok": false, "error": {"code": "invalid_argument",
        "message": "approval a3 is unknown, expired or used"}})
    .to_string();
    let fake = Fake::start(StatusCode::NOT_FOUND, &body).await;
    let out = fake.dir.join("approval");
    let run = fake
        .run(&[
            "approve",
            "a3",
            "--by",
            "김철수",
            "--out",
            out.to_str().unwrap(),
        ])
        .await;
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(
        run.stderr.contains("unknown, expired or used"),
        "{}",
        run.stderr
    );
    assert!(!out.exists(), "the file of a refused approval is removed");
    // A 404 that is not the daemon's own error is an older daemon without the route.
    let fake = Fake::start(StatusCode::NOT_FOUND, "").await;
    let run = fake.run(&["state"]).await;
    assert_eq!(run.code, 3, "{}", run.stderr);
}

#[tokio::test]
async fn preflight_sends_the_act_and_prints_one_line_per_step() {
    let body = json!({"steps": [{"step": 1, "origin": "http://127.0.0.1:18080",
        "url": "http://127.0.0.1:18080/guard/shop/checkout.html", "title": "주문/결제",
        "target": {"role": "button", "name": "결제하기"}, "category": "payment",
        "approval_id": "a77", "verdict": "approval_required"}]})
    .to_string();
    let fake = Fake::start(StatusCode::OK, &body).await;
    let run = fake
        .run(&[
            "preflight",
            "--call-id",
            "pay-1",
            "--tab",
            "t2",
            "click",
            "e9",
        ])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "1 approval_required a77 · payment · button \"결제하기\" · page \"주문/결제\" · \
         http://127.0.0.1:18080\n"
    );
    let seen = fake.only();
    assert_eq!(
        (seen.listener, seen.path.as_str(), seen.body),
        (
            "control",
            "/v1/preflight",
            json!({"call_id": "pay-1",
                "arguments": {"steps": [{"do": "click", "ref": "e9"}], "tab": "t2"}})
        )
    );
}

fn stream(events: &[Value]) -> Route {
    let mut body = String::from(": subscribed\n\n");
    for event in events {
        let name = event["type"].as_str().expect("a type");
        body.push_str("event: ");
        body.push_str(name);
        body.push_str("\ndata: ");
        body.push_str(&event.to_string());
        body.push_str("\n\n: alive\n\n");
    }
    Route {
        status: StatusCode::OK,
        content_type: "text/event-stream",
        body: body.into_bytes(),
    }
}

#[tokio::test]
async fn events_print_a_line_each_and_stop_where_asked() {
    let events = [
        json!({"type": "help_requested", "reason": "sign_in", "message": "로그인해 주세요",
            "at_ms": 1_796_360_590_250_u64}),
        json!({"type": "control_changed", "from": "help_requested", "to": "human",
            "by": "김철수", "reason": "take", "at_ms": 1_796_360_591_250_u64}),
        json!({"type": "control_changed", "from": "human", "to": "agent",
            "by": "김철수", "reason": "release", "at_ms": 1_796_360_592_250_u64}),
    ];
    let routes = HashMap::from([("/v1/events".to_owned(), stream(&events))]);
    let fake = Fake::with_routes(StatusCode::OK, "{}", routes).await;
    let run = fake.run(&["events", "--count", "2"]).await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "05:03:10 help_requested sign_in: \"로그인해 주세요\"\n\
         05:03:11 control_changed help_requested -> human by 김철수 (take)\n"
    );
    assert!(run.stderr.contains("subscribed"), "{}", run.stderr);
    assert_eq!(fake.seen()[0].listener, "control");

    let run = fake
        .run(&["--json", "events", "--until", "control_changed"])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    let lines: Vec<Value> = run
        .stdout
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines, events[..2]);

    // The fake's stream ends after three events: the daemon is gone.
    let run = fake.run(&["events"]).await;
    assert_eq!(run.code, 3, "{}", run.stderr);
    assert_eq!(run.stdout.lines().count(), 3);
}

#[tokio::test]
async fn events_give_up_at_the_timeout_with_exit_1() {
    let path = std::env::temp_dir().join(format!("nb-cli-events-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let socket = UnixListener::bind(&path).expect("a socket");
    // A stream that opens and then says nothing more: a daemon with no events.
    tokio::spawn(async move {
        let (mut stream, _) = socket.accept().await.expect("a client");
        let mut request = [0; 1024];
        let _ = tokio::io::AsyncReadExt::read(&mut stream, &mut request).await;
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\
                  transfer-encoding: chunked\r\n\r\nE\r\n: subscribed\n\n\r\n",
            )
            .await
            .expect("the head");
        std::future::pending::<()>().await;
    });
    let mut command = command(&std::env::temp_dir(), &["events", "--timeout", "1"]);
    command.env("BUDEUL_BROWSER_SOCKET", &path);
    let started = std::time::Instant::now();
    let run = Run::of(command).await;
    let _ = std::fs::remove_file(&path);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(run.stderr.contains("subscribed"), "{}", run.stderr);
    assert!(run.stderr.contains("--timeout"), "{}", run.stderr);
}

#[tokio::test]
async fn trace_prints_the_record_and_saves_the_pictures_asked_for() {
    let record = json!({"call_id": "cli-1", "caller": "cli", "started_at_ms": 1_796_360_590_250_u64,
        "elapsed_ms": 900, "url_before": "http://127.0.0.1:18080/", "url_after": "http://127.0.0.1:18080/",
        "steps": [{"step": {"do": "back"}, "status": "ok"}], "screenshots": ["before.jpg"]});
    let jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 1, 2, 3];
    let routes = HashMap::from([
        (
            "/v1/trace/cli-1".to_owned(),
            Route {
                status: StatusCode::OK,
                content_type: "application/json",
                body: record.to_string().into_bytes(),
            },
        ),
        (
            "/v1/trace/cli-1/before.jpg".to_owned(),
            Route {
                status: StatusCode::OK,
                content_type: "image/jpeg",
                body: jpeg.clone(),
            },
        ),
    ]);
    let fake = Fake::with_routes(StatusCode::NOT_FOUND, "", routes).await;
    let before = fake.dir.join("before.jpg");
    let run = fake
        .run(&["trace", "cli-1", "--before", before.to_str().unwrap()])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout.starts_with("[trace] act cli-1 by cli"),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("\n1 back ok\n"), "{}", run.stdout);
    assert_eq!(std::fs::read(&before).unwrap(), jpeg);
    assert_eq!(mode(&before), 0o600);

    let after = fake.dir.join("after.jpg");
    let run = fake
        .run(&["trace", "cli-1", "--after", after.to_str().unwrap()])
        .await;
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(run.stderr.contains("has no after.jpg"), "{}", run.stderr);
    assert!(!after.exists());
    let run = fake.run(&["trace", "not an id"]).await;
    assert_eq!(run.code, 2, "{}", run.stderr);
}

#[tokio::test]
async fn screenshot_writes_the_picture_to_a_new_file() {
    let jpeg = vec![0xff, 0xd8, 0xff, 0xdb, 9, 9];
    let routes = HashMap::from([(
        "/v1/screenshot".to_owned(),
        Route {
            status: StatusCode::OK,
            content_type: "image/jpeg",
            body: jpeg.clone(),
        },
    )]);
    let fake = Fake::with_routes(StatusCode::NOT_FOUND, "", routes).await;
    let out = fake.dir.join("page.jpg");
    let run = fake
        .run(&["screenshot", "--tab", "t2", "--out", out.to_str().unwrap()])
        .await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(std::fs::read(&out).unwrap(), jpeg);
    let seen = fake.only();
    assert_eq!(
        (seen.listener, seen.path.as_str(), seen.query.as_deref()),
        ("control", "/v1/screenshot", Some("tab=t2"))
    );
    let mut command = fake.command(&["--color", "always", "screenshot", "--out", "-"]);
    command.stdout(Stdio::piped());
    let output = command.output().await.unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, jpeg);
    let run = fake
        .run(&["screenshot", "--tab", "tab two", "--out", "-"])
        .await;
    assert_eq!(run.code, 2, "{}", run.stderr);
}

#[tokio::test]
async fn live_token_revoke_deletes_it_and_prints_the_state() {
    let fake = Fake::start(StatusCode::OK, STATE).await;
    let run = fake.run(&["live-token", "revoke", "7"]).await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "revoked live token 7\n\
         control    human, held by 김철수 since 2026-12-04 05:03:10 UTC\n\
         browser    running\n\
         tabs       t1 (active) \"목록\" · http://127.0.0.1:18080/\n"
    );
    let seen = fake.only();
    assert_eq!(
        (seen.listener, seen.method.as_str(), seen.path.as_str()),
        ("control", "DELETE", "/v1/live-tokens/7")
    );
    for args in [
        &["live-token", "revoke"][..],
        &["live-token", "revoke", "7", "--label", "김철수"],
        &["live-token", "revoke", "7", "--ttl", "60"],
        &["live-token", "revoke", "seven"],
        &["live-token", "viewer", "7", "--label", "김철수"],
        &["live-token", "viewer"],
    ] {
        let run = fake.run(args).await;
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
        assert_eq!(run.stdout, "", "{args:?}");
    }
    assert_eq!(fake.seen().len(), 1, "bad flags call nothing");

    let body = json!({"ok": false, "error": {"code": "invalid_argument",
        "message": "no live token 9 is held"}})
    .to_string();
    let fake = Fake::start(StatusCode::NOT_FOUND, &body).await;
    let run = fake.run(&["live-token", "revoke", "9"]).await;
    assert_eq!((run.code, run.stdout.as_str()), (1, ""), "{}", run.stderr);
    assert!(run.stderr.contains("no live token 9"), "{}", run.stderr);
}

#[tokio::test]
async fn approvals_lists_what_waits_one_line_each() {
    let waiting = json!({"approvals": [
        {"facts": {"step": 1, "origin": "http://127.0.0.1:18080",
            "url": "http://127.0.0.1:18080/guard/shop/checkout.html", "title": "주문/결제",
            "target": {"role": "button", "name": "결제하기"}, "category": "payment",
            "approval_id": "a3", "reason": "\"결제하기\" in the target's name"},
         "asked_at_ms": 1_796_360_590_250_u64, "expires_at_ms": 1_796_360_890_250_u64,
         "approved": false},
        {"facts": {"step": 2, "origin": "http://127.0.0.1:18080",
            "url": "http://127.0.0.1:18080/guard/account/settings/profile.html", "title": "계정 설정",
            "target": {"role": "button", "name": "계정 삭제\u{202e}"}, "category": "destructive",
            "approval_id": "a4"},
         "asked_at_ms": 1_796_360_591_000_u64, "expires_at_ms": 1_796_360_891_000_u64,
         "approved": true}
    ]})
    .to_string();
    let fake = Fake::start(StatusCode::OK, &waiting).await;
    let run = fake.run(&["approvals"]).await;
    assert_eq!(run.code, 0, "{}", run.stderr);
    let lines: Vec<_> = run.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}", run.stdout);
    assert!(
        lines[0].starts_with(
            "a3 waiting · asked 2026-12-04 05:03:10 UTC · waits until 2026-12-04 05:08:10 UTC · \
             payment · button \"결제하기\""
        ),
        "{}",
        run.stdout
    );
    assert!(
        lines[1].starts_with("a4 approved, token not used yet · "),
        "{}",
        run.stdout
    );
    assert!(
        !run.stdout.contains('\u{202e}'),
        "a page's bidirectional mark reached the terminal: {}",
        run.stdout
    );
    let seen = fake.only();
    assert_eq!(
        (seen.listener, seen.method.as_str(), seen.path.as_str()),
        ("control", "GET", "/v1/approvals")
    );
    let fake = Fake::start(StatusCode::OK, r#"{"approvals": []}"#).await;
    let run = fake.run(&["approvals"]).await;
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "no approval waits\n"),
        "{}",
        run.stderr
    );
}

#[test]
fn an_explicit_invalid_desktop_home_does_not_target_the_server() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_budeul-browser"))
        .env_clear()
        .env("BUDEUL_BROWSER_DESKTOP_HOME", "relative")
        .arg("snapshot")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("absolute desktop data directory"));
}

#[tokio::test]
async fn highlighting_keeps_page_text_and_json_separate() {
    let text = "[browser] tab t1\n[view] viewport\n- button \"목록 [ref=e10]\" [ref=e21]\n- text \"한글\"\n";
    let body = tool_reply(true, text);
    let fake = Fake::start(StatusCode::OK, &body).await;
    let plain = fake.run(&["snapshot", "--color", "never"]).await;
    assert_eq!(plain.stdout, text);
    let styled = fake.run(&["--color=always", "snapshot"]).await;
    assert_eq!(styled.code, 0);
    assert!(styled.stdout.starts_with("\x1b["));
    assert!(styled.stdout.contains("목록 [ref=e10]"));
    assert!(styled.stdout.contains("[ref=e21]\x1b[0m"));
    assert_eq!(styled.stderr, "");
    for args in [
        ["--json", "snapshot", "--color=always"],
        ["--color=always", "--json", "snapshot"],
    ] {
        let json = fake.run(&args).await;
        assert_eq!(json.stdout, format!("{body}\n"));
    }

    let stale = Fake::start(
        StatusCode::OK,
        &tool_reply(false, "[act] stopped\n\x1b[2J\u{202e}"),
    )
    .await;
    let error = stale
        .run(&["--color", "always", "act", "click", "e9"])
        .await;
    assert_eq!(error.code, 1);
    assert!(error.stdout.contains("[act]"));
    assert!(!error.stdout.contains("\x1b[2J") && !error.stdout.contains('\u{202e}'));
}

#[tokio::test]
async fn color_does_not_change_control_data_or_secrets() {
    let fake = Fake::start(StatusCode::OK, STATE).await;
    let state = fake.run(&["state", "--color=always"]).await;
    assert_eq!(state.code, 0);
    assert!(state.stdout.contains("\x1b[") && state.stdout.contains("t1 (active)"));
    assert!(state.stdout.contains("김철수") && state.stdout.contains("목록"));
    let json = fake.run(&["state", "--color=always", "--json"]).await;
    assert_eq!(json.stdout, format!("{STATE}\n"));

    let body = json!({"token":LIVE_TOKEN, "id":3, "role":"viewer", "label":"review",
        "expires_at_ms":1_796_360_590_250_u64})
    .to_string();
    let token = Fake::start(StatusCode::OK, &body).await;
    let run = token
        .run(&[
            "--color",
            "always",
            "live-token",
            "viewer",
            "--label",
            "review",
        ])
        .await;
    assert_eq!((run.code, run.stdout), (0, format!("{LIVE_TOKEN}\n")));
    assert!(!run.stderr.contains(LIVE_TOKEN));
}
#[tokio::test]
async fn plugin_tools_reads_only_the_assigned_agent_catalog() {
    let spec = json!({"name":"demo_search","description":"Search the catalog","inputSchema":{"type":"object","properties":{"query":{"type":"string"}}}});
    let fake = Fake::start(
        StatusCode::OK,
        &json!({"public":false,"tools":[spec]}).to_string(),
    )
    .await;
    let listing = fake.run(&["plugin", "tools"]).await;
    assert_eq!(listing.code, 0);
    assert!(listing.stdout.contains("demo_search") && !listing.stdout.contains("inputSchema"));
    let schema = fake.run(&["plugin", "tools", "demo_search"]).await;
    assert_eq!(
        serde_json::from_str::<Value>(&schema.stdout).expect("schema"),
        spec["inputSchema"]
    );
    let whole = fake
        .run(&["--json", "plugin", "tools", "demo_search"])
        .await;
    assert_eq!(
        serde_json::from_str::<Value>(&whole.stdout).expect("spec"),
        spec
    );
    let absent = fake.run(&["plugin", "tools", "other_get"]).await;
    assert_eq!(absent.code, 1);
    assert_eq!(absent.stdout, "");
    let calls = fake.seen();
    assert_eq!(calls.len(), 4);
    assert!(
        calls
            .iter()
            .all(|c| c.listener == "agent" && c.method == "GET" && c.path == "/v1/tools/_catalog")
    );
    let basic = Fake::start(StatusCode::OK, "null").await;
    let empty = basic.run(&["--json", "plugin", "tools"]).await;
    assert_eq!(
        serde_json::from_str::<Value>(&empty.stdout).expect("empty"),
        json!({"tools":[]})
    );
}
