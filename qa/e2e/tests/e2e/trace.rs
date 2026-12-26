//! What the daemon keeps of each act (design §11): the trace record and its two pictures, none
//! while a person has the browser and none of a tab a person may have typed into until it loads
//! a new document, with the reason in the record; the screenshot of the page now; and the event stream, which
//! outlives the HTTP limits that close idle and half-sent requests.

use std::time::Duration;

use nb_api::control::{ControlReason, DaemonEvent, PictureSkipped, TRACE_AFTER, TRACE_BEFORE};
use nb_api::tools::ActData;
use nb_api::{CallId, ErrorCode, ToolName};
use nb_cli::client::Answer;
use nb_cli::reply::new_call_id;
use nb_e2e::control::{self, release, take};
use nb_e2e::events::Events;
use nb_e2e::{Reply, Session, a, env};
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

fn call_id() -> CallId {
    new_call_id("e2e-trace").unwrap_or_else(|error| panic!("{error}"))
}

/// The width and height a JPEG says in its first start-of-frame segment.
fn jpeg_size(what: &str, answer: &Answer) -> (u16, u16) {
    assert_eq!(
        answer.status,
        200,
        "{what}: {}",
        String::from_utf8_lossy(&answer.body)
    );
    let bytes = &answer.body;
    assert!(
        bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9]),
        "{what} is not a whole JPEG ({} bytes)",
        bytes.len()
    );
    let mut at = 2;
    while at + 9 < bytes.len() {
        assert_eq!(bytes[at], 0xff, "{what}: a segment at {at}");
        let marker = bytes[at + 1];
        let length = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        if matches!(marker, 0xc0..=0xc3) {
            let height = u16::from_be_bytes([bytes[at + 5], bytes[at + 6]]);
            let width = u16::from_be_bytes([bytes[at + 7], bytes[at + 8]]);
            return (width, height);
        }
        at += 2 + length;
    }
    panic!("{what}: no start of frame");
}

/// The pictures of an act's trace, and why the missing ones are missing.
async fn pictures_and_why_not(call_id: &CallId) -> (Vec<String>, Vec<(String, PictureSkipped)>) {
    let record = control::trace(call_id)
        .await
        .unwrap_or_else(|refusal| panic!("the trace of {call_id}: {refusal:?}"));
    (
        record.screenshots,
        record.screenshots_skipped.into_iter().collect(),
    )
}

/// An act of one short wait under a new call id, which must succeed; returns the id.
async fn short_act(s: &Session, steps: serde_json::Value) -> CallId {
    let id = call_id();
    s.call_as::<ActData>(id.clone(), ToolName::Act, json!({"steps": steps}))
        .await
        .ok();
    id
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn an_act_leaves_a_trace_with_a_picture_before_and_after() {
    let s = Session::open("/forms/form-post.html").await;
    let name = s.ref_of("textbox", "이름").await;
    let id = call_id();
    let reply: Reply<ActData> = s
        .call_as(
            id.clone(),
            ToolName::Act,
            json!({"steps": [
                {"do": "fill", "ref": name, "text": "홍길동"},
                {"do": "goto", "url": a("/index.html")}
            ]}),
        )
        .await;
    let data = reply.ok();
    let record = control::trace(&id)
        .await
        .unwrap_or_else(|refusal| panic!("{refusal:?}"));
    assert_eq!(record.call_id, id);
    assert_eq!(record.caller.as_deref(), Some("e2e"));
    assert_eq!(
        (record.url_before.as_str(), record.url_after.as_str()),
        (
            a("/forms/form-post.html").as_str(),
            a("/index.html").as_str()
        )
    );
    assert_eq!(record.steps, data.steps, "the steps as the result had them");
    assert_eq!(
        record.snapshot_id,
        data.observation
            .as_ref()
            .map(|observation| observation.view.snapshot_id)
    );
    assert_eq!(record.error, None);
    assert_eq!(record.screenshots, [TRACE_BEFORE, TRACE_AFTER]);
    for name in [TRACE_BEFORE, TRACE_AFTER] {
        let picture = control::bytes(&format!("/v1/trace/{id}/{name}")).await;
        let (width, height) = jpeg_size(name, &picture);
        assert!(
            width == 1280 && (600..800).contains(&height),
            "{name} is {width}x{height}, not the page's viewport"
        );
    }
    let unknown = control::trace(&call_id()).await.expect_err("no such call");
    assert_eq!(
        (unknown.status, unknown.code),
        (404, ErrorCode::InvalidArgument)
    );
    let missing = control::bytes(&format!("/v1/trace/{}/{TRACE_BEFORE}", call_id())).await;
    assert_eq!(missing.status, 404);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn no_picture_is_taken_while_a_person_has_the_browser() {
    let s = Session::open("/live/live.html").await;
    // An act a person takes over: the picture before only.
    let taken_over = call_id();
    let (reply, _) = tokio::join!(
        s.call_as::<ActData>(
            taken_over.clone(),
            ToolName::Act,
            json!({"steps": [{"do": "wait", "ms": 1500}, {"do": "wait", "ms": 10}]}),
        ),
        async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            take("김철수").await
        }
    );
    reply.failed(ErrorCode::HumanInControl);
    assert_eq!(
        pictures_and_why_not(&taken_over).await,
        (
            vec![TRACE_BEFORE.to_owned()],
            vec![(TRACE_AFTER.to_owned(), PictureSkipped::PersonHasBrowser)]
        )
    );
    // An act refused before its turn leaves nothing.
    let refused = call_id();
    s.call_as::<ActData>(
        refused.clone(),
        ToolName::Act,
        json!({"steps": [{"do": "wait", "ms": 10}]}),
    )
    .await
    .failed(ErrorCode::HumanInControl);
    let nothing = control::trace(&refused)
        .await
        .expect_err("a trace of a refused act");
    assert_eq!(nothing.status, 404);
    release("김철수", None).await;
    // After the hand-back, what the person typed may still be on the screen: no picture of
    // the tab until it has loaded a new document, and the record says why.
    let first = short_act(&s, json!([{"do": "wait", "ms": 10}])).await;
    assert_eq!(
        pictures_and_why_not(&first).await,
        (
            vec![],
            vec![
                (TRACE_AFTER.to_owned(), PictureSkipped::AfterPerson),
                (TRACE_BEFORE.to_owned(), PictureSkipped::AfterPerson)
            ]
        )
    );
    let reloaded = short_act(&s, json!([{"do": "goto", "url": a("/live/live.html")}])).await;
    assert_eq!(
        pictures_and_why_not(&reloaded).await,
        (
            vec![TRACE_AFTER.to_owned()],
            vec![(TRACE_BEFORE.to_owned(), PictureSkipped::AfterPerson)]
        )
    );
    let second = short_act(&s, json!([{"do": "wait", "ms": 10}])).await;
    assert_eq!(
        pictures_and_why_not(&second).await,
        (
            vec![TRACE_BEFORE.to_owned(), TRACE_AFTER.to_owned()],
            vec![]
        )
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_screenshot_is_the_page_now_without_the_browsers_bars() {
    let s = Session::open("/index.html").await;
    let shot = control::bytes("/v1/screenshot").await;
    let (width, height) = jpeg_size("the screenshot", &shot);
    assert!(
        width == 1280 && (600..800).contains(&height),
        "{width}x{height} is not the page's viewport"
    );
    let tab = control::bytes(&format!("/v1/screenshot?tab={}", s.tab())).await;
    jpeg_size("the screenshot of the session's tab", &tab);
    let other = control::bytes("/v1/screenshot?full=1").await;
    assert_eq!(
        other.status,
        400,
        "{}",
        String::from_utf8_lossy(&other.body)
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn an_event_stream_outlives_the_limits_on_idle_and_half_sent_requests() {
    let _s = Session::open("/index.html").await;
    let mut events = Events::subscribe().await;
    // 70 connections that send half a head: past the 64-connection cap, so idle ones are
    // closed to make room, and each runs into the 10 s head limit.
    let mut half = Vec::new();
    for _ in 0..70 {
        let mut stream = TcpStream::connect(env().address.as_str())
            .await
            .unwrap_or_else(|error| panic!("{error}"));
        stream
            .write_all(b"GET /healthz HTTP/1.1\r\nHost: x\r\n")
            .await
            .unwrap_or_else(|error| panic!("{error}"));
        half.push(stream);
    }
    tokio::time::sleep(Duration::from_secs(12)).await;
    take("김철수").await;
    release("김철수", None).await;
    let (taken, _) = events
        .wait_for("the take", Duration::from_secs(5), |event| {
            matches!(
                event,
                DaemonEvent::ControlChanged {
                    reason: ControlReason::Take,
                    ..
                }
            )
        })
        .await;
    assert!(matches!(taken, DaemonEvent::ControlChanged { .. }));
    drop(half);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn diagnostic_cookie_values_are_absent_from_trace_and_replay() {
    let s = Session::open("/nav/diagnostics.html").await;
    let id = call_id();
    let cookie = "demo-private-cookie-content";
    let set = json!({"steps":[{"do":"cookie","op":"set","name":"trace_pref","path":"/","origin":nb_e2e::ORIGIN_A,"value":cookie}],"observe":"none"});
    let written: Reply<ActData> = s.call_as(id.clone(), ToolName::Act, set.clone()).await;
    assert!(written.is_ok() && !written.raw.to_string().contains(cookie));
    let trace = control::trace(&id).await.unwrap();
    assert!(!serde_json::to_string(&trace).unwrap().contains(cookie));
    s.run(json!([{"do":"cookie","op":"delete","name":"trace_pref","path":"/","origin":nb_e2e::ORIGIN_A}])).await;
    let replay: Reply<ActData> = s.call_as(id, ToolName::Act, set).await;
    assert!(replay.is_ok() && !replay.raw.to_string().contains(cookie));
    let list = s.extract(json!({"what":"cookies"})).await;
    assert!(list.is_ok() && !list.text().contains("trace_pref"));
}
