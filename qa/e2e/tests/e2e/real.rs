//! qa/fixtures/site/real/: pages built after real sites (Naver Map, a bookshop, a bank's exchange rates,
//! the bot checks of Cloudflare, Google and hCaptcha, Naver's block pages). What they pin:
//! a click reaches a link under its own `::after`; the tiles of a map make no lines and a
//! marker of no size is clicked at what it shows; what no scrolling shows is not counted above
//! the view; names the page draws in parts keep their gaps; a place panel's labels, phone line
//! and the text of its buttons are read; a closed select counts its options; a bot check or a
//! block page is for a person, and a page that only mentions one is not. On the control side:
//! a click on a name written with its gaps works; a click the page has not answered yet says
//! so; a page the server answered as a check takes no input; a call that shows no page still
//! says that it ended on a check.

use nb_api::tools::{FindData, Receipt};
use nb_api::{ErrorCode, ToolName};
use nb_cli::reply::new_call_id;
use nb_e2e::{Session, a, control};
use serde_json::{Value, json};

/// The lines of `text` that hold every one of `parts`.
fn lines_with<'a>(text: &'a str, parts: &[&str]) -> Vec<&'a str> {
    text.lines()
        .filter(|line| parts.iter().all(|part| line.contains(part)))
        .collect()
}

/// The lines under the first line that holds `head`, as far as they are indented deeper.
fn lines_under<'a>(text: &'a str, head: &str) -> Vec<&'a str> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let mut lines = text.lines().skip_while(|line| !line.contains(head));
    let Some(first) = lines.next() else {
        panic!("no line with {head:?} in:\n{text}");
    };
    let depth = indent(first);
    lines.take_while(|line| indent(line) > depth).collect()
}

/// The ref written on `line` as `[ref=eN]`.
fn ref_on(line: &str) -> String {
    let rest = line
        .split_once("[ref=")
        .unwrap_or_else(|| panic!("no ref on {line:?}"))
        .1;
    rest.split_once(']')
        .unwrap_or_else(|| panic!("no end of the ref on {line:?}"))
        .0
        .to_owned()
}

/// The text of a snapshot in `mode`, which must succeed.
async fn outline(s: &Session, mode: &str) -> String {
    let shot = s.snapshot(json!({"mode": mode})).await;
    let text = shot.text().to_owned();
    shot.ok();
    text
}

/// `find` with `arguments`: its text and what it found.
async fn find_text(s: &Session, arguments: Value) -> (String, FindData) {
    let found = s.call::<FindData>(ToolName::Find, arguments).await;
    let text = found.text().to_owned();
    (text, found.ok())
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn repeated_button_names_keep_their_visible_time_across_search_and_click() {
    let s = Session::open("/real/reservation-times.html").await;
    let text = outline(&s, "full").await;
    assert_eq!(
        lines_with(&text, &["button \"오후 6시\"", "hint="]).len(),
        48,
        "{text}"
    );
    // The separate accessible child may be read, but a one-pixel span
    // must never become part of the visible time used for disambiguation.
    assert!(
        lines_with(&text, &["hint=", "보조 문구"]).is_empty(),
        "{text}"
    );
    let slots = lines_with(&text, &["button", "hint=\"오후 7:00\""]);
    assert_eq!(slots.len(), 1, "{text}");
    let (result, data) = find_text(&s, json!({"text": "오후 7:00", "role": "button"})).await;
    assert_eq!(data.total, 1, "{result}");
    assert_eq!(data.matches[0].target.to_string(), ref_on(slots[0]));
    s.run(json!([{"do": "click", "ref": data.matches[0].target}]))
        .await;
    s.sees("고른 시간 오후 7:00").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_click_reaches_a_link_under_its_own_pseudo_element() {
    let s = Session::open("/real/stretched-link.html").await;
    s.sees("아직 누르지 않았습니다.").await;
    s.click("button", "노들섬 사진").await;
    s.sees("사진 열림: 노들섬").await;
    s.click("link", "노들서가").await;
    s.sees("장소 열림: 노들서가").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_tiles_of_a_map_make_no_lines_and_its_markers_are_clicked_at_what_they_show() {
    let s = Session::open("/real/map.html").await;
    for mode in ["viewport", "full"] {
        let text = outline(&s, mode).await;
        assert!(
            !text.lines().any(|line| line.trim() == "- group"),
            "{mode}: a group line with nothing on it:\n{text}"
        );
        let markers: Vec<_> = lines_under(&text, "- application")
            .into_iter()
            .filter(|line| line.contains("clickable"))
            .collect();
        assert_eq!(markers.len(), 3, "{mode}:\n{text}");
    }
    let text = outline(&s, "viewport").await;
    let markers: Vec<String> = lines_under(&text, "- application")
        .into_iter()
        .filter(|line| line.contains("clickable"))
        .map(ref_on)
        .collect();
    for (marker, place) in markers
        .iter()
        .zip(["노들섬", "노들서가", "노들섬 라이브하우스"])
    {
        s.run(json!([{"do": "click", "ref": marker}])).await;
        s.sees(&format!("고른 곳: {place}")).await;
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn what_no_scrolling_shows_is_not_counted_above_the_view() {
    let s = Session::open("/real/skip-links.html").await;
    let top = outline(&s, "viewport").await;
    assert!(lines_with(&top, &["[above]"]).is_empty(), "{top}");
    assert_eq!(
        lines_with(&top, &["[below] 1,525 px more: 1 heading, 1 button"]).len(),
        1,
        "{top}"
    );
    s.run(json!([{"do": "scroll", "by": 900}])).await;
    let lower = outline(&s, "viewport").await;
    assert_eq!(
        lines_with(&lower, &["[above] 900 px more: 1 heading, 2 links"]).len(),
        1,
        "{lower}"
    );
    let (text, found) = find_text(&s, json!({"text": "바로가기", "role": "link"})).await;
    let mut names: Vec<_> = found.matches.iter().map(|m| m.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["본문 바로가기", "주 메뉴 바로가기"], "{text}");
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn names_the_page_draws_in_parts_keep_their_gaps() {
    let s = Session::open("/real/joined-names.html").await;
    let text = outline(&s, "full").await;
    for name in [
        "button \"노들섬 · 복합문화공간\"",
        "button \"운영 중 · 21:00에 운영 종료\"",
        "button \"사진 노들서가 · 문화시설\"",
        "button \"날씨 흐림 · 7° 기온 · 미세 보통\"",
        "button \"길찾기 열기\"",
    ] {
        assert_eq!(lines_with(&text, &[name]).len(), 1, "{name}:\n{text}");
    }
    let texts: Vec<_> = lines_under(&text, "- list")
        .into_iter()
        .map(str::trim_start)
        .filter(|line| line.starts_with("- text"))
        .collect();
    assert_eq!(texts, ["- text \"출발 · 도착\""], "{text}");
    // `find` takes the text with or without the marks.
    for needle in ["노들섬 복합문화공간", "노들섬 · 복합문화공간"] {
        let (found, data) = find_text(&s, json!({"text": needle, "role": "button"})).await;
        assert_eq!(data.matches.len(), 1, "{needle}: {found}");
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_place_panel_reads_its_labels_its_phone_line_and_what_its_buttons_say() {
    let s = Session::open("/real/place-panel.html").await;
    s.sees("02-749-4500").await;
    let text = outline(&s, "viewport").await;
    assert_eq!(
        lines_with(&text, &["text \"전화번호 · 02-749-4500\""]).len(),
        1,
        "{text}"
    );
    // The signs of road works all over the map are no lines of the view.
    let full = outline(&s, "full").await;
    let view_lines = text.lines().count();
    assert!(view_lines < full.lines().count(), "{text}");
    let words = s.extract(json!({"what": "text"})).await;
    let said = words.text().to_owned();
    words.ok();
    assert!(said.contains("주소 서울 용산구 양녕로 445"), "{said}");
    let (found, data) = find_text(&s, json!({"text": "02-749"})).await;
    assert_eq!(data.matches.len(), 1, "{found}");
    assert_eq!(
        lines_with(&found, &["in main [ref=", "in iframe \"장소 정보\""]).len(),
        1,
        "{found}"
    );
    // An advertisement in the list says so of itself.
    assert!(!lines_with(&full, &["- listitem ad"]).is_empty(), "{full}");
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn snapshot_of_a_place_panel_preserves_child_refs_and_continuation() {
    let s = Session::open("/real/place-panel.html").await;
    s.sees("02-749-4500").await;
    let whole = outline(&s, "viewport").await;
    let root = ref_on(lines_with(&whole, &["iframe \"장소 정보\""])[0]);
    let close = ref_on(lines_with(&whole, &["button \"페이지 닫기\""])[0]);
    for mode in ["viewport", "full", "interactive"] {
        let scoped = s.snapshot(json!({"ref": root, "mode": mode})).await;
        assert!(scoped.text().contains(&format!("[scope] {root}")));
        assert!(
            scoped
                .text()
                .contains(&format!("button \"페이지 닫기\" [ref={close}]"))
        );
        assert!(!scoped.text().contains("장소 검색 결과"));
        scoped.ok();
    }
    let first = s
        .snapshot(json!({"ref": root, "mode": "full", "max_chars": 1000}))
        .await
        .ok();
    let id = first.view.snapshot_id;
    let rest = s
        .snapshot(json!({"snapshot_id": id, "offset": first.cut.unwrap().next_offset}))
        .await;
    assert!(rest.text().contains(&format!("[scope] {root}")));
    assert!(!rest.text().contains("장소 검색 결과"));
    rest.ok();
    s.run(json!([{"do": "click", "ref": close}])).await;
    s.goto(&a("/forms/form-post.html")).await;
    s.snapshot(json!({"ref": root}))
        .await
        .failed(ErrorCode::StaleRef);
}

/// A search may have produced its results even though the model guessed the wrong label.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_missing_result_label_reports_the_input_and_how_to_read_its_panel() {
    let s = Session::open("/real/place-panel.html").await;
    s.sees("02-749-4500").await;
    let reply = s.act(json!({
        "steps": [{"do":"wait","ms":1}], "until":{"text":"nonexistent result marker"}, "observe":"none"
    })).await;
    let err = reply.failed(ErrorCode::Timeout);
    assert!(err.message.contains("steps already ran"));
    let (_, frame) = err
        .message
        .split_once("\"장소 정보\"")
        .expect("a result panel in the timeout");
    let panel = ref_on(frame);
    assert_eq!(reply.data().steps[0].status, nb_api::tools::StepStatus::Ok);
    let scoped = s.snapshot(json!({"ref": panel})).await;
    assert!(scoped.text().contains("02-749-4500"));
    scoped.ok();
}

/// The pages that are a bot check or a block page, whose check it is, and whether it is known
/// by a frame (`true`) or by the page's title or words.
const CHECKS: [(&str, &str, bool); 10] = [
    ("/real/bot-check-title.html", "Cloudflare", false),
    ("/real/bot-check-cloudflare.html", "Cloudflare", false),
    ("/real/turnstile-form.html", "Cloudflare", true),
    ("/real/recaptcha-checkbox.html", "reCAPTCHA", true),
    ("/real/recaptcha-enterprise.html", "reCAPTCHA", true),
    ("/real/recaptcha-challenge.html", "reCAPTCHA", true),
    (
        "/real/recaptcha-enterprise-challenge.html",
        "reCAPTCHA",
        true,
    ),
    ("/real/hcaptcha.html", "hCaptcha", true),
    ("/real/block-page.html", "Naver", false),
    ("/real/captcha-question.html", "Naver", false),
];

/// The note a bot check gets, for the check of `whose`.
fn note(whose: &str) -> String {
    format!(
        "[note] this looks like a bot check or a block page ({whose}); it is for a person, not \
         for you: do not try to pass it, call request_help"
    )
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_bot_check_or_a_block_page_is_for_a_person() {
    for (page, whose, by_frame) in CHECKS {
        let s = Session::open(page).await;
        let text = outline(&s, "viewport").await;
        let note = note(whose);
        assert_eq!(lines_with(&text, &[&note]).len(), 1, "{page}:\n{text}");
        if by_frame {
            let frame = lines_with(&text, &["- iframe", "[bot check: for a person]"]);
            assert_eq!(frame.len(), 1, "{page}:\n{text}");
            let inside = lines_under(&text, frame[0]);
            assert!(
                !inside.iter().any(|line| line.contains("[ref=")),
                "{page}: a ref inside the check:\n{text}"
            );
            assert!(
                !frame[0].contains("[ref="),
                "{page}: the frame has a ref:\n{text}"
            );
        } else {
            assert!(
                lines_with(&text, &["[ref="]).is_empty(),
                "{page}: a ref on a page that is a check:\n{text}"
            );
        }
        let (found, data) = find_text(&s, json!({"text": "확인"})).await;
        assert_eq!(lines_with(&found, &[&note]).len(), 1, "{page}: {found}");
        if !by_frame {
            assert!(data.matches.is_empty(), "{page}: {found}");
        }
        drop(s);
    }
}

/// A call that shows no page and waited for an address (a search on Gmarket can end on a
/// Cloudflare check) still says, once, that the page it ended on is a check, in the words of
/// the outline's note, and so does `extract` there. Known by the title, by the server's
/// answer, by a frame and by the words of a block page; an ordinary page says nothing.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_call_that_shows_no_page_still_says_it_ended_on_a_check() {
    for (page, glob, whose) in [
        (
            "/real/bot-check-cloudflare.html",
            "*bot-check*",
            Some("Cloudflare"),
        ),
        ("/challenge?status=403", "*challenge*", Some("Cloudflare")),
        (
            "/real/turnstile-form.html",
            "*turnstile*",
            Some("Cloudflare"),
        ),
        ("/real/block-page.html", "*block-page*", Some("Naver")),
        ("/forms/form-post.html", "*form-post*", None),
    ] {
        let s = Session::open("/index.html").await;
        let reply = s
            .act(json!({
                "steps": [{"do": "goto", "url": a(page)}],
                "observe": "none",
                "until": {"url": glob},
            }))
            .await;
        let text = reply.text().to_owned();
        let data = reply.ok();
        assert!(text.contains("\n[until] ok after "), "{page}:\n{text}");
        assert!(!text.contains("[browser]"), "{page}:\n{text}");
        assert_eq!(data.bot_check.as_deref(), whose, "{page}:\n{text}");
        let Some(whose) = whose else {
            assert!(lines_with(&text, &["[note]"]).is_empty(), "{page}:\n{text}");
            let read = s.extract(json!({"what": "text"})).await;
            assert!(!read.text().contains("[note]"), "{page}: {}", read.text());
            continue;
        };
        let note = note(whose);
        assert_eq!(
            lines_with(&text, &["[note]"]),
            [note.as_str()],
            "{page}:\n{text}"
        );
        assert!(text.ends_with(&format!("{note}\n")), "{page}:\n{text}");
        for what in ["text", "form"] {
            let read = s.extract(json!({"what": what})).await;
            let text = read.text().to_owned();
            read.ok();
            assert_eq!(
                text.lines().nth(1),
                Some(note.as_str()),
                "{page} {what}:\n{text}"
            );
        }
        drop(s);
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_page_that_only_mentions_a_check_or_hides_one_carries_no_note() {
    for page in ["/real/recaptcha-badge.html", "/real/about-blocks.html"] {
        let s = Session::open(page).await;
        for mode in ["viewport", "full"] {
            let text = outline(&s, mode).await;
            assert!(
                lines_with(&text, &["[note]"]).is_empty(),
                "{page} {mode}:\n{text}"
            );
            assert!(
                lines_with(&text, &["[bot check"]).is_empty(),
                "{page} {mode}:\n{text}"
            );
        }
        drop(s);
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_closed_select_counts_its_options_and_one_is_chosen_by_its_name() {
    let s = Session::open("/real/collapsed-selects.html").await;
    let text = outline(&s, "full").await;
    let from = lines_with(&text, &["combobox \"환율을 계산할 국가를 선택\""]);
    assert_eq!(from.len(), 1, "{text}");
    assert!(from[0].contains("options=30"), "{text}");
    assert_eq!(
        lines_with(
            &text,
            &["combobox \"전환 환율을 계산할 국가를 선택\"", "options=27"]
        )
        .len(),
        1,
        "{text}"
    );
    assert!(lines_with(&text, &["- option"]).is_empty(), "{text}");
    let form = s.extract(json!({"what": "form"})).await;
    let fields = form.text().to_owned();
    form.ok();
    for option in ["미국", "카자흐스탄", "싱가포르"] {
        assert!(fields.contains(option), "{option}: {fields}");
    }
    let (found, data) = find_text(&s, json!({"text": "카자흐스탄"})).await;
    assert_eq!(data.matches.len(), 1, "{found}");
    assert!(
        found.contains("in combobox \"환율을 계산할 국가를 선택\""),
        "{found}"
    );
    let from = ref_on(from[0]);
    s.run(json!([{"do": "select", "ref": from, "option": "카자흐스탄"}]))
        .await;
    s.sees("from: 카자흐스탄").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn what_buttons_say_is_text_and_a_match_is_placed_under_its_own_heading() {
    let s = Session::open("/real/directions.html").await;
    let words = s.extract(json!({"what": "text"})).await;
    let said = words.text().to_owned();
    words.ok();
    assert!(
        said.lines()
            .any(|line| line.contains("최적") && line.contains("19분")),
        "every route is a button, and says what it is:\n{said}"
    );
    drop(s);
    let s = Session::open("/real/result-list.html").await;
    let (found, _) = find_text(&s, json!({"text": "소년이 온다", "role": "link"})).await;
    assert!(
        lines_with(&found, &["빠른분야찾기"]).is_empty(),
        "a heading of the side column: {found}"
    );
    assert!(!lines_with(&found, &["in item 1 of"]).is_empty(), "{found}");
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_name_written_with_its_gaps_is_still_the_element_s_name() {
    let s = Session::open("/real/joined-names.html").await;
    let text = outline(&s, "viewport").await;
    let buttons: Vec<String> = lines_under(&text, "- list")
        .into_iter()
        .filter(|line| line.trim_start().starts_with("- button"))
        .map(ref_on)
        .collect();
    assert_eq!(buttons.len(), 5, "{text}");
    for button in buttons {
        let done = s.steps(json!([{"do": "click", "ref": button}])).await;
        assert!(done.is_ok(), "{button}: {}", done.text());
        s.sees("눌렀습니다").await;
        s.run(json!([{"do": "wait", "ms": 10}])).await;
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_delayed_route_returns_its_panel_in_the_click_observation() {
    let s = Session::open("/real/late-route.html").await;
    let go = s.ref_of("button", "길찾기").await;
    let clicked = s.steps(json!([{"do": "click", "ref": go}])).await;
    let text = clicked.text().to_owned();
    let data = clicked.ok();
    assert!(
        !data.steps[0].receipts.contains(&Receipt::NoChange),
        "{text}"
    );
    assert!(
        text.contains("/real/late-route.html?directions=transit")
            && text.contains("- heading \"길찾기\" [level=1]")
            && text.contains("textbox \"출발지\"")
            && text.contains("textbox \"도착지\""),
        "{text}"
    );
    drop(s);
    // A click the page answers at once has no such line.
    let s = Session::open("/real/stretched-link.html").await;
    let photo = s.ref_of("button", "노들섬 사진").await;
    let clicked = s.steps(json!([{"do": "click", "ref": photo}])).await;
    let text = clicked.text().to_owned();
    let data = clicked.ok();
    assert!(
        !data.steps[0].receipts.contains(&Receipt::NoChange),
        "{text}"
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_page_the_server_answered_as_a_check_takes_no_input() {
    for status in [403, 429, 503] {
        let s = Session::open(&format!("/challenge?status={status}")).await;
        let text = outline(&s, "viewport").await;
        assert_eq!(
            lines_with(&text, &[&note("Cloudflare")]).len(),
            1,
            "{status}:\n{text}"
        );
        for steps in [
            json!([{"do": "press", "key": "Enter"}]),
            json!([{"do": "type", "text": "노트북"}]),
        ] {
            let refused = s.steps(steps.clone()).await;
            refused.failed(ErrorCode::BotCheck);
            assert!(
                refused.text().contains("request_help"),
                "{status} {steps}: {}",
                refused.text()
            );
            // `preflight` does not refuse a page the server answered as a check; only the step
            // does. What `preflight` says is printed for the report, not checked.
            let planned = control::preflight(
                &new_call_id("e2e-check").unwrap_or_else(|error| panic!("{error}")),
                &json!({"steps": steps}),
            )
            .await;
            let verdicts = planned.as_ref().map(|plan| {
                plan.steps
                    .iter()
                    .map(|step| step.verdict)
                    .collect::<Vec<_>>()
            });
            println!("{status} {steps}: preflight {verdicts:?}");
        }
        drop(s);
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn find_within_a_place_panel_limits_repeated_controls_to_the_selected_frame() {
    let s = Session::open("/real/place-panel.html").await;
    let panel = s.ref_of("iframe", "장소 정보").await;
    let query = json!({"ref":panel, "role":"button", "text":"저장"});
    let all = s.find(json!({"role":"button","text":"저장"})).await;
    let saved = s.find(query.clone()).await;
    assert!(all.total > 1);
    assert_eq!(saved.total, 1);
    assert!(all.matches.contains(&saved.matches[0]));
    let phone = s.find(json!({"ref":panel,"text":"02-749"})).await;
    assert_eq!(phone.matches[0].ref_role.as_deref(), Some("main"));
    let empty = s.find(json!({"ref":panel, "text":"지도 홈"})).await;
    assert_eq!(empty.total, 0);
    s.run(json!([{"do":"tab","op":"new"}])).await;
    s.call::<FindData>(ToolName::Find, query.clone())
        .await
        .failed(ErrorCode::UnknownRef);
    s.run(json!([{"do":"tab","op":"close"}])).await;
    s.goto("/index.html").await;
    s.call::<FindData>(ToolName::Find, query)
        .await
        .failed(ErrorCode::StaleRef);
}
