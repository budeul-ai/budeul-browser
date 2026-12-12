//! Native selects and option groups, custom listboxes, hover menus and scrolling.

use nb_api::ErrorCode;
use nb_e2e::Session;
use serde_json::json;

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn grouped_options_are_counted_listed_and_selected_through_their_combobox() {
    let s = Session::open("/forms/grouped-options.html").await;
    let page = s.page_text().await;
    assert!(
        page.contains("options=5") && !page.contains("- option "),
        "{page}"
    );
    let fruit = s.ref_of("combobox", "과일").await;
    let form = s.extract(json!({"what":"form"})).await;
    let text = form.text();
    assert_eq!(text.matches("- option ").count(), 5, "{text}");
    for name in ["선택하세요", "품절 수박", "복숭아", "사과", "배"] {
        assert!(text.contains(&format!("option \"{name}\"")), "{text}");
        assert_eq!(s.ref_of("option", name).await, fruit, "{name}");
    }
    assert!(text.contains("option \"품절 수박\" disabled"), "{text}");
    let target = s.ref_of("option", "복숭아").await;
    s.run(json!([{"do": "select","ref":target,"option":"복숭아"}]))
        .await;
    s.sees("선택 값 peach").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_native_select_takes_select_and_a_built_listbox_takes_clicks() {
    let s = Session::open("/forms/selects.html").await;
    let ship = s.ref_of("combobox", "배송 방법").await;
    s.run(json!([{"do": "select", "ref": ship, "option": "새벽 배송"}]))
        .await;
    s.sees("배송 방법을 바꿨습니다: 새벽 배송").await;
    s.sees("배송비: 4,000원").await;

    let sort = s.ref_of("combobox", "정렬").await;
    s.steps(json!([{"do": "select", "ref": sort, "option": "낮은 가격순"}]))
        .await
        .failed(ErrorCode::NotEditable);
    s.run(json!([{"do": "click", "ref": sort}])).await;
    s.sees("정렬 목록을 열었습니다").await;
    s.click("option", "낮은 가격순").await;
    s.sees("정렬: 낮은 가격순").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn hover_opens_a_menu_whose_links_then_appear() {
    let s = Session::open("/forms/selects.html").await;
    let before = s.named(Some("link"), "가전").await;
    assert!(before.is_empty(), "{before:#?}");
    let menu = s.ref_of("button", "카테고리").await;
    s.run(json!([{"do": "hover", "ref": menu}])).await;
    s.sees("카테고리 메뉴가 열렸습니다").await;
    s.click("link", "가전").await;
    s.sees("카테고리: 가전").await;
    // The pointer leaves the menu the click closed; that must not overwrite the choice.
    s.lacks("카테고리 메뉴가 닫혔습니다").await;
}

/// The outline line of the inner scroll region "알림 목록".
fn region_line(text: &str) -> &str {
    text.lines()
        .find(|line| line.contains("region \"알림 목록\""))
        .unwrap_or_else(|| panic!("no line for the region in:\n{text}"))
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_scroll_container_hides_its_clipped_items_and_scrolls_inside() {
    let s = Session::open("/outline/scroll.html").await;
    // Items the container clips are not in the viewport snapshot (design.md §4.2).
    let shot = s.snapshot(json!({})).await;
    let text = shot.text().to_owned();
    shot.ok();
    assert!(text.contains("알림 1: 배송 시작"), "{text}");
    assert!(!text.contains("알림 20: 재입고"), "{text}");
    // The container's line counts what it hides (10 of 200 items show).
    assert!(region_line(&text).contains("[hidden: 190 below]"), "{text}");

    let inbox = s.ref_of("region", "알림 목록").await;
    s.run(json!([{"do": "scroll", "to": "bottom", "ref": inbox}]))
        .await;
    s.sees("알림 목록 맨 위 항목: 알림 191").await;
    let text = s.snapshot(json!({})).await.text().to_owned();
    assert!(text.contains("알림 200"), "{text}");
    assert!(region_line(&text).contains("[hidden: 190 above]"), "{text}");
    s.click("button", "100번째 알림 열기").await;
    s.sees("100번째 알림을 열었습니다").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn scrolling_to_the_bottom_loads_the_feed_once_each_time() {
    let s = Session::open("/outline/scroll.html").await;
    for count in [40, 60] {
        s.run(json!([{"do": "scroll", "to": "bottom"}])).await;
        let shown = format!("피드 {count}개 / 최대 100개");
        s.sees(&shown).await;
        // A load takes 400 ms; a second load from the same scroll would have changed the count
        // within this second.
        s.run(json!([{"do": "wait", "ms": 1000}])).await;
        s.sees(&shown).await;
    }
}
