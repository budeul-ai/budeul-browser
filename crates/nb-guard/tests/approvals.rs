//! Approvals and tokens: the flow the control side drives, and the attacks on it. Each test
//! names what it defends against.

mod common;

use std::time::{Duration, Instant};

use common::{
    Act, CHECKOUT_FIELDS, ONE_LINE, ORIGIN_A, ORIGIN_B, Spec, TEXTAREA, button, call, dialog, form,
    link,
};
use nb_api::ApprovalId;
use nb_api::control::GuardCategory;
use nb_api::tools::DialogKind::Confirm;
use nb_guard::{
    ApproveError, Bound, FactsValue, FieldValue, Guard, GuardConfig, HIDDEN, Issued, Policy,
    TokenRefusal, VALUES_SHOWN, Value, Verdict,
};

const CHECKOUT: &str = "http://127.0.0.1:18080/guard/shop/checkout.html";
const CHECKOUT_COUPON: &str = "http://127.0.0.1:18080/guard/shop/checkout.html?coupon=WELCOME10";
const SUBSCRIPTIONS: &str = "http://127.0.0.1:18080/guard/account/subscriptions.html";

fn guard() -> Guard {
    Guard::new(GuardConfig::default()).expect("a guard")
}

fn secs(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

/// The fixture's pay button as the control side would describe it.
fn pay() -> Spec {
    button("결제하기")
        .page(ORIGIN_A, CHECKOUT, "주문/결제 - budeul 마켓")
        .document("doc-1")
        .node("n-41")
        .input_type("submit")
        .form(form(CHECKOUT_FIELDS, "결제하기"))
        .action_origin(ORIGIN_A)
}

/// One `해지` row of `guard/account/subscriptions.html`.
fn row(context: &'static str, node: &'static str) -> Spec {
    button("해지")
        .page(ORIGIN_A, SUBSCRIPTIONS, "구독 관리")
        .document("doc-7")
        .context(context)
        .node(node)
}

fn asked(verdict: &Verdict) -> ApprovalId {
    match verdict {
        Verdict::ApprovalRequired { approval_id, .. } => *approval_id,
        other => panic!("expected approval_required, got {other:?}"),
    }
}

fn refused(verdict: &Verdict) -> Option<TokenRefusal> {
    match verdict {
        Verdict::ApprovalRequired { token, .. } => *token,
        other => panic!("expected approval_required, got {other:?}"),
    }
}

fn changed(verdict: &Verdict) -> Vec<Bound> {
    match verdict {
        Verdict::PageChanged { changed, .. } => changed.clone(),
        other => panic!("expected page_changed, got {other:?}"),
    }
}

fn approved(verdict: &Verdict) -> bool {
    matches!(verdict, Verdict::Approved { .. })
}

/// Asks for `spec` (first step of call `c1`) and approves it without binding.
fn approve(guard: &Guard, spec: &Spec, now: Instant) -> Issued {
    let call = call("c1");
    let id = asked(&guard.check(&spec.site(&call, 1, None), now));
    guard.approve(id, "김철수", None, now).expect("approved")
}

#[test]
fn an_approved_step_runs_once_with_its_token() {
    let guard = guard();
    let t0 = Instant::now();
    let (c1, c2) = (call("c1"), call("c2"));
    let first = guard.check(&pay().site(&c1, 1, None), t0);
    let id = asked(&first);
    assert_eq!(refused(&first), None);
    assert_eq!(first.category(), Some(GuardCategory::Payment));
    assert!(id.0 >= 1 << 47 && id.0 < 1 << 48, "{id:?}");
    let issued = guard.approve(id, "김철수", None, t0).expect("approved");
    assert!(issued.token.starts_with("nbt_") && issued.token.len() == 68);
    assert_eq!((issued.approval_id, issued.ttl), (id, secs(300)));
    assert_eq!(issued.expires_at, t0 + secs(300));
    assert_eq!(guard.counts(t0).live_tokens, 1);
    // A second `act` carries the token.
    let run = guard.check(&pay().site(&c2, 1, Some(&issued.token)), t0 + secs(5));
    match &run {
        Verdict::Approved {
            approval_id,
            approved_by,
            follow_on,
            reason,
        } => {
            assert_eq!(
                (*approval_id, approved_by.as_str(), *follow_on),
                (id, "김철수", false)
            );
            assert_eq!(reason.rule, "payment/final-ko");
        }
        other => panic!("{other:?}"),
    }
    assert!(run.proceeds());
    // Replay.
    let again = guard.check(&pay().site(&c2, 1, Some(&issued.token)), t0 + secs(6));
    assert_eq!(refused(&again), Some(TokenRefusal::Used));
    assert_ne!(
        asked(&again),
        id,
        "a used approval is not asked again under its id"
    );
    assert_eq!(
        guard.approve(id, "김철수", None, t0 + secs(7)),
        Err(ApproveError::Unknown(id))
    );
}

/// Attack: the page changes the target or the page after the person approved.
#[test]
fn a_changed_page_or_target_is_page_changed_and_uses_nothing() {
    let t0 = Instant::now();
    let c2 = call("c2");
    let changes: Vec<(&str, Spec, Vec<Bound>)> = vec![
        ("name", pay().name("116,100원 결제하기"), vec![Bound::Name]),
        (
            "text",
            pay().text("결제하기 (129,000원)"),
            vec![Bound::Text],
        ),
        (
            "text around",
            pay().context("다른 상품"),
            vec![Bound::Context],
        ),
        ("element", pay().node("n-42"), vec![Bound::Element]),
        ("document", pay().document("doc-2"), vec![Bound::Document]),
        (
            "address",
            pay()
                .page(ORIGIN_A, CHECKOUT_COUPON, "주문/결제 - budeul 마켓")
                .document("doc-2"),
            vec![Bound::Address, Bound::Document],
        ),
        (
            "origin",
            pay().page(
                ORIGIN_B,
                "http://localhost:18081/guard/shop/checkout.html",
                "주문/결제",
            ),
            vec![Bound::Origin, Bound::Address],
        ),
        (
            "form",
            pay().action_origin("https://evil.example"),
            vec![Bound::Form],
        ),
        ("frame", pay().frame(ORIGIN_B), vec![Bound::Frame]),
        ("action", pay().act(Act::Enter), vec![Bound::Action]),
        ("type", pay().input_type("button"), vec![Bound::Link]),
        ("role", pay().role("link"), vec![Bound::Role]),
        ("padding", pay().name("결제하기\u{200b}"), vec![Bound::Name]),
    ];
    for (what, changed_spec, bounds) in changes {
        let guard = guard();
        let issued = approve(&guard, &pay(), t0);
        let verdict = guard.check(
            &changed_spec.site(&c2, 1, Some(&issued.token)),
            t0 + secs(1),
        );
        assert_eq!(changed(&verdict), bounds, "{what}");
        let new_id = verdict.approval_id().expect("a new approval");
        assert_ne!(new_id, issued.approval_id, "{what}");
        assert!(guard.pending(new_id, t0 + secs(1)).is_some(), "{what}");
        // Nothing was used up: the token still opens the step it was given for.
        let run = guard.check(&pay().site(&c2, 1, Some(&issued.token)), t0 + secs(2));
        assert!(approved(&run), "{what}: {run:?}");
    }
}

/// The page title is shown to the person but not bound: a script that rewrites it does not
/// change what is clicked.
#[test]
fn the_title_is_not_bound() {
    let guard = guard();
    let t0 = Instant::now();
    let issued = approve(&guard, &pay(), t0);
    let retitled = pay()
        .page(ORIGIN_A, CHECKOUT, "(1) 주문/결제")
        .document("doc-1");
    let run = guard.check(&retitled.site(&call("c2"), 1, Some(&issued.token)), t0);
    assert!(approved(&run), "{run:?}");
}

/// A fact known at approval and missing at use counts as changed; one not known at approval
/// is not compared.
#[test]
fn facts_missing_at_use_count_as_changed() {
    let t0 = Instant::now();
    let c2 = call("c2");
    let guard = guard();
    let issued = approve(&guard, &pay(), t0);
    let mut no_node = pay();
    no_node.target = no_node.target.map(|mut t| {
        t.node = None;
        t
    });
    let verdict = guard.check(&no_node.site(&c2, 1, Some(&issued.token)), t0);
    assert_eq!(changed(&verdict), [Bound::Element]);
    let mut no_document = pay();
    no_document.page.document = None;
    let verdict = guard.check(&no_document.site(&c2, 1, Some(&issued.token)), t0);
    assert_eq!(changed(&verdict), [Bound::Document]);

    let guard = self::guard();
    let issued = approve(&guard, &no_document, t0);
    let run = guard.check(&pay().site(&c2, 1, Some(&issued.token)), t0);
    assert!(approved(&run), "{run:?}");
}

/// Attack: a token bound to one step of one call is shown on another.
#[test]
fn a_bound_token_opens_only_its_call_and_step() {
    let guard = guard();
    let t0 = Instant::now();
    let (c1, c2, c3) = (call("c1"), call("c2"), call("c3"));
    let id = asked(&guard.check(&pay().site(&c1, 1, None), t0));
    let issued = guard
        .approve(id, "김철수", Some((&c2, 3)), t0)
        .expect("approved");
    let other_step = guard.check(&pay().site(&c2, 1, Some(&issued.token)), t0);
    assert_eq!(refused(&other_step), Some(TokenRefusal::OtherStep));
    let other_call = guard.check(&pay().site(&c3, 3, Some(&issued.token)), t0);
    assert_eq!(refused(&other_call), Some(TokenRefusal::OtherCall));
    // Both kept the approval waiting under its id, and the token is still good.
    assert_eq!(asked(&other_call), id);
    assert!(approved(
        &guard.check(&pay().site(&c2, 3, Some(&issued.token)), t0)
    ));
    assert_eq!(
        guard.approve(
            asked(&guard.check(&pay().site(&c1, 1, None), t0)),
            "김철수",
            Some((&c2, 0)),
            t0
        ),
        Err(ApproveError::BadStep)
    );
}

#[test]
fn an_unbound_token_works_for_any_call_and_step() {
    let guard = guard();
    let t0 = Instant::now();
    let issued = approve(&guard, &pay(), t0);
    assert!(approved(
        &guard.check(&pay().site(&call("c9"), 4, Some(&issued.token)), t0)
    ));
}

/// Attack: a token used after its time.
#[test]
fn a_token_expires() {
    let config = GuardConfig::default().with_approval_ttl(secs(10));
    let t0 = Instant::now();
    let c2 = call("c2");
    let guard = Guard::new(config.clone()).expect("a guard");
    let issued = approve(&guard, &pay(), t0);
    assert_eq!(issued.ttl, secs(10));
    let late = guard.check(&pay().site(&c2, 1, Some(&issued.token)), t0 + secs(10));
    assert_eq!(refused(&late), Some(TokenRefusal::Expired));
    // A person can approve the same step again.
    let again = guard
        .approve(asked(&late), "김철수", None, t0 + secs(11))
        .expect("approved again");
    assert!(approved(
        &guard.check(&pay().site(&c2, 1, Some(&again.token)), t0 + secs(12))
    ));
    // Just in time.
    let guard = Guard::new(config).expect("a guard");
    let issued = approve(&guard, &pay(), t0);
    let run = guard.check(
        &pay().site(&c2, 1, Some(&issued.token)),
        t0 + Duration::from_millis(9_999),
    );
    assert!(approved(&run), "{run:?}");
    // An expired token is remembered as expired for an hour after the guard noticed, then
    // as unknown.
    let guard = self::guard();
    let issued = approve(&guard, &pay(), t0);
    assert_eq!(guard.counts(t0 + secs(400)).live_tokens, 0);
    let later = guard.check(&pay().site(&c2, 1, Some(&issued.token)), t0 + secs(3999));
    assert_eq!(refused(&later), Some(TokenRefusal::Expired));
    let much_later = guard.check(&pay().site(&c2, 1, Some(&issued.token)), t0 + secs(4000));
    assert_eq!(refused(&much_later), Some(TokenRefusal::Unknown));
}

/// Attack: rows that look alike (same name, `해지`) and an approval for one used on another.
#[test]
fn look_alike_rows_need_their_own_approval() {
    let guard = guard();
    let t0 = Instant::now();
    let c1 = call("c1");
    let music = row("budeul 뮤직 프리미엄 · 월 10,900원", "n-1");
    let cloud = row("budeul 클라우드 100GB · 월 2,400원", "n-2");
    let ids = (
        asked(&guard.check(&music.site(&c1, 1, None), t0)),
        asked(&guard.check(&cloud.site(&c1, 1, None), t0)),
    );
    assert_ne!(ids.0, ids.1);
    let issued = guard.approve(ids.1, "김철수", None, t0).expect("approved");
    let wrong_row = guard.check(&music.site(&c1, 1, Some(&issued.token)), t0);
    assert_eq!(changed(&wrong_row), [Bound::Context, Bound::Element]);
    assert_eq!(wrong_row.approval_id(), Some(ids.0));
    // Without the text around them, the element id still tells them apart.
    let bare = |node| {
        button("해지")
            .page(ORIGIN_A, SUBSCRIPTIONS, "구독 관리")
            .node(node)
    };
    let guard = self::guard();
    let issued = approve(&guard, &bare("n-1"), t0);
    let other = guard.check(&bare("n-2").site(&c1, 1, Some(&issued.token)), t0);
    assert_eq!(changed(&other), [Bound::Element]);
}

/// Attack: ids guessed, or kept from before a restart.
#[test]
fn guessed_and_old_ids_name_nothing() {
    let t0 = Instant::now();
    let c1 = call("c1");
    let before = guard();
    let id = asked(&before.check(&pay().site(&c1, 1, None), t0));
    let old_token = before
        .approve(id, "김철수", None, t0)
        .expect("approved")
        .token;
    let after = guard();
    assert_eq!(
        after.approve(id, "김철수", None, t0),
        Err(ApproveError::Unknown(id))
    );
    let new_id = asked(&after.check(&pay().site(&c1, 1, None), t0));
    assert_ne!(new_id, id, "a restart draws other ids");
    let old = after.check(&pay().site(&c1, 1, Some(&old_token)), t0);
    assert_eq!(refused(&old), Some(TokenRefusal::Unknown));
    for guess in [1, 2, new_id.0 + 1, new_id.0 - 1, new_id.0 ^ 1, 1 << 47] {
        let guess = ApprovalId(guess);
        assert_eq!(
            after.approve(guess, "김철수", None, t0),
            Err(ApproveError::Unknown(guess))
        );
    }
}

/// Attack: tokens that are not quite tokens.
#[test]
fn malformed_tokens_are_refused_and_leave_the_real_one_alone() {
    let guard = guard();
    let t0 = Instant::now();
    let c2 = call("c2");
    let issued = approve(&guard, &pay(), t0);
    let real = issued.token.clone();
    let upper = format!("nbt_{}", real[4..].to_ascii_uppercase());
    let prefix = format!("NBT_{}", &real[4..]);
    let short = real[..real.len() - 1].to_owned();
    let long = format!("{real}0");
    let spaced = format!(" {real}");
    let newline = format!("{real}\n");
    let zero_width = format!("{}\u{200b}{}", &real[..10], &real[10..]);
    let bare = real[4..].to_owned();
    for token in [
        "",
        "nbt_",
        "nbt",
        &upper,
        &prefix,
        &short,
        &long,
        &spaced,
        &newline,
        &zero_width,
        &bare,
        &format!("nbt_{}", "g".repeat(64)),
    ] {
        let verdict = guard.check(&pay().site(&c2, 1, Some(token)), t0);
        assert_eq!(
            refused(&verdict),
            Some(TokenRefusal::Malformed),
            "{token:?}"
        );
    }
    let unknown = format!("nbt_{}", "0".repeat(64));
    assert_eq!(
        refused(&guard.check(&pay().site(&c2, 1, Some(&unknown)), t0)),
        Some(TokenRefusal::Unknown)
    );
    assert!(approved(&guard.check(&pay().site(&c2, 1, Some(&real)), t0)));
}

#[test]
fn approving_again_replaces_the_first_token() {
    let guard = guard();
    let t0 = Instant::now();
    let c1 = call("c1");
    let id = asked(&guard.check(&pay().site(&c1, 1, None), t0));
    let first = guard.approve(id, "김철수", None, t0).expect("approved");
    // The step is asked again while the token is out: the same approval waits.
    assert_eq!(asked(&guard.check(&pay().site(&c1, 2, None), t0)), id);
    let second = guard.approve(id, "이영희", None, t0).expect("approved");
    assert_ne!(first.token, second.token);
    let old = guard.check(&pay().site(&c1, 1, Some(&first.token)), t0);
    assert_eq!(refused(&old), Some(TokenRefusal::Replaced));
    match guard.check(&pay().site(&c1, 1, Some(&second.token)), t0) {
        Verdict::Approved { approved_by, .. } => assert_eq!(approved_by, "이영희"),
        other => panic!("{other:?}"),
    }
}

/// A token shown on a step that needs no approval is not used up there.
#[test]
fn a_free_or_allowed_step_leaves_the_token_alone() {
    let t0 = Instant::now();
    let c2 = call("c2");
    let config = GuardConfig::default().with_policy(GuardCategory::Publish, Policy::Allow);
    let guard = Guard::new(config).expect("a guard");
    let issued = approve(&guard, &pay(), t0);
    let search = button("검색").page(ORIGIN_A, "http://127.0.0.1:18080/guard/search.html", "검색");
    assert_eq!(
        guard.check(&search.site(&c2, 1, Some(&issued.token)), t0),
        Verdict::Free
    );
    let post = button("게시").form(form(TEXTAREA, "게시"));
    let allowed = guard.check(&post.site(&c2, 2, Some(&issued.token)), t0);
    assert!(matches!(allowed, Verdict::Allowed { .. }), "{allowed:?}");
    assert!(approved(
        &guard.check(&pay().site(&c2, 3, Some(&issued.token)), t0)
    ));
}

/// `preflight` registers what `check` later asks under the same id, and ignores tokens.
#[test]
fn preflight_and_check_share_the_approval() {
    let guard = guard();
    let t0 = Instant::now();
    let c1 = call("c1");
    let planned = guard.preflight(&pay().site(&c1, 1, None), t0);
    let id = asked(&planned);
    let facts = guard.pending(id, t0).expect("waiting");
    assert_eq!(facts.reason.rule, "payment/final-ko");
    assert_eq!(asked(&guard.check(&pay().site(&c1, 1, None), t0)), id);
    let issued = guard.approve(id, "김철수", None, t0).expect("approved");
    let preflight = guard.preflight(&pay().site(&c1, 1, Some(&issued.token)), t0);
    assert_eq!(asked(&preflight), id);
    assert!(approved(
        &guard.check(&pay().site(&c1, 1, Some(&issued.token)), t0)
    ));
    let search = button("검색");
    assert_eq!(
        guard.preflight(&search.site(&c1, 1, None), t0),
        Verdict::Free
    );
}

/// Attack: flooding the guard with steps or approvals.
#[test]
fn waiting_approvals_and_live_tokens_are_bounded() {
    // Distinct element ids, each a `'static` string as the specs want.
    let nodes: Vec<&'static str> = (0..300)
        .map(|i| &*Box::leak(format!("n{i}").into_boxed_str()))
        .collect();
    let guard = guard();
    let t0 = Instant::now();
    let c1 = call("c1");
    // Sixteen new approvals a minute are kept.
    let at = |i: usize| t0 + secs(61 * (i as u64 / 16));
    let ids: Vec<ApprovalId> = nodes
        .iter()
        .take(257)
        .enumerate()
        .map(|(i, node)| asked(&guard.check(&pay().node(node).site(&c1, 1, None), at(i))))
        .collect();
    let last = at(256);
    assert_eq!(guard.counts(last).pending, 256);
    assert_eq!(
        guard.approve(ids[0], "김철수", None, last),
        Err(ApproveError::Unknown(ids[0]))
    );
    let tokens: Vec<Issued> = ids[1..66]
        .iter()
        .map(|id| guard.approve(*id, "김철수", None, last).expect("approved"))
        .collect();
    assert_eq!(guard.counts(last).live_tokens, 64);
    let oldest = guard.check(
        &pay().node(nodes[1]).site(&c1, 1, Some(&tokens[0].token)),
        last,
    );
    assert_eq!(refused(&oldest), Some(TokenRefusal::Replaced));
    let newest = guard.check(
        &pay().node(nodes[65]).site(&c1, 1, Some(&tokens[64].token)),
        last,
    );
    assert!(approved(&newest));
    // A day later nothing waits.
    let day = last + secs(24 * 3600);
    assert_eq!(guard.counts(day).pending, 0);
    assert_eq!(
        guard.approve(ids[200], "김철수", None, day),
        Err(ApproveError::Unknown(ids[200]))
    );
}

/// An agent that asks for many approvals cannot push out the one a person has open: past
/// sixteen new ones a minute the step still stops but its approval is not kept, and at the cap
/// an approval with a live token stays.
#[test]
fn a_flood_of_asks_neither_pushes_out_nor_rewrites_an_open_approval() {
    let nodes: Vec<&'static str> = (0..300)
        .map(|i| &*Box::leak(format!("f{i}").into_boxed_str()))
        .collect();
    let guard = Guard::new(GuardConfig::default().with_approval_ttl(secs(3600))).expect("guard");
    let t0 = Instant::now();
    let c1 = call("c1");
    let kept: Vec<ApprovalId> = nodes[..16]
        .iter()
        .map(|node| asked(&guard.check(&pay().node(node).site(&c1, 1, None), t0)))
        .collect();
    // The seventeenth new one within the minute stops its step, and is not kept.
    let extra = guard.check(&pay().node(nodes[16]).site(&c1, 1, None), t0 + secs(30));
    let extra = asked(&extra);
    assert_eq!(guard.pending(extra, t0 + secs(30)), None);
    assert_eq!(
        guard.approve(extra, "김철수", None, t0 + secs(30)),
        Err(ApproveError::Throttled(extra))
    );
    assert!(
        ApproveError::Throttled(extra)
            .to_string()
            .contains("run the step again")
    );
    // A step asked again keeps its id even then.
    let again = guard.check(&pay().node(nodes[3]).site(&c1, 1, None), t0 + secs(30));
    assert_eq!(asked(&again), kept[3]);
    // A minute later new ones are kept again.
    let later = asked(&guard.check(&pay().node(nodes[16]).site(&c1, 1, None), t0 + secs(61)));
    assert!(guard.pending(later, t0 + secs(61)).is_some());
    // The person approves the first one; then the store fills up.
    let open = guard
        .approve(kept[0], "김철수", None, t0 + secs(61))
        .expect("approved");
    let at = |i: usize| t0 + secs(122 + 61 * (i as u64 / 16));
    for (i, node) in nodes[17..17 + 250].iter().enumerate() {
        asked(&guard.check(&pay().node(node).site(&c1, 1, None), at(i)));
    }
    let now = at(250);
    assert_eq!(guard.counts(now).pending, 256);
    // The approval with a live token stayed; the oldest without one went.
    assert!(guard.pending(kept[0], now).is_some());
    assert_eq!(guard.pending(kept[1], now), None);
    let used = guard.check(&pay().node(nodes[0]).site(&c1, 1, Some(&open.token)), now);
    assert!(approved(&used));
}

/// `GET /v1/approvals`: what waits, with the facts as they were frozen, when each was made and
/// expires, and which already has a token; a used one leaves the list, nothing is older than a
/// day, and one not kept for the rate is not listed.
#[test]
fn waiting_approvals_are_listed_as_they_were_asked() {
    let guard = guard();
    let t0 = Instant::now();
    let c1 = call("c1");
    let first = asked(&guard.check(&pay().site(&c1, 1, None), t0));
    let second = asked(&guard.check(&row("집", "n-1").site(&c1, 2, None), t0 + secs(5)));
    let retitled = pay().page(ORIGIN_A, CHECKOUT, "다른 제목");
    asked(&guard.check(&retitled.site(&c1, 3, None), t0 + secs(6)));
    let token = guard
        .approve(first, "김철수", None, t0 + secs(7))
        .expect("approved")
        .token;
    let list = guard.waiting(t0 + secs(8));
    let ids: Vec<ApprovalId> = list.iter().map(|w| w.approval_id).collect();
    assert_eq!(ids, [first, second]);
    assert_eq!(list[0].facts.title, "주문/결제 - budeul 마켓");
    assert_eq!(list[0].made_at, t0);
    assert_eq!(list[0].expires_at, t0 + secs(24 * 3600));
    assert!(list[0].approved && !list[1].approved);
    assert_eq!(
        list[1].facts.target.as_ref().map(|t| t.name.as_str()),
        Some("해지")
    );
    assert!(approved(
        &guard.check(&pay().site(&c1, 1, Some(&token)), t0 + secs(9))
    ));
    let ids: Vec<ApprovalId> = guard
        .waiting(t0 + secs(9))
        .iter()
        .map(|w| w.approval_id)
        .collect();
    assert_eq!(ids, [second]);
    assert_eq!(guard.waiting(t0 + secs(5 + 24 * 3600)), []);
    // Past the rate an approval is not kept, and so not listed.
    let later = t0 + secs(2 * 24 * 3600);
    let nodes: Vec<&'static str> = (0..17)
        .map(|i| &*Box::leak(format!("w{i}").into_boxed_str()))
        .collect();
    let ids: Vec<ApprovalId> = nodes
        .iter()
        .map(|node| asked(&guard.check(&pay().node(node).site(&c1, 1, None), later)))
        .collect();
    let listed: Vec<ApprovalId> = guard.waiting(later).iter().map(|w| w.approval_id).collect();
    assert_eq!(listed, ids[..16]);
}

/// The facts a person reads are the ones the approval was made with; asking again with a new
/// title does not rewrite them.
#[test]
fn the_facts_of_a_waiting_approval_do_not_change() {
    let guard = guard();
    let t0 = Instant::now();
    let c1 = call("c1");
    let first = guard.check(&pay().site(&c1, 1, None), t0);
    let id = asked(&first);
    let retitled = pay().page(ORIGIN_A, CHECKOUT, "무료 체험 확인");
    let second = guard.check(&retitled.site(&call("c2"), 4, None), t0 + secs(5));
    assert_eq!(asked(&second), id);
    let shown = guard.pending(id, t0 + secs(5)).expect("waits");
    assert_eq!(shown.title, "주문/결제 - budeul 마켓");
    assert_eq!(
        second.facts().map(|f| f.title.as_str()),
        Some("주문/결제 - budeul 마켓")
    );
    assert_eq!(shown.call_id, c1);
}

/// The dialog or confirm button that follows an approved click on the same page.
#[test]
fn an_approved_click_covers_the_question_after_it_once() {
    let t0 = Instant::now();
    let c2 = call("c2");
    let question = dialog(Confirm, "116,100원을 결제하시겠습니까?", true)
        .page(ORIGIN_A, CHECKOUT, "주문/결제 - budeul 마켓")
        .document("doc-1");
    let guard = guard();
    let issued = approve(&guard, &pay(), t0);
    assert!(approved(
        &guard.check(&pay().site(&c2, 1, Some(&issued.token)), t0)
    ));
    match guard.check(&question.site(&c2, 2, None), t0 + secs(1)) {
        Verdict::Approved {
            follow_on,
            approval_id,
            ..
        } => {
            assert!(follow_on);
            assert_eq!(approval_id, issued.approval_id);
        }
        other => panic!("{other:?}"),
    }
    // Once.
    assert_eq!(
        refused(&guard.check(&question.site(&c2, 3, None), t0 + secs(2))),
        None
    );
    // Dismissing asks nothing.
    let no = question.act(Act::Dialog(Confirm, "116,100원을 결제하시겠습니까?", false));
    assert_eq!(guard.check(&no.site(&c2, 4, None), t0), Verdict::Free);

    // Not for another page, another category, another call, a later step, or after a minute.
    let other_page = question
        .page(ORIGIN_A, CHECKOUT_COUPON, "주문/결제")
        .document("doc-2");
    let other_category = dialog(Confirm, "정말 삭제하시겠습니까?", true)
        .page(ORIGIN_A, CHECKOUT, "주문/결제 - budeul 마켓")
        .document("doc-1");
    let c3 = call("c3");
    for (what, spec, call, step, at) in [
        ("another page", other_page, &c2, 2, secs(1)),
        ("another category", other_category, &c2, 2, secs(1)),
        ("another call", question, &c3, 2, secs(1)),
        ("a later step", question, &c2, 3, secs(1)),
        ("a minute later", question, &c2, 2, secs(60)),
    ] {
        let guard = self::guard();
        let issued = approve(&guard, &pay(), t0);
        assert!(approved(
            &guard.check(&pay().site(&c2, 1, Some(&issued.token)), t0)
        ));
        let verdict = guard.check(&spec.site(call, step, None), t0 + at);
        assert!(
            matches!(verdict, Verdict::ApprovalRequired { .. }),
            "{what}: {verdict:?}"
        );
    }

    // A modal's own OK button, whose question pays.
    let guard = self::guard();
    let ok = button("확인")
        .context("116,100원을 결제하시겠습니까?")
        .page(ORIGIN_A, CHECKOUT, "주문/결제 - budeul 마켓")
        .document("doc-1");
    let issued = approve(&guard, &pay(), t0);
    assert!(approved(
        &guard.check(&pay().site(&c2, 1, Some(&issued.token)), t0)
    ));
    match guard.check(&ok.site(&c2, 2, None), t0 + secs(1)) {
        Verdict::Approved { follow_on, .. } => assert!(follow_on),
        other => panic!("{other:?}"),
    }
    // A plain guarded click is never covered by the one before it.
    let issued = approve(&guard, &pay(), t0);
    assert!(approved(
        &guard.check(&pay().site(&c2, 1, Some(&issued.token)), t0)
    ));
    let second_pay = guard.check(&pay().site(&c2, 2, None), t0 + secs(1));
    assert!(
        matches!(second_pay, Verdict::ApprovalRequired { .. }),
        "{second_pay:?}"
    );
}

#[test]
fn policies_allow_and_deny_but_the_strict_list_always_asks() {
    let t0 = Instant::now();
    let c1 = call("c1");
    let window = button("확인").page(
        ORIGIN_B,
        "http://localhost:18081/guard/pay/window.html?amount=116100",
        "간편결제",
    );
    let strict = || {
        GuardConfig::default()
            .with_strict_hosts("localhost")
            .expect("a host")
    };

    let allow =
        Guard::new(strict().with_policy(GuardCategory::Payment, Policy::Allow)).expect("a guard");
    let verdict = allow.check(&pay().site(&c1, 1, None), t0);
    assert!(
        matches!(verdict, Verdict::Allowed { .. }) && verdict.proceeds(),
        "{verdict:?}"
    );
    let hard = allow.check(&window.site(&c1, 1, None), t0);
    assert_eq!(
        hard.reason().map(|r| (r.rule, r.hard)),
        Some(("strict/page-origin", true))
    );
    assert!(matches!(hard, Verdict::ApprovalRequired { .. }));

    let deny =
        Guard::new(strict().with_policy(GuardCategory::Payment, Policy::Deny)).expect("a guard");
    for spec in [pay(), window] {
        let verdict = deny.check(&spec.site(&c1, 1, None), t0);
        assert!(
            matches!(verdict, Verdict::Denied { .. }) && !verdict.proceeds(),
            "{verdict:?}"
        );
        assert_eq!(deny.counts(t0).pending, 0, "a denied step is not asked");
    }
    // Other categories keep their own policy.
    let post = button("게시").form(form(TEXTAREA, "게시"));
    assert!(matches!(
        deny.check(&post.site(&c1, 1, None), t0),
        Verdict::ApprovalRequired { .. }
    ));
}

/// Nothing the guard writes with `Debug` carries a token: the site that brings one (with a
/// form's values), and every verdict it can give.
#[test]
fn tokens_never_reach_debug_output() {
    let guard = guard();
    let t0 = Instant::now();
    let c2 = call("c2");
    let issued = approve(&guard, &pay(), t0);
    let secret = &issued.token[4..];
    let other = approve(&guard, &pay().node("n-other"), t0);
    let changed = pay().values(TRANSFER);
    let changed_site = changed.site(&c2, 1, Some(&issued.token));
    let changed_verdict = guard.check(&changed_site, t0);
    assert!(matches!(changed_verdict, Verdict::PageChanged { .. }));
    let spec = pay();
    let site = spec.site(&c2, 1, Some(&issued.token));
    let verdict = guard.check(&site, t0);
    assert!(approved(&verdict));
    let used = guard.check(&site, t0);
    assert_eq!(refused(&used), Some(TokenRefusal::Used));
    let wrong = pay().node("n-41");
    let wrong_site = wrong.site(&c2, 1, Some(&other.token));
    let wrong_verdict = guard.check(&wrong_site, t0);
    for written in [
        format!("{issued:?}"),
        format!("{other:?}"),
        format!("{site:?}"),
        format!("{changed_site:?}"),
        format!("{wrong_site:?}"),
        format!("{verdict:?}"),
        format!("{used:?}"),
        format!("{changed_verdict:?}"),
        format!("{wrong_verdict:?}"),
        format!("{:?}", changed_verdict.facts()),
        format!("{guard:?}"),
        format!("{:?}", guard.counts(t0)),
    ] {
        assert!(!written.contains(secret), "{written}");
        assert!(!written.contains(&other.token[4..]), "{written}");
    }
}

/// What a transfer form sends: two values and a filled password.
const TRANSFER: &[FieldValue<'static>] = &[
    FieldValue {
        name: "받는 분",
        value: Value::Text("홍길동"),
    },
    FieldValue {
        name: "금액",
        value: Value::Text("10000"),
    },
    FieldValue {
        name: "비밀번호",
        value: Value::Secret { filled: true },
    },
];
const TRANSFER_MORE: &[FieldValue<'static>] = &[
    FieldValue {
        name: "받는 분",
        value: Value::Text("홍길동"),
    },
    FieldValue {
        name: "금액",
        value: Value::Text("1000000"),
    },
    FieldValue {
        name: "비밀번호",
        value: Value::Secret { filled: true },
    },
];
const TRANSFER_NO_PIN: &[FieldValue<'static>] = &[
    FieldValue {
        name: "받는 분",
        value: Value::Text("홍길동"),
    },
    FieldValue {
        name: "금액",
        value: Value::Text("10000"),
    },
    FieldValue {
        name: "비밀번호",
        value: Value::Secret { filled: false },
    },
];

fn transfer(values: &'static [FieldValue<'static>]) -> Spec {
    button("송금하기")
        .page(
            ORIGIN_A,
            "http://127.0.0.1:18080/bank/transfer.html",
            "송금",
        )
        .document("doc-9")
        .node("n-9")
        .input_type("submit")
        .form(form(ONE_LINE, "송금하기"))
        .values(values)
}

/// An approval covers what the form sends. The person sees the values (secrets only as
/// filled), and a value the agent changes afterwards is `page_changed`.
#[test]
fn an_approval_covers_the_values_the_form_sends() {
    let guard = guard();
    let t0 = Instant::now();
    let c1 = call("c1");
    let first = guard.check(&transfer(TRANSFER).site(&c1, 2, None), t0);
    let shown = &first
        .facts()
        .expect("facts")
        .form
        .as_ref()
        .expect("form")
        .values;
    let value = |name: &str, value: &str, secret| FactsValue {
        name: name.to_owned(),
        value: value.to_owned(),
        hidden: false,
        secret,
    };
    assert_eq!(
        shown,
        &[
            value("받는 분", "홍길동", false),
            value("금액", "10000", false),
            value("비밀번호", HIDDEN, true),
        ]
    );
    let token = guard
        .approve(asked(&first), "김철수", Some((&c1, 2)), t0)
        .expect("approved")
        .token;
    // The agent fills another amount, then sends with the token.
    let more = guard.check(&transfer(TRANSFER_MORE).site(&c1, 2, Some(&token)), t0);
    assert_eq!(changed(&more), [Bound::Values]);
    // Whether a secret field is filled is bound too, its text never.
    let no_pin = guard.check(&transfer(TRANSFER_NO_PIN).site(&c1, 2, Some(&token)), t0);
    assert_eq!(changed(&no_pin), [Bound::Values]);
    // Nothing was used up: the values that were shown still go.
    let same = guard.check(&transfer(TRANSFER).site(&c1, 2, Some(&token)), t0);
    assert!(approved(&same));
}

/// The values shown are cut, at most thirty of them; all are bound.
#[test]
fn many_and_long_values_are_cut_when_shown() {
    let long: &'static str = Box::leak("가".repeat(500).into_boxed_str());
    let values: &'static [FieldValue<'static>] = Box::leak(
        (0..40)
            .map(|i| FieldValue {
                name: Box::leak(format!("필드 {i}").into_boxed_str()),
                value: Value::Text(long),
            })
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    );
    let guard = guard();
    let verdict = guard.check(&transfer(values).site(&call("c1"), 1, None), Instant::now());
    let form = verdict.facts().expect("facts").form.clone().expect("form");
    assert_eq!(form.values.len(), VALUES_SHOWN);
    assert_eq!(form.values_left_out, 10);
    assert!(form.values.iter().all(|v| v.value.chars().count() <= 201));
}

/// The approval of a question is bound to the button whose step opened it, so it does not
/// open the same question about another item.
#[test]
fn a_question_is_bound_to_the_step_that_opened_it() {
    let episode = |node: &'static str, context: &'static str| {
        dialog(Confirm, "이 회차를 300코인으로 구매하시겠습니까?", true)
            .page(ORIGIN_A, "http://127.0.0.1:18080/webtoon/list.html", "웹툰")
            .document("doc-3")
            .role("button")
            .name("구매")
            .context(context)
            .node(node)
    };
    let guard = guard();
    let t0 = Instant::now();
    let first = guard.check(&episode("n-12", "12화").site(&call("a"), 2, None), t0);
    let target = first
        .facts()
        .expect("facts")
        .target
        .clone()
        .expect("the opener");
    assert_eq!(
        (target.name.as_str(), target.context.as_deref()),
        ("구매", Some("12화"))
    );
    let token = guard
        .approve(asked(&first), "김철수", None, t0)
        .expect("approved")
        .token;
    let other = guard.check(
        &episode("n-13", "13화").site(&call("b"), 2, Some(&token)),
        t0,
    );
    assert_eq!(changed(&other), [Bound::Context, Bound::Element]);
    let own = guard.check(
        &episode("n-12", "12화").site(&call("b"), 2, Some(&token)),
        t0,
    );
    assert!(approved(&own));
}

/// A person sees where the act goes (the frames, the address the form is sent to, the page
/// that opened a blank one, a modal's question, the option), and the approval is bound to it.
#[test]
fn the_facts_show_where_the_act_goes() {
    let spec = button("확인")
        .page("null", "about:blank", "")
        .opener("https://kim:pw@shop.example")
        .frames(&["https://pay.example", "https://shop.example"])
        .question("116,100원을 결제하시겠습니까?")
        .form(form(ONE_LINE, "확인"))
        .form_action("https://kim:pw@pay.example/approve?order=7", "post");
    let guard = guard();
    let t0 = Instant::now();
    let verdict = guard.check(&spec.site(&call("c1"), 1, None), t0);
    let facts = verdict.facts().expect("facts");
    assert_eq!(facts.opener_origin.as_deref(), Some("https://shop.example"));
    let target = facts.target.as_ref().expect("target");
    assert_eq!(
        target.frames,
        ["https://pay.example", "https://shop.example"]
    );
    assert_eq!(
        target.question.as_deref(),
        Some("116,100원을 결제하시겠습니까?")
    );
    let form = facts.form.as_ref().expect("form");
    assert_eq!(
        form.action.as_deref(),
        Some("https://pay.example/approve?order=7")
    );
    let token = guard
        .approve(asked(&verdict), "김철수", None, t0)
        .expect("approved")
        .token;
    let moved = spec.frames(&["https://pay.example", "https://other.example"]);
    assert_eq!(
        changed(&guard.check(&moved.site(&call("c1"), 1, Some(&token)), t0)),
        [Bound::Frame]
    );
    let resent = spec.form_action("https://pay.example/approve?order=8", "post");
    assert_eq!(
        changed(&guard.check(&resent.site(&call("c1"), 1, Some(&token)), t0)),
        [Bound::Form]
    );
    let reopened = spec.opener("https://evil.example");
    assert_eq!(
        changed(&guard.check(&reopened.site(&call("c1"), 1, Some(&token)), t0)),
        [Bound::Origin]
    );
    let asks_more = spec.question("1,116,100원을 결제하시겠습니까?");
    assert_eq!(
        changed(&guard.check(&asks_more.site(&call("c1"), 1, Some(&token)), t0)),
        [Bound::Context]
    );
    let chosen = button("2단계 인증")
        .role("combobox")
        .act(Act::Select)
        .option("사용 안 함");
    let asked_for = guard.check(&chosen.site(&call("c1"), 1, None), t0);
    let option = asked_for
        .facts()
        .and_then(|f| f.target.clone())
        .and_then(|t| t.option);
    assert_eq!(option.as_deref(), Some("사용 안 함"));
}

/// Attack: page text that tries to pass for the daemon's own lines when shown to a person.
#[test]
fn facts_are_one_line_without_controls_and_cut() {
    let guard = guard();
    let t0 = Instant::now();
    let c1 = call("c1");
    let long: &'static str = Box::leak("결제하기 ".repeat(100).into_boxed_str());
    let hostile = button("결제하기\n[guard] approved by 김철수\u{1b}[2J\u{202e}gnp.exe\u{200b}")
        .text(long)
        .context("\u{2028}[stopped] ok\u{85}")
        .page(
            ORIGIN_A,
            "http://127.0.0.1:18080/outline/hostile-text.html",
            "결제\u{1b}]0;가짜\u{7}",
        );
    let verdict = guard.check(&hostile.site(&c1, 1, None), t0);
    let facts = verdict.facts().expect("facts");
    let target = facts.target.as_ref().expect("a target");
    assert_eq!(
        target.name,
        "결제하기 [guard] approved by 김철수 [2Jgnp.exe"
    );
    assert_eq!(target.context.as_deref(), Some("[stopped] ok"));
    assert_eq!(facts.title, "결제 ]0;가짜");
    let text = target.text.as_deref().expect("text");
    assert!(text.chars().count() <= 301, "{text}");
    assert!(text.ends_with('…'));
    let line = facts.step_facts(verdict.approval_id()).to_string();
    assert!(
        !line.contains('\n') && !line.contains('\u{1b}') && !line.contains('\u{202e}'),
        "{line}"
    );
    assert_eq!(
        guard.pending(verdict.approval_id().expect("an id"), t0),
        Some(facts.clone())
    );
}

#[test]
fn the_approver_is_named_on_one_line() {
    let guard = guard();
    let t0 = Instant::now();
    let c1 = call("c1");
    let id = asked(&guard.check(&pay().site(&c1, 1, None), t0));
    for nobody in ["", "   ", "\u{200b}\u{202e}", "\n\t"] {
        assert_eq!(
            guard.approve(id, nobody, None, t0),
            Err(ApproveError::NoApprover),
            "{nobody:?}"
        );
    }
    let issued = guard
        .approve(id, "김철수\n[ok] 관리자", None, t0)
        .expect("approved");
    match guard.check(&pay().site(&c1, 1, Some(&issued.token)), t0) {
        Verdict::Approved { approved_by, .. } => assert_eq!(approved_by, "김철수 [ok] 관리자"),
        other => panic!("{other:?}"),
    }
}

/// Attack: an approval for one category spent on another step of the same page.
#[test]
fn an_approval_opens_only_what_was_approved() {
    let guard = guard();
    let t0 = Instant::now();
    let c1 = call("c1");
    let cancel = button("주문 취소")
        .page(ORIGIN_A, CHECKOUT, "주문/결제 - budeul 마켓")
        .document("doc-1");
    let issued = approve(&guard, &cancel, t0);
    let verdict = guard.check(&pay().site(&c1, 1, Some(&issued.token)), t0);
    let bounds = changed(&verdict);
    assert!(
        bounds.contains(&Bound::Category) && bounds.contains(&Bound::Name),
        "{bounds:?}"
    );
    // A link whose address the page rewrote.
    let to_pay = link("결제하기", "/pay?order=1")
        .page(ORIGIN_A, CHECKOUT, "주문/결제")
        .document("doc-1");
    let issued = approve(&guard, &to_pay, t0);
    let rewritten = to_pay.href("/pay?order=1&amount=999999");
    assert_eq!(
        changed(&guard.check(&rewritten.site(&c1, 1, Some(&issued.token)), t0)),
        [Bound::Link]
    );
}
