//! `request_help` (design §4.6) with the default help timeout: a person signs in where the
//! agent may not, the request holds no turn, a cancel or a hang-up withdraws it, and the same
//! call id answers from the journal. "Nobody came" and the idle limit need short settings and
//! are in tests/settings.rs.

use std::time::{Duration, Instant};

use nb_api::control::{ControlReason, ControlState, DaemonEvent, LiveRole};
use nb_api::tools::{HelpData, HelpReason};
use nb_api::{CallId, ErrorCode, ToolName};
use nb_cli::reply::new_call_id;
use nb_e2e::control::{self, live_token, release, release_with, take, take_with};
use nb_e2e::events::Events;
use nb_e2e::live::{RETURN, Rfb, TAB, click_and_type};
use nb_e2e::{Reply, Session, env};
use serde_json::{Value, json};

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn only_a_visible_sign_in_submit_in_the_content_suggests_owner_help() {
    let s = Session::open("/nav/account-links.html").await;
    let hint = "call request_help with reason=sign_in";
    for mode in ["viewport", "full", "interactive"] {
        let public = s.snapshot(json!({"mode":mode})).await;
        assert!(
            public.is_ok() && !public.text().contains(hint),
            "{}",
            public.text()
        );
    }
    s.goto("/workflows/human-handoff.html").await;
    for mode in ["viewport", "full", "interactive"] {
        let page = s.snapshot(json!({"mode":mode})).await;
        assert!(page.is_ok(), "{}", page.text());
        assert_eq!(page.text().matches(hint).count(), 1, "{}", page.text());
    }
    s.click("link", "운영 시간 보기").await;
    let public = s.snapshot(json!({})).await;
    assert!(
        public.is_ok()
            && public.text().contains("마루 회관 운영 시간")
            && !public.text().contains(hint),
        "{}",
        public.text()
    );
}

fn help_arguments(message: &str) -> Value {
    json!({"reason": "sign_in", "message": message})
}

/// Waits until the daemon has asked for help (the event), so that what follows happens while
/// the request waits.
async fn asked(events: &mut Events, message: &str) {
    let (event, _) = events
        .wait_for("help_requested", Duration::from_secs(10), |event| {
            matches!(event, DaemonEvent::HelpRequested { .. })
        })
        .await;
    let DaemonEvent::HelpRequested {
        reason,
        message: said,
        ..
    } = event
    else {
        unreachable!()
    };
    assert_eq!((reason, said.as_str()), (HelpReason::SignIn, message));
}

fn changed(
    event: &DaemonEvent,
) -> Option<(ControlState, ControlState, Option<&str>, ControlReason)> {
    match event {
        DaemonEvent::ControlChanged {
            from,
            to,
            by,
            reason,
            ..
        } => Some((*from, *to, by.as_deref(), *reason)),
        _ => None,
    }
}

/// While a help request waits, it holds no turn: a snapshot answers at once, nothing else.
async fn only_snapshot_works(s: &Session) {
    let looked = Instant::now();
    let shot = s.snapshot(json!({})).await;
    assert!(shot.is_ok(), "{}", shot.text());
    assert!(looked.elapsed() < Duration::from_secs(2));
    assert!(
        shot.text().contains("control: help requested"),
        "{}",
        shot.text()
    );
    let refused = s.steps(json!([{"do": "wait", "ms": 10}])).await;
    refused.failed(ErrorCode::HumanInControl);
    assert!(
        refused.text().contains("only snapshot works"),
        "{}",
        refused.text()
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_person_signs_in_through_the_live_view_where_the_agent_may_not() {
    let s = Session::open("/live/sign-in.html").await;
    s.fill("textbox", "아이디", "budeul-user").await;
    let password = s.ref_of("textbox", "비밀번호").await;
    let refused = s
        .steps(json!([{"do": "fill", "ref": password, "text": "pw-12345"}]))
        .await;
    refused.failed(ErrorCode::SecretField);
    // A secret field is no approval's business: nothing waits for a person.
    assert!(
        refused
            .data()
            .steps
            .iter()
            .all(|step| step.approval.is_none()),
        "{}",
        refused.text()
    );
    assert!(!refused.text().contains("[approval]"), "{}", refused.text());
    let at = s.point("비밀번호 칸 위치: ").await;
    let controller = live_token(LiveRole::Controller, "김철수", None).await;
    let mut person = Rfb::open(controller.token()).await;
    let mut events = Events::subscribe().await;
    let message = "네이버 로그인 화면에서 비밀번호와 인증번호를 넣어 주세요";
    let started = Instant::now();

    let (help, ()) = tokio::join!(
        s.call::<HelpData>(ToolName::RequestHelp, help_arguments(message)),
        async {
            asked(&mut events, message).await;
            let state = control::state().await;
            assert_eq!(state.control, ControlState::HelpRequested);
            let help = state.help.expect("the request in the state");
            assert_eq!(help.message, message);
            only_snapshot_works(&s).await;
            take_with(&controller).await;
            click_and_type(&mut person, at, "pw-12345").await;
            person.chord(&[TAB]).await;
            person.type_ascii("482913").await;
            person.chord(&[RETURN]).await;
            person.round_trip().await;
            // Give the page a moment to handle the submit before the agent gets it back.
            tokio::time::sleep(Duration::from_millis(300)).await;
            release_with(&controller, &json!({"note": "로그인했어요"})).await;
        }
    );
    let text = help.text().to_owned();
    let data = help.ok();
    let HelpData::HandedBack {
        by,
        waited_ms,
        note,
        ..
    } = data
    else {
        panic!("not handed back: {data:?}\n{text}")
    };
    assert_eq!(
        (by.as_str(), note.as_deref()),
        ("김철수", Some("로그인했어요"))
    );
    assert!(
        u128::from(waited_ms) <= started.elapsed().as_millis() && waited_ms > 0,
        "{waited_ms}"
    );
    assert!(
        text.starts_with("[control] 김철수 had the browser from "),
        "{text}"
    );
    assert!(
        text.contains("[help] 김철수 handed the browser back after ")
            && text.contains(" · note: \"로그인했어요\""),
        "{text}"
    );
    let heard: Vec<_> = events.drain(Duration::from_millis(500)).await;
    let changes: Vec<_> = heard.iter().filter_map(changed).collect();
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
                ControlState::Human,
                Some("김철수"),
                ControlReason::Take
            ),
            (
                ControlState::Human,
                ControlState::Agent,
                Some("김철수"),
                ControlReason::Release
            ),
        ],
        "{heard:#?}"
    );
    // The page took what the person typed; the agent's next result has no second [control].
    let after = s.snapshot(json!({})).await;
    assert!(!after.text().contains("[control]"), "{}", after.text());
    s.sees("로그인했습니다: budeul-user (비밀번호 8자, 인증번호 6자)")
        .await;
}

/// `request_help` under `call_id`, as an answer that may be a refusal.
async fn help_as(s: &Session, call_id: &CallId, message: &str) -> Reply<Value> {
    s.call_as(
        call_id.clone(),
        ToolName::RequestHelp,
        help_arguments(message),
    )
    .await
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_cancelled_help_request_is_withdrawn_and_its_id_answers_from_the_journal() {
    let s = Session::open("/live/sign-in.html").await;
    let mut events = Events::subscribe().await;
    let call_id = new_call_id("e2e-help").unwrap_or_else(|error| panic!("{error}"));
    let message = "로그인해 주세요";
    let (cancelled, ()) = tokio::join!(help_as(&s, &call_id, message), async {
        asked(&mut events, message).await;
        let answer = env()
            .control
            .post(
                "/v1/cancel",
                json!({"call_id": call_id}).to_string().into_bytes(),
            )
            .await
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(answer.status, 200);
    });
    cancelled.failed(ErrorCode::Cancelled);
    let (withdrawn, _) = events
        .wait_for("the withdrawal", Duration::from_secs(5), |event| {
            changed(event).is_some_and(|(_, to, _, _)| to == ControlState::Agent)
        })
        .await;
    assert_eq!(
        changed(&withdrawn),
        Some((
            ControlState::HelpRequested,
            ControlState::Agent,
            None,
            ControlReason::HelpWithdrawn
        ))
    );
    // The same id again: the journal's answer, and nobody is asked again.
    let again = help_as(&s, &call_id, message).await;
    assert_eq!(again.raw, cancelled.raw);
    assert_eq!(events.drain(Duration::from_secs(1)).await, []);

    // A request a person answered, then the same id: the same answer, nobody asked.
    let answered_id = new_call_id("e2e-help").unwrap_or_else(|error| panic!("{error}"));
    let (answered, ()) = tokio::join!(help_as(&s, &answered_id, message), async {
        asked(&mut events, message).await;
        take("운영자").await;
        release("운영자", None).await;
    });
    assert_eq!(
        answered.raw["data"]["outcome"], "handed_back",
        "{}",
        answered.raw
    );
    events.drain(Duration::from_millis(300)).await;
    let again = help_as(&s, &answered_id, message).await;
    assert_eq!(again.raw, answered.raw);
    assert_eq!(events.drain(Duration::from_secs(1)).await, []);
    // Other arguments, or another tool, under the id: call_conflict, nothing done.
    help_as(&s, &answered_id, "다른 부탁")
        .await
        .failed(ErrorCode::CallConflict);
    let act: Reply<Value> = s
        .call_as(
            answered_id.clone(),
            ToolName::Act,
            json!({"steps": [{"do": "wait", "ms": 10}]}),
        )
        .await;
    act.failed(ErrorCode::CallConflict);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_client_that_hangs_up_withdraws_its_help_request() {
    let s = Session::open("/live/sign-in.html").await;
    let mut events = Events::subscribe().await;
    let message = "잠깐 도와주세요";
    let call_id = hang_up(&s, &mut events, message).await;
    let hung_up = Instant::now();
    // The request waits 30 s for its client to come again, then it is withdrawn.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        control::state().await.control,
        ControlState::HelpRequested,
        "the request is withdrawn before the client had a chance to come again"
    );
    let (withdrawn, _) = events
        .wait_for("the withdrawal", Duration::from_secs(40), |event| {
            changed(event).is_some_and(|(_, to, _, _)| to == ControlState::Agent)
        })
        .await;
    let after = hung_up.elapsed();
    assert_eq!(
        changed(&withdrawn).map(|(_, to, _, reason)| (to, reason)),
        Some((ControlState::Agent, ControlReason::HelpWithdrawn))
    );
    assert!(
        (Duration::from_secs(29)..Duration::from_secs(35)).contains(&after),
        "withdrawn {after:?} after the hang-up"
    );
    assert_eq!(control::state().await.control, ControlState::Agent);
    // The same call id afterwards answers from the journal; it does not ask again.
    let again = s
        .call_as::<Value>(call_id, ToolName::RequestHelp, help_arguments(message))
        .await;
    assert!(!again.is_ok(), "{}", again.text());
    assert_eq!(control::state().await.control, ControlState::Agent);
}

/// Sends a help request under a new call id and hangs up once it is out; returns the id.
async fn hang_up(s: &Session, events: &mut Events, message: &str) -> CallId {
    let call_id = new_call_id("e2e-help").unwrap_or_else(|error| panic!("{error}"));
    let call = s.call_as::<Value>(
        call_id.clone(),
        ToolName::RequestHelp,
        help_arguments(message),
    );
    let hang_up = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(call, asked(events, message))
    });
    // The call is dropped (its connection closed) once the request is out.
    tokio::select! {
        _ = hang_up => panic!("the help call ended by itself"),
        () = tokio::time::sleep(Duration::from_secs(2)) => {}
    }
    call_id
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_help_request_sent_again_after_a_hang_up_joins_the_one_that_waits() {
    let s = Session::open("/live/sign-in.html").await;
    let mut events = Events::subscribe().await;
    let message = "다시 도와주세요";
    let call_id = hang_up(&s, &mut events, message).await;
    assert_eq!(control::state().await.control, ControlState::HelpRequested);
    let (help, ()) = tokio::join!(
        s.call_as::<HelpData>(call_id, ToolName::RequestHelp, help_arguments(message)),
        async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            take("김철수").await;
            release("김철수", Some("다 했어요")).await;
        }
    );
    let text = help.text().to_owned();
    let data = help.ok();
    let HelpData::HandedBack { by, note, .. } = data else {
        panic!("not handed back: {data:?}\n{text}")
    };
    assert_eq!(
        (by.as_str(), note.as_deref()),
        ("김철수", Some("다 했어요"))
    );
    // One request: one help_requested event, and no withdrawal.
    let heard = events.drain(Duration::from_millis(500)).await;
    assert!(
        !heard
            .iter()
            .any(|event| matches!(event, DaemonEvent::HelpRequested { .. })),
        "asked twice: {heard:?}"
    );
    assert!(
        !heard
            .iter()
            .filter_map(changed)
            .any(|(.., reason)| reason == ControlReason::HelpWithdrawn),
        "{heard:?}"
    );
}
