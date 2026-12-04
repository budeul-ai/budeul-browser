//! outline/replace.html: elements replaced in place, refs rebound or refused; stale and unknown
//! refs.

use nb_api::{ErrorCode, Ref};
use nb_e2e::Session;
use serde_json::json;

use crate::{page, rebound};

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_search_box_swapped_for_a_combobox_is_rebound() {
    let s = Session::open("/outline/replace.html").await;
    let search = s.ref_of("searchbox", "위키백과 검색").await;
    let done = s
        .run(json!([
            {"do": "fill", "ref": search, "text": "노들"},
            {"do": "fill", "ref": search, "text": "노들섬"}
        ]))
        .await;
    let (from, to) = rebound(&done.steps[1]).expect("step 2 rebound its ref");
    assert_eq!(from, search);
    assert_ne!(to, search);
    s.sees("검색창이 combobox로 바뀌었습니다").await;
    s.sees("입력값: \"노들섬\"").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_redrawn_list_rebinds_one_candidate_and_refuses_two() {
    let s = Session::open("/outline/replace.html").await;
    let all = s.ref_of("button", "전체 담기").await;
    let adds = s.named(Some("button"), "담기").await;
    assert_eq!(adds.len(), 2, "{adds:#?}");
    s.click("button", "목록 다시 그리기").await;
    s.sees("목록을 다시 그렸습니다 (1회)").await;

    let again = s.run(json!([{"do": "click", "ref": all}])).await;
    assert_eq!(rebound(&again.steps[0]).map(|(from, _)| from), Some(all));
    s.sees("전체 담기를 눌렀습니다").await;

    s.steps(json!([{"do": "click", "ref": adds[0].target}]))
        .await
        .failed(ErrorCode::NotFound);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_removed_element_has_no_candidate() {
    let s = Session::open("/outline/replace.html").await;
    let more = s.ref_of("link", "자세히 보기").await;
    s.click("button", "공지 닫기").await;
    s.sees("공지를 닫았습니다").await;
    s.steps(json!([{"do": "click", "ref": more}]))
        .await
        .failed(ErrorCode::NotFound);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_button_turned_link_is_rebound_as_a_compatible_role() {
    let s = Session::open("/outline/replace.html").await;
    let share = s.ref_of("button", "공유하기").await;
    s.click("button", "링크로 바꾸기").await;
    s.sees("공유하기 버튼을 링크로 바꿨습니다").await;
    let done = s.run(json!([{"do": "click", "ref": share}])).await;
    assert_eq!(rebound(&done.steps[0]).map(|(from, _)| from), Some(share));
    s.sees("공유하기 링크를 눌렀습니다").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn refs_go_stale_when_their_document_goes() {
    let s = Session::open("/outline/replace.html").await;
    let share = s.ref_of("button", "공유하기").await;
    s.run(json!([{"do": "reload"}])).await;
    let refused = s.steps(json!([{"do": "click", "ref": share}])).await;
    refused.failed(ErrorCode::StaleRef);
    // The text names the ref and ends with what to do next.
    assert!(
        refused.text().contains(&share.to_string()),
        "{}",
        refused.text()
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_ref_of_another_tab_is_unknown_there() {
    let s = Session::open("/outline/replace.html").await;
    let share = s.ref_of("button", "공유하기").await;
    let opened = s
        .run(json!([{"do": "tab", "op": "new", "url": nb_e2e::a("/outline/replace.html")}]))
        .await;
    let other = page(&opened).tab;
    assert_ne!(other, s.tab());
    s.act(json!({"tab": other, "steps": [{"do": "click", "ref": share}]}))
        .await
        .failed(ErrorCode::UnknownRef);
    // In its own tab the ref still works.
    s.act(json!({"tab": s.tab(), "steps": [{"do": "click", "ref": share}]}))
        .await
        .ok();
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_ref_of_a_closed_tab_is_stale_in_another_tab() {
    let s = Session::open("/outline/replace.html").await;
    let opened = s
        .run(json!([{"do": "tab", "op": "new", "url": nb_e2e::a("/outline/replace.html")}]))
        .await;
    let other = page(&opened).tab;
    // `find` reads the active tab, which `tab new` made the new one.
    let share = s.ref_of("button", "공유하기").await;
    assert_eq!(s.close_tab(other).await, Some(1));
    // Its documents are gone with it: stale, not unknown (the driver's answer to the question
    // both codes left open).
    s.act(json!({"tab": s.tab(), "steps": [{"do": "click", "ref": share}]}))
        .await
        .failed(ErrorCode::StaleRef);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn refs_the_daemon_never_gave_are_unknown() {
    let s = Session::open("/outline/replace.html").await;
    s.steps(json!([{"do": "click", "ref": Ref(999_999)}]))
        .await
        .failed(ErrorCode::UnknownRef);
}
