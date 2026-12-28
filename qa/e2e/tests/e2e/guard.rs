//! What the guard is told and how it judges (design.md §7), on qa/fixtures/site/guard/: the focused
//! control is named as refs are; an approval covers the values the form sends, and preflight
//! gives no id for a guarded step after a fill of the same call; the question of a modal and
//! the step that opened a dialog are in the facts;
//! Control+Enter in a field is its send button; the element a press works is judged; a link
//! shows where it goes; every frame of another origin is named; a page that came from a sent
//! form is not reloaded; the approvals that wait are listed, and past 16 new ones a minute the
//! next is not kept.

use std::time::{Duration, Instant};

use nb_api::control::{BoundFacts, GuardCategory, GuardedStep, PreflightStep, PreflightVerdict};
use nb_api::tools::ActData;
use nb_api::{ApprovalId, CallId, ErrorCode, Ref};
use nb_cli::reply::new_call_id;
use nb_e2e::control::{self, approve};
use nb_e2e::{Reply, Session};
use serde_json::{Value, json};

fn call_id() -> CallId {
    new_call_id("e2e-guard-facts").unwrap_or_else(|error| panic!("{error}"))
}

/// Preflight of `steps` against the page as it is; every step's verdict and facts.
async fn preflight(steps: &Value) -> Vec<PreflightStep> {
    control::preflight(&call_id(), &json!({"steps": steps}))
        .await
        .unwrap_or_else(|refusal| panic!("preflight {steps}: {refusal:?}"))
        .steps
}

/// The one step of a preflight of `steps`.
async fn preflight_one(steps: &Value) -> PreflightStep {
    let mut answer = preflight(steps).await;
    assert_eq!(answer.len(), 1, "{steps}: {answer:#?}");
    answer.remove(0)
}

/// The facts of the step an act stopped at with `approval_required`, and its id.
fn asked(reply: &Reply<ActData>) -> (GuardedStep, ApprovalId) {
    reply.failed(ErrorCode::ApprovalRequired);
    let facts = reply
        .data()
        .steps
        .iter()
        .find_map(|step| step.approval.clone())
        .unwrap_or_else(|| panic!("no facts for the person:\n{}", reply.text()));
    let id = facts
        .facts
        .approval_id
        .unwrap_or_else(|| panic!("no approval id:\n{}", reply.text()));
    (facts, id)
}

/// An act of `steps` that carries `token`.
async fn act_with(s: &Session, steps: &Value, token: &str) -> Reply<ActData> {
    s.act(json!({"steps": steps, "approval": token})).await
}

/// A person's token for `id`; never shown.
async fn token_for(id: ApprovalId) -> String {
    approve(id, "e2e", None)
        .await
        .unwrap_or_else(|refusal| panic!("approving {id}: {refusal:?}"))
        .token
}

/// The refs of the buttons named exactly `name`, in the page's order.
async fn buttons(s: &Session, name: &str) -> Vec<Ref> {
    s.named(Some("button"), name)
        .await
        .into_iter()
        .map(|found| found.target)
        .collect()
}

/// The values a guarded step's form sends, as (name, value).
fn values(facts: &GuardedStep) -> Vec<(String, String)> {
    facts.bound.form.as_ref().map_or_else(Vec::new, |form| {
        form.values
            .iter()
            .map(|value| (value.name.clone(), value.value.clone()))
            .collect()
    })
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn an_approval_covers_what_the_form_sends_and_its_page_is_not_sent_again() {
    let s = Session::open("/guard/guard-facts.html").await;
    let pay = buttons(&s, "결제하기").await[0];
    let name = s.ref_of("textbox", "받는 분").await;
    let click = json!([{"do": "click", "ref": pay}]);
    let judged = preflight_one(&click).await;
    assert_eq!(
        judged.verdict,
        PreflightVerdict::ApprovalRequired,
        "{judged:#?}"
    );
    assert_eq!(judged.facts.facts.category, Some(GuardCategory::Payment));
    let sent = [
        ("받는 분", "홍길동"),
        ("카드 비밀번호", "<hidden>"),
        ("요청 사항", "문 앞에 두세요"),
        ("결제 수단", "신용카드"),
    ];
    assert_eq!(values(&judged.facts), pairs(&sent), "{judged:#?}");
    let action = judged
        .facts
        .bound
        .form
        .as_ref()
        .and_then(|form| form.action.clone());
    assert!(
        action
            .as_deref()
            .is_some_and(|action| action.ends_with("/echo")),
        "{judged:#?}"
    );
    // A guarded step after a fill of the same call is judged when the act reaches it.
    let planned = preflight(&json!([
        {"do": "fill", "ref": name, "text": "김철수"},
        {"do": "click", "ref": pay}
    ]))
    .await;
    assert_eq!(
        planned[1].verdict,
        PreflightVerdict::Unknown,
        "{planned:#?}"
    );
    assert_eq!(planned[1].facts.facts.approval_id, None, "{planned:#?}");

    // Approved with 홍길동; sent with 김철수 it is another order: page_changed, nothing sent.
    let (facts, id) = asked(&s.steps(click.clone()).await);
    assert_eq!(values(&facts), pairs(&sent));
    let token = token_for(id).await;
    s.run(json!([{"do": "fill", "ref": name, "text": "김철수"}]))
        .await;
    let changed = act_with(&s, &click, &token).await;
    changed.failed(ErrorCode::PageChanged);
    s.sees("아직 아무 일도 없었습니다").await;
    // The same values again: the token opens the step, and the form goes.
    s.run(json!([{"do": "fill", "ref": name, "text": "홍길동"}]))
        .await;
    act_with(&s, &click, &token).await.ok();
    s.sees("방식: POST").await;
    // The page came from a sent form: reloading it would send the order again.
    let reload = s.steps(json!([{"do": "reload"}])).await;
    reload.failed(ErrorCode::DeniedByPolicy);
    for op in ["reload_no_cache", "reload_slow"] {
        s.steps(json!([{"do":"diagnostics","op":op}]))
            .await
            .failed(ErrorCode::DeniedByPolicy);
    }
    assert!(
        reload.text().contains("goto") && reload.text().contains("/echo"),
        "{}",
        reload.text()
    );
    s.run(json!([{"do": "back"}, {"do": "reload"}])).await;
    s.sees("주문/결제").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_focused_control_is_judged_by_the_name_a_ref_would_have() {
    let s = Session::open("/guard/guard-facts.html").await;
    let memo = s.ref_of("textbox", "요청 사항").await;
    // From the memo: the select, the form's button, then the input submit "12,000원 결제".
    s.run(json!([
        {"do": "click", "ref": memo},
        {"do": "press", "key": "Tab"},
        {"do": "press", "key": "Tab"},
        {"do": "press", "key": "Tab"}
    ]))
    .await;
    for key in ["Enter", "Space"] {
        let judged = preflight_one(&json!([{"do": "press", "key": key}])).await;
        assert_eq!(
            judged.verdict,
            PreflightVerdict::ApprovalRequired,
            "{key}: {judged:#?}"
        );
        assert_eq!(
            judged
                .facts
                .facts
                .target
                .as_ref()
                .map(|target| target.name.as_str()),
            Some("12,000원 결제"),
            "{key}: {judged:#?}"
        );
    }
    // The next stop is the button that holds only a picture: named by its alt.
    s.run(json!([{"do": "press", "key": "Tab"}])).await;
    let judged = preflight_one(&json!([{"do": "press", "key": "Enter"}])).await;
    assert_eq!(
        judged.verdict,
        PreflightVerdict::ApprovalRequired,
        "{judged:#?}"
    );
    assert_eq!(
        judged
            .facts
            .facts
            .target
            .as_ref()
            .map(|target| (target.role.as_str(), target.name.as_str())),
        Some(("button", "결제하기")),
        "{judged:#?}"
    );
    s.sees("아직 아무 일도 없었습니다").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn control_enter_in_a_field_is_its_send_button() {
    let s = Session::open("/guard/guard-facts.html").await;
    let memo = s.ref_of("textbox", "요청 사항").await;
    s.run(json!([{"do": "click", "ref": memo}])).await;
    let plain = preflight_one(&json!([{"do": "press", "key": "Enter"}])).await;
    assert_eq!(plain.verdict, PreflightVerdict::Allowed, "{plain:#?}");
    let send = json!([{"do": "press", "key": "Control+Enter"}]);
    let (facts, id) = asked(&s.steps(send.clone()).await);
    assert_eq!(
        facts.facts.category,
        Some(GuardCategory::Payment),
        "{facts:#?}"
    );
    s.sees("아직 아무 일도 없었습니다").await;
    let token = token_for(id).await;
    act_with(&s, &send, &token).await.ok();
    s.sees("한 일: Control+Enter로 보냄").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_modal_s_question_and_a_dialog_s_opener_are_in_the_facts() {
    let s = Session::open("/guard/guard-facts.html").await;
    s.click("button", "주문서 보기").await;
    let yes = s.ref_of("button", "확인").await;
    let judged = preflight_one(&json!([{"do": "click", "ref": yes}])).await;
    assert_eq!(
        judged.verdict,
        PreflightVerdict::ApprovalRequired,
        "{judged:#?}"
    );
    assert_eq!(judged.facts.facts.category, Some(GuardCategory::Payment));
    assert!(
        judged
            .facts
            .bound
            .question
            .as_deref()
            .is_some_and(|question| question.contains("50,000원을 결제하시겠습니까?")),
        "{judged:#?}"
    );
    let no = s.ref_of("button", "취소").await;
    let judged = preflight_one(&json!([{"do": "click", "ref": no}])).await;
    assert_eq!(judged.verdict, PreflightVerdict::Allowed, "{judged:#?}");
    s.run(json!([{"do": "click", "ref": no}])).await;

    // A confirm the page raises: its accept is bound to the step that opened it.
    let opener = s.ref_of("button", "12화 열기").await;
    let raised = s.steps(json!([{"do": "click", "ref": opener}])).await;
    assert!(
        raised.text().contains("300코인으로 구매하시겠습니까?"),
        "{}",
        raised.text()
    );
    let accept = preflight_one(&json!([{"do": "dialog", "op": "accept"}])).await;
    assert_eq!(
        accept.verdict,
        PreflightVerdict::ApprovalRequired,
        "{accept:#?}"
    );
    assert_eq!(
        accept
            .facts
            .facts
            .target
            .as_ref()
            .map(|target| target.name.as_str()),
        Some("12화 열기"),
        "{accept:#?}"
    );
    let dismiss = preflight_one(&json!([{"do": "dialog", "op": "dismiss"}])).await;
    assert_eq!(dismiss.verdict, PreflightVerdict::Allowed, "{dismiss:#?}");
    s.run(json!([{"do": "dialog", "op": "dismiss"}])).await;
    s.sees("한 일: 구매 안 함").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_element_a_press_works_is_judged_and_a_link_shows_where_it_goes() {
    // A link that downloads is asked about, and the person sees where it goes.
    let files = Session::open("/forms/files.html").await;
    let link = files.ref_of("link", "주문내역 내려받기 (CSV)").await;
    let click = json!([{"do": "click", "ref": link}]);
    let judged = preflight_one(&click).await;
    assert_eq!(
        judged.verdict,
        PreflightVerdict::ApprovalRequired,
        "{judged:#?}"
    );
    let goes = nb_e2e::a("/download/orders.csv");
    assert_eq!(
        judged.facts.bound.href.as_deref(),
        Some(goes.as_str()),
        "{judged:#?}"
    );
    let stopped = files.steps(click).await;
    let (facts, _) = asked(&stopped);
    assert_eq!(facts.bound.href.as_deref(), Some(goes.as_str()));
    assert!(
        stopped.text().contains(&format!(" · goes to {goes}")),
        "{}",
        stopped.text()
    );
    drop(files);
    // A link to the page where something is bought does nothing yet: the guard lets it go,
    // and nothing is bound to a step nobody is asked about.
    let s = Session::open("/guard/guard-facts.html").await;
    let link = s.ref_of("link", "구매하기").await;
    let judged = preflight_one(&json!([{"do": "click", "ref": link}])).await;
    assert_eq!(judged.verdict, PreflightVerdict::Allowed, "{judged:#?}");
    assert_eq!(judged.facts.bound, BoundFacts::default(), "{judged:#?}");
    // The picture fills the button: the press lands on the picture, and the guard judges the
    // button it works.
    let picture = buttons(&s, "결제하기").await[1];
    let (facts, _) = asked(&s.steps(json!([{"do": "click", "ref": picture}])).await);
    assert_eq!(
        facts
            .facts
            .target
            .as_ref()
            .map(|target| (target.role.as_str(), target.name.as_str())),
        Some(("button", "결제하기")),
        "{facts:#?}"
    );
    // A button that makes no box of its own is clicked at what it shows.
    s.click("button", "장바구니 담기").await;
    s.sees("한 일: 상자 없는 버튼").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_step_in_a_frame_of_another_origin_names_the_frame() {
    let s = Session::open("/guard/guard-frame.html").await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    // The frame holds guard-facts.html: its form's "결제하기" comes first, the picture button
    // second.
    let pay = buttons(&s, "결제하기").await[0];
    let click = json!([{"do": "click", "ref": pay}]);
    let judged = preflight_one(&click).await;
    assert_eq!(
        judged.verdict,
        PreflightVerdict::ApprovalRequired,
        "{judged:#?}"
    );
    assert_eq!(
        judged.facts.bound.frames,
        ["http://localhost:18080"],
        "{judged:#?}"
    );
    let stopped = s.steps(click).await;
    let (facts, _) = asked(&stopped);
    assert_eq!(facts.bound.frames, ["http://localhost:18080"]);
    assert!(
        stopped
            .text()
            .contains("in a frame of http://localhost:18080"),
        "{}",
        stopped.text()
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_approvals_that_wait_are_listed_and_a_second_approval_replaces_the_first() {
    let s = Session::open("/guard/guard-facts.html").await;
    let pay = buttons(&s, "결제하기").await[0];
    let click = json!([{"do": "click", "ref": pay}]);
    let (_, id) = asked(&s.steps(click.clone()).await);
    let listed = |id: ApprovalId| async move {
        control::waiting()
            .await
            .approvals
            .into_iter()
            .find(|waiting| waiting.facts.facts.approval_id == Some(id))
    };
    let waiting = listed(id)
        .await
        .unwrap_or_else(|| panic!("{id} is not listed"));
    assert!(!waiting.approved);
    assert_eq!(
        waiting
            .facts
            .facts
            .target
            .as_ref()
            .map(|target| target.name.as_str()),
        Some("결제하기")
    );
    assert!(waiting.asked_at_ms < waiting.expires_at_ms);
    let first = token_for(id).await;
    assert!(listed(id).await.is_some_and(|waiting| waiting.approved));
    let second = token_for(id).await;
    assert!(first != second, "a second approval gives a second token");
    let replaced = act_with(&s, &click, &first).await;
    replaced.failed(ErrorCode::ApprovalRequired);
    assert!(replaced.text().contains("replaced"), "{}", replaced.text());
    act_with(&s, &click, &second).await.ok();
    s.sees("방식: POST").await;
    assert!(listed(id).await.is_none(), "a used approval stays listed");
}

/// Asks for a new approval of the order with `who` as its name; the id the act stopped with.
async fn ask_with(s: &Session, name: Ref, pay: Ref, who: &str) -> ApprovalId {
    let reply = s
        .steps(json!([
            {"do": "fill", "ref": name, "text": who},
            {"do": "click", "ref": pay}
        ]))
        .await;
    asked(&reply).1
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn past_16_new_approvals_a_minute_the_next_is_not_kept() {
    let s = Session::open("/guard/guard-facts.html").await;
    let pay = buttons(&s, "결제하기").await[0];
    let name = s.ref_of("textbox", "받는 분").await;
    // Each name is another order, so another approval. Earlier cases may have used some of
    // the minute's 16 already.
    let mut kept = 0;
    let mut throttled = None;
    let mut last_kept = Instant::now();
    for n in 1..=17 {
        let id = ask_with(&s, name, pay, &format!("받는 분 {n}")).await;
        match approve(id, "e2e", None).await {
            Ok(_) => {
                kept += 1;
                last_kept = Instant::now();
            }
            Err(refusal) => {
                throttled = Some(refusal);
                break;
            }
        }
    }
    let refusal = throttled.unwrap_or_else(|| panic!("17 new approvals in a minute were kept"));
    assert_eq!(
        (refusal.status, refusal.code),
        (429, ErrorCode::Busy),
        "{refusal:?}"
    );
    assert!(kept >= 1, "none was kept");
    // A minute after the last one kept, an approval is kept again; the cases after this one
    // get the whole minute's allowance back.
    tokio::time::sleep(Duration::from_secs(61).saturating_sub(last_kept.elapsed())).await;
    let id = ask_with(&s, name, pay, "받는 분 다시").await;
    if let Err(refusal) = approve(id, "e2e", None).await {
        panic!("a minute later: {refusal:?}");
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn clear_search_is_not_the_default_submitter_of_a_real_form() {
    let s = Session::open("/guard/search-clear.html").await;
    for (label, expected) in [
        ("장소 검색", PreflightVerdict::Allowed),
        ("검색 기록", PreflightVerdict::ApprovalRequired),
        ("결제 항목", PreflightVerdict::ApprovalRequired),
    ] {
        let field = s.ref_of("searchbox", label).await;
        s.run(json!([{"do":"click","ref":field}])).await;
        let enter = preflight_one(&json!([{"do":"press","key":"Enter"}])).await;
        assert_eq!(enter.verdict, expected, "{label}: {enter:?}");
    }
    let clear = buttons(&s, "삭제").await[0];
    let click = preflight_one(&json!([{"do":"click","ref":clear}])).await;
    assert_eq!(click.verdict, PreflightVerdict::ApprovalRequired);
}
