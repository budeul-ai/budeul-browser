//! forms/form-post.html, forms/form-get.html and forms/text-input.html: fill, check, select,
//! submit, Hangul.

use nb_api::tools::StepStatus;
use nb_e2e::{Session, a};
use serde_json::json;

use crate::{navigation, page};

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_post_form_is_filled_checked_selected_and_sent() {
    let s = Session::open("/forms/form-post.html").await;
    let name = s.ref_of("textbox", "이름").await;
    let it = s.ref_of("checkbox", "IT").await;
    let region = s.ref_of("combobox", "지역").await;
    let submit = s.ref_of("button", "제출").await;
    let done = s
        .run(json!([
            {"do": "fill", "ref": name, "text": "홍길동"},
            {"do": "check", "ref": it, "checked": true},
            {"do": "select", "ref": region, "option": "부산"},
            {"do": "click", "ref": submit}
        ]))
        .await;
    assert!(
        done.steps.iter().all(|step| step.status == StepStatus::Ok),
        "{done:#?}"
    );
    assert_eq!(
        navigation(&done.steps[3]),
        Some((a("/echo").as_str(), false))
    );
    assert_eq!(page(&done).title, "전송 결과");
    for shown in ["방식: POST", "항목 수: 7", "홍길동", "busan"] {
        s.sees(shown).await;
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_get_form_sends_its_fields_in_the_query() {
    let s = Session::open("/forms/form-get.html").await;
    s.fill("textbox", "이름", "김노들").await;
    s.fill("textbox", "문의 내용", "배송 문의").await;
    let sent = s.click("button", "제출").await;
    let (url, within_document) = navigation(&sent.steps[0]).expect("a navigation");
    assert!(url.starts_with(&a("/echo?name=")), "{url}");
    assert!(!within_document);
    for shown in ["방식: GET", "항목 수: 6", "김노들", "배송 문의"] {
        s.sees(shown).await;
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn extract_form_lists_the_fields_and_their_values() {
    let s = Session::open("/forms/form-post.html").await;
    s.fill("textbox", "이름", "홍길동").await;
    let form = s.extract(json!({"what": "form"})).await;
    let text = form.text().to_owned();
    let data = form.ok();
    assert_eq!(data.offset, 0);
    assert!(data.total_chars > 0);
    for shown in ["이름", "홍길동", "이메일", "지역", "뉴스레터 수신 동의"] {
        assert!(text.contains(shown), "no {shown:?} in:\n{text}");
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn hangul_reaches_a_field_that_checks_composition() {
    let s = Session::open("/forms/text-input.html").await;
    s.fill("textbox", "한글 이름", "홍길동").await;
    s.click("button", "이름 확인").await;
    s.sees("수락됨: \"홍길동\"").await;

    let search = s.ref_of("combobox", "검색어").await;
    s.run(json!([
        {"do": "click", "ref": search},
        {"do": "type", "text": "서울"}
    ]))
    .await;
    s.sees("추천 검색어 4개").await;
    s.run(json!([
        {"do": "press", "key": "ArrowDown"},
        {"do": "press", "key": "Enter"}
    ]))
    .await;
    s.sees("선택한 검색어: 서울 날씨").await;
}
