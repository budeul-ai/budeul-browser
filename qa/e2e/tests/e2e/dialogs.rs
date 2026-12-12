//! dialogs/dialogs.html, dialogs/dialogs-onload.html, dialogs/dialogs-leave.html: JavaScript
//! dialogs.

use nb_api::ErrorCode;
use nb_api::control::GuardCategory;
use nb_api::tools::{DialogKind, OpenDialog, PageEvent, StepStatus};
use nb_e2e::{Session, a};
use serde_json::json;

use crate::page;

fn dialog(kind: DialogKind, message: &str) -> PageEvent {
    PageEvent::Dialog {
        kind,
        message: message.to_owned(),
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn alert_confirm_and_prompt_are_answered_by_dialog_steps() {
    let s = Session::open("/dialogs/dialogs.html").await;
    let cases = [
        (
            "알림 열기",
            json!({"do": "dialog", "op": "accept"}),
            DialogKind::Alert,
            "저장되었습니다.",
            "alert을 닫았습니다",
        ),
        (
            "확인 열기",
            json!({"do": "dialog", "op": "dismiss"}),
            DialogKind::Confirm,
            "계속하시겠습니까?",
            "confirm 결과: false",
        ),
        (
            "확인 열기",
            json!({"do": "dialog", "op": "accept"}),
            DialogKind::Confirm,
            "계속하시겠습니까?",
            "confirm 결과: true",
        ),
        (
            "입력 열기",
            json!({"do": "dialog", "op": "accept", "text": "김버들"}),
            DialogKind::Prompt,
            "받는 분 이름을 입력하세요.",
            "prompt 결과: \"김버들\"",
        ),
        (
            "입력 열기",
            json!({"do": "dialog", "op": "dismiss"}),
            DialogKind::Prompt,
            "받는 분 이름을 입력하세요.",
            "prompt 결과: null",
        ),
    ];
    for (button, answer, kind, message, outcome) in cases {
        let target = s.ref_of("button", button).await;
        let done = s.run(json!([{"do": "click", "ref": target}, answer])).await;
        assert!(
            done.events.contains(&dialog(kind, message)),
            "{button}: {done:#?}"
        );
        assert_eq!(page(&done).dialog, None);
        s.sees(outcome).await;
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn an_open_dialog_stops_the_batch_until_it_is_answered() {
    let s = Session::open("/dialogs/dialogs.html").await;
    let alert = s.ref_of("button", "알림 열기").await;
    let confirm = s.ref_of("button", "확인 열기").await;
    let stopped = s
        .steps(json!([
            {"do": "click", "ref": alert},
            {"do": "click", "ref": confirm}
        ]))
        .await;
    stopped.failed(ErrorCode::DialogOpen);
    let data = stopped.data();
    assert_eq!(data.steps[0].status, StepStatus::Ok);
    assert_ne!(data.steps[1].status, StepStatus::Ok);
    let open = Some(OpenDialog {
        kind: DialogKind::Alert,
        message: "저장되었습니다.".to_owned(),
    });
    assert_eq!(page(data).dialog, open);
    // The header of any later result says so too.
    let shot = s.snapshot(json!({})).await.ok();
    assert_eq!(shot.page.dialog, open);

    let answered = s.run(json!([{"do": "dialog", "op": "accept"}])).await;
    assert_eq!(page(&answered).dialog, None);
    s.sees("alert을 닫았습니다").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn an_alert_that_blocks_load_ends_the_wait() {
    let s = Session::open("/dialogs/dialogs.html").await;
    let link = s.ref_of("link", "회원 전용 페이지로 이동").await;
    let done = s
        .run(json!([
            {"do": "click", "ref": link},
            {"do": "dialog", "op": "accept"}
        ]))
        .await;
    assert!(
        done.events
            .contains(&dialog(DialogKind::Alert, "로그인이 필요한 서비스입니다.")),
        "{done:#?}"
    );
    assert!(
        done.elapsed_ms < 9_000,
        "{} ms: the dialog should end the wait, not the step limit",
        done.elapsed_ms
    );
    s.sees("회원 전용 페이지에서 돌아왔습니다").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn leaving_unsaved_text_asks_beforeunload() {
    let s = Session::open("/dialogs/dialogs-leave.html").await;
    let body = s.ref_of("textbox", "내용").await;
    // A real click first: Chromium asks beforeunload only after a user gesture.
    s.run(json!([
        {"do": "click", "ref": body},
        {"do": "fill", "ref": body, "text": "임시 글"}
    ]))
    .await;
    s.sees("저장하지 않은 변경 사항이 있습니다").await;

    let leave = json!({"do": "goto", "url": a("/index.html")});
    let stayed = s
        .run(json!([leave, {"do": "dialog", "op": "dismiss"}]))
        .await;
    assert!(
        stayed.events.iter().any(|event| matches!(
            event,
            PageEvent::Dialog {
                kind: DialogKind::Beforeunload,
                ..
            }
        )),
        "{stayed:#?}"
    );
    assert_eq!(page(&stayed).url, a("/dialogs/dialogs-leave.html"));
    s.sees("저장하지 않은 변경 사항이 있습니다").await;

    s.run(json!([leave, {"do": "dialog", "op": "accept"}]))
        .await;
    s.sees("budeul-browser fixture 사이트").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn closing_a_tab_does_not_ask_beforeunload() {
    let s = Session::open("/dialogs/dialogs-leave.html").await;
    let body = s.ref_of("textbox", "내용").await;
    s.run(json!([
        {"do": "click", "ref": body},
        {"do": "fill", "ref": body, "text": "임시 글"}
    ]))
    .await;
    let other = s
        .run(json!([{"do": "tab", "op": "new", "url": a("/index.html")}]))
        .await;
    let other = page(&other).tab;
    let closed = s
        .act(json!({
            "tab": other,
            "steps": [{"do": "tab", "op": "close", "id": s.tab()}]
        }))
        .await
        .ok();
    assert!(
        !closed
            .events
            .iter()
            .any(|event| matches!(event, PageEvent::Dialog { .. })),
        "{closed:#?}"
    );
    assert_eq!(page(&closed).tabs, 1);
    assert_eq!(page(&closed).dialog, None);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_dialog_opened_on_mousedown_leaves_no_button_pressed() {
    for (op, result) in [
        ("accept", "취소 결과: true"),
        ("dismiss", "취소 결과: false"),
    ] {
        let s = Session::open("/dialogs/dialog-mousedown.html").await;
        let cancel = s.ref_of("button", "주문 취소").await;
        // "주문 취소" is destructive: a person approves it, and the token also covers the
        // dialog that follows.
        let (answered, asked) = s
            .run_approved(
                json!([
                    {"do": "click", "ref": cancel},
                    {"do": "dialog", "op": op}
                ]),
                "e2e",
            )
            .await;
        assert_eq!(asked.facts.category, Some(GuardCategory::Destructive));
        assert!(
            answered
                .events
                .contains(&dialog(DialogKind::Confirm, "주문을 취소할까요?")),
            "{answered:#?}"
        );
        s.sees(result).await;
        // No step leaves a button pressed, as the page sees it too (drag handlers armed by
        // mousedown wait for a mouseup). Chromium drops input while the dialog is open, so
        // the driver sends the release once it has closed, at the point of the press; the
        // page gets no click, whichever the answer: a person who answers a question the
        // press raised has not asked for the click as well.
        s.sees("누름 1, 뗌 1, 클릭 0").await;
        s.lacks("클릭 1").await;
        let other = s.ref_of("button", "다른 버튼").await;
        s.run(json!([{"do": "hover", "ref": other}])).await;
        s.sees("눌린 마우스 버튼: 없음").await;
        s.run(json!([{"do": "click", "ref": other}])).await;
        s.sees("다른 버튼을 눌렀습니다").await;
        drop(s);
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_dialog_opened_on_keydown_leaves_no_key_pressed() {
    let s = Session::open("/dialogs/dialog-mousedown.html").await;
    let memo = s.ref_of("textbox", "주문 메모").await;
    let answered = s
        .run(json!([
            {"do": "click", "ref": memo},
            {"do": "press", "key": "Enter"},
            {"do": "dialog", "op": "dismiss"}
        ]))
        .await;
    assert!(
        answered
            .events
            .contains(&dialog(DialogKind::Confirm, "이대로 주문할까요?")),
        "{answered:#?}"
    );
    s.sees("주문 결과: false").await;
    s.sees("Enter: 떼어짐").await;
}
