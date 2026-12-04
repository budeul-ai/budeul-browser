//! outline/shadow-dom.html: controls inside open and closed shadow roots, and slotted content.

use nb_e2e::Session;

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn open_and_closed_shadow_roots_are_reachable() {
    let s = Session::open("/outline/shadow-dom.html").await;
    for kind in ["열린", "닫힌"] {
        let value = format!("{kind} 값");
        s.fill("textbox", &format!("{kind} shadow 입력"), &value)
            .await;
        s.click("button", &format!("{kind} shadow 버튼")).await;
        s.sees(&format!("{kind} shadow 버튼을 눌렀습니다: \"{value}\""))
            .await;
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn slotted_content_follows_its_slot() {
    let s = Session::open("/outline/shadow-dom.html").await;
    s.click("button", "슬롯 버튼").await;
    s.sees("슬롯 버튼을 눌렀습니다").await;
    s.click("button", "패널 접기").await;
    s.sees("패널을 접었습니다").await;
    let folded = s.named(Some("button"), "슬롯 버튼").await;
    assert!(folded.is_empty(), "{folded:#?}");
    s.click("button", "패널 펼치기").await;
    s.sees("패널을 펼쳤습니다").await;
    assert_eq!(s.named(Some("button"), "슬롯 버튼").await.len(), 1);
}
