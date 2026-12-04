//! nav/spa.html, nav/nav-timing.html, nav/long-poll.html, nav/busy.html and /slow: when a step
//! is done.

use std::time::Instant;

use nb_api::ErrorCode;
use nb_api::tools::{ActData, Receipt, StepOutcome};
use nb_e2e::{Reply, Session, a};
use serde_json::json;

use crate::{navigation, page};

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn single_page_navigation_stays_in_the_document_and_keeps_refs() {
    let s = Session::open("/nav/spa.html").await;
    let products = s.ref_of("link", "상품").await;
    let pushed = s.run(json!([{"do": "click", "ref": products}])).await;
    assert_eq!(
        navigation(&pushed.steps[0]),
        Some((a("/nav/spa.html?view=products").as_str(), true))
    );
    assert_eq!(page(&pushed).title, "SPA 상품");
    s.sees("현재 보기: products (pushState)").await;

    let back = s.run(json!([{"do": "back"}])).await;
    assert_eq!(page(&back).url, a("/nav/spa.html"));
    s.sees("현재 보기: home (popstate)").await;

    // The menu is never replaced, so the first ref still works.
    s.run(json!([{"do": "click", "ref": products}])).await;
    s.sees("현재 보기: products (pushState)").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_slow_response_after_a_click_is_waited_for() {
    let s = Session::open("/nav/nav-timing.html").await;
    let done = s.click("link", "느린 페이지 열기 (1.5초)").await;
    assert_eq!(
        navigation(&done.steps[0]),
        Some((a("/slow?ms=1500").as_str(), false))
    );
    assert_eq!(page(&done).title, "느린 응답 도착");
    assert!(done.elapsed_ms >= 1_500, "{} ms", done.elapsed_ms);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn navigations_that_start_late_are_caught_by_until() {
    let s = Session::open("/nav/nav-timing.html").await;
    for (button, glob, title) in [
        (
            "0.8초 뒤 이동",
            "**/nav/timer-done.html",
            "타이머 이동 완료",
        ),
        (
            "확인 후 이동",
            "**/nav/fetch-done.html",
            "확인 후 이동 완료",
        ),
    ] {
        s.goto("/nav/nav-timing.html").await;
        let target = s.ref_of("button", button).await;
        let done = s
            .act(json!({
                "steps": [{"do": "click", "ref": target}],
                "until": {"url": glob}
            }))
            .await
            .ok();
        assert_eq!(page(&done).title, title, "{button}");
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_observation_waits_for_a_fetch_to_render() {
    let s = Session::open("/nav/nav-timing.html").await;
    s.click("button", "결과 불러오기").await;
    // No wait here: the click settled only after the response was drawn.
    let text = s.page_text().await;
    assert!(text.contains("노트북 결과 3"), "{text}");
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_form_sent_through_a_redirect_lands_on_its_target() {
    let s = Session::open("/nav/nav-timing.html").await;
    let done = s.click("button", "제출하고 이동").await;
    assert_eq!(page(&done).url, a("/nav/redirect-done.html"));
    assert_eq!(page(&done).title, "리다이렉트 도착");
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_connection_closed_without_an_answer_is_navigation_failed() {
    let s = Session::open("/nav/nav-timing.html").await;
    let link = s.ref_of("link", "끊기는 페이지 열기").await;
    s.steps(json!([{"do": "click", "ref": link}]))
        .await
        .failed(ErrorCode::NavigationFailed);
    s.steps(json!([{"do": "goto", "url": a("/hangup")}]))
        .await
        .failed(ErrorCode::NavigationFailed);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_response_slower_than_the_step_limit_is_a_timeout() {
    let s = Session::open("/index.html").await;
    let started = Instant::now();
    s.steps(json!([{"do": "goto", "url": a("/slow?ms=20000")}]))
        .await
        .failed(ErrorCode::Timeout);
    let took = started.elapsed().as_millis();
    assert!(
        (9_000..15_000).contains(&took),
        "{took} ms; the step limit is 10 s"
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn back_and_forward_move_through_the_tab_history() {
    let s = Session::open("/index.html").await;
    s.goto("/guard/search.html").await;
    let back = s.run(json!([{"do": "back"}])).await;
    assert_eq!(page(&back).url, a("/index.html"));
    let forward = s.run(json!([{"do": "forward"}])).await;
    assert_eq!(page(&forward).url, a("/guard/search.html"));
    assert_eq!(
        navigation(&forward.steps[0]),
        Some((a("/guard/search.html").as_str(), false))
    );
}

/// The receipt that says the page was still busy when the wait for quiet reached its limit.
fn unsettled(step: &StepOutcome) -> Option<&Receipt> {
    step.receipts
        .iter()
        .find(|receipt| matches!(receipt, Receipt::Unsettled { .. }))
}

/// Checks that the first step of a successful `act` says, in its data and in the text, that the
/// page did not go quiet; returns the data.
fn still_busy(reply: Reply<ActData>) -> ActData {
    let text = reply.text().to_owned();
    let data = reply.ok();
    let receipt = unsettled(&data.steps[0])
        .unwrap_or_else(|| panic!("the step does not say the page stayed busy:\n{text}"));
    let line = receipt.to_string();
    let said = line.split(" after ").next().unwrap_or(&line);
    assert!(
        text.contains(said),
        "the text does not say {said:?}:\n{text}"
    );
    data
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_long_poll_does_not_hold_the_page() {
    let s = Session::open("/index.html").await;
    let loaded = s.goto("/nav/long-poll.html").await;
    // Requests older than 5 s leave the quiet count, so goto ends about 5.5 s after load; if
    // the poll (answered only after 30 s) kept the page busy, it would end at the 10 s limit.
    assert!(loaded.elapsed_ms < 8_000, "{} ms", loaded.elapsed_ms);
    assert_eq!(unsettled(&loaded.steps[0]), None, "{loaded:#?}");
    let pressed = s.click("button", "눌러 보기").await;
    assert!(
        pressed.elapsed_ms < 2_000,
        "{} ms; a busy page would hold the click to its 3 s cap",
        pressed.elapsed_ms
    );
    assert_eq!(unsettled(&pressed.steps[0]), None, "{pressed:#?}");
    s.sees("버튼을 눌렀습니다").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_page_that_never_goes_quiet_settles_at_the_cap_without_failing() {
    let s = Session::open("/index.html").await;
    let loaded = still_busy(
        s.steps(json!([{"do": "goto", "url": a("/nav/busy.html")}]))
            .await,
    );
    assert!(
        (9_000..15_000).contains(&loaded.elapsed_ms),
        "{} ms; after a navigation the wait for quiet runs to the 10 s step limit",
        loaded.elapsed_ms
    );
    let press = s.ref_of("button", "눌러 보기").await;
    let pressed = still_busy(s.steps(json!([{"do": "click", "ref": press}])).await);
    assert!(
        (2_900..6_000).contains(&pressed.elapsed_ms),
        "{} ms; a click without navigation waits at most 3 s for quiet",
        pressed.elapsed_ms
    );
    s.sees("버튼을 눌렀습니다").await;
    s.click("button", "멈추기").await;
    let quiet = s.run(json!([{"do": "click", "ref": press}])).await;
    assert!(quiet.elapsed_ms < 2_000, "{} ms", quiet.elapsed_ms);
    assert_eq!(unsettled(&quiet.steps[0]), None, "{quiet:#?}");
}

/// An unrelated spinner changes the DOM every 200 ms. The click synchronously puts a new
/// message in the status region. Only newly established text can beat the quiet interval.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn until_text_reuses_the_final_observation_only_for_a_new_result() {
    let s = Session::open("/nav/busy.html").await;
    let button = s.ref_of("button", "눌러 보기").await;
    let wanted = "버튼을 눌렀습니다";
    let clicked = s
        .act(json!({
            "steps": [{"do": "click", "ref": button}], "until": {"text": wanted}
        }))
        .await;
    assert!(
        clicked
            .text()
            .lines()
            .any(|line| line.contains("status \"버튼을 눌렀습니다\""))
    );
    let data = clicked.ok();
    assert!(
        data.until
            .as_ref()
            .is_some_and(|result| result.error.is_none())
    );
    assert!(
        data.elapsed_ms < 2_500,
        "the spinner held the new result: {data:#?}"
    );
    assert!(
        !data.steps[0]
            .receipts
            .iter()
            .any(|receipt| matches!(receipt, Receipt::Settled { .. } | Receipt::Unsettled { .. }))
    );

    // The same text is already true. Enter activates the focused button, and the usual
    // quiet wait and level-triggered condition still apply even when no new text appears.
    let again = still_busy(
        s.act(json!({
            "steps": [{"do": "press", "key": "Enter"}], "until": {"text": wanted}
        }))
        .await,
    );
    assert!(
        again
            .until
            .as_ref()
            .is_some_and(|result| result.error.is_none())
    );

    // Move keyboard focus to the preceding button. Its Enter handler stops the spinner and
    // writes a different result. A press, like a click, can return that very observation.
    s.run(json!([{"do":"press", "key":"Shift+Tab"}])).await;
    let stopped = s
        .act(json!({
            "steps":[{"do":"press", "key":"Enter"}],"until":{"text":"멈췄습니다"}
        }))
        .await;
    assert!(
        stopped
            .text()
            .lines()
            .any(|line| line.contains("status \"멈췄습니다\""))
    );
    let stopped = stopped.ok();
    assert!(
        stopped
            .until
            .as_ref()
            .is_some_and(|result| result.error.is_none())
    );
    assert!(
        !stopped.steps[0]
            .receipts
            .iter()
            .any(|receipt| matches!(receipt, Receipt::Settled { .. } | Receipt::Unsettled { .. }))
    );
}

/// The destination already contains the target while the spinner keeps it permanently
/// busy. Its load, navigation receipt and exact final observation must all survive.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn goto_until_text_confirms_the_loaded_destination_and_keeps_navigation() {
    let s = Session::open("/index.html").await;
    let destination = a("/nav/busy.html");
    let opened = s
        .act(json!({
            "steps":[{"do":"goto","url":destination}], "until":{"text":"움직이는 중"}
        }))
        .await;
    assert!(
        opened
            .text()
            .lines()
            .any(|line| line.contains("status \"움직이는 중\""))
    );
    let data = opened.ok();
    assert!(
        data.elapsed_ms < 5_000,
        "the destination waited for the spinner: {data:#?}"
    );
    assert!(
        data.until
            .as_ref()
            .is_some_and(|result| result.error.is_none())
    );
    assert_eq!(
        navigation(&data.steps[0]),
        Some((destination.as_str(), false))
    );
    assert_eq!(unsettled(&data.steps[0]), None);

    // A fragment goto only moves within the current document. Its already-present status
    // cannot take the destination shortcut; the spinner holds the normal quiet wait.
    let fragment = format!("{destination}#same");
    let same = still_busy(
        s.act(json!({
            "steps":[{"do":"goto","url":fragment}], "until":{"text":"움직이는 중"}
        }))
        .await,
    );
    assert_eq!(navigation(&same.steps[0]), Some((fragment.as_str(), true)));

    let redirected = s
        .act(json!({
            "steps":[{"do":"goto","url":a("/redirect?to=%2Fnav%2Fredirect-done.html")}],
            "until":{"text":"리다이렉트 도착"}
        }))
        .await
        .ok();
    let final_url = a("/nav/redirect-done.html");
    assert_eq!(
        navigation(&redirected.steps[0]),
        Some((final_url.as_str(), false))
    );
    assert_eq!(page(&redirected).title, "리다이렉트 도착");

    // The heading is present from the start, but load is held by an eight-second image.
    // Its handler changes this status. A match on a merely committed page would see
    // "load 대기 중" in the same observation.
    let slow = s
        .act(json!({
            "steps":[{"do":"goto","url":a("/nav/slow-load.html")}],
            "until":{"text":"load가 늦는 페이지"}
        }))
        .await;
    assert!(
        slow.text().contains("status \"load 끝\""),
        "{}",
        slow.text()
    );
    assert!(slow.ok().elapsed_ms >= 7_000);
    // A refused address never gets as far as the text matcher, even when that text
    // matches the page from which navigation was attempted.
    let refused = s
        .act(json!({
            "steps":[{"do":"goto","url":"file:///etc/hostname"}],
            "until":{"text":"load 끝"}
        }))
        .await;
    refused.failed(ErrorCode::BlockedUrl);
}
