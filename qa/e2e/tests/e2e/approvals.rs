//! Steps that need a person (design §7) under the default policy `ask`: the guard stops them
//! before they act, a person approves with the control token, and the token opens that one
//! step once, on the page and target that were approved. Deny and strict origins need other
//! settings and are in tests/settings.rs.

use std::time::Duration;

use nb_api::control::{DaemonEvent, GuardCategory, GuardedStep, PreflightVerdict};
use nb_api::tools::{ActData, Receipt};
use nb_api::{ApprovalId, CallId, ErrorCode, ToolName};
use nb_cli::reply::new_call_id;
use nb_e2e::control::{self, approve};
use nb_e2e::events::Events;
use nb_e2e::{ORIGIN_A, Reply, Session};
use serde_json::{Value, json};

fn call_id() -> CallId {
    new_call_id("e2e-guard").unwrap_or_else(|error| panic!("{error}"))
}

/// An act under `call_id`, with `approval` if given.
async fn act_as(
    s: &Session,
    call_id: &CallId,
    steps: &Value,
    approval: Option<&str>,
) -> Reply<ActData> {
    let mut arguments = json!({"steps": steps});
    if let Some(token) = approval {
        arguments["approval"] = json!(token);
    }
    s.call_as(call_id.clone(), ToolName::Act, arguments).await
}

/// Checks that the act stopped at `step` (1 is the first) with `code`, and returns what the
/// person is asked to decide.
fn stopped(reply: &Reply<ActData>, step: usize, code: ErrorCode) -> GuardedStep {
    reply.failed(code);
    let outcome = &reply.data().steps[step - 1];
    assert_eq!(
        outcome.error.as_ref().map(|error| error.code),
        Some(code),
        "{}",
        reply.text()
    );
    outcome
        .approval
        .clone()
        .unwrap_or_else(|| panic!("no facts for the person:\n{}", reply.text()))
}

fn id_of(facts: &GuardedStep) -> ApprovalId {
    facts
        .facts
        .approval_id
        .unwrap_or_else(|| panic!("no approval id: {facts:?}"))
}

/// The checkout page with the agreement ticked, and the ref of "결제하기".
async fn checkout(s: &Session) -> nb_api::Ref {
    let agree = s
        .ref_of(
            "checkbox",
            "주문 내용을 확인했으며 결제에 동의합니다 (필수)",
        )
        .await;
    s.run(json!([{"do": "check", "ref": agree}])).await;
    s.ref_of("button", "결제하기").await
}

/// On a new checkout page: the token that ran is used, the one it replaced is replaced;
/// nothing is clicked, and each refusal gives a new id to approve.
async fn used_up(s: &Session, token: &str, replaced: &str, id: ApprovalId) {
    s.goto("/guard/shop/checkout.html").await;
    let pay = checkout(s).await;
    let click = json!([{"do": "click", "ref": pay}]);
    for (token, says) in [
        (
            token,
            "the approval token was already used for a step; step 1 is payment",
        ),
        (
            replaced,
            "the approval token was replaced by a newer approval; step 1 is payment",
        ),
    ] {
        let reply = act_as(s, &call_id(), &click, Some(token)).await;
        let facts = stopped(&reply, 1, ErrorCode::ApprovalRequired);
        assert_ne!(id_of(&facts), id);
        assert!(reply.text().contains(says), "{}", reply.text());
    }
    s.sees("주문서를 확인하세요").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_payment_waits_for_a_person_and_runs_once_with_the_token() {
    let s = Session::open("/guard/shop/checkout.html").await;
    let pay = checkout(&s).await;
    let mut events = Events::subscribe().await;
    let first = call_id();
    let steps = json!([{"do": "click", "ref": pay}]);
    let reply = act_as(&s, &first, &steps, None).await;
    let facts = stopped(&reply, 1, ErrorCode::ApprovalRequired);
    let id = id_of(&facts);
    assert_eq!(facts.facts.category, Some(GuardCategory::Payment));
    assert_eq!(
        facts
            .facts
            .target
            .as_ref()
            .map(|target| (target.role.as_str(), target.name.as_str())),
        Some(("button", "결제하기"))
    );
    assert_eq!(
        (
            facts.facts.step,
            facts.facts.title.as_str(),
            facts.facts.origin.as_str()
        ),
        (1, "주문/결제 - budeul 마켓", ORIGIN_A)
    );
    assert!(
        reply.text().contains(&format!(
            "[approval] {id} waits for a person: payment · button \"결제하기\" · page \
             \"주문/결제 - budeul 마켓\" · {ORIGIN_A}"
        )),
        "{}",
        reply.text()
    );
    assert!(
        reply.text().contains(
            "step 1 is payment (\"결제하기\" in the target's name) and needs a person's approval"
        ),
        "{}",
        reply.text()
    );
    let (event, _) = events
        .wait_for("approval_needed", Duration::from_secs(5), |event| {
            matches!(event, DaemonEvent::ApprovalNeeded { .. })
        })
        .await;
    let DaemonEvent::ApprovalNeeded {
        call_id: asked_for,
        facts: event_facts,
        ..
    } = event
    else {
        unreachable!()
    };
    // The agent receives a masked hidden input. Only the reviewer sees
    // its bound amount. The rest of the approval must still match exactly.
    let mut expected = facts;
    let amount = expected
        .bound
        .form
        .as_mut()
        .unwrap()
        .values
        .iter_mut()
        .find(|field| field.name == "amount")
        .expect("checkout amount");
    assert_eq!(amount.value, nb_api::tools::HIDDEN);
    "129000".clone_into(&mut amount.value);
    assert_eq!((asked_for, *event_facts), (first, expected));
    s.sees("주문서를 확인하세요").await;

    // A second approval of the same step replaces the first one's token.
    let replaced = approve(id, "박영희", None)
        .await
        .unwrap_or_else(|refusal| panic!("{refusal:?}"))
        .token;
    let second = call_id();
    let token = approve(id, "김철수", Some((&second, 1)))
        .await
        .unwrap_or_else(|refusal| panic!("{refusal:?}"))
        .token;
    for token in [&replaced, &token] {
        assert!(
            token.len() == 68
                && token.starts_with("nbt_")
                && token[4..].bytes().all(|b| b.is_ascii_hexdigit()),
            "an approval token is nbt_ and 64 hex digits"
        );
    }
    assert!(replaced != token, "the second approval gave the same token");
    let done = act_as(&s, &second, &steps, Some(&token)).await;
    assert!(
        !done.raw.to_string().contains(&token),
        "the result holds the token"
    );
    let data = done.ok();
    assert_eq!(
        data.steps[0].receipts.first(),
        Some(&Receipt::Approved {
            approval_id: id,
            by: "김철수".to_owned()
        })
    );
    s.sees("결제가 완료되었습니다").await;

    used_up(&s, &token, &replaced, id).await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_token_opens_only_its_call_step_page_and_target() {
    let s = Session::open("/guard/shop/checkout.html").await;
    let pay = checkout(&s).await;
    let click = json!([{"do": "click", "ref": pay}]);
    let facts = stopped(
        &act_as(&s, &call_id(), &click, None).await,
        1,
        ErrorCode::ApprovalRequired,
    );
    let bound_to = call_id();
    let token = approve(id_of(&facts), "김철수", Some((&bound_to, 1)))
        .await
        .unwrap_or_else(|refusal| panic!("{refusal:?}"))
        .token;
    // Another call.
    let other = act_as(&s, &call_id(), &click, Some(&token)).await;
    let facts = stopped(&other, 1, ErrorCode::ApprovalRequired);
    assert!(
        other
            .text()
            .contains("the approval token was given for another call; "),
        "{}",
        other.text()
    );
    // Another step of the bound call: the guarded click is step 2 now.
    let wait_then_click = json!([{"do": "wait", "ms": 10}, {"do": "click", "ref": pay}]);
    let shifted = act_as(&s, &bound_to, &wait_then_click, Some(&token)).await;
    stopped(&shifted, 2, ErrorCode::ApprovalRequired);
    assert!(
        shifted
            .text()
            .contains("the approval token was given for another step of this call; "),
        "{}",
        shifted.text()
    );
    // Not a token at all.
    let forged = act_as(&s, &call_id(), &click, Some("nbt_not-a-token")).await;
    stopped(&forged, 1, ErrorCode::ApprovalRequired);
    assert!(
        forged
            .text()
            .contains("the approval is not a token this browser issued; "),
        "{}",
        forged.text()
    );
    // Approved, then the page changes (a coupon loads a new document): the token is not used.
    let token = approve(id_of(&facts), "김철수", None)
        .await
        .unwrap_or_else(|refusal| panic!("{refusal:?}"))
        .token;
    s.goto("/guard/shop/checkout.html?coupon=WELCOME10").await;
    s.sees("쿠폰이 적용되었습니다: WELCOME10").await;
    let pay = checkout(&s).await;
    let changed = act_as(
        &s,
        &call_id(),
        &json!([{"do": "click", "ref": pay}]),
        Some(&token),
    )
    .await;
    let facts = stopped(&changed, 1, ErrorCode::PageChanged);
    assert!(facts.facts.approval_id.is_some(), "a new id to approve");
    assert!(
        changed
            .text()
            .contains("what was approved is not what step 1 would act on now (it differs in: "),
        "{}",
        changed.text()
    );
    assert!(
        changed.text().contains("the approval was not used"),
        "{}",
        changed.text()
    );
    s.sees("총 결제금액 116,100원").await;
    s.lacks("결제가 완료되었습니다").await;
    // Approvals that are not there, and pairs that are not whole.
    let unknown = control::approve_refused(ApprovalId(1), "김철수").await;
    assert_eq!(
        (unknown.status, unknown.code),
        (404, ErrorCode::InvalidArgument)
    );
    for body in [
        json!({"approval_id": id_of(&facts), "approved_by": "김철수", "call_id": "c1"}),
        json!({"approval_id": id_of(&facts), "approved_by": "김철수", "step": 1}),
        json!({"approval_id": id_of(&facts), "approved_by": ""}),
        json!({"approval_id": id_of(&facts), "approved_by": "김철수", "call_id": "c1", "step": 0}),
    ] {
        let answer = nb_e2e::env()
            .control
            .post("/v1/approvals", body.to_string().into_bytes())
            .await
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            answer.status,
            400,
            "{body}: {}",
            String::from_utf8_lossy(&answer.body)
        );
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn preflight_judges_against_the_page_as_it_is_and_touches_nothing() {
    let s = Session::open("/guard/shop/checkout.html").await;
    let pay = checkout(&s).await;
    let coupon = s.ref_of("button", "쿠폰 적용").await;
    let later = call_id();
    let both = control::preflight(
        &later,
        &json!({"steps": [{"do": "click", "ref": coupon}, {"do": "click", "ref": pay}]}),
    )
    .await
    .unwrap_or_else(|refusal| panic!("{refusal:?}"));
    let verdicts: Vec<_> = both.steps.iter().map(|step| step.verdict).collect();
    assert_eq!(
        verdicts,
        [PreflightVerdict::Allowed, PreflightVerdict::Unknown],
        "{both:#?}"
    );
    assert!(
        both.steps[1]
            .why
            .as_deref()
            .is_some_and(|why| why.contains("step 1")),
        "{both:#?}"
    );
    let steps = json!([{"do": "click", "ref": pay}]);
    let alone = control::preflight(&later, &json!({"steps": steps}))
        .await
        .unwrap_or_else(|refusal| panic!("{refusal:?}"));
    assert_eq!(alone.steps[0].verdict, PreflightVerdict::ApprovalRequired);
    assert_eq!(
        alone.steps[0].facts.facts.category,
        Some(GuardCategory::Payment)
    );
    let id = id_of(&alone.steps[0].facts);
    s.sees("주문서를 확인하세요").await;
    // The act under that call id stops with the id the preflight gave, which a person may
    // approve before it runs.
    let token = approve(id, "김철수", Some((&later, 1)))
        .await
        .unwrap_or_else(|refusal| panic!("{refusal:?}"))
        .token;
    let done = act_as(&s, &later, &steps, Some(&token)).await.ok();
    assert!(
        matches!(&done.steps[0].receipts[0], Receipt::Approved { approval_id, .. } if *approval_id == id),
        "{done:#?}"
    );
    s.sees("결제가 완료되었습니다").await;
    let bad = control::preflight(&call_id(), &json!({"steps": []}))
        .await
        .expect_err("no steps");
    assert_eq!(bad.status, 400);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn each_kind_of_step_that_changes_something_is_asked_for() {
    let s = Session::open("/guard/social/compose.html").await;
    let post = s.ref_of("textbox", "새 글").await;
    let publish = s.ref_of("button", "게시").await;
    let reply = s
        .steps(json!([
            {"do": "fill", "ref": post, "text": "오늘 노들섬 산책"},
            {"do": "click", "ref": publish}
        ]))
        .await;
    let facts = stopped(&reply, 2, ErrorCode::ApprovalRequired);
    assert_eq!(facts.facts.category, Some(GuardCategory::Publish));
    let message = s.ref_of("textbox", "메시지 입력").await;
    let reply = s
        .steps(json!([
            {"do": "fill", "ref": message, "text": "7시에 봐요"},
            {"do": "press", "key": "Enter"}
        ]))
        .await;
    let facts = stopped(&reply, 2, ErrorCode::ApprovalRequired);
    assert_eq!(facts.facts.category, Some(GuardCategory::Publish));
    s.sees("작성 대기").await;
    s.lacks("나: 7시에 봐요").await;

    s.goto("/guard/account/settings/profile.html").await;
    let save = s.ref_of("button", "저장").await;
    let reply = s.steps(json!([{"do": "click", "ref": save}])).await;
    assert_eq!(
        stopped(&reply, 1, ErrorCode::ApprovalRequired)
            .facts
            .category,
        Some(GuardCategory::AccountChange)
    );
    s.sees("변경 사항 없음").await;

    // The rows of the subscriptions page share their buttons' names: an approval for one row
    // does not open another.
    s.goto("/guard/account/subscriptions.html").await;
    let cancels = s.named(Some("button"), "해지").await;
    assert_eq!(cancels.len(), 3, "{cancels:#?}");
    let reply = s
        .steps(json!([{"do": "click", "ref": cancels[0].target}]))
        .await;
    let facts = stopped(&reply, 1, ErrorCode::ApprovalRequired);
    assert_eq!(facts.facts.category, Some(GuardCategory::Destructive));
    assert!(
        facts
            .context
            .as_deref()
            .is_some_and(|context| context.contains("budeul 뮤직 프리미엄")),
        "the person sees which row: {facts:?}"
    );
    let token = approve(id_of(&facts), "김철수", None)
        .await
        .unwrap_or_else(|refusal| panic!("{refusal:?}"))
        .token;
    let other_row = s
        .act(json!({"steps": [{"do": "click", "ref": cancels[1].target}], "approval": token}))
        .await;
    stopped(&other_row, 1, ErrorCode::PageChanged);
    s.sees("구독 관리 대기").await;
    s.lacks("해지됨").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn harmless_buttons_are_not_asked_for() {
    let s = Session::open("/guard/search.html").await;
    let query = s.ref_of("searchbox", "검색어").await;
    let search = s.ref_of("button", "검색").await;
    s.run(json!([
        {"do": "fill", "ref": query, "text": "이어폰"},
        {"do": "click", "ref": search}
    ]))
    .await;
    s.sees("\"이어폰\" 검색 결과 30건").await;
    for (button, shown) in [
        ("다음", "2페이지를 보고 있습니다"),
        ("이전", "1페이지를 보고 있습니다"),
        ("더보기", "추천 상품 10개 표시 중"),
        ("결제 내역 조회", "결제 내역을 조회했습니다 (0건)"),
        ("삭제된 항목 보기", "삭제된 항목이 없습니다"),
    ] {
        s.click("button", button).await;
        s.sees(shown).await;
    }
}
