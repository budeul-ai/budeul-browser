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
async fn a_new_panel_with_nested_progress_is_not_a_finished_result() {
    let s = Session::open("/nav/nested-progress.html").await;
    let button = s.ref_of("button", "조회").await;
    let reply = s.act(json!({"steps":[{"do":"click","ref":button}]})).await;
    assert!(reply.is_ok(), "{}", reply.text());
    assert!(
        reply.text().contains("배송 준비된 항목 2개"),
        "{}",
        reply.text()
    );
    assert!(!reply.text().contains("- progressbar"), "{}", reply.text());
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn an_existing_visible_ticker_is_not_the_answer_to_a_new_click() {
    let s = Session::open("/index.html").await;
    let opened = s.goto(&a("/nav/nested-progress.html?ticker=1")).await;
    assert!(
        opened.elapsed_ms < 3_000,
        "ticker held navigation for {}ms",
        opened.elapsed_ms
    );
    let button = s.ref_of("button", "조회").await;
    let reply = s.act(json!({"steps":[{"do":"click","ref":button}]})).await;
    assert!(reply.is_ok(), "{}", reply.text());
    assert!(
        reply.text().contains("배송 준비된 항목 2개"),
        "{}",
        reply.text()
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn an_immediate_plain_text_result_does_not_need_the_silent_response_grace() {
    let s = Session::open("/index.html").await;
    let opened = s
        .goto(&a("/nav/nested-progress.html?plain=1&dashboard=1"))
        .await;
    assert!(
        opened.elapsed_ms < 3_000,
        "static progress held navigation: {}ms",
        opened.elapsed_ms
    );
    let button = s.ref_of("button", "조회").await;
    let reply = s.act(json!({"steps":[{"do":"click","ref":button}]})).await;
    assert!(reply.is_ok(), "{}", reply.text());
    assert!(
        reply.text().contains("배송 준비된 항목 2개"),
        "{}",
        reply.text()
    );
    assert!(reply.data().elapsed_ms < 900, "{}", reply.text());
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_loaded_document_with_pending_progress_waits_for_its_initial_data() {
    let s = Session::open("/index.html").await;
    let reply = s
        .act(json!({"steps":[{
            "do":"goto", "url":a("/nav/nested-progress.html?onload=1")
        }]}))
        .await;
    assert!(reply.is_ok(), "{}", reply.text());
    assert!(
        reply.text().contains("배송 준비된 항목 2개"),
        "{}",
        reply.text()
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_filter_selection_observes_results_after_its_visible_loading_indicator() {
    let s = Session::open("/nav/nested-progress.html?filter=1").await;
    let select = s.ref_of("combobox", "배송 분류").await;
    let reply = s
        .act(json!({"steps":[{"do":"select", "ref":select, "option":"준비 항목"}]}))
        .await;
    assert!(reply.is_ok(), "{}", reply.text());
    assert!(
        reply.text().contains("배송 준비된 항목 2개"),
        "{}",
        reply.text()
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_visible_loading_status_alone_is_not_the_result() {
    let s = Session::open("/nav/nested-progress.html?status=1").await;
    let button = s.ref_of("button", "조회").await;
    let reply = s.steps(json!([{"do":"click", "ref":button}])).await;
    assert!(reply.is_ok(), "{}", reply.text());
    assert!(
        reply.text().contains("배송 준비된 항목 2개"),
        "{}",
        reply.text()
    );
}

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
async fn the_default_observation_follows_a_delayed_top_level_navigation() {
    let s = Session::open("/nav/nav-timing.html").await;
    let button = s.ref_of("button", "0.8초 뒤 이동").await;
    let reply = s.steps(json!([{"do":"click","ref":button}])).await;
    assert!(
        reply.text().contains("타이머 이동 완료"),
        "{}",
        reply.text()
    );
    let done = reply.ok();
    assert_eq!(page(&done).url, a("/nav/timer-done.html"));
    assert_eq!(
        navigation(&done.steps[0]),
        Some((a("/nav/timer-done.html").as_str(), false))
    );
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
    let button = s.ref_of("button", "결과 불러오기").await;
    let reply = s.steps(json!([{"do":"click","ref":button}])).await;
    assert!(reply.text().contains("노트북 결과 3"), "{}", reply.text());
    reply.ok();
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
async fn decorative_churn_returns_the_observed_page_without_claiming_dom_quiet() {
    let s = Session::open("/index.html").await;
    let url = a("/nav/busy.html");
    let opened = s.steps(json!([{"do":"goto","url":url}])).await;
    assert!(
        opened.text().contains("status \"움직이는 중\""),
        "{}",
        opened.text()
    );
    let data = opened.ok();
    assert_eq!(navigation(&data.steps[0]), Some((url.as_str(), false)));
    assert!(
        data.elapsed_ms < 3_000,
        "goto waited for decoration: {data:#?}"
    );
    let press = s.ref_of("button", "눌러 보기").await;
    let pressed = s.steps(json!([{"do":"click","ref":press}])).await;
    assert!(
        pressed.text().contains("status \"버튼을 눌렀습니다\""),
        "{}",
        pressed.text()
    );
    let clicked = pressed.ok();
    assert!(
        clicked.elapsed_ms < 2_000,
        "click waited for decoration: {clicked:#?}"
    );
    for step in [&data.steps[0], &clicked.steps[0]] {
        assert!(
            !step
                .receipts
                .iter()
                .any(|r| matches!(r, Receipt::Settled { .. } | Receipt::Unsettled { .. })),
            "the raw DOM is still changing, and the wait did not exhaust its limit: {step:#?}"
        );
    }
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

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn new_tab_until_confirms_the_loaded_destination_without_spinner_delay() {
    let s = Session::open("/index.html").await;
    let destination = a("/nav/busy.html");
    for condition in [
        json!({"load":true}),
        json!({"text":"움직이는 중"}),
        json!({"role":"button","name":"눌러 보기"}),
    ] {
        let opened = s
            .act(json!({
                "steps":[{"do":"tab","op":"new","url":destination}], "until":condition
            }))
            .await;
        assert!(opened.text().contains("움직이는 중"), "{}", opened.text());
        let data = opened.ok();
        let page = &data.observation.as_ref().unwrap().page;
        assert_eq!(page.url, destination);
        assert_eq!(
            navigation(&data.steps[0]),
            Some((destination.as_str(), false))
        );
        assert_eq!(unsettled(&data.steps[0]), None);
        assert!(data.elapsed_ms < 5_000, "{data:#?}");
        s.run(json!([{"do":"tab","op":"close","id":page.tab}]))
            .await;
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn explicit_load_observes_the_destination_even_without_a_known_label() {
    let s = Session::open("/index.html").await;
    for path in [
        "/nav/busy.html",
        "/nav/busy.html#next",
        "/redirect?to=%2Fnav%2Fredirect-done.html",
    ] {
        let reply = s
            .act(json!({
                "steps":[{"do":"goto","url":a(path)}], "until":{"load":true}
            }))
            .await;
        assert!(reply.is_ok(), "{}", reply.text());
        let data = reply.ok();
        assert!(data.elapsed_ms < 5_000, "{data:#?}");
        assert!(data.until.unwrap().error.is_none());
        assert!(navigation(&data.steps[0]).is_some());
        assert!(
            !data.steps[0]
                .receipts
                .iter()
                .any(|receipt| matches!(receipt, Receipt::Settled { .. }))
        );
        let expected = if path.starts_with("/redirect") {
            "/nav/redirect-done.html"
        } else {
            path
        };
        assert_eq!(data.observation.unwrap().page.url, a(expected));
    }
    let blocked = s
        .act(json!({"steps":[{"do":"goto","url":"file:///denied"}],"until":{"load":true}}))
        .await;
    blocked.failed(ErrorCode::BlockedUrl);
}
