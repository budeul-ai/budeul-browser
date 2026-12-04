//! outline/unnamed.html: controls without an accessible name carry a hint, duplicate names are told
//! apart by their context, and both can still be used.

use nb_api::Ref;
use nb_e2e::Session;
use serde_json::json;

/// The ref on an outline line, `[ref=eN]`.
fn ref_on(line: &str) -> Ref {
    let rest = line
        .split_once("[ref=")
        .unwrap_or_else(|| panic!("no ref on {line:?}"))
        .1;
    let id = rest.split_once(']').map_or(rest, |(id, _)| id);
    id.parse()
        .unwrap_or_else(|error| panic!("{id:?} on {line:?}: {error:?}"))
}

/// The lines of `text` that contain every one of `parts`.
fn lines_with<'a>(text: &'a str, parts: &[&str]) -> Vec<&'a str> {
    text.lines()
        .filter(|line| parts.iter().all(|part| line.contains(part)))
        .collect()
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn unnamed_controls_carry_hints_and_still_work() {
    let s = Session::open("/outline/unnamed.html").await;
    let shot = s.snapshot(json!({"mode": "full"})).await;
    let text = shot.text().to_owned();
    shot.ok();
    let edits = lines_with(&text, &["- button [ref=", "hint=\"icon-pencil\""]);
    assert_eq!(edits.len(), 10, "{text}");
    assert_eq!(
        lines_with(&text, &["- button [ref=", "hint=\"icon-trash\""]).len(),
        10,
        "{text}"
    );
    let heart = lines_with(&text, &["- button [ref=", "hint=\"heart\""]);
    assert_eq!(heart.len(), 1, "{text}");
    assert_eq!(
        lines_with(&text, &["- button [ref=", "hint=\"share\""]).len(),
        1,
        "{text}"
    );
    for name in ["\"오늘의 특가 보기\"", "\"이용약관\""] {
        assert_eq!(lines_with(&text, &[name, "clickable"]).len(), 1, "{text}");
    }
    let phone = lines_with(&text, &["- textbox [ref=", "hint=\"받는 분 연락처\""]);
    assert_eq!(phone.len(), 1, "{text}");

    s.run(json!([{"do": "click", "ref": ref_on(heart[0])}]))
        .await;
    s.sees("좋아요를 눌렀습니다").await;
    s.run(json!([{"do": "click", "ref": ref_on(edits[2])}]))
        .await;
    s.sees("행 3 편집: USB-C 케이블").await;
    s.run(json!([{"do": "fill", "ref": ref_on(phone[0]), "text": "010-1234-5678"}]))
        .await;
    s.fill("textbox", "배송 메모", "문 앞").await;
    s.click("button", "입력 확인").await;
    s.sees("연락처: \"010-1234-5678\", 배송 메모: \"문 앞\"")
        .await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn duplicate_names_are_told_apart_by_their_heading() {
    let s = Session::open("/outline/unnamed.html").await;
    let both = s.named(Some("button"), "전체 보기").await;
    assert_eq!(both.len(), 2, "{both:#?}");
    for (found, region) in both.iter().zip(["공지사항", "이벤트"]) {
        let context = found.context.as_deref().unwrap_or_default();
        assert!(context.contains(region), "{both:#?}");
    }
    s.run(json!([{"do": "click", "ref": both[1].target}])).await;
    s.sees("전체 보기: 이벤트").await;

    // The interactive outline keeps the headings, so the two stay apart there too.
    let shot = s.snapshot(json!({"mode": "interactive"})).await;
    let text = shot.text().to_owned();
    shot.ok();
    let at = |part: &str| {
        text.find(part)
            .unwrap_or_else(|| panic!("no {part:?} in:\n{text}"))
    };
    let notices = at("heading \"공지사항\"");
    let events = at("heading \"이벤트\"");
    let first = at("button \"전체 보기\"");
    assert!(notices < first && first < events, "{text}");
}
