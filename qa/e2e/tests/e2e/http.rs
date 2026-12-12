//! The daemon's HTTP layer, with no page in it: every refusal is a JSON error body, on TCP and
//! on the agent socket, and clients that send half a request neither keep others out nor keep
//! their connection past the limits (10 s for a head or a body, 1 MiB of body, 64
//! connections with the oldest idle one closed to make room). The agent has 16 calls in flight
//! on TCP; the 17th is refused with `busy` and `Retry-After: 1` while `/healthz` and the
//! control scope still answer.

use std::time::{Duration, Instant};

use hyper::StatusCode;
use nb_api::ErrorResponse;
use nb_cli::client::Answer;
use nb_e2e::env;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::{AGENT_USER, exec};

/// The largest request body the daemon reads.
const MAX_BODY: usize = 1024 * 1024;

/// The python script that sends the agent-socket requests (probes/http.py).
pub(crate) const HTTP_PROBE: &str = include_str!("probes/http.py");

/// Checks that `body` is an `ErrorResponse` with `ok: false` and `code`.
fn error_body(what: &str, body: &[u8], code: &str) {
    let text = String::from_utf8_lossy(body);
    let response: ErrorResponse = serde_json::from_slice(body)
        .unwrap_or_else(|error| panic!("{what}: not an error body ({error}): {text}"));
    assert!(!response.ok, "{what}: {text}");
    assert_eq!(response.error.code.as_str(), code, "{what}: {text}");
    assert!(!response.error.message.is_empty(), "{what}: {text}");
}

fn refused(what: &str, answer: &Answer, status: StatusCode, code: &str) {
    assert_eq!(
        answer.status,
        status,
        "{what}: {}",
        String::from_utf8_lossy(&answer.body)
    );
    error_body(what, &answer.body, code);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn every_refusal_is_a_json_error_body_on_tcp_and_on_the_agent_socket() {
    let env = env();
    let get = |endpoint: &'static nb_cli::client::Endpoint, path: &'static str| async move {
        endpoint
            .get(path)
            .await
            .unwrap_or_else(|error| panic!("GET {path}: {error}"))
    };
    let post = |endpoint: &'static nb_cli::client::Endpoint, path: &'static str, body: Vec<u8>| async move {
        endpoint
            .post(path, body)
            .await
            .unwrap_or_else(|error| panic!("POST {path}: {error}"))
    };
    refused(
        "control GET /v1/nowhere",
        &get(&env.control, "/v1/nowhere").await,
        StatusCode::NOT_FOUND,
        "invalid_argument",
    );
    refused(
        "agent GET /v1/tools/act",
        &get(&env.agent, "/v1/tools/act").await,
        StatusCode::METHOD_NOT_ALLOWED,
        "invalid_argument",
    );
    refused(
        "agent POST /v1/tools/nowhere",
        &post(&env.agent, "/v1/tools/nowhere", b"{}".to_vec()).await,
        StatusCode::NOT_FOUND,
        "invalid_argument",
    );
    refused(
        "agent POST /v1/tools/act, not JSON",
        &post(&env.agent, "/v1/tools/act", b"{".to_vec()).await,
        StatusCode::BAD_REQUEST,
        "invalid_argument",
    );
    // One byte over the limit, every byte of it read by the daemon before it answers, so the
    // answer cannot be lost to a reset of unread data.
    refused(
        "agent POST /v1/tools/act, 1 MiB + 1",
        &post(&env.agent, "/v1/tools/act", vec![b' '; MAX_BODY + 1]).await,
        StatusCode::PAYLOAD_TOO_LARGE,
        "invalid_argument",
    );

    // The same rules on the agent socket, as nobody; the half body takes the 10 s limit. The
    // agent socket serves the tools and nothing of the control plane or the live view.
    let expected = [
        ("request_help", 400, "invalid_argument"),
        ("state", 403, "forbidden"),
        ("take", 403, "forbidden"),
        ("live_tokens", 403, "forbidden"),
        ("approvals", 403, "forbidden"),
        ("events", 403, "forbidden"),
        ("screenshot", 403, "forbidden"),
        ("live", 403, "forbidden"),
        ("live_page", 403, "forbidden"),
        ("no_such_tool", 404, "invalid_argument"),
        ("not_a_tool", 403, "forbidden"),
        ("get_act", 405, "invalid_argument"),
        ("not_json", 400, "invalid_argument"),
        ("too_large", 413, "invalid_argument"),
        ("half_body", 408, "invalid_argument"),
    ];
    let mut args = vec!["python3", "-c", HTTP_PROBE];
    args.extend(expected.iter().map(|(name, ..)| *name));
    let probe = exec(Some(AGENT_USER), &args).await;
    let stdout = String::from_utf8_lossy(&probe.stdout);
    assert!(
        probe.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&probe.stderr)
    );
    let answers: Vec<Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|error| panic!("{error}: {line}")))
        .collect();
    assert_eq!(answers.len(), expected.len(), "{stdout}");
    for ((name, status, code), answer) in expected.iter().zip(&answers) {
        assert_eq!(answer["name"], *name, "{stdout}");
        assert_eq!(answer["status"], *status, "agent.sock {name}: {answer}");
        let body = answer["body"].as_str().unwrap_or_default();
        error_body(&format!("agent.sock {name}"), body.as_bytes(), code);
    }
    let half = answers
        .iter()
        .find(|answer| answer["name"] == "half_body")
        .and_then(|answer| answer["seconds"].as_f64())
        .unwrap_or_default();
    assert!(
        (9.5..13.0).contains(&half),
        "the half body was answered after {half} s, not at the 10 s limit"
    );
}

/// How a connection that sent half a head ended, once the rest of the head was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Closed,
    Served,
    Open,
}

async fn end_of(mut stream: TcpStream) -> End {
    // The rest of the head: a connection still open would now be answered.
    let _ = stream.write_all(b"\r\n").await;
    let mut buffer = [0_u8; 256];
    match tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buffer)).await {
        Ok(Ok(0) | Err(_)) => End::Closed,
        Ok(Ok(_)) => End::Served,
        Err(_) => End::Open,
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn clients_that_send_half_a_head_neither_keep_others_out_nor_stay() {
    let env = env();
    let mut streams = Vec::new();
    for _ in 0..200 {
        let mut stream = TcpStream::connect(&env.address)
            .await
            .unwrap_or_else(|error| panic!("cannot connect to {}: {error}", env.address));
        stream
            .write_all(b"GET /healthz HTTP/1.1\r\nHost: e2e\r\n")
            .await
            .unwrap_or_else(|error| panic!("cannot write half a head: {error}"));
        streams.push(stream);
    }
    let sent = Instant::now();

    let began = Instant::now();
    let health = env
        .anonymous
        .get("/healthz")
        .await
        .unwrap_or_else(|error| panic!("GET /healthz beside 200 half heads: {error}"));
    let took = began.elapsed();
    assert_eq!(health.status, StatusCode::OK);
    assert!(
        took < Duration::from_secs(1),
        "/healthz took {took:?} beside 200 half heads"
    );

    tokio::time::sleep(Duration::from_secs(12).saturating_sub(sent.elapsed())).await;
    let mut ends = Vec::new();
    for stream in streams {
        ends.push(tokio::spawn(end_of(stream)));
    }
    let (mut closed, mut served, mut open) = (0, 0, 0);
    for end in ends {
        match end.await.unwrap_or_else(|error| panic!("{error}")) {
            End::Closed => closed += 1,
            End::Served => served += 1,
            End::Open => open += 1,
        }
    }
    assert_eq!(
        (closed, served, open),
        (200, 0, 0),
        "12 s after half a head: {closed} closed, {served} served, {open} still open"
    );
}

/// The agent token as the token file holds it, for a request written by hand. Never shown.
fn agent_token() -> String {
    let file = std::env::var_os("BUDEUL_BROWSER_E2E_TOKENS")
        .unwrap_or_else(|| panic!("BUDEUL_BROWSER_E2E_TOKENS is not set"));
    let tokens = std::fs::read_to_string(file)
        .unwrap_or_else(|error| panic!("cannot read the token file: {error}"));
    tokens
        .lines()
        .find_map(|line| line.strip_prefix("BUDEUL_BROWSER_AGENT_TOKEN="))
        .unwrap_or_else(|| panic!("the token file has no agent token"))
        .to_owned()
}

/// One agent call written by hand on its own connection: the status, the `Retry-After` header
/// and the body.
async fn agent_call_by_hand(tool: &str, arguments: &Value) -> (u16, Option<String>, String) {
    let call_id = nb_cli::reply::new_call_id("e2e").unwrap_or_else(|error| panic!("{error}"));
    let body = serde_json::json!({"call_id": call_id, "caller": "e2e", "arguments": arguments})
        .to_string();
    let head = format!(
        "POST /v1/tools/{tool} HTTP/1.1\r\nHost: e2e\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\nAuthorization: Bearer ",
        body.len()
    );
    let mut stream = TcpStream::connect(&env().address)
        .await
        .unwrap_or_else(|error| panic!("cannot connect: {error}"));
    let mut request = head.into_bytes();
    request.extend_from_slice(agent_token().as_bytes());
    request.extend_from_slice(b"\r\n\r\n");
    request.extend_from_slice(body.as_bytes());
    stream
        .write_all(&request)
        .await
        .unwrap_or_else(|error| panic!("cannot send {tool}: {error}"));
    let mut answer = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), stream.read_to_end(&mut answer))
        .await
        .unwrap_or_else(|_| panic!("{tool}: no answer within 30 s"))
        .unwrap_or_else(|error| panic!("{tool}: {error}"));
    let answer = String::from_utf8_lossy(&answer).into_owned();
    let (head, body) = answer
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("{tool}: no head in {answer:?}"));
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or_else(|| panic!("{tool}: no status in {head:?}"));
    let retry_after = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("retry-after")
            .then(|| value.trim().to_owned())
    });
    (status, retry_after, body.to_owned())
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_agent_has_16_calls_in_flight_on_tcp_and_the_control_side_still_answers() {
    let s = nb_e2e::Session::open("/index.html").await;
    // One call holds the browser for 3 s; fifteen more wait behind it for their turn. All 16
    // are in flight.
    let mut running = vec![tokio::spawn({
        let arguments = serde_json::json!({"steps": [{"do": "wait", "ms": 3000}]});
        async move { agent_call_by_hand("act", &arguments).await }
    })];
    tokio::time::sleep(Duration::from_millis(300)).await;
    for _ in 0..15 {
        let arguments = serde_json::json!({"mode": "interactive"});
        running.push(tokio::spawn(async move {
            agent_call_by_hand("snapshot", &arguments).await
        }));
    }
    tokio::time::sleep(Duration::from_millis(700)).await;
    let (status, retry_after, body) = agent_call_by_hand("snapshot", &serde_json::json!({})).await;
    assert_eq!(status, 503, "the 17th call: {body}");
    assert_eq!(retry_after.as_deref(), Some("1"), "the 17th call: {body}");
    error_body("the 17th call", body.as_bytes(), "busy");
    let health = env()
        .anonymous
        .get("/healthz")
        .await
        .unwrap_or_else(|error| panic!("GET /healthz: {error}"));
    assert_eq!(
        health.status,
        StatusCode::OK,
        "/healthz beside 16 agent calls"
    );
    let state = env()
        .control
        .get("/v1/state")
        .await
        .unwrap_or_else(|error| panic!("GET /v1/state: {error}"));
    assert_eq!(
        state.status,
        StatusCode::OK,
        "/v1/state beside 16 agent calls"
    );
    for (index, call) in running.into_iter().enumerate() {
        let (status, _, body) = call.await.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(status, 200, "call {}: {body}", index + 1);
        assert!(body.contains("\"ok\":true"), "call {}: {body}", index + 1);
    }
    // The places are free again.
    let (status, _, body) = agent_call_by_hand("snapshot", &serde_json::json!({})).await;
    assert_eq!(status, 200, "after the 16: {body}");
    drop(s);
}
