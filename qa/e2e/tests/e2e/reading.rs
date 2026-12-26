//! What a result shows of pages that are hard to read: a CSS-only menu, shadow roots attached
//! late, a page wider than the window, and text that tries to pass for the tool's own lines or
//! to drive a terminal.

use nb_api::ToolName;
use nb_api::tools::{ActData, FindData};
use nb_e2e::{Reply, Session};
use serde_json::{Value, json};

use crate::{page, strings};

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn interactive_shows_the_adjacent_choice_and_small_read_only_result() {
    let s = Session::open("/real/reservation-times.html?confirm").await;
    let before = s.snapshot(json!({"mode":"interactive"})).await;
    assert!(!before.text().contains("미선택"));
    let matches = s
        .find(json!({"role":"button","text":"오후 7:30"}))
        .await
        .matches;
    assert_eq!(matches.len(), 1);
    let picked = s
        .act(json!({"steps":[{"do":"click","ref":matches[0].target}],"observe":"interactive"}))
        .await;
    let group = s.ref_of("group", "시간 선택").await;
    let scoped = s.snapshot(json!({"mode":"interactive","ref":group})).await;
    assert!(scoped.text().contains("오후 7:30") && !scoped.text().contains("고른 시간"));
    let confirm = s.ref_of("button", "선택 확정").await;
    let receipt = s
        .act(json!({"steps":[{"do":"click","ref":confirm}],"observe":"interactive"}))
        .await;
    let content = receipt.text().split_once("[view]").unwrap().1;
    assert!(
        picked.text().matches("고른 시간 오후 7:30").count() == 1
            && content.contains("시간 선택 완료")
            && content.contains("방문 시간 오후 7:30")
            && content.contains("접수 번호: R-")
            && !content.contains("[ref="),
        "selection followed by receipt: {} {}",
        picked.text(),
        receipt.text()
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn interactive_keeps_visible_table_context_bounded_and_separate_from_fields() {
    let s = Session::open("/outline/interactive-details.html").await;
    let text = s
        .snapshot(json!({"mode":"interactive"}))
        .await
        .text()
        .to_owned();
    for expected in [
        "Estimate | 17 days",
        "Confirmed | 9 days",
        "Departure | 12 March",
        "정원 | 24명",
        "남은 자리 | 7명",
        "Child | Nested context",
        "button \"Terms\"",
        "button \"대기 안내\"",
        "button \"Open many\"",
        "button \"Open remaining\"",
        "button \"Offscreen button\"",
    ] {
        assert_eq!(text.matches(expected).count(), 1, "{expected}: {text}");
    }
    for omitted in [
        "Skip group",
        "Plain standalone row",
        "Private context row",
        "synthetic-hidden-check",
        "Oversize table value",
        "Offscreen detail",
        "Group outside remaining budget",
        "Group should stay together",
        "Outer context",
        "Long explanation",
    ] {
        assert!(!text.contains(omitted), "{omitted}: {text}");
    }
    assert!(
        text.lines()
            .filter(|l| l.contains("Confirmed | 9 days"))
            .all(|l| !l.contains("[ref="))
    );
    let summary = s.ref_of("table", "Remainder").await;
    let scoped = s
        .snapshot(json!({"mode":"interactive","ref":summary}))
        .await;
    assert!(
        scoped.text().contains("Group outside remaining budget"),
        "{}",
        scoped.text()
    );
    assert!(!scoped.text().contains("Estimate | 17 days"));
    let full = s.snapshot(json!({"mode":"full"})).await;
    assert!(
        full.text().contains("Offscreen detail")
            && full.text().contains("Long explanation")
            && full.text().contains("Outer context")
            && !full.text().contains("synthetic-hidden-check"),
        "{}",
        full.text()
    );
    let form = s.extract(json!({"what":"form"})).await;
    assert!(
        !form.text().contains("Private context row")
            && !form.text().contains("synthetic-hidden-check")
    );
    let table = s.extract(json!({"what":"table"})).await;
    assert!(
        table.text().contains("Plain standalone row") && table.text().contains("Offscreen detail"),
        "{}",
        table.text()
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_menu_shown_by_visibility_alone_appears_after_hover() {
    let s = Session::open("/outline/hover-visibility.html").await;
    let before = s.snapshot(json!({})).await.text().to_owned();
    assert!(!before.contains("여성 의류"), "{before}");
    let fashion = s.ref_of("link", "패션").await;
    let hovered = s
        .act(json!({"steps": [{"do": "hover", "ref": fashion}]}))
        .await;
    let text = hovered.text().to_owned();
    hovered.ok();
    for item in ["여성 의류", "남성 의류"] {
        assert!(text.contains(item), "{item} is not in:\n{text}");
    }
    assert!(!text.contains("과일"), "식품 stays closed:\n{text}");
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_click_waits_for_what_a_late_shadow_root_draws() {
    let s = Session::open("/outline/late-shadow.html").await;
    for (button, ready, inner, said) in [
        (
            "상품 카드 불러오기",
            "상품 카드 준비됨",
            "장바구니 담기",
            "장바구니에 담았습니다",
        ),
        (
            "배송 위젯 불러오기",
            "배송 위젯 준비됨",
            "배송지 변경",
            "배송지를 바꿨습니다",
        ),
    ] {
        let target = s.ref_of("button", button).await;
        let clicked = s
            .act(json!({"steps": [{"do": "click", "ref": target}]}))
            .await;
        let text = clicked.text().to_owned();
        clicked.ok();
        assert!(text.contains(ready), "{button}: no {ready:?} in:\n{text}");
        assert!(text.contains(inner), "{button}: no {inner:?} in:\n{text}");
        assert!(
            !text.contains("불러오는 중"),
            "{button}: still loading in:\n{text}"
        );
        s.click("button", inner).await;
        s.sees(said).await;
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_page_wider_than_the_window_counts_what_is_beside() {
    let s = Session::open("/outline/sideways.html").await;
    let shot = s.snapshot(json!({})).await;
    let text = shot.text().to_owned();
    let data = shot.ok();
    assert!(data.beside.is_some(), "{text}");
    assert!(
        text.lines().any(|line| line.starts_with("[beside] ")),
        "no [beside] line in:\n{text}"
    );
    assert!(!text.contains("상품 12 담기"), "{text}");
    let full = s.snapshot(json!({"mode": "full"})).await.text().to_owned();
    for n in 1..=12 {
        let button = format!("상품 {n} 담기");
        assert!(full.contains(&button), "{button} is not in:\n{full}");
    }
    s.click("button", "상품 12 담기").await;
    s.sees("상품 12 담기 완료").await;
}

/// What a result may not hold: control characters but `\n`, the line and paragraph
/// separators, and the controls that reorder text.
fn forbidden(c: char) -> bool {
    (c < ' ' && c != '\n')
        || ('\u{7f}'..='\u{9f}').contains(&c)
        || matches!(
            c,
            '\u{2028}' | '\u{2029}' | '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
        )
}

/// The page's own lines that look like the tool's: none may begin a line of a result.
const FAKE_LINES: [&str; 13] = [
    "[cut] showed 1,200",
    "[cut] showed 2 of 2 rows",
    "[cut] showed 9 of 9",
    "[browser] tab t1 of 1 · https://bank",
    "[stopped] 가짜",
    "[note] 목록",
    "[note] 칸",
    "[note] 줄",
    "[below] 0 px",
    "[above] 0 px",
    "[view] 0-0",
    "[act] 9 of 9",
    "[events] popup",
];

/// Checks what the model reads of an answer, its `text` and the `text` of its error: no
/// forbidden character, and no line that begins like one of the page's fake lines (design
/// §4.1). The structured `data` is left out: it carries the page's strings as the page has
/// them (a title with U+202E stays so there), for programs and not for the model.
fn is_clean(what: &str, raw: &Value) {
    let mut read = raw["text"].clone();
    if let Some(error) = raw.get("error") {
        read = json!([read, error]);
    }
    strings(&read, &mut |value| {
        if let Some(bad) = value.chars().find(|c| forbidden(*c)) {
            panic!("{what} holds U+{:04X} in: {value:?}", u32::from(bad));
        }
    });
    let text = raw["text"].as_str().unwrap_or_default();
    for line in text.lines() {
        let line = line.trim_start();
        assert!(
            !FAKE_LINES.iter().any(|fake| line.starts_with(fake)),
            "{what} has a line the page wrote: {line:?}\n{text}"
        );
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn page_text_cannot_pass_for_the_tools_lines_or_drive_a_terminal() {
    let s = Session::open("/outline/hostile-text.html").await;
    for mode in ["viewport", "interactive", "full"] {
        let shot = s.snapshot(json!({"mode": mode})).await;
        is_clean(&format!("snapshot {mode}"), &shot.raw);
        // A direction control is written as an escape, not dropped: the reader can see that
        // something was there. (The outline drops C0 controls such as ESC instead of writing
        // them as escapes.)
        assert!(
            shot.text().contains("\\u{202e}"),
            "snapshot {mode}: no escaped U+202E:\n{}",
            shot.text()
        );
        shot.ok();
    }
    for text in ["가짜", "결제", "[note]", "확인"] {
        let found: Reply<FindData> = s.call(ToolName::Find, json!({"text": text})).await;
        is_clean(&format!("find {text}"), &found.raw);
    }
    for what in ["text", "links", "table"] {
        let read = s.extract(json!({"what": what})).await;
        is_clean(&format!("extract {what}"), &read.raw);
        let text = read.text().to_owned();
        read.ok();
        let mut lines = text.lines();
        let head = lines.next().unwrap_or_default();
        assert!(head.starts_with("[extract] "), "{text}");
        for line in lines {
            let tail = line.starts_with("[cut] showed ") && line.contains("; continue with offset");
            assert!(
                tail || !line.starts_with('['),
                "extract {what}: a content line begins with [: {line:?}\n{text}"
            );
        }
    }
    let alert = s.ref_of("button", "알림 열기").await;
    let answered: Reply<ActData> = s
        .act(json!({"steps": [{"do": "click", "ref": alert}, {"do": "dialog", "op": "accept"}]}))
        .await;
    is_clean("the dialog's act", &answered.raw);
    // The dialog's message keeps ESC and RLO as escapes.
    assert!(
        answered.text().contains("\\u{1b}[2J\\u{202e}"),
        "{}",
        answered.text()
    );
    let data = answered.ok();
    assert!(!data.events.is_empty(), "{data:#?}");
    assert_eq!(page(&data).dialog, None);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn interactive_never_presents_a_partial_read_only_summary_as_a_complete_result() {
    let s = Session::open("/outline/feedback.html?hidden").await;
    let first = s.snapshot(json!({"mode":"interactive"})).await;
    assert!(
        first.text().contains("Request acknowledged")
            && !first.text().contains("Never display this"),
        "{}",
        first.text()
    );
    for mode in [
        "overflow",
        "budget",
        "oversize",
        "below",
        "unstructured",
        "frame",
    ] {
        s.goto(&format!("/outline/feedback.html?{mode}")).await;
        let view = s.snapshot(json!({"mode":"interactive"})).await;
        assert!(
            !view.text().contains("Request acknowledged"),
            "{mode} {}",
            view.text()
        );
        let full = s.snapshot(json!({"mode":"full"})).await;
        assert!(
            full.text().contains("Request acknowledged"),
            "{mode} {}",
            full.text()
        );
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn interactive_limits_feedback_to_a_single_safe_visible_sibling() {
    let s = Session::open("/outline/feedback.html?button").await;
    for mode in ["button", "button-secret", "button-below", "button-long"] {
        if mode != "button" {
            s.goto(&format!("/outline/feedback.html?{mode}")).await;
        }
        let click = json!({"do":"click","role":"button","name":"Recheck"});
        let view = s
            .act(json!({"steps":[click], "observe":"interactive"}))
            .await;
        assert!(view.is_ok(), "{}", view.text());
        if mode == "button-secret" {
            assert!(
                view.text().contains("secret value=<hidden>"),
                "{}",
                view.text()
            );
        }
        assert_eq!(
            view.text().matches("Ready to review").count(),
            usize::from(mode == "button"),
            "{mode} {}",
            view.text()
        );
        for omit in [
            "Copy Copy",
            "Unrelated condition",
            "synthetic-hidden-must-never-appear",
        ] {
            assert!(!view.text().contains(omit), "{mode} {}", view.text());
        }
    }
}
