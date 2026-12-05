//! outline/covered-banner.html and outline/covered-modal.html: `obscured`, and covers that do
//! not count.

use nb_api::ErrorCode;
use nb_e2e::Session;
use serde_json::json;

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_cookie_card_obscures_the_button_under_it() {
    let s = Session::open("/outline/covered-banner.html").await;
    let coupon = s.ref_of("button", "쿠폰 받기").await;
    let refused = s.steps(json!([{"do": "click", "ref": coupon}])).await;
    let error = refused.failed(ErrorCode::Obscured);
    assert!(error.message.contains("쿠키 사용 동의"), "{error:?}");

    // A checkbox under a decorative box in its own label, and a button under a
    // pointer-events: none overlay, click normally.
    s.click("checkbox", "이벤트 약관에 동의합니다").await;
    s.sees("약관 동의: 예").await;
    s.click("button", "목록 펼치기").await;
    s.sees("목록을 펼쳤습니다").await;

    s.click("button", "모두 동의").await;
    s.sees("쿠키 배너를 닫았습니다: 모두 동의").await;
    s.run(json!([{"do": "click", "ref": coupon}])).await;
    s.sees("쿠폰을 받았습니다").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_modal_backdrop_obscures_the_page_and_is_named_by_its_dialog() {
    let s = Session::open("/outline/covered-modal.html").await;
    // Chromium may drop the page outside an aria-modal dialog from the tree or keep it
    // (qa/fixtures/site/README.md, "What the fixtures cannot settle"): either way is accepted; the
    // run's output records which one Chromium took.
    let while_open = s.named(Some("button"), "주문 내역 보기").await.len();
    println!(
        "aria-modal pruning: find saw {while_open} \"주문 내역 보기\" while the aria-modal dialog \
         was open ({})",
        if while_open == 0 {
            "pruned"
        } else {
            "not pruned"
        }
    );

    s.click("button", "닫기").await;
    s.sees("공지를 닫았습니다").await;
    let orders = s.ref_of("button", "주문 내역 보기").await;
    s.click("button", "공지 다시 보기").await;
    s.sees("공지를 다시 열었습니다").await;
    let refused = s.steps(json!([{"do": "click", "ref": orders}])).await;
    let error = refused.failed(ErrorCode::Obscured);
    assert!(error.message.contains("공지사항"), "{error:?}");

    s.click("button", "닫기").await;
    s.run(json!([{"do": "click", "ref": orders}])).await;
    s.sees("주문 내역을 열었습니다").await;
}
