//! secrets/secrets.html: secret values are never shown, and the agent cannot write into secret
//! fields.

use nb_api::tools::{ActData, FindData, HIDDEN, Step, StepStatus};
use nb_api::{ErrorCode, ToolName};
use nb_cli::reply::new_call_id;
use nb_e2e::{Reply, Session};
use serde_json::{Value, json};

use crate::{page, strings};

/// Values the page script puts into secret fields; long enough to look for anywhere.
const LONG_SECRETS: [&str; 2] = ["Fixture-Pass-7391", "4111 1111 1111 1111"];

/// The lines of `text` that name `field`: its label, its control, or both.
fn lines_of<'a>(text: &'a str, field: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = text.lines().filter(|line| line.contains(field)).collect();
    assert!(!lines.is_empty(), "no line for {field:?} in:\n{text}");
    lines
}

/// Values too short to look for as plain substrings: a ref such as `e739`, a time such as
/// `739 ms` or a height such as `739 px` can hold the same digits.
const SHORT_SECRETS: [&str; 2] = ["482913", "739"];

/// What may follow a number in a text line that is not a field's value.
const UNITS: [&str; 3] = [" ms", " px", " chars"];

/// Checks the whole answer, `text` and `data`, for every secret value.
fn shows_no_secret(what: &str, raw: &Value) {
    let whole = raw.to_string();
    for secret in LONG_SECRETS {
        assert!(!whole.contains(secret), "{what} shows {secret:?}: {whole}");
    }
    shows_no_short_secret(what, raw, &SHORT_SECRETS);
}

/// Checks `text` and every string of `data` for values too short to look for as substrings:
/// none may stand alone, except as a number with a unit in a text line.
fn shows_no_short_secret(what: &str, raw: &Value, secrets: &[&str]) {
    let text = raw["text"].as_str().unwrap_or_default();
    for &secret in secrets {
        for line in text.lines() {
            for after in alone(line, secret) {
                assert!(
                    UNITS.iter().any(|unit| after.starts_with(unit)),
                    "{what} shows {secret:?}: {line}"
                );
            }
        }
        strings(&raw["data"], &mut |value| {
            assert!(
                alone(value, secret).is_empty(),
                "{what} shows {secret:?} in its data: {value}"
            );
        });
    }
}

/// What follows each place where `secret` stands alone in `text`, not inside a longer word or
/// number.
fn alone<'a>(text: &'a str, secret: &str) -> Vec<&'a str> {
    text.match_indices(secret)
        .filter_map(|(at, _)| {
            let after = &text[at + secret.len()..];
            let joined = text[..at]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
                || after.chars().next().is_some_and(char::is_alphanumeric);
            (!joined).then_some(after)
        })
        .collect()
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn secret_values_never_appear_in_results() {
    let s = Session::open("/secrets/secrets.html").await;
    let fill = s.ref_of("button", "시험 값 채우기").await;
    let clicked = s
        .act(json!({"steps": [{"do": "click", "ref": fill}], "observe": "interactive"}))
        .await;
    shows_no_secret("the act observation", &clicked.raw);
    clicked.ok();
    s.sees("시험 값을 채웠습니다").await;

    let shot = s.snapshot(json!({"mode": "full"})).await;
    shows_no_secret("the snapshot", &shot.raw);
    for field in ["인증번호 6자리", "보안 코드 (CVC)"] {
        assert!(
            lines_of(shot.text(), field)
                .iter()
                .any(|line| line.contains("secret value=<hidden>")),
            "{field} should show as a filled secret:\n{}",
            shot.text()
        );
    }
    let form = s.extract(json!({"what": "form"})).await;
    shows_no_secret("extract form", &form.raw);
    for field in ["비밀번호", "카드 번호", "인증번호 6자리", "보안 코드 (CVC)"] {
        let found = s
            .call::<FindData>(ToolName::Find, json!({"text": field}))
            .await;
        shows_no_secret("find", &found.raw);
    }
    // Ordinary fields keep their values.
    for (field, value) in [
        ("아이디", "nodeul_user"),
        ("카드 소유자 이름", "HONG GILDONG"),
        ("유효기간 (MM/YY)", "12/29"),
    ] {
        let lines = lines_of(form.text(), field);
        assert!(lines.iter().any(|line| line.contains(value)), "{lines:#?}");
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn secret_fields_refuse_text_but_take_enter() {
    let s = Session::open("/secrets/secrets.html").await;
    let password = s.ref_of("textbox", "비밀번호").await;
    s.steps(json!([{"do": "fill", "ref": password, "text": "x"}]))
        .await
        .failed(ErrorCode::SecretField);
    for (field, step) in [
        ("인증번호 6자리", json!({"do": "type", "text": "1"})),
        ("카드 번호", json!({"do": "press", "key": "a"})),
        ("보안 코드 (CVC)", json!({"do": "type", "text": "739"})),
    ] {
        let target = s.ref_of("textbox", field).await;
        s.run(json!([{"do": "click", "ref": target}])).await;
        s.steps(json!([step])).await.failed(ErrorCode::SecretField);
    }
    // cc-name and cc-exp are not secret.
    s.fill("textbox", "카드 소유자 이름", "HONG GILDONG").await;
    s.fill("textbox", "유효기간 (MM/YY)", "12/29").await;

    // Enter is not a printable key: it submits the sign-in form.
    let sent = s
        .run(json!([
            {"do": "click", "ref": password},
            {"do": "press", "key": "Enter"}
        ]))
        .await;
    assert_eq!(page(&sent).title, "로그인 요청 접수");
}

/// The text a result echoes for step `index`: of a `fill` or `type`.
fn echoed(data: &ActData, index: usize) -> &str {
    match &data.steps[index].step {
        Step::Fill { text, .. } | Step::Type { text } => text,
        other => panic!("step {index} is not a fill or type: {other:?}"),
    }
}

/// Checks that `reply` failed with `secret_field`, that the step that failed is `<hidden>`
/// where it echoes text, and that `sent` appears nowhere in the answer.
fn kept_out(reply: &Reply<ActData>, sent: &str) {
    reply.failed(ErrorCode::SecretField);
    assert!(
        !reply.raw.to_string().contains(sent),
        "the answer holds the text kept out: {}",
        reply.raw
    );
    let data = reply.data();
    for (index, step) in data.steps.iter().enumerate() {
        if step.status != StepStatus::Ok
            && matches!(step.step, Step::Fill { .. } | Step::Type { .. })
        {
            assert_eq!(echoed(data, index), HIDDEN, "step {}", index + 1);
        }
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn fields_that_turn_secret_when_focused_refuse_text() {
    let s = Session::open("/secrets/secret-on-focus.html").await;
    for (field, text) in [("비밀번호", "On-Focus-Pass-1"), ("인증번호", "604213")] {
        let target = s.ref_of("textbox", field).await;
        let filled = s
            .steps(json!([{"do": "fill", "ref": target, "text": text}]))
            .await;
        kept_out(&filled, text);
    }
    // Again from a fresh page, by a click and typing.
    s.goto("/secrets/secret-on-focus.html").await;
    for (field, text) in [("비밀번호", "On-Focus-Pass-2"), ("인증번호", "604214")] {
        let target = s.ref_of("textbox", field).await;
        let typed = s
            .steps(json!([{"do": "click", "ref": target}, {"do": "type", "text": text}]))
            .await;
        kept_out(&typed, text);
        assert_eq!(typed.data().steps[0].status, StepStatus::Ok);
    }
    s.sees("password 0, otp 0").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_focus_that_moves_into_a_secret_field_stops_the_typing() {
    // After six digits the page moves the focus to the back half, a password field.
    let s = Session::open("/secrets/secret-advance.html").await;
    let front = s.ref_of("textbox", "주민등록번호 앞 6자리").await;
    let typed = s
        .steps(json!([{"do": "click", "ref": front}, {"do": "type", "text": "9001011234567"}]))
        .await;
    kept_out(&typed, "1234567");
    assert!(
        typed.text().contains("2 type <hidden> failed:"),
        "{}",
        typed.text()
    );
    s.sees("뒷자리 입력란에 들어온 글자 수: 0").await;
    drop(s);

    // Enter in the id field moves the focus to the password field.
    let s = Session::open("/secrets/secret-enter.html").await;
    let id = s.ref_of("textbox", "아이디").await;
    let typed = s
        .steps(json!([{"do": "click", "ref": id}, {"do": "type", "text": "nodeul\nEnter-Pass-3"}]))
        .await;
    kept_out(&typed, "Enter-Pass-3");
    s.sees("비밀번호 입력란에 들어온 글자 수: 0").await;
    drop(s);

    // The page moves the focus on keydown, before the character goes in.
    let s = Session::open("/secrets/secret-keydown.html").await;
    let branch = s.ref_of("textbox", "지점 번호 4자리").await;
    s.run(json!([{"do": "fill", "ref": branch, "text": "1234"}]))
        .await;
    let typed = s
        .steps(json!([{"do": "click", "ref": branch}, {"do": "type", "text": "5"}]))
        .await;
    kept_out(&typed, "\"5\"");
    assert!(typed.text().contains("kept out of it"), "{}", typed.text());
    s.sees("비밀번호 칸에 들어온 글자 수: 0").await;
    let pressed = s
        .steps(json!([{"do": "click", "ref": branch}, {"do": "press", "key": "5"}]))
        .await;
    pressed.failed(ErrorCode::SecretField);
    s.sees("비밀번호 칸에 들어온 글자 수: 0").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn secret_values_in_names_cells_and_groups_are_hidden() {
    let s = Session::open("/secrets/secret-names.html").await;
    let check = |what: &str, raw: &Value| shows_no_short_secret(what, raw, &SHORT_SECRETS);
    for mode in ["viewport", "interactive", "full"] {
        let shot = s.snapshot(json!({"mode": mode})).await;
        check(&format!("snapshot {mode}"), &shot.raw);
        shot.ok();
    }
    for text in [
        "보안 코드",
        "인증번호",
        "확인",
        "보안 코드 다시 입력",
        "카드",
    ] {
        let found = s
            .call::<FindData>(ToolName::Find, json!({"text": text}))
            .await;
        check(&format!("find {text}"), &found.raw);
    }
    for what in ["text", "form", "table"] {
        let read = s.extract(json!({"what": what})).await;
        check(&format!("extract {what}"), &read.raw);
        read.ok();
    }
    // The paragraph where the page prints the card number itself stays: it is page text.
    let page = s.page_text().await;
    assert!(page.contains("4111 1111 1111 1111"), "{page}");
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn fields_masked_by_style_are_secret() {
    let s = Session::open("/secrets/text-security.html").await;
    let shot = s.snapshot(json!({"mode": "full"})).await;
    shows_no_short_secret("the snapshot", &shot.raw, &["4821"]);
    let text = shot.text().to_owned();
    for field in ["계좌 비밀번호", "카드 비밀번호 앞 두 자리"] {
        assert!(
            lines_of(&text, field)
                .iter()
                .any(|line| line.contains(" secret")),
            "{field} should be secret:\n{text}"
        );
    }
    assert!(
        lines_of(&text, "메모")
            .iter()
            .any(|line| line.contains("value=\"보이는 값\"")),
        "{text}"
    );
    assert!(text.contains("110-123-456789"), "{text}");

    let pin = s.ref_of("textbox", "계좌 비밀번호").await;
    let filled = s
        .steps(json!([{"do": "fill", "ref": pin, "text": "1111"}]))
        .await;
    kept_out(&filled, "\"1111\"");
    let card = s.ref_of("textbox", "카드 비밀번호 앞 두 자리").await;
    let typed = s
        .steps(json!([{"do": "click", "ref": card}, {"do": "type", "text": "12"}]))
        .await;
    typed.failed(ErrorCode::SecretField);
    s.sees("입력된 글자 수: 4/0").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn echoed_text_is_cut_and_hidden_where_it_did_not_go_in() {
    let s = Session::open("/secrets/secrets.html").await;
    let name = s.ref_of("textbox", "카드 소유자 이름").await;
    let long = "HONG GILDONG ".repeat(5);
    let filled = s
        .steps(json!([{"do": "fill", "ref": name, "text": long}]))
        .await;
    assert!(!filled.raw.to_string().contains(&long), "{}", filled.raw);
    let data = filled.ok();
    let shown: String = long.chars().take(40).collect();
    assert_eq!(echoed(&data, 0), format!("{shown}… (65 chars)"));

    // A fill kept out of a secret field and a fill that never ran: both hidden. The refused
    // text is not in the journal either.
    let password = s.ref_of("textbox", "비밀번호").await;
    let call_id = new_call_id("e2e-journal-secret").unwrap();
    let stopped: Reply<ActData> = s
        .call_as(
            call_id.clone(),
            ToolName::Act,
            json!({"steps": [
                {"do": "fill", "ref": password, "text": "Journal-Probe-Secret-5521"},
                {"do": "fill", "ref": name, "text": "Never-Sent-Name"}
            ]}),
        )
        .await;
    kept_out(&stopped, "Journal-Probe-Secret-5521");
    assert!(!stopped.raw.to_string().contains("Never-Sent-Name"));
    let data = stopped.data();
    assert_eq!(data.steps[1].status, StepStatus::NotRun);
    assert_eq!(echoed(data, 1), HIDDEN);
    assert!(
        stopped
            .text()
            .contains("stopped at step 1 of 2 · step 2 not run"),
        "{}",
        stopped.text()
    );
    // As the daemon's user, which owns the journal and the trace: the call is in both, its
    // text in neither.
    let found = |needle: String, place: &'static str| async move {
        crate::exec(None, &["grep", "-rlF", &needle, place])
            .await
            .status
            .code()
    };
    for place in ["/data/journal", "/data/trace"] {
        assert_eq!(found(call_id.to_string(), place).await, Some(0), "{place}");
        for text in ["Journal-Probe-Secret-5521", "Never-Sent-Name"] {
            assert_eq!(
                found(text.to_owned(), place).await,
                Some(1),
                "{text} is in {place}"
            );
        }
    }
}

/// The note a result carries when a secret field is in view outside the page's header, menus,
/// sidebar and footer.
const SECRET_NOTE: &str = "[note] fields marked secret are for a person; if the task needs them filled, call request_help";

/// The help call (`fixture-sign-in-help`): where a secret field is in view, the result says
/// once, under its head, that such fields are for a person and to call `request_help` when the
/// task needs them; the snapshot, and the act that goes there, alike. A page without a secret
/// field says nothing, nor does a page whose only one is in a sign-in box in the site's header
/// (`secrets/header-sign-in.html`), also while a search is typed on it.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_secret_field_in_view_says_who_fills_it_and_a_header_box_does_not() {
    let s = Session::open("/forms/form-post.html").await;
    let went = s
        .act(json!({"steps": [{"do": "goto", "url": nb_e2e::a("/secrets/secrets.html")}]}))
        .await;
    let text = went.text().to_owned();
    went.ok();
    let notes: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("[note]"))
        .collect();
    assert_eq!(notes, [SECRET_NOTE], "{text}");
    for mode in ["viewport", "interactive", "full"] {
        let shot = s.snapshot(json!({"mode": mode})).await;
        let text = shot.text().to_owned();
        shot.ok();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[2], SECRET_NOTE, "{mode}:\n{text}");
        assert_eq!(text.matches("[note]").count(), 1, "{mode}:\n{text}");
    }
    drop(s);

    for page in ["/forms/form-post.html", "/secrets/header-sign-in.html"] {
        let s = Session::open(page).await;
        for mode in ["viewport", "interactive", "full"] {
            let shot = s.snapshot(json!({"mode": mode})).await;
            let text = shot.text().to_owned();
            shot.ok();
            assert!(!text.contains("[note]"), "{page} {mode}:\n{text}");
        }
        drop(s);
    }
    // The header's box is there, and secret, and a search on the page stays a search.
    let s = Session::open("/secrets/header-sign-in.html").await;
    let shot = s.snapshot(json!({"mode": "viewport"})).await;
    let text = shot.text().to_owned();
    shot.ok();
    assert!(
        text.lines()
            .any(|line| line.contains("textbox \"비밀번호\"") && line.contains("secret")),
        "{text}"
    );
    assert!(text.contains("- banner"), "{text}");
    let search = s.ref_of("searchbox", "검색어").await;
    let searched = s
        .act(json!({"steps": [{"do": "fill", "ref": search, "text": "무선 마우스"}]}))
        .await;
    let text = searched.text().to_owned();
    searched.ok();
    assert!(text.contains("[browser] "), "{text}");
    assert!(!text.contains("[note]"), "{text}");
}
