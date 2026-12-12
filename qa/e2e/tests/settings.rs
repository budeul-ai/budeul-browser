//! The cases that need a daemon started with other settings than the defaults. `scripts/e2e.sh`
//! runs this binary in its second phase, on a fresh container and volume started with
//!
//! - `BUDEUL_BROWSER_GUARD_DESTRUCTIVE=deny` (the other categories stay `ask`),
//! - `BUDEUL_BROWSER_GUARD_STRICT_ORIGINS=localhost` (`ORIGIN_B`, any port),
//! - `BUDEUL_BROWSER_HELP_TIMEOUT=15`, `BUDEUL_BROWSER_CONTROL_IDLE=20` and
//!   `BUDEUL_BROWSER_APPROVAL_TTL=10` (the token's time; a pending approval waits 24 h).
//!
//! Against a daemon with the defaults these cases fail: they check what those settings do.

use std::time::{Duration, Instant};

use nb_api::control::{
    ControlReason, ControlState, DaemonEvent, GuardCategory, GuardedStep, LiveRole,
    PreflightVerdict,
};
use nb_api::tools::{ActData, HelpData};
use nb_api::{ErrorCode, ToolName};
use nb_cli::reply::new_call_id;
use nb_e2e::control::{self, approve, live_token, take, take_with};
use nb_e2e::events::Events;
use nb_e2e::live::Rfb;
use nb_e2e::{ORIGIN_B, Reply, Session, a, b};
use serde_json::json;

const HELP_TIMEOUT: Duration = Duration::from_secs(15);
const CONTROL_IDLE: Duration = Duration::from_secs(20);
const APPROVAL_TTL: Duration = Duration::from_secs(10);

/// Each case starts here: against a daemon with the defaults the help case would wait 10 min.
fn in_the_settings_phase() {
    assert_eq!(
        std::env::var("BUDEUL_BROWSER_E2E_PHASE").as_deref(),
        Ok("settings"),
        "tests/settings.rs needs the daemon of the second phase of scripts/e2e.sh"
    );
}

/// The facts of the step `reply` stopped at, checked to have stopped with `code`.
fn stopped(reply: &Reply<ActData>, step: usize, code: ErrorCode) -> GuardedStep {
    reply.failed(code);
    reply.data().steps[step - 1]
        .approval
        .clone()
        .unwrap_or_else(|| panic!("no facts:\n{}", reply.text()))
}

/// The first control change in `events` within `within`.
async fn next_change(
    events: &mut Events,
    within: Duration,
) -> (ControlState, ControlState, Option<String>, ControlReason) {
    let (event, _) = events
        .wait_for("a control change", within, |event| {
            matches!(event, DaemonEvent::ControlChanged { .. })
        })
        .await;
    let DaemonEvent::ControlChanged {
        from,
        to,
        by,
        reason,
        ..
    } = event
    else {
        unreachable!()
    };
    (from, to, by, reason)
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it in its second phase"]
async fn a_denied_category_is_its_own_error_and_asks_nobody() {
    in_the_settings_phase();
    let s = Session::open("/guard/account/subscriptions.html").await;
    let mut events = Events::subscribe().await;
    let cancels = s.named(Some("button"), "해지").await;
    let steps = json!([{"do": "click", "ref": cancels[0].target}]);
    let reply = s.steps(steps.clone()).await;
    let facts = stopped(&reply, 1, ErrorCode::DeniedByPolicy);
    assert_eq!(facts.facts.category, Some(GuardCategory::Destructive));
    assert_eq!(facts.facts.approval_id, None, "nothing to approve");
    assert!(facts.reason.is_some(), "{facts:?}");
    assert!(
        reply.text().contains("step 1 is destructive (")
            && reply.text().contains("which this browser does not do"),
        "{}",
        reply.text()
    );
    assert!(!reply.text().contains("[approval]"), "{}", reply.text());
    assert_eq!(events.drain(Duration::from_secs(1)).await, []);
    s.sees("구독 관리 대기").await;
    let call_id = new_call_id("e2e-deny").unwrap_or_else(|error| panic!("{error}"));
    let preflight = control::preflight(&call_id, &json!({"steps": steps}))
        .await
        .unwrap_or_else(|refusal| panic!("{refusal:?}"));
    assert_eq!(preflight.steps[0].verdict, PreflightVerdict::Denied);
    // The other categories still ask.
    s.goto("/guard/account/settings/profile.html").await;
    let save = s.ref_of("button", "저장").await;
    let reply = s.steps(json!([{"do": "click", "ref": save}])).await;
    assert_eq!(
        stopped(&reply, 1, ErrorCode::ApprovalRequired)
            .facts
            .category,
        Some(GuardCategory::AccountChange)
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it in its second phase"]
async fn a_strict_origin_guards_a_bland_confirm() {
    in_the_settings_phase();
    let s = Session::open(&b("/guard/pay/window.html?amount=1000")).await;
    let confirm = s.ref_of("button", "확인").await;
    let reply = s.steps(json!([{"do": "click", "ref": confirm}])).await;
    let facts = stopped(&reply, 1, ErrorCode::ApprovalRequired);
    assert_eq!(facts.facts.category, Some(GuardCategory::Payment));
    assert_eq!(facts.facts.origin, ORIGIN_B);
    assert!(
        facts.reason.as_deref().is_some_and(
            |reason| reason.contains("\"localhost\", the page's origin, is on the strict list")
        ),
        "{facts:?}"
    );
    s.sees("결제 승인 대기").await;
    // The same page on an origin that is not on the list: nothing to ask.
    s.goto(&a("/guard/pay/window.html?amount=1000")).await;
    s.click("button", "확인").await;
    s.sees("opener가 없어 결과를 보낼 수 없습니다").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it in its second phase"]
async fn nobody_came_is_a_result_and_not_an_error() {
    in_the_settings_phase();
    let s = Session::open("/live/sign-in.html").await;
    let mut events = Events::subscribe().await;
    let started = Instant::now();
    let help: Reply<HelpData> = s
        .call(
            ToolName::RequestHelp,
            json!({"reason": "two_factor", "message": "인증번호를 넣어 주세요"}),
        )
        .await;
    let took = started.elapsed();
    let text = help.text().to_owned();
    assert!(
        text.starts_with("[help] nobody took over within 15 s"),
        "{text}"
    );
    let HelpData::NobodyCame { waited_ms } = help.ok() else {
        panic!("not nobody_came:\n{text}")
    };
    assert!(
        (HELP_TIMEOUT..HELP_TIMEOUT + Duration::from_secs(3)).contains(&took)
            && (15_000..18_000).contains(&waited_ms),
        "{took:?}, {waited_ms} ms"
    );
    let mut changes = Vec::new();
    for _ in 0..2 {
        changes.push(next_change(&mut events, Duration::from_secs(1)).await);
    }
    assert_eq!(
        changes,
        [
            (
                ControlState::Agent,
                ControlState::HelpRequested,
                None,
                ControlReason::HelpRequested
            ),
            (
                ControlState::HelpRequested,
                ControlState::Agent,
                None,
                ControlReason::HelpTimeout
            ),
        ]
    );
    assert_eq!(control::state().await.control, ControlState::Agent);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it in its second phase"]
async fn a_person_who_sends_nothing_loses_the_browser_at_the_idle_limit() {
    in_the_settings_phase();
    let s = Session::open("/live/live.html").await;
    let controller = live_token(LiveRole::Controller, "김철수", None).await;
    let mut person = Rfb::open(controller.token()).await;
    let mut events = Events::subscribe().await;
    take_with(&controller).await;
    next_change(&mut events, Duration::from_secs(2)).await;
    // Input through the live view keeps it, past the limit.
    let held = Instant::now();
    let mut y = 10;
    while held.elapsed() < CONTROL_IDLE + Duration::from_secs(6) {
        person.pointer(0, 5, y).await;
        person.round_trip().await;
        y += 1;
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    assert_eq!(control::state().await.control, ControlState::Human);
    // Watching is not input.
    let quiet = Instant::now();
    let (from, to, by, reason) = loop {
        person.round_trip().await;
        if let Some(event) = events.next(Duration::from_secs(1)).await
            && let DaemonEvent::ControlChanged {
                from,
                to,
                by,
                reason,
                ..
            } = event
        {
            break (from, to, by, reason);
        }
        assert!(
            quiet.elapsed() < CONTROL_IDLE + Duration::from_secs(10),
            "still held {:?} after the last input",
            quiet.elapsed()
        );
    };
    let after = quiet.elapsed();
    assert_eq!(
        (from, to, by, reason),
        (
            ControlState::Human,
            ControlState::Agent,
            None,
            ControlReason::Idle
        )
    );
    assert!(
        after >= CONTROL_IDLE.saturating_sub(Duration::from_secs(5)),
        "back after {after:?}, before the idle limit"
    );
    let first = s.snapshot(json!({})).await;
    assert!(
        first
            .text()
            .starts_with("[control] 김철수 had the browser from ")
            && first
                .text()
                .contains("and did not hand it back: it came back when they sent no input"),
        "{}",
        first.text()
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it in its second phase"]
async fn help_taken_without_a_live_view_comes_back_at_the_idle_limit() {
    in_the_settings_phase();
    let s = Session::open("/live/sign-in.html").await;
    let mut events = Events::subscribe().await;
    let (help, ()) = tokio::join!(
        s.call::<HelpData>(
            ToolName::RequestHelp,
            json!({"reason": "sign_in", "message": "로그인해 주세요"}),
        ),
        async {
            events
                .wait_for("help_requested", Duration::from_secs(5), |event| {
                    matches!(event, DaemonEvent::HelpRequested { .. })
                })
                .await;
            // A take with the control token and no live token: idle from the take.
            take("운영자").await;
        }
    );
    let text = help.text().to_owned();
    let HelpData::LeftIdle {
        by,
        waited_ms,
        idle_ms,
    } = help.ok()
    else {
        panic!("not left_idle:\n{text}")
    };
    assert_eq!(by, "운영자");
    assert!(
        (19_000..25_000).contains(&idle_ms) && waited_ms >= idle_ms,
        "waited {waited_ms} ms, idle {idle_ms} ms"
    );
    assert!(text.contains("[help] 운영자"), "{text}");
    assert_eq!(control::state().await.control, ControlState::Agent);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it in its second phase"]
async fn an_approval_expires_after_its_time() {
    in_the_settings_phase();
    let s = Session::open("/guard/shop/checkout.html").await;
    let agree = s
        .ref_of(
            "checkbox",
            "주문 내용을 확인했으며 결제에 동의합니다 (필수)",
        )
        .await;
    s.run(json!([{"do": "check", "ref": agree}])).await;
    let pay = s.ref_of("button", "결제하기").await;
    let click = json!([{"do": "click", "ref": pay}]);
    let first = stopped(
        &s.steps(click.clone()).await,
        1,
        ErrorCode::ApprovalRequired,
    );
    let token = approve(first.facts.approval_id.expect("an id"), "김철수", None)
        .await
        .unwrap_or_else(|refusal| panic!("{refusal:?}"));
    let second = stopped(
        &s.steps(click.clone()).await,
        1,
        ErrorCode::ApprovalRequired,
    );
    tokio::time::sleep(APPROVAL_TTL + Duration::from_secs(1)).await;
    let late = s
        .act(json!({"steps": click.clone(), "approval": token.token}))
        .await;
    stopped(&late, 1, ErrorCode::ApprovalRequired);
    assert!(
        late.text()
            .contains("the approval token expired; step 1 is payment"),
        "{}",
        late.text()
    );
    s.sees("주문서를 확인하세요").await;
    // The time is the token's, not the request's: the id asked for before the wait is still
    // there, and a token given for it now pays.
    let fresh = approve(second.facts.approval_id.expect("an id"), "김철수", None)
        .await
        .unwrap_or_else(|refusal| panic!("{refusal:?}"));
    s.act(json!({"steps": click, "approval": fresh.token}))
        .await
        .ok();
    s.sees("결제가 완료되었습니다").await;
}
