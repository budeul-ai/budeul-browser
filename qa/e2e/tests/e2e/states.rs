//! outline/states.html: `disabled`, `not_editable`, `not_visible`, and an editor that takes text.

use nb_api::ErrorCode;
use nb_e2e::Session;
use serde_json::json;

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn disabled_and_aria_disabled_controls_are_disabled() {
    let s = Session::open("/outline/states.html").await;
    let join = s.ref_of("button", "가입하기").await;
    s.steps(json!([{"do": "click", "ref": join}]))
        .await
        .failed(ErrorCode::Disabled);
    let next = s.ref_of("button", "다음 단계").await;
    s.steps(json!([{"do": "click", "ref": next}]))
        .await
        .failed(ErrorCode::Disabled);

    s.fill("textbox", "닉네임 (필수)", " 버들 ").await;
    s.run(json!([{"do": "click", "ref": join}])).await;
    s.sees("가입 완료: 버들").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn read_only_and_disabled_inputs_refuse_text() {
    let s = Session::open("/outline/states.html").await;
    let member = s.ref_of("textbox", "회원 번호").await;
    s.steps(json!([{"do": "fill", "ref": member, "text": "M-1"}]))
        .await
        .failed(ErrorCode::NotEditable);
    s.run(json!([{"do": "click", "ref": member}])).await;
    s.steps(json!([{"do": "type", "text": "1"}]))
        .await
        .failed(ErrorCode::NotEditable);
    let referral = s.ref_of("textbox", "추천인 코드 (비활성)").await;
    s.steps(json!([{"do": "fill", "ref": referral, "text": "X"}]))
        .await
        .failed(ErrorCode::Disabled);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn controls_that_cannot_be_seen_are_not_visible() {
    let s = Session::open("/outline/states.html").await;
    for (role, name) in [("button", "크기 없는 버튼"), ("link", "본문 바로가기")] {
        let target = s.ref_of(role, name).await;
        s.steps(json!([{"do": "click", "ref": target}]))
            .await
            .failed(ErrorCode::NotVisible);
    }

    let target = s.ref_of("button", "대상 버튼").await;
    s.click("button", "대상 숨기기").await;
    s.sees("대상 버튼을 숨겼습니다").await;
    s.steps(json!([{"do": "click", "ref": target}]))
        .await
        .failed(ErrorCode::NotVisible);
    s.click("button", "대상 보이기").await;
    s.run(json!([{"do": "click", "ref": target}])).await;
    s.sees("대상 버튼을 눌렀습니다").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_hidden_block_appears_once_expanded() {
    let s = Session::open("/outline/states.html").await;
    let before = s.named(Some("button"), "숨은 버튼").await;
    assert!(before.is_empty(), "{before:#?}");
    s.click("button", "상세 정보 펼치기").await;
    s.sees("상세 정보를 펼쳤습니다").await;
    s.click("button", "숨은 버튼").await;
    s.sees("숨은 버튼을 눌렀습니다").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_contenteditable_editor_takes_fill() {
    let s = Session::open("/outline/states.html").await;
    s.fill("textbox", "본문 편집기", "안녕하세요").await;
    s.sees("글자 수: 5").await;
}
