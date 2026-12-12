//! Form controls, submission, Hangul input and synchronous changes to native values.

use nb_api::ErrorCode;
use nb_api::tools::StepStatus;
use nb_e2e::{Session, a};
use serde_json::json;

use crate::{navigation, page};

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn rejected_values_preserve_the_old_values_and_send_no_events() {
    let s = Session::open("/forms/native-values.html").await;
    let read = s.ref_of("button", "값 읽기").await;
    for (role, name, text) in [
        ("date", "날짜", "2026-02-30"),
        ("datetime", "시간", "2026-12-13T24:70"),
        ("colorpicker", "색상", "inherit"),
        ("colorpicker", "색상", "var(--missing)"),
        ("slider", "수량", "99"),
        ("slider", "수량", "3.25"),
        ("date", "고정일", "2026-12-24"),
    ] {
        let target = s.ref_of(role, name).await;
        let failed = s
            .steps(json!([
                {"do": "fill", "ref": target, "text": text},
                {"do": "click", "ref": read}
            ]))
            .await;
        failed.failed(ErrorCode::NotEditable);
        assert_eq!(failed.data().steps[1].status, StepStatus::NotRun);
    }
    s.click("button", "값 읽기").await;
    s.sees("2026-12-13 / 2026-12-13T09:30 / #123456 / 2 / 2026-12-14")
        .await;
    s.sees("이벤트 없음").await;

    s.fill("date", "날짜", "2026-02-28").await;
    s.fill("datetime", "시간", "2026-12-13 12:00:00").await;
    s.fill("colorpicker", "색상", "#ABCDEF").await;
    s.fill("slider", "수량", "3.50").await;
    s.click("button", "값 읽기").await;
    s.sees("2026-02-28 / 2026-12-13T12:00 / #abcdef / 3.5")
        .await;
    s.fill("colorpicker", "색상", "black").await;
    s.click("button", "값 읽기").await;
    s.sees("#000000 / 3.5").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn native_controls_that_reject_a_choice_on_focus_or_change_stop_the_batch() {
    async fn rejected(s: &Session, name: &str, code: ErrorCode) {
        let target = s.ref_of("combobox", name).await;
        let failed = s
            .steps(json!([
                {"do": "select", "ref": target, "option": "오후"},
                {"do": "press", "key": "Enter"}
            ]))
            .await;
        failed.failed(code);
        assert_eq!(failed.data().steps[1].status, StepStatus::NotRun);
    }
    let s = Session::open("/forms/native-values.html").await;
    rejected(&s, "마감", ErrorCode::NotFound).await;
    rejected(&s, "품절", ErrorCode::Disabled).await;
    rejected(&s, "시간대", ErrorCode::NotEditable).await;
    let date = s.ref_of("date", "원래 날짜").await;
    s.steps(json!([{"do": "fill", "ref": date, "text": "2026-12-24"}]))
        .await
        .failed(ErrorCode::NotEditable);
    s.click("button", "값 읽기").await;
    s.sees("2026-12-15 / 오전 / 오전 / 오전 · 이벤트 input change input change")
        .await;

    rejected(&s, "항목 잠금", ErrorCode::Disabled).await;
    rejected(&s, "목록 잠금", ErrorCode::Disabled).await;
    s.click("button", "값 읽기").await;
    s.sees("오후 / 오후 · 전송 항목 0").await;
}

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
    s.fill("textbox", "이름", "김버들").await;
    s.fill("textbox", "문의 내용", "배송 문의").await;
    let sent = s.click("button", "제출").await;
    let (url, within_document) = navigation(&sent.steps[0]).expect("a navigation");
    assert!(url.starts_with(&a("/echo?name=")), "{url}");
    assert!(!within_document);
    for shown in ["방식: GET", "항목 수: 6", "김버들", "배송 문의"] {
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
