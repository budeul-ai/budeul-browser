//! outline/replace.html and index.html: the explicit waits, `wait {ms}`, `wait {gone}` and
//! `until {gone}`, a wait that does not hold, and the step and batch limits.

use std::time::Instant;

use hyper::StatusCode;
use nb_api::tools::{ActData, StepStatus};
use nb_api::{ErrorCode, ErrorResponse, ToolName};
use nb_cli::reply::new_call_id;
use nb_e2e::Session;
use serde_json::json;

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn wait_ms_waits_that_long() {
    let s = Session::open("/index.html").await;
    let started = Instant::now();
    let waited = s.run(json!([{"do": "wait", "ms": 1_500}])).await;
    let took = started.elapsed().as_millis();
    assert!(
        (1_500..4_000).contains(&waited.elapsed_ms),
        "{} ms",
        waited.elapsed_ms
    );
    assert!(took >= 1_500, "{took} ms");
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn until_gone_and_wait_gone_hold_once_the_element_goes() {
    let s = Session::open("/outline/replace.html").await;
    let notice = s.ref_of("complementary", "공지").await;
    let close = s.ref_of("button", "공지 닫기").await;
    let closed = s
        .act(json!({"steps": [{"do": "click", "ref": close}], "until": {"gone": notice}}))
        .await;
    assert!(closed.is_ok(), "{}", closed.text());
    s.sees("공지를 닫았습니다").await;
    s.run(json!([{"do": "wait", "gone": notice}])).await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_wait_that_does_not_hold_is_a_timeout_that_says_what_the_page_shows() {
    let s = Session::open("/outline/replace.html").await;
    let share = s.ref_of("button", "공유하기").await;
    let started = Instant::now();
    let waited = s.steps(json!([{"do": "wait", "gone": share}])).await;
    let gone = waited.failed(ErrorCode::Timeout).message.clone();
    let took = started.elapsed().as_millis();
    assert!(
        (9_000..15_000).contains(&took),
        "{took} ms; the step limit is 10 s"
    );
    // The error itself (not the observation after it, which shows the page anyway) names what
    // was waited for, and the page by title and by address.
    assert!(
        gone.contains(&share.to_string()) || gone.contains("공유하기"),
        "{gone}"
    );
    let waited = s
        .steps(json!([{"do": "wait", "text": "어디에도 없는 글"}]))
        .await;
    let absent = waited.failed(ErrorCode::Timeout).message.clone();
    assert!(absent.contains("어디에도 없는 글"), "{absent}");
    let address = nb_e2e::a("/outline/replace.html");
    for message in [&gone, &absent] {
        for part in ["제자리에서 바뀌는 요소", address.as_str()] {
            assert!(message.contains(part), "{part:?} is not in: {message}");
        }
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_batch_stops_at_its_limit() {
    let s = Session::open("/index.html").await;
    let wait = json!({"do": "wait", "ms": 9_000});
    let started = Instant::now();
    let stopped = s.steps(json!([wait, wait, wait, wait])).await;
    stopped.failed(ErrorCode::Timeout);
    let took = started.elapsed().as_millis();
    assert!(
        (29_000..36_000).contains(&took),
        "{took} ms; the batch limit is 30 s unless BUDEUL_BROWSER_BATCH_TIMEOUT says otherwise"
    );
    let data: &ActData = stopped.data();
    let status: Vec<StepStatus> = data.steps.iter().map(|step| step.status).collect();
    assert_eq!(
        status,
        [
            StepStatus::Ok,
            StepStatus::Ok,
            StepStatus::Ok,
            StepStatus::Failed
        ],
        "{}",
        stopped.text()
    );
}

/// `wait.ms` has no fixed maximum in the schema; the daemon refuses a wait longer
/// than its own step limit (10 s here) before anything runs, and a wait of exactly that long
/// runs to its end, since it counts from the step's start.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_wait_as_long_as_a_step_may_take_runs_and_a_longer_one_is_refused() {
    let s = Session::open("/index.html").await;
    let longer = s
        .send(
            new_call_id("e2e").unwrap(),
            ToolName::Act,
            json!({"steps": [{"do": "back"}, {"do": "wait", "ms": 10_001}]}),
        )
        .await;
    let body = String::from_utf8_lossy(&longer.body);
    assert_eq!(longer.status, StatusCode::BAD_REQUEST, "{body}");
    let refused: ErrorResponse = serde_json::from_slice(&longer.body).unwrap();
    assert_eq!(refused.error.code, ErrorCode::InvalidArgument, "{body}");
    assert!(
        refused
            .error
            .message
            .starts_with("step 2: a wait of 10001 ms is longer than a step may take (10 s)"),
        "{body}"
    );

    let started = Instant::now();
    let waited = s.run(json!([{"do": "wait", "ms": 10_000}])).await;
    let took = started.elapsed().as_millis();
    assert!(took >= 10_000, "{took} ms");
    assert!(
        (10_000..12_000).contains(&waited.elapsed_ms),
        "{} ms",
        waited.elapsed_ms
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn until_follows_a_popup_opened_after_the_step_has_settled() {
    let s = Session::open("/nav/controls.html").await;
    let reply = s
        .act(json!({
            "steps": [{"do":"click","role":"button","name":"늦게 열기"}],
            "until":{"text":"자식 창 대기"}
        }))
        .await;
    let data = reply.ok();
    let popup = data.until.as_ref().unwrap().tab.expect("late popup");
    assert_ne!(data.observation.as_ref().unwrap().page.tab, popup);
    s.run(json!([{"do":"tab","op":"close","id":popup}])).await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn named_wait_requires_one_enabled_control_and_does_not_click_it() {
    let s = Session::open("/nav/controls.html").await;
    let open = json!({"do":"click","role":"button","name":"목록 열기"});
    let reply = s
        .act(json!({
            "steps":[open], "until":{"role":"button","name":"상세 보기"}
        }))
        .await;
    assert!(reply.is_ok(), "{}", reply.text());
    assert!(reply.text().contains("목록 준비 완료"), "{}", reply.text());
    let reply = s
        .steps(json!([
            open,
            {"do":"wait","role":"button","name":"상세 보기"},
            {"do":"click","role":"button","name":"상세 보기"}
        ]))
        .await;
    assert!(reply.is_ok(), "{}", reply.text());
    assert!(reply.text().contains("상세 화면"), "{}", reply.text());
}
