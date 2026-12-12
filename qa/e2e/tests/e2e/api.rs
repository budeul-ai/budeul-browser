//! The daemon's own rules, with any page as a backdrop: the call journal, schema errors, the URL
//! rule, scopes and tokens, cancellation, downloads.
//!
//! The cancellation cases use guard/search.html's 더보기 (5 more items per click) after a `wait`: a
//! call that was really stopped never clicks.

use std::time::{Duration, Instant};

use hyper::StatusCode;
use nb_api::control::{CancelResponse, DaemonEvent, GuardCategory};
use nb_api::info::InfoResponse;
use nb_api::tools::{ActData, PageEvent, StepStatus};
use nb_api::{ErrorCode, ToolName};
use nb_cli::client::{Answer, Endpoint, Token};
use nb_cli::reply::new_call_id;
use nb_e2e::events::Events;
use nb_e2e::{Reply, Session, a, env};
use serde_json::{Value, json};

fn body(answer: &Answer) -> Value {
    serde_json::from_slice(&answer.body).unwrap_or_else(|error| {
        panic!(
            "not JSON ({error}): {}",
            String::from_utf8_lossy(&answer.body)
        )
    })
}

fn refused(answer: &Answer, status: StatusCode, code: &str) {
    let body = body(answer);
    assert_eq!(answer.status, status, "{body}");
    assert_eq!(body["ok"], false, "{body}");
    assert_eq!(body["error"]["code"], code, "{body}");
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_same_call_id_answers_from_the_journal_without_acting_again() {
    let s = Session::open("/guard/search.html").await;
    let more = s.ref_of("button", "더보기").await;
    let call_id = new_call_id("e2e-journal").unwrap();
    let arguments = json!({"steps": [{"do": "click", "ref": more}], "observe": "none"});
    let first: Reply<ActData> = s
        .call_as(call_id.clone(), ToolName::Act, arguments.clone())
        .await;
    let again: Reply<ActData> = s.call_as(call_id.clone(), ToolName::Act, arguments).await;
    assert!(first.is_ok(), "{}", first.text());
    assert_eq!(first.raw, again.raw);
    s.sees("추천 상품 10개 표시 중").await;
    s.lacks("추천 상품 15개 표시 중").await;

    // Other arguments under the same id: refused (HTTP 200, `call_conflict` with its next
    // step in the text), nothing done.
    s.call_as::<ActData>(
        call_id,
        ToolName::Act,
        json!({"steps": [{"do": "click", "ref": more}]}),
    )
    .await
    .failed(ErrorCode::CallConflict);
    s.lacks("추천 상품 15개 표시 중").await;
}

/// `act` arguments that click 더보기 after waiting `ms`.
fn click_later(more: nb_api::Ref, ms: u64) -> Value {
    json!({"steps": [{"do": "wait", "ms": ms}, {"do": "click", "ref": more}], "observe": "none"})
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_same_call_id_while_the_first_call_runs_waits_for_its_result() {
    let s = Session::open("/guard/search.html").await;
    let more = s.ref_of("button", "더보기").await;
    let call_id = new_call_id("e2e-journal").unwrap();
    let arguments = click_later(more, 2_000);
    let first = s.call_as::<ActData>(call_id.clone(), ToolName::Act, arguments.clone());
    let again = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        s.call_as::<ActData>(call_id.clone(), ToolName::Act, arguments.clone())
            .await
    };
    let (first, again) = tokio::join!(first, again);
    assert!(first.is_ok(), "{}", first.text());
    assert_eq!(first.raw, again.raw);
    s.sees("추천 상품 10개 표시 중").await;
    s.lacks("추천 상품 15개 표시 중").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn closing_the_connection_cancels_the_call() {
    let s = Session::open("/guard/search.html").await;
    let more = s.ref_of("button", "더보기").await;
    let call = s.send(
        new_call_id("e2e-hang-up").unwrap(),
        ToolName::Act,
        click_later(more, 3_000),
    );
    // Dropping the call at the time limit closes its connection.
    assert!(
        tokio::time::timeout(Duration::from_secs(1), call)
            .await
            .is_err(),
        "the call ended before its 3 s wait"
    );
    tokio::time::sleep(Duration::from_secs(3)).await;
    s.lacks("추천 상품 10개 표시 중").await;
    // Left to run, the same steps click.
    s.run(json!([{"do": "wait", "ms": 500}, {"do": "click", "ref": more}]))
        .await;
    s.sees("추천 상품 10개 표시 중").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_call_running_when_chromium_dies_ends_with_browser_restarted() {
    let path = "/index.html?restore=interrupted-call";
    let s = Session::open(path).await;
    let url = a(path);
    // Chromium writes its session asynchronously. Establish that this tab has been saved
    // before killing the browser; otherwise even a healthy restart may restore about:blank.
    let saved = crate::exec(
        None,
        &["python3", "-c", include_str!("probes/saved_tab.py"), &url],
    )
    .await;
    assert!(saved.status.success(), "{saved:?}");
    let info = env().control.get("/v1/info").await.unwrap();
    let info: InfoResponse = serde_json::from_slice(&info.body).unwrap();
    let pid = info.browser.pid.expect("the browser's pid").to_string();
    let mut events = Events::subscribe().await;
    let call = s.steps(json!([{"do": "wait", "ms": 5_000}]));
    let kill = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        // As the daemon's user, which runs Chromium.
        let killed = crate::exec(None, &["kill", "-KILL", &pid]).await;
        assert!(killed.status.success(), "{killed:?}");
    };
    let (reply, ()) = tokio::join!(call, kill);
    reply.failed(ErrorCode::BrowserRestarted);
    // Subscribers hear it too.
    let (restarted, _) = events
        .wait_for("browser_restarted", Duration::from_secs(30), |event| {
            matches!(event, DaemonEvent::BrowserRestarted { .. })
        })
        .await;
    let DaemonEvent::BrowserRestarted { restarts, .. } = restarted else {
        unreachable!()
    };
    assert!(restarts > info.browser.restarts, "{restarts}");
    // The browser the daemon started again restored the tab, and the daemon attached to it.
    nb_e2e::control::restored(&url).await;
    drop(s);
    // The browser the daemon started again takes the next session.
    let s = Session::open("/index.html").await;
    s.sees("budeul-browser fixture 사이트").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn arguments_outside_the_schema_are_refused_with_400() {
    let s = Session::open("/index.html").await;
    let back = json!({"do": "back"});
    for arguments in [
        json!({"steps": []}),
        json!({"steps": vec![back; 21]}),
        json!({"steps": [{"do": "fly"}]}),
        json!({"steps": [{"do": "back"}], "until": {"text": "a", "url": "b"}}),
        json!({"steps": [{"do": "back"}], "max_chars": 10}),
    ] {
        let answer = s
            .send(new_call_id("e2e").unwrap(), ToolName::Act, arguments)
            .await;
        refused(&answer, StatusCode::BAD_REQUEST, "invalid_argument");
    }
    let answer = s
        .send(new_call_id("e2e").unwrap(), ToolName::Find, json!({}))
        .await;
    refused(&answer, StatusCode::BAD_REQUEST, "invalid_argument");
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn urls_other_than_http_and_https_are_blocked() {
    let s = Session::open("/index.html").await;
    for url in [
        "file:///etc/passwd",
        "chrome://settings",
        "javascript:alert(1)",
        "data:text/html,hi",
    ] {
        s.steps(json!([{"do": "goto", "url": url}]))
            .await
            .failed(ErrorCode::BlockedUrl);
        s.steps(json!([{"do": "tab", "op": "new", "url": url}]))
            .await
            .failed(ErrorCode::BlockedUrl);
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn private_link_local_and_unspecified_addresses_are_blocked_whatever_the_settings() {
    let s = Session::open("/index.html").await;
    for url in [
        // host.containers.internal under podman machine, which reaches the Mac's loopback; then
        // the same address as one number, in hex and in octal.
        "http://192.168.127.254/",
        "http://3232268286/",
        "http://0xc0a87ffe/",
        "http://0300.0250.0177.0376/",
        "http://10.0.0.1/",
        "http://172.16.0.1/",
        "http://169.254.169.254/latest/meta-data/",
        "http://100.64.0.1/",
        "http://0.0.0.0:18080/",
        "http://[::]:18080/",
        "http://[fc00::1]/",
        "http://[fe80::1]/",
        "http://[::ffff:192.168.127.254]/",
    ] {
        s.steps(json!([{"do": "goto", "url": url}]))
            .await
            .failed(ErrorCode::BlockedUrl);
        s.steps(json!([{"do": "tab", "op": "new", "url": url}]))
            .await
            .failed(ErrorCode::BlockedUrl);
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_agent_token_reaches_the_tools_only() {
    let env = env();
    let snapshot = || {
        json!({"call_id": new_call_id("e2e").unwrap(), "arguments": {}})
            .to_string()
            .into_bytes()
    };
    refused(
        &env.agent.get("/v1/info").await.unwrap(),
        StatusCode::FORBIDDEN,
        "forbidden",
    );
    refused(
        &env.agent.post("/v1/cancel", b"{}".to_vec()).await.unwrap(),
        StatusCode::FORBIDDEN,
        "forbidden",
    );
    assert_eq!(
        env.control.get("/v1/info").await.unwrap().status,
        StatusCode::OK
    );

    let wrong = Endpoint::tcp(&env.address, Some(Token::new(&"0".repeat(64)))).unwrap();
    for endpoint in [&env.anonymous, &wrong] {
        let answer = endpoint
            .post("/v1/tools/snapshot", snapshot())
            .await
            .unwrap();
        refused(&answer, StatusCode::UNAUTHORIZED, "unauthorized");
        refused(
            &endpoint.get("/v1/info").await.unwrap(),
            StatusCode::UNAUTHORIZED,
            "unauthorized",
        );
    }
    for path in ["/healthz", "/readyz"] {
        let answer = env.anonymous.get(path).await.unwrap();
        assert_eq!(answer.status, StatusCode::OK, "{path}: {}", body(&answer));
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn cancel_stops_a_call_while_it_waits() {
    let s = Session::open("/index.html").await;
    let call_id = new_call_id("e2e-cancel").unwrap();
    let started = Instant::now();
    let call = s.call_as::<ActData>(
        call_id.clone(),
        ToolName::Act,
        json!({"steps": [
            {"do": "goto", "url": a("/slow?ms=8000")},
            {"do": "fill", "ref": "e1", "text": "보내지 않은 글"},
        ]}),
    );
    let cancel = async {
        // Into the goto's wait: a call cancelled before its first step runs nothing at all.
        tokio::time::sleep(Duration::from_secs(1)).await;
        let request = json!({"call_id": call_id}).to_string().into_bytes();
        for _ in 0..100 {
            let answer = env()
                .control
                .post("/v1/cancel", request.clone())
                .await
                .unwrap();
            assert_eq!(answer.status, StatusCode::OK, "{}", body(&answer));
            let cancelled: CancelResponse = serde_json::from_slice(&answer.body).unwrap();
            if cancelled.cancelled.contains(&call_id) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    };
    let (reply, cancelled) = tokio::join!(call, cancel);
    assert!(cancelled, "the call never showed up as running");
    reply.failed(ErrorCode::Cancelled);
    // The step under way failed with the cancel; the one after it never began, and what it
    // would have sent is not written back.
    let statuses: Vec<StepStatus> = reply.data().steps.iter().map(|step| step.status).collect();
    assert_eq!(statuses, [StepStatus::Failed, StepStatus::NotRun]);
    assert!(
        reply
            .text()
            .starts_with("[act] stopped at step 1 of 2 · step 2 not run · "),
        "{}",
        reply.text()
    );
    assert!(
        !reply.raw.to_string().contains("보내지 않은 글"),
        "{:#}",
        reply.raw
    );
    let took = started.elapsed();
    assert!(
        took < Duration::from_secs(7),
        "{took:?}: a cancel should stop the wait, not the 8 s response"
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_download_is_an_event_not_a_navigation() {
    let s = Session::open("/forms/files.html").await;
    // Downloading is file_transfer: a person approves it first.
    let link = s.ref_of("link", "주문내역 내려받기 (CSV)").await;
    let (done, asked) = s
        .run_approved(json!([{"do": "click", "ref": link}]), "e2e")
        .await;
    assert_eq!(asked.facts.category, Some(GuardCategory::FileTransfer));
    assert!(
        done.events.iter().any(
            |event| matches!(event, PageEvent::Download { file } if file.ends_with("orders.csv"))
        ),
        "{done:#?}"
    );
    assert_eq!(crate::page(&done).url, a("/forms/files.html"));
    s.sees("내려받기를 시작했습니다").await;
}
