//! Who has the browser (design §6.1): a person takes it and hands it back, a batch stops at the
//! take (the step that runs fails, nothing of the person's time is in the result), every tool
//! is refused at once while a person has it, refs from before are gone afterwards and the agent
//! is told, the agent can be paused, and the control routes take the control scope or a
//! controller's live token only. A revoked live token, and a
//! controller link that expires with no connection open, hand the browser back; a take names
//! only a token that can type; a preflight that waits for its turn can be cancelled.

use std::time::{Duration, Instant};

use nb_api::control::{ControlReason, ControlState, DaemonEvent, LiveRole};
use nb_api::tools::StepStatus;
use nb_api::{ErrorCode, ToolName};
use nb_cli::reply::new_call_id;
use nb_e2e::control::{self, live_token, release, take, take_with};
use nb_e2e::events::Events;
use nb_e2e::live::{Ended, Rfb, connect};
use nb_e2e::{Reply, Session, env};
use serde_json::{Value, json};

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_take_stops_a_batch_at_once() {
    let s = Session::open("/live/live.html").await;
    let copy = s.ref_of("button", "클립보드에 복사").await;
    let started = Instant::now();
    let (stopped, taken) = tokio::join!(
        s.steps(json!([
            {"do": "wait", "ms": 1500},
            {"do": "click", "ref": copy},
            {"do": "wait", "ms": 100}
        ])),
        async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            take("김철수").await
        }
    );
    let took = started.elapsed();
    assert_eq!(taken.control, ControlState::Human);
    stopped.failed(ErrorCode::HumanInControl);
    let data = stopped.data();
    let statuses: Vec<_> = data.steps.iter().map(|step| step.status).collect();
    assert_eq!(
        statuses,
        [StepStatus::Failed, StepStatus::NotRun, StepStatus::NotRun],
        "{}",
        stopped.text()
    );
    assert_eq!(
        data.steps[0].error.as_ref().map(|error| error.code),
        Some(ErrorCode::HumanInControl),
        "{}",
        stopped.text()
    );
    assert!(
        data.observation.is_none(),
        "no observation while a person has it"
    );
    // The take came 500 ms in; the wait of 1,500 ms ended there.
    assert!(
        took < Duration::from_millis(1_400),
        "the wait did not end at the take: {took:?}"
    );
    release("김철수", None).await;
    s.sees("아직 복사하지 않았습니다").await;
}

/// Each tool, called while a person holds the browser, with arguments that would work.
async fn every_tool(s: &Session) -> Vec<(String, Value, Duration)> {
    let mut answers = Vec::new();
    for (tool, arguments) in [
        (ToolName::Snapshot, json!({})),
        (ToolName::Act, json!({"steps": [{"do": "wait", "ms": 10}]})),
        (ToolName::Find, json!({"text": "라이브"})),
        (ToolName::Extract, json!({"what": "text"})),
        (
            ToolName::RequestHelp,
            json!({"reason": "other", "message": "도와주세요"}),
        ),
    ] {
        let started = Instant::now();
        let reply: Reply<Value> = s.call(tool, arguments).await;
        answers.push((tool.as_str().to_owned(), reply.raw, started.elapsed()));
    }
    answers
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn while_a_person_has_the_browser_every_tool_is_refused_at_once() {
    let s = Session::open("/live/live.html").await;
    let before = s.ref_of("button", "클립보드에 복사").await;
    take("김철수").await;
    for (tool, raw, took) in every_tool(&s).await {
        assert_eq!(raw["ok"], false, "{tool}: {raw}");
        assert_eq!(raw["error"]["code"], "human_in_control", "{tool}: {raw}");
        assert!(took < Duration::from_secs(1), "{tool} took {took:?}");
    }
    // The control plane's own view of the page waits too.
    let shot = control::bytes("/v1/screenshot").await;
    assert_eq!(shot.status, 409, "{}", String::from_utf8_lossy(&shot.body));
    let call_id = nb_cli::reply::new_call_id("e2e").unwrap_or_else(|error| panic!("{error}"));
    let preflight = control::preflight(
        &call_id,
        &json!({"steps": [{"do": "click", "ref": before}]}),
    )
    .await
    .expect_err("a preflight while a person has it");
    assert_eq!(
        (preflight.status, preflight.code),
        (409, ErrorCode::HumanInControl)
    );
    release("김철수", None).await;

    // The first answer after says who had it, once; refs from before are gone.
    let first = s.snapshot(json!({})).await;
    assert!(
        first
            .text()
            .starts_with("[control] 김철수 had the browser from "),
        "{}",
        first.text()
    );
    assert!(
        first
            .text()
            .lines()
            .next()
            .is_some_and(|line| line
                .ends_with("every ref from before is gone and the page may have changed")),
        "{}",
        first.text()
    );
    let second = s.snapshot(json!({})).await;
    assert!(!second.text().contains("[control]"), "{}", second.text());
    let stale = s.steps(json!([{"do": "click", "ref": before}])).await;
    stale.failed(ErrorCode::StaleRef);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_paused_agent_is_refused_until_it_is_resumed() {
    let s = Session::open("/live/live.html").await;
    let paused = control::control("pause", &json!({"by": "운영자"}))
        .await
        .unwrap_or_else(|refusal| panic!("pause: {refusal:?}"));
    assert_eq!(paused.control, ControlState::Paused);
    for (tool, raw, took) in every_tool(&s).await {
        assert_eq!(raw["error"]["code"], "paused", "{tool}: {raw}");
        assert!(took < Duration::from_secs(1), "{tool} took {took:?}");
    }
    let resumed = control::control("resume", &json!({"by": "운영자"}))
        .await
        .unwrap_or_else(|refusal| panic!("resume: {refusal:?}"));
    assert_eq!(resumed.control, ControlState::Agent);
    let first = s.snapshot(json!({})).await;
    assert!(
        first
            .text()
            .starts_with("[control] 운영자 had paused the agent from "),
        "{}",
        first.text()
    );
    assert!(
        !first.text().contains("page may have changed"),
        "{}",
        first.text()
    );
    // A person may take it from a paused agent, and hands it back to the agent.
    control::control("pause", &json!({})).await.ok();
    assert_eq!(take("김철수").await.control, ControlState::Human);
    assert_eq!(release("김철수", None).await.control, ControlState::Agent);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn transitions_the_state_does_not_allow_are_409_and_change_nothing() {
    let _s = Session::open("/live/live.html").await;
    let wrong = |action: &'static str, body: Value, words: &'static str| async move {
        let before = control::state().await.control;
        let refusal = control::control(action, &body).await.expect_err(action);
        assert_eq!(
            (refusal.status, refusal.code),
            (409, ErrorCode::WrongState),
            "{action}: {refusal:?}"
        );
        assert!(
            refusal.message.contains(words),
            "{action}: {:?} does not say {words:?}",
            refusal.message
        );
        assert_eq!(control::state().await.control, before, "{action}");
    };
    wrong("release", json!({}), "nobody has the browser").await;
    wrong("resume", json!({}), "not paused").await;
    take("김철수").await;
    wrong(
        "take",
        json!({"by": "박영희"}),
        "김철수 has the browser already",
    )
    .await;
    wrong("pause", json!({}), "only while it has the browser").await;
    release("김철수", None).await;
    // Bad bodies are 400, as elsewhere.
    for body in [json!({"as": "admin"}), json!({"note": "가".repeat(501)})] {
        let refusal = control::control("release", &body)
            .await
            .expect_err("a bad body");
        assert_eq!(refusal.status, 400, "{body}: {refusal:?}");
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_state_names_the_holder_the_tabs_and_the_last_time_a_person_had_it() {
    let s = Session::open("/live/live.html").await;
    let opened = s
        .run(json!([{"do": "tab", "op": "new", "url": nb_e2e::b("/index.html")}]))
        .await;
    let second = crate::page(&opened).tab;
    let before = now_ms();
    let taken = take("김철수").await;
    assert_eq!(taken.holder.as_deref(), Some("김철수"));
    assert_eq!(taken.holder_live_token, None);
    assert!(
        (before.saturating_sub(2_000)..now_ms() + 2_000).contains(&taken.since_ms),
        "since {} is not now",
        taken.since_ms
    );
    let state = control::state().await;
    assert_eq!(state, taken);
    let tabs: Vec<_> = state
        .tabs
        .iter()
        .map(|tab| (tab.id, tab.url.as_str(), tab.active))
        .collect();
    assert_eq!(
        tabs,
        [
            (s.tab(), nb_e2e::a("/live/live.html").as_str(), false),
            (second, nb_e2e::b("/index.html").as_str(), true)
        ]
    );
    assert_eq!(state.tabs[0].title, "라이브 화면 입력");
    let back = release("김철수", Some("로그인했어요")).await;
    assert_eq!(back.control, ControlState::Agent);
    let span = back.last_human.expect("the time with a person");
    assert_eq!(
        (span.by.as_deref(), span.held, span.ended),
        (Some("김철수"), true, ControlReason::Release)
    );
    assert_eq!(span.from_ms, taken.since_ms, "{span:?}");
    assert_eq!(span.to_ms, back.since_ms, "{span:?}");
    assert!(span.to_ms >= span.from_ms, "{span:?}");
    s.close_tab(second).await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_control_plane_takes_the_control_scope_or_a_controller_token_only() {
    let _s = Session::open("/live/live.html").await;
    let env = env();
    let viewer = live_token(LiveRole::Viewer, "보는 사람", None).await;
    let controller = live_token(LiveRole::Controller, "김철수", None).await;
    for (path, body) in [
        ("/v1/state", None),
        ("/v1/events", None),
        ("/v1/screenshot", None),
        ("/v1/trace/e2e-none", None),
        ("/v1/control/take", Some(json!({}))),
        ("/v1/control/pause", Some(json!({}))),
        (
            "/v1/live-tokens",
            Some(json!({"role": "viewer", "label": "a"})),
        ),
        (
            "/v1/approvals",
            Some(json!({"approval_id": "a1", "approved_by": "a"})),
        ),
        (
            "/v1/preflight",
            Some(json!({"call_id": "c", "arguments": {"steps": []}})),
        ),
    ] {
        for (who, endpoint, status, code) in [
            ("the agent token", &env.agent, 403, "forbidden"),
            ("no token", &env.anonymous, 401, "unauthorized"),
            ("a viewer token", &viewer.bearer, 401, "unauthorized"),
        ] {
            let answer = match &body {
                Some(body) => endpoint.post(path, body.to_string().into_bytes()).await,
                None => endpoint.get(path).await,
            }
            .unwrap_or_else(|error| panic!("{path}: {error}"));
            let viewer_take = who == "a viewer token" && path == "/v1/control/take";
            let (status, code) = if viewer_take {
                (403, "forbidden")
            } else {
                (status, code)
            };
            let text = String::from_utf8_lossy(&answer.body);
            assert_eq!(answer.status, status, "{path} with {who}: {text}");
            assert!(text.contains(code), "{path} with {who}: {text}");
        }
    }
    // A controller's token takes and releases; it is no control token for the rest.
    let answer = controller
        .bearer
        .get("/v1/state")
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(answer.status, 401);
    let refusal = control::control_with(&controller.bearer, "pause", &json!({}))
        .await
        .expect_err("pause with a live token");
    assert_eq!(refusal.status, 401);
    control::take_with(&controller).await;
    // Only the holder's token hands it back.
    let other = live_token(LiveRole::Controller, "박영희", None).await;
    let refusal = control::control_with(&other.bearer, "release", &json!({}))
        .await
        .expect_err("release by a token that does not hold it");
    assert_eq!((refusal.status, refusal.code), (403, ErrorCode::Forbidden));
    let back = control::control_with(&controller.bearer, "release", &json!({"by": "누구든"}))
        .await
        .unwrap_or_else(|refusal| panic!("{refusal:?}"));
    assert_eq!(
        back.last_human.and_then(|span| span.by).as_deref(),
        Some("김철수"),
        "with a live token the holder is the token's label"
    );
}

/// The control change to `to` with `reason`, heard within 10 s.
async fn heard_change(events: &mut Events, to: ControlState, reason: ControlReason) {
    let (event, _) = events
        .wait_for(
            "the control change",
            Duration::from_secs(10),
            |event| matches!(event, DaemonEvent::ControlChanged { to: now, .. } if *now == to),
        )
        .await;
    let DaemonEvent::ControlChanged { reason: why, .. } = event else {
        unreachable!()
    };
    assert_eq!(why, reason);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn revoking_the_live_token_that_holds_the_browser_hands_it_back() {
    let s = Session::open("/live/live.html").await;
    let mut events = Events::subscribe().await;
    let controller = live_token(LiveRole::Controller, "김철수", None).await;
    let mut person = Rfb::open(controller.token()).await;
    take_with(&controller).await;
    let id = controller.answer.id.0.to_string();
    let state = control::revoke(&id)
        .await
        .unwrap_or_else(|refusal| panic!("revoke: {refusal:?}"));
    assert_eq!(state.control, ControlState::Agent);
    assert_eq!(
        state.last_human.map(|span| span.ended),
        Some(ControlReason::Revoked)
    );
    heard_change(&mut events, ControlState::Agent, ControlReason::Revoked).await;
    assert_eq!(
        person.ending(Duration::from_secs(5)).await,
        Ended::Closed {
            code: 1008,
            reason: "the live token was revoked".to_owned()
        }
    );
    assert_eq!(connect(controller.token()).await.err(), Some(401));
    let refused = control::control_with(&controller.bearer, "take", &json!({}))
        .await
        .err()
        .map(|refusal| refusal.status);
    assert_eq!(refused, Some(401), "a take with a revoked token");
    // Revoked once; an id nobody holds, and no number.
    let again = control::revoke(&id).await.err();
    assert_eq!(
        again.map(|refusal| (refusal.status, refusal.code)),
        Some((404, ErrorCode::InvalidArgument))
    );
    let nonsense = control::revoke("first").await.err();
    assert_eq!(nonsense.map(|refusal| refusal.status), Some(400));
    s.run(json!([{"do": "wait", "ms": 10}])).await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_take_names_only_a_live_token_that_can_type() {
    let _s = Session::open("/live/live.html").await;
    let viewer = live_token(LiveRole::Viewer, "보는 사람", None).await;
    for (id, why) in [
        (viewer.answer.id.0, "a viewer's id"),
        (u64::from(u32::MAX), "an id nobody holds"),
    ] {
        let refused = control::control("take", &json!({"by": "운영자", "live_token": id}))
            .await
            .err();
        assert_eq!(
            refused.map(|refusal| (refusal.status, refusal.code)),
            Some((400, ErrorCode::InvalidArgument)),
            "{why}"
        );
        assert_eq!(control::state().await.control, ControlState::Agent, "{why}");
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_holder_whose_link_expires_with_no_connection_open_loses_the_browser() {
    let s = Session::open("/live/live.html").await;
    let mut events = Events::subscribe().await;
    let short = live_token(LiveRole::Controller, "잠깐 맡은 사람", Some(3)).await;
    take_with(&short).await;
    let taken = Instant::now();
    heard_change(&mut events, ControlState::Human, ControlReason::Take).await;
    heard_change(&mut events, ControlState::Agent, ControlReason::Left).await;
    let after = taken.elapsed();
    assert!(
        (Duration::from_secs(2)..Duration::from_secs(6)).contains(&after),
        "the browser went back {after:?} after the take of a 3 s link"
    );
    let state = control::state().await;
    assert_eq!(state.control, ControlState::Agent);
    assert_eq!(
        state.last_human.map(|span| (span.by, span.ended)),
        Some((Some("잠깐 맡은 사람".to_owned()), ControlReason::Left))
    );
    let seen = s.snapshot(json!({})).await;
    assert!(
        seen.text()
            .starts_with("[control] 잠깐 맡은 사람 had the browser from "),
        "{}",
        seen.text()
    );
    seen.ok();
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_preflight_that_waits_for_its_turn_can_be_cancelled() {
    let s = Session::open("/live/live.html").await;
    let waiting = new_call_id("e2e-preflight").unwrap_or_else(|error| panic!("{error}"));
    let arguments = json!({"steps": [{"do": "wait", "ms": 10}]});
    let (long, (planned, cancelled)) =
        tokio::join!(s.steps(json!([{"do": "wait", "ms": 3000}])), async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            tokio::join!(control::preflight(&waiting, &arguments), async {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let answer = env()
                    .control
                    .post(
                        "/v1/cancel",
                        json!({"call_id": waiting}).to_string().into_bytes(),
                    )
                    .await
                    .unwrap_or_else(|error| panic!("POST /v1/cancel: {error}"));
                String::from_utf8_lossy(&answer.body).into_owned()
            })
        });
    long.ok();
    assert!(cancelled.contains(waiting.as_str()), "{cancelled}");
    let refusal = planned.err();
    assert_eq!(
        refusal.map(|refusal| (refusal.status, refusal.code)),
        Some((503, ErrorCode::Cancelled))
    );
}
