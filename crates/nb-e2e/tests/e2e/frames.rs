//! frames/frame-same-origin.html, frames/frame-cross-origin.html, frames/frame-nested.html: refs
//! in every frame.

use nb_e2e::{Session, a};

use crate::page;

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_same_origin_frame_is_filled_clicked_and_navigated() {
    let s = Session::open("/frames/frame-same-origin.html").await;
    s.fill("textbox", "프레임 S1 입력", "안녕").await;
    s.click("button", "프레임 S1 버튼").await;
    s.sees("프레임 S1 버튼을 눌렀습니다: \"안녕\"").await;
    s.click("button", "프레임 값 읽기").await;
    s.sees("프레임 입력값: \"안녕\"").await;

    // A link in the frame navigates the frame only.
    let moved = s.click("link", "프레임 S1 다음 페이지").await;
    assert_eq!(page(&moved).url, a("/frames/frame-same-origin.html"));
    s.click("button", "프레임 S1 두 번째 버튼").await;
    s.sees("프레임 S1 두 번째 버튼을 눌렀습니다").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_cross_site_frame_in_its_own_process_is_reachable() {
    let s = Session::open("/frames/frame-cross-origin.html").await;
    s.fill("textbox", "프레임 X1 입력", "교차").await;
    s.click("button", "프레임 X1 버튼").await;
    s.sees("프레임 X1 버튼을 눌렀습니다: \"교차\"").await;
    s.fill("textbox", "부모 입력란", "부모").await;
    s.click("button", "부모 버튼").await;
    s.sees("부모 버튼을 눌렀습니다: \"부모\"").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn nested_frames_on_both_sides_of_an_origin_boundary() {
    let s = Session::open("/frames/frame-nested.html").await;
    // Out-of-process middle frame, and its in-process child.
    s.fill("textbox", "중간 프레임 2 입력", "둘").await;
    s.click("button", "중간 프레임 2 버튼").await;
    s.sees("중간 프레임 2 버튼을 눌렀습니다: \"둘\"").await;
    s.fill("textbox", "프레임 N2 입력", "넷").await;
    s.click("button", "프레임 N2 버튼").await;
    s.sees("프레임 N2 버튼을 눌렀습니다: \"넷\"").await;
    // In-process middle frame, and its out-of-process child.
    s.click("button", "중간 프레임 1 버튼").await;
    s.sees("중간 프레임 1 버튼을 눌렀습니다: \"\"").await;
    s.fill("textbox", "프레임 N1 입력", "하나").await;
    s.click("button", "프레임 N1 버튼").await;
    s.sees("프레임 N1 버튼을 눌렀습니다: \"하나\"").await;
}

/// Fails when a step of `data` was still busy at its end.
fn settled_quickly(data: &nb_api::tools::ActData, within_ms: u64) {
    assert!(
        data.elapsed_ms < within_ms,
        "{} ms: {data:#?}",
        data.elapsed_ms
    );
    for step in &data.steps {
        assert!(
            !step
                .receipts
                .iter()
                .any(|receipt| matches!(receipt, nb_api::tools::Receipt::Unsettled { .. })),
            "{step:#?}"
        );
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn two_dozen_frames_are_all_read_and_hold_no_step() {
    let s = Session::open("/frames/many-frames.html").await;
    let started = std::time::Instant::now();
    let full = s
        .snapshot(serde_json::json!({"mode": "full", "max_chars": nb_api::tools::MAX_MAX_CHARS}))
        .await;
    let took = started.elapsed();
    let text = full.text().to_owned();
    full.ok();
    assert!(took.as_secs() < 10, "{took:?} for a full snapshot");
    for n in 1..=24 {
        let row = format!("\"frame | {n}\"");
        assert!(text.contains(&row), "no row {row} in:\n{text}");
    }
    let top = s.ref_of("button", "맨 위 버튼").await;
    let done = s
        .run(serde_json::json!([{"do": "click", "ref": top}, {"do": "press", "key": "Escape"}]))
        .await;
    settled_quickly(&done, 3_000);
    s.sees("맨 위 버튼을 눌렀습니다").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_slow_ad_frame_holds_neither_a_snapshot_nor_the_steps_on_the_page() {
    let s = Session::open("/frames/slow-frame.html").await;
    // The frame of the other site now waits 20 s for its next document.
    s.click("button", "광고 바꾸기").await;
    let started = std::time::Instant::now();
    let shot = s.snapshot(serde_json::json!({})).await;
    let took = started.elapsed();
    let text = shot.text().to_owned();
    shot.ok();
    assert!(took.as_millis() < 3_000, "{took:?} for a snapshot");
    let line = text
        .lines()
        .find(|line| line.contains("iframe") && line.contains("광고"))
        .unwrap_or_else(|| panic!("no line for the frame in:\n{text}"));
    assert!(line.ends_with(" [still loading]"), "{line}");

    let ok = s.ref_of("button", "확인").await;
    let done = s
        .run(serde_json::json!([{"do": "click", "ref": ok}, {"do": "press", "key": "Escape"}]))
        .await;
    settled_quickly(&done, 3_000);
    s.sees("확인을 눌렀습니다").await;
}
