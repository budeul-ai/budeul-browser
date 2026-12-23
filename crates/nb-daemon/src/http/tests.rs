//! The routes over a daemon without a browser: what the health checks say, and what the
//! envelope around a tool call does with a call that waits, is cancelled, or comes again.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use nb_api::info::BrowserStatus;
use serde_json::{Value, json};
use tokio::sync::watch;
use tower::ServiceExt;

use super::routes::{AppState, router};
use crate::browser::BrowserState;
use crate::config::Config;
use crate::journal::tests::Scratch;

/// A daemon on a volume of its own. The browser never comes up unless the test says so.
struct Daemon {
    router: Router,
    app: AppState,
    browser: watch::Sender<BrowserState>,
    volume: Scratch,
}

impl Daemon {
    fn new() -> Self {
        Self::on(Scratch::new())
    }

    /// The daemon as it starts on a volume, new or used by a daemon before it.
    fn on(volume: Scratch) -> Self {
        let data = volume.0.to_string_lossy().into_owned();
        let config =
            Config::from_lookup(|name| (name == "BUDEUL_BROWSER_DATA_DIR").then(|| data.clone()))
                .unwrap();
        std::fs::create_dir_all(config.journal_dir()).unwrap();
        let (browser, state) = watch::channel(BrowserState::default());
        let app = AppState::open(Arc::new(config), state, Instant::now()).unwrap();
        Self {
            router: router(app.clone()),
            app,
            browser,
            volume,
        }
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        let request = Request::get(path).body(Body::empty()).unwrap();
        let (status, body) = self.send(request).await;
        (status, serde_json::from_slice(&body).unwrap())
    }

    /// The status and the body exactly as sent.
    async fn post(&self, path: &str, body: &Value) -> (StatusCode, Vec<u8>) {
        self.send(
            Request::post(path)
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
    }

    async fn send(&self, request: Request<Body>) -> (StatusCode, Vec<u8>) {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        (
            status,
            to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
    }

    /// A tool call in a task, as a client that waits for the answer.
    fn call(
        &self,
        tool: &'static str,
        call_id: &str,
        arguments: &Value,
    ) -> tokio::task::JoinHandle<(StatusCode, Vec<u8>)> {
        let router = self.router.clone();
        let body = json!({"call_id": call_id, "arguments": arguments}).to_string();
        tokio::spawn(async move {
            let request = Request::post(format!("/v1/tools/{tool}"))
                .body(Body::from(body))
                .unwrap();
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            (
                status,
                to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap()
                    .to_vec(),
            )
        })
    }

    async fn act(&self, call_id: &str, arguments: Value) -> (StatusCode, Value) {
        let (status, body) = self.call("act", call_id, &arguments).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    /// A call of the control plane: the status and the JSON of the answer.
    async fn plane(&self, method: &str, path: &str, body: &Value) -> (StatusCode, Value) {
        let body = if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        let request = Request::builder().method(method).uri(path).body(body);
        let (status, body) = self.send(request.unwrap()).await;
        (status, serde_json::from_slice(&body).unwrap())
    }

    fn help(&self, call_id: &str) -> tokio::task::JoinHandle<(StatusCode, Vec<u8>)> {
        let asking = json!({"reason": "two_factor", "message": "코드를 입력해 주세요"});
        self.call("request_help", call_id, &asking)
    }
}

fn parsed(answer: &(StatusCode, Vec<u8>)) -> Value {
    assert_eq!(answer.0, StatusCode::OK);
    serde_json::from_slice(&answer.1).unwrap()
}

fn wait_a_moment() -> Value {
    json!({"steps": [{"do": "wait", "ms": 50}]})
}

fn code(response: &Value) -> &str {
    response["error"]["code"].as_str().unwrap_or("")
}

/// Lets the tasks that can run do so, without letting time pass.
async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn healthz_is_always_ok_and_readyz_follows_the_browser() {
    let daemon = Daemon::new();
    assert_eq!(
        daemon.get("/healthz").await,
        (StatusCode::OK, json!({"ok": true, "browser": "starting"}))
    );
    assert_eq!(
        daemon.get("/readyz").await,
        (
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"ok": false, "browser": "starting"})
        )
    );
    for (status, ready) in [
        (BrowserStatus::Running, true),
        (BrowserStatus::Restarting, false),
        (BrowserStatus::Stopping, false),
    ] {
        daemon
            .browser
            .send_modify(|browser| browser.status = status);
        let name = serde_json::to_value(status).unwrap();
        assert_eq!(
            daemon.get("/healthz").await,
            (StatusCode::OK, json!({"ok": true, "browser": name}))
        );
        let expected = if ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        assert_eq!(
            daemon.get("/readyz").await,
            (expected, json!({"ok": ready, "browser": name}))
        );
    }
}

#[tokio::test(start_paused = true)]
async fn cancel_ends_the_call_it_names_and_the_result_is_kept() {
    let daemon = Daemon::new();
    let waiting = daemon.call("act", "c1", &wait_a_moment());
    let reading = daemon.call("snapshot", "s1", &json!({}));
    settle().await;

    let (status, body) = daemon
        .post("/v1/cancel", &json!({"call_id": "nobody"}))
        .await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, br#"{"cancelled":[]}"#.as_slice())
    );
    let (_, body) = daemon.post("/v1/cancel", &json!({"call_id": "c1"})).await;
    assert_eq!(body, br#"{"cancelled":["c1"]}"#);
    let (status, first) = waiting.await.unwrap();
    let response: Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(
        (status, code(&response), &response["ok"]),
        (StatusCode::OK, "cancelled", &json!(false))
    );
    assert!(!reading.is_finished());

    // Without an id, whatever runs.
    let (_, body) = daemon.post("/v1/cancel", &json!({})).await;
    assert_eq!(body, br#"{"cancelled":["s1"]}"#);
    let (status, body) = reading.await.unwrap();
    let response: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!((status, code(&response)), (StatusCode::OK, "cancelled"));
    let (_, body) = daemon.post("/v1/cancel", &json!({})).await;
    assert_eq!(body, br#"{"cancelled":[]}"#);

    // The act is not run again: its id answers what it answered, to the byte.
    let (status, again) = daemon.call("act", "c1", &wait_a_moment()).await.unwrap();
    assert_eq!((status, again), (StatusCode::OK, first));
    // A read is: with the same id it waits for the browser like the first time.
    let reading = daemon.call("snapshot", "s1", &json!({}));
    settle().await;
    assert!(!reading.is_finished());
    reading.abort();

    let (status, body) = daemon.post("/v1/cancel", &json!({"all": true})).await;
    let refusal: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        (status, code(&refusal)),
        (StatusCode::BAD_REQUEST, "invalid_argument")
    );
}

#[tokio::test(start_paused = true)]
async fn the_same_act_while_the_first_runs_gets_the_first_result() {
    let daemon = Daemon::new();
    let first = daemon.call("act", "c1", &wait_a_moment());
    settle().await;
    let second = daemon.call("act", "c1", &wait_a_moment());
    // Other arguments under the id of a call that runs are refused at once.
    let (status, other) = daemon
        .act("c1", json!({"steps": [{"do": "wait", "ms": 51}]}))
        .await;
    assert_eq!((status, code(&other)), (StatusCode::OK, "call_conflict"));
    assert!(
        other["text"]
            .as_str()
            .unwrap()
            .starts_with("call_conflict: call_id c1 belongs to another call: an act or a request_help with other arguments.")
    );
    assert!(!first.is_finished() && !second.is_finished());

    // No browser comes: the one call that runs gives up, and both requests get its answer.
    let began = tokio::time::Instant::now();
    let (first, second) = (first.await.unwrap(), second.await.unwrap());
    assert_eq!(began.elapsed(), Duration::from_secs(15));
    assert_eq!(first, second);
    let response: Value = serde_json::from_slice(&first.1).unwrap();
    assert_eq!(
        (first.0, code(&response)),
        (StatusCode::OK, "browser_restarted")
    );

    // Spacing, key order and a default written out are not other arguments.
    let body = r#"{ "arguments": {"observe": "viewport", "steps": [ {"ms": 50, "do": "wait"} ]}, "call_id": "c1" }"#;
    let request = Request::post("/v1/tools/act")
        .body(Body::from(body))
        .unwrap();
    assert_eq!(daemon.send(request).await, first);
    let (_, other) = daemon
        .act(
            "c1",
            json!({"steps": [{"do": "wait", "ms": 50}], "observe": "none"}),
        )
        .await;
    assert_eq!(code(&other), "call_conflict");
}

#[tokio::test(start_paused = true)]
async fn an_approval_token_is_no_part_of_what_the_journal_keeps_of_a_call() {
    let daemon = Daemon::new();
    let with = |token: &str| json!({"steps": [{"do": "wait", "ms": 50}], "approval": token});
    let token = format!("nbt_{}", "5a".repeat(32));
    let first = daemon.act("c1", with(&token)).await;
    // The call again is the same call whatever token it shows now; without one it is another.
    let other_token = format!("nbt_{}", "6b".repeat(32));
    assert_eq!(daemon.act("c1", with(&other_token)).await, first);
    let (_, without) = daemon.act("c1", wait_a_moment()).await;
    assert_eq!(code(&without), "call_conflict");
    // A call without a token has the fingerprint it always had.
    let plain = daemon.act("c2", wait_a_moment()).await;
    assert_eq!(daemon.act("c2", wait_a_moment()).await, plain);

    let journal = daemon.volume.0.join("journal");
    let mut files = 0;
    for file in std::fs::read_dir(&journal).unwrap() {
        let kept = std::fs::read(file.unwrap().path()).unwrap();
        let kept = String::from_utf8_lossy(&kept);
        assert!(!kept.contains("nbt_") && !kept.contains("5a5a"), "{kept}");
        files += 1;
    }
    assert!(files > 0);
}

#[tokio::test(start_paused = true)]
async fn a_client_that_hangs_up_cancels_its_call_and_the_journal_has_the_end() {
    let daemon = Daemon::new();
    let hung_up = daemon.call("act", "c1", &wait_a_moment());
    settle().await;
    hung_up.abort();
    settle().await;
    let began = tokio::time::Instant::now();
    let (status, response) = daemon.act("c1", wait_a_moment()).await;
    assert_eq!((status, code(&response)), (StatusCode::OK, "cancelled"));
    assert_eq!(began.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn an_act_that_began_before_the_daemon_was_killed_is_refused_not_run() {
    let daemon = Daemon::new();
    let running = daemon.call("act", "c1", &wait_a_moment());
    settle().await;
    // Killed: the daemon after it has the same volume and no memory of the call.
    let Daemon { volume, router, .. } = daemon;
    running.abort();
    std::mem::forget(router);
    let journal = volume.0.join("journal");
    // Beside the journal's one file are the counters, saved before the call began.
    let segments: Vec<_> = std::fs::read_dir(&journal)
        .unwrap()
        .map(|file| file.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .collect();
    assert_eq!(segments.len(), 1);
    // The hang-up may have ended the call in the old daemon; a kill leaves only the start.
    let records = std::fs::read_to_string(&segments[0]).unwrap();
    let start = records.lines().next().unwrap();
    assert!(
        start.starts_with(r#"{"t":"start","id":"c1","args":""#),
        "{start}"
    );
    std::fs::write(&segments[0], format!("{start}\n")).unwrap();

    let daemon = Daemon::on(volume);
    let began = tokio::time::Instant::now();
    let (status, response) = daemon.act("c1", wait_a_moment()).await;
    assert_eq!(
        (status, code(&response)),
        (StatusCode::OK, "browser_restarted")
    );
    assert_eq!(began.elapsed(), Duration::ZERO);
    assert_eq!(
        response["text"],
        "browser_restarted: the act with call_id c1 began before the browser service restarted; how far it got is not known, and it was not run again. The browser restarted and refs are gone; take a new snapshot and check the page before repeating any step.\n"
    );
    let (_, other) = daemon
        .act("c1", json!({"steps": [{"do": "wait", "ms": 51}]}))
        .await;
    assert_eq!(code(&other), "call_conflict");
}

#[tokio::test(start_paused = true)]
async fn a_request_that_is_not_a_call_is_a_400_and_uses_up_no_call_id() {
    let daemon = Daemon::new();
    for (tool, arguments) in [
        ("act", json!({"steps": []})),
        (
            "act",
            json!({"steps": [{"do": "wait", "ms": 50}], "more": 1}),
        ),
        ("act", json!({"steps": [{"do": "wait", "ms": 999_999}]})),
        ("find", json!({})),
        ("extract", json!({"what": "everything"})),
    ] {
        let (status, body) = daemon.call(tool, "c1", &arguments).await.unwrap();
        let refusal: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            (status, code(&refusal)),
            (StatusCode::BAD_REQUEST, "invalid_argument"),
            "{tool} {arguments}"
        );
    }
    let waiting = daemon.call("act", "c1", &wait_a_moment());
    settle().await;
    assert!(!waiting.is_finished());
    let (_, body) = daemon.post("/v1/cancel", &json!({})).await;
    assert_eq!(body, br#"{"cancelled":["c1"]}"#);
}

/// A call the control state refuses did nothing, so it is not kept: the same id runs once the
/// agent may act again, instead of answering the old refusal for a day. An answer a call that
/// ran gave stays its answer.
#[tokio::test(start_paused = true)]
async fn a_call_refused_while_a_person_is_in_the_way_runs_when_it_comes_again() {
    let daemon = Daemon::new();
    let (status, _) = daemon
        .plane("POST", "/v1/control/pause", &Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, refused) = daemon.act("a1", wait_a_moment()).await;
    assert_eq!(code(&refused), "paused");
    assert_eq!(code(&parsed(&daemon.help("h1").await.unwrap())), "paused");
    // Nothing of either is in the journal.
    let journal = daemon.app.config.journal_dir();
    let written: u64 = std::fs::read_dir(&journal)
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum();
    daemon
        .plane("POST", "/v1/control/resume", &Value::Null)
        .await;

    // The act runs now (it waits for the browser, which never comes here) ...
    let acting = daemon.call("act", "a1", &wait_a_moment());
    settle().await;
    assert!(
        !acting.is_finished(),
        "the act is run, not answered from the journal"
    );
    let (_, cancelled) = daemon
        .plane("POST", "/v1/cancel", &json!({"call_id": "a1"}))
        .await;
    assert_eq!(cancelled["cancelled"], json!(["a1"]));
    assert_eq!(code(&parsed(&acting.await.unwrap())), "cancelled");
    // ... and the person is asked.
    let asking = daemon.help("h1");
    settle().await;
    assert_eq!(
        daemon.app.control.state(),
        nb_api::control::ControlState::HelpRequested
    );
    let grew: u64 = std::fs::read_dir(&journal)
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum();
    assert!(grew > written, "the calls that ran are journaled");

    // A person takes the browser. The act that ran keeps its answer; a new one is refused
    // and not kept.
    daemon.plane("POST", "/v1/control/take", &Value::Null).await;
    let (_, again) = daemon.act("a1", wait_a_moment()).await;
    assert_eq!(code(&again), "cancelled");
    let (_, refused) = daemon.act("a2", wait_a_moment()).await;
    assert_eq!(code(&refused), "human_in_control");
    daemon
        .plane("POST", "/v1/control/release", &Value::Null)
        .await;
    assert_eq!(
        parsed(&asking.await.unwrap())["data"]["outcome"],
        "handed_back"
    );
    let acting = daemon.call("act", "a2", &wait_a_moment());
    settle().await;
    assert!(!acting.is_finished());
    acting.abort();
}

/// The agent's connection breaks while it waits for a person. The request stands for a grace,
/// the retry under the same id joins it, and the person who comes helps the retry. With no
/// retry the request is withdrawn when the grace is over.
#[tokio::test(start_paused = true)]
async fn a_retried_request_for_help_joins_the_one_that_waits() {
    use nb_api::control::ControlState;
    let daemon = Daemon::new();
    let asked = daemon.help("h1");
    settle().await;
    assert_eq!(daemon.app.control.state(), ControlState::HelpRequested);
    asked.abort();
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(daemon.app.control.state(), ControlState::HelpRequested);
    let (_, state) = daemon.plane("GET", "/v1/state", &Value::Null).await;
    assert_eq!(state["help"]["message"], "코드를 입력해 주세요");

    let retry = daemon.help("h1");
    // Well past the grace of the first hang-up: somebody waits again.
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(!retry.is_finished());
    assert_eq!(daemon.app.control.state(), ControlState::HelpRequested);
    daemon
        .plane("POST", "/v1/control/take", &json!({"by": "김철수"}))
        .await;
    daemon
        .plane("POST", "/v1/control/release", &json!({"note": "했어요"}))
        .await;
    let answer = parsed(&retry.await.unwrap());
    assert_eq!(answer["data"]["outcome"], "handed_back");
    assert_eq!(answer["data"]["note"], "했어요");

    // Nobody comes again: withdrawn after the grace, and that is the call's answer.
    let asked = daemon.help("h2");
    settle().await;
    asked.abort();
    tokio::time::sleep(Duration::from_secs(29)).await;
    assert_eq!(daemon.app.control.state(), ControlState::HelpRequested);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(daemon.app.control.state(), ControlState::Agent);
    assert_eq!(
        code(&parsed(&daemon.help("h2").await.unwrap())),
        "cancelled"
    );

    // POST /v1/cancel does not wait for the grace.
    let asked = daemon.help("h3");
    settle().await;
    asked.abort();
    settle().await;
    let (_, cancelled) = daemon
        .plane("POST", "/v1/cancel", &json!({"call_id": "h3"}))
        .await;
    assert_eq!(cancelled["cancelled"], json!(["h3"]));
    settle().await;
    assert_eq!(daemon.app.control.state(), ControlState::Agent);
}

#[tokio::test]
async fn hidden_values_are_bound_and_shown_only_to_the_reviewer() {
    use nb_api::ErrorCode;
    use nb_api::control::DaemonEvent;
    use nb_driver::Policy;

    let daemon = Daemon::new();
    let app = &daemon.app;
    let rules =
        crate::rules::Rules::new(app.control.clone(), app.guard.clone(), app.events.clone());
    let mut heard = app.events.listen();
    let mut site = crate::rules::tests::pay("review-hidden");
    // Two fields with the same name can have different visibility. This is the
    // format produced by the page reader, in document order.
    site.form.as_mut().unwrap().values = serde_json::from_value(json!([
        {"name":"amount","value":"visible-label"},
        {"name":"amount","value":"424242","hidden":true},
        {"name":"reference","value":"hidden-test-value","hidden":true},
        {"name":"private","value":"","secret":true,"filled":true}
    ]))
    .unwrap();
    let denied = rules.before_step(&site).unwrap_err();
    let shown = denied.facts.unwrap();
    let id = shown.facts.approval_id.unwrap();
    let agent = serde_json::to_value(&shown).unwrap();
    assert_eq!(agent["form"]["values"][0]["value"], "visible-label");
    for i in [1, 2, 3] {
        assert_eq!(agent["form"]["values"][i]["value"], "<hidden>");
    }
    for value in ["424242", "hidden-test-value"] {
        assert!(!shown.to_string().contains(value));
        assert!(!agent.to_string().contains(value));
    }
    let received = heard.try_recv().unwrap();
    let DaemonEvent::ApprovalNeeded { facts, .. } = received.as_ref() else {
        panic!("expected an approval");
    };
    let (status, waiting) = daemon.plane("GET", "/v1/approvals", &Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let reviewer = &waiting["approvals"][0]["facts"];
    assert_eq!(*reviewer, json!(facts));
    assert_eq!(reviewer["form"]["values"][1]["value"], "424242");
    assert_eq!(reviewer["form"]["values"][2]["value"], "hidden-test-value");
    assert_eq!(reviewer["form"]["values"][3]["value"], "<hidden>");

    let issued = app
        .guard
        .approve(id, "reviewer", None, Instant::now())
        .unwrap();
    site.approval = Some(issued.token);
    let mut changed = site.clone();
    changed.form.as_mut().unwrap().values[1].value = "424243".to_owned();
    let rejected = rules.before_step(&changed).unwrap_err();
    assert_eq!(rejected.error.code, ErrorCode::PageChanged);
    let update = rejected.facts.unwrap();
    assert!(!update.to_string().contains("424243"));
    assert!(!json!(update).to_string().contains("424243"));
    // Changing a visible field to hidden must not reuse the old visible facts.
    let mut moved = site.clone();
    moved.form.as_mut().unwrap().values[0].hidden = true;
    let refused = rules.before_step(&moved).unwrap_err();
    assert_eq!(refused.error.code, ErrorCode::PageChanged);
    assert!(!refused.facts.unwrap().to_string().contains("visible-label"));
    assert!(rules.before_step(&site).is_ok());
}

/// `GET /v1/approvals` lists what waits, with the facts a person is shown; an approved id
/// that was not used can be approved again; who approved is a label; an approval asked
/// while too many were is 429 `busy`.
#[tokio::test]
async fn the_approvals_that_wait_are_listed_and_approved() {
    use nb_guard::Verdict;

    use crate::rules::{judge, tests::pay};
    let daemon = Daemon::new();
    let (status, none) = daemon.plane("GET", "/v1/approvals", &Value::Null).await;
    assert_eq!((status, &none), (StatusCode::OK, &json!({"approvals": []})));

    let ask = |site: &nb_driver::StepSite| {
        let verdict = judge(site, |site| daemon.app.guard.check(site, Instant::now()));
        let Verdict::ApprovalRequired { approval_id, .. } = verdict else {
            panic!("the click that pays needs approval: {verdict:?}");
        };
        approval_id
    };
    let before = crate::control::wall_ms();
    let id = ask(&pay("c1"));
    let (_, listed) = daemon.plane("GET", "/v1/approvals", &Value::Null).await;
    let waiting = listed["approvals"].as_array().unwrap();
    assert_eq!(waiting.len(), 1, "{listed}");
    let facts = &waiting[0]["facts"];
    assert_eq!(facts["approval_id"], json!(id));
    assert_eq!(
        (&facts["category"], &facts["target"]["name"], &facts["step"]),
        (&json!("payment"), &json!("결제하기"), &json!(2))
    );
    assert_eq!(
        facts["form"]["action"],
        "https://pay.example/charge?order=1"
    );
    assert_eq!(facts["form"]["values"][1]["secret"], true);
    assert_eq!(waiting[0]["approved"], false);
    let asked_at = waiting[0]["asked_at_ms"].as_u64().unwrap();
    assert!((before..=crate::control::wall_ms()).contains(&asked_at));
    let day = 24 * 60 * 60 * 1000;
    let expires = waiting[0]["expires_at_ms"].as_u64().unwrap();
    assert!(expires.abs_diff(asked_at + day) < 5_000, "{listed}");

    let approve = |by: String| json!({"approval_id": id, "approved_by": by});
    let (status, long) = daemon
        .plane("POST", "/v1/approvals", &approve("가".repeat(81)))
        .await;
    assert_eq!(
        (status, long["error"]["message"].as_str().unwrap()),
        (
            StatusCode::BAD_REQUEST,
            "approved_by is at most 80 characters"
        )
    );
    let (status, first) = daemon
        .plane("POST", "/v1/approvals", &approve(" 김철수 ".to_owned()))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, listed) = daemon.plane("GET", "/v1/approvals", &Value::Null).await;
    assert_eq!(listed["approvals"][0]["approved"], true);
    // Approved and not used: approving again makes another token.
    let (status, second) = daemon
        .plane("POST", "/v1/approvals", &approve("김철수".to_owned()))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(first["token"], second["token"]);
    let (_, listed) = daemon.plane("GET", "/v1/approvals", &Value::Null).await;
    assert_eq!(listed["approvals"].as_array().unwrap().len(), 1);

    // More asks in a minute than are kept: the last one is not there to approve.
    let mut last = id;
    for number in 0..40 {
        let mut site = pay("c2");
        if let Some(target) = &mut site.target {
            target.node = 1000 + number;
        }
        last = ask(&site);
    }
    let (status, busy) = daemon
        .plane(
            "POST",
            "/v1/approvals",
            &json!({"approval_id": last, "approved_by": "김철수"}),
        )
        .await;
    assert_eq!(
        (status, &busy["error"]["code"]),
        (StatusCode::TOO_MANY_REQUESTS, &json!("busy")),
        "{busy}"
    );
}

/// A preflight is listed like a tool call while it waits, so `POST /v1/cancel` ends it and a
/// daemon that stops tells it so.
#[tokio::test(start_paused = true)]
async fn a_preflight_that_waits_is_cancelled_and_told_of_the_stop() {
    let daemon = Daemon::new();
    let preflight = |id: &str| {
        let router = daemon.router.clone();
        let body = json!({"call_id": id, "arguments": wait_a_moment()}).to_string();
        tokio::spawn(async move {
            let request = Request::post("/v1/preflight").body(Body::from(body));
            let response = router.oneshot(request.unwrap()).await.unwrap();
            let status = response.status();
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            (status, serde_json::from_slice::<Value>(&body).unwrap())
        })
    };
    let waits = preflight("p1");
    settle().await;
    assert!(!waits.is_finished());
    let (_, cancelled) = daemon
        .plane("POST", "/v1/cancel", &json!({"call_id": "p1"}))
        .await;
    assert_eq!(cancelled["cancelled"], json!(["p1"]));
    let (status, answer) = waits.await.unwrap();
    assert_eq!(
        (status, &answer["error"]["code"]),
        (StatusCode::SERVICE_UNAVAILABLE, &json!("cancelled"))
    );

    let waits = preflight("p2");
    settle().await;
    daemon.app.calls.close();
    let (_, answer) = waits.await.unwrap();
    let said = answer["error"]["message"].as_str().unwrap();
    assert!(
        said.starts_with("the browser service is stopping"),
        "{said}"
    );
}

/// A take by the control scope that names a live token: only a controller's token that the
/// daemon holds. An id nobody holds would leave the state `human` with nobody able to type
/// while the caller thinks somebody can.
#[tokio::test]
async fn a_take_names_only_a_live_token_that_can_type() {
    let daemon = Daemon::new();
    let made = |role: &'static str| {
        let daemon = &daemon;
        async move {
            let asked = json!({"role": role, "label": "김철수"});
            let (status, made) = daemon.plane("POST", "/v1/live-tokens", &asked).await;
            assert_eq!(status, StatusCode::OK);
            made["id"].as_u64().unwrap()
        }
    };
    let (viewer, controller) = (made("viewer").await, made("controller").await);
    for (id, says) in [
        (controller + 1000, "is no live token this browser holds"),
        (viewer, "is a viewer's token"),
    ] {
        let (status, refused) = daemon
            .plane("POST", "/v1/control/take", &json!({"live_token": id}))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert_eq!(refused["error"]["code"], "invalid_argument");
        let message = refused["error"]["message"].as_str().unwrap();
        assert!(message.contains(says), "{message}");
        assert_eq!(
            daemon.app.control.state(),
            nb_api::control::ControlState::Agent
        );
    }
    let (status, taken) = daemon
        .plane(
            "POST",
            "/v1/control/take",
            &json!({"live_token": controller}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(taken["holder_live_token"], json!(controller));
}

/// `DELETE /v1/live-tokens/{id}`: the token is gone, and the browser with it when its
/// person had it.
#[tokio::test]
async fn revoking_the_live_token_that_holds_the_browser_hands_it_back() {
    let daemon = Daemon::new();
    let asked = json!({"role": "controller", "label": "김철수"});
    let (_, made) = daemon.plane("POST", "/v1/live-tokens", &asked).await;
    let id = made["id"].as_u64().unwrap();
    let (status, taken) = daemon
        .plane(
            "POST",
            "/v1/control/take",
            &json!({"live_token": id, "by": "김철수"}),
        )
        .await;
    assert_eq!(
        (status, &taken["control"]),
        (StatusCode::OK, &json!("human"))
    );
    let path = format!("/v1/live-tokens/{id}");
    let (status, state) = daemon.plane("DELETE", &path, &Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(state["control"], "agent");
    assert_eq!(state["last_human"]["ended"], "revoked");
    assert_eq!(state["last_human"]["by"], "김철수");
    // It is gone: it cannot be revoked again or named in a take.
    let (status, gone) = daemon.plane("DELETE", &path, &Value::Null).await;
    assert_eq!(
        (status, &gone["error"]["code"]),
        (StatusCode::NOT_FOUND, &json!("invalid_argument"))
    );
    let (status, _) = daemon
        .plane("POST", "/v1/control/take", &json!({"live_token": id}))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = daemon
        .plane("DELETE", "/v1/live-tokens/abc", &Value::Null)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // A token that holds nothing: revoked, and the state is as it was.
    let (_, made) = daemon.plane("POST", "/v1/live-tokens", &asked).await;
    let other = format!("/v1/live-tokens/{}", made["id"].as_u64().unwrap());
    daemon
        .plane("POST", "/v1/control/pause", &Value::Null)
        .await;
    let (status, state) = daemon.plane("DELETE", &other, &Value::Null).await;
    assert_eq!(
        (status, &state["control"]),
        (StatusCode::OK, &json!("paused"))
    );
}

/// Who calls is a name, not a megabyte for the trace to keep.
#[tokio::test]
async fn a_caller_longer_than_a_name_is_refused() {
    let daemon = Daemon::new();
    let body = json!({"call_id": "c1", "caller": "x".repeat(129), "arguments": wait_a_moment()});
    let (status, body) = daemon.post("/v1/tools/act", &body).await;
    let refusal: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        (status, refusal["error"]["message"].as_str().unwrap()),
        (StatusCode::BAD_REQUEST, "caller is at most 128 characters")
    );
}

#[tokio::test]
async fn desktop_start_preserves_a_non_socket_and_rolls_back_the_first_bind() {
    let scratch = Scratch::new();
    let path = scratch.0.to_str().unwrap();
    let config = Config::from_lookup(|name| match name {
        "BUDEUL_BROWSER_DESKTOP" => Some("1".to_owned()),
        "BUDEUL_BROWSER_DATA_DIR" | "BUDEUL_BROWSER_RUN_DIR" => Some(path.to_owned()),
        _ => None,
    })
    .unwrap();
    std::fs::write(config.control_socket(), "keep").unwrap();
    let result = super::Listeners::bind(&config).await;
    assert!(matches!(result, Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists));
    assert_eq!(std::fs::read(config.control_socket()).unwrap(), b"keep");
    assert!(!config.agent_socket().exists());
}

fn desktop_with_mcp(scratch: &Scratch, agent: &str, server_control: &str) -> AppState {
    use std::os::unix::fs::PermissionsExt;

    let key = scratch.0.join("key");
    std::fs::write(&key, agent).unwrap();
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    let config = Config::from_lookup(|name| match name {
        "BUDEUL_BROWSER_DESKTOP" => Some("1".to_owned()),
        "BUDEUL_BROWSER_DESKTOP_MCP_PORT" => Some("7310".to_owned()),
        "BUDEUL_BROWSER_DESKTOP_MCP_TOKEN_FILE" => Some(key.to_str().unwrap().to_owned()),
        "BUDEUL_BROWSER_CONTROL_TOKEN" => Some(server_control.to_owned()),
        "BUDEUL_BROWSER_DATA_DIR" | "BUDEUL_BROWSER_RUN_DIR" => {
            Some(scratch.0.to_str().unwrap().to_owned())
        }
        _ => None,
    })
    .unwrap();
    std::fs::create_dir_all(config.journal_dir()).unwrap();
    let (_, browser) = watch::channel(BrowserState::default());
    AppState::open(Arc::new(config), browser, Instant::now()).unwrap()
}

#[tokio::test(start_paused = true)]
async fn only_resize_waits_for_capture_and_only_for_the_same_human_turn() {
    use super::desktop::input;
    use crate::control::Releaser;
    use axum::extract::State;
    use tokio::time::timeout;

    let scratch = Scratch::new();
    let state = desktop_with_mcp(&scratch, "desktop-agent-0123456789abcdef0123456789", "");
    state.control.take(Some("first"), None).unwrap();
    let capture = state.viewport.read().await;
    let call = |body: Value| {
        input(
            State(state.clone()),
            axum::http::HeaderMap::new(),
            body.to_string().into(),
        )
    };
    let resize = call(json!({
        "op":"resize","tab":"t1","document":1,"width":960,"height":600
    }));
    tokio::pin!(resize);
    let limit = Duration::from_millis(50);
    assert!(timeout(limit, &mut resize).await.is_err());

    // The driver has no active page. Even with a writer waiting, a keyboard
    // event must reach that check immediately, independently of this capture.
    let key = call(json!({"op":"key","tab":"t1","document":1,"key":"Enter","modifiers":0}));
    assert!(!timeout(limit, key).await.unwrap().status().is_success());
    state.control.release(Releaser::Scope(None), None).unwrap();
    state.control.take(Some("second"), None).unwrap();
    drop(capture);
    let response = timeout(limit, resize).await.unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    let reply: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(reply["error"]["message"], "browser control changed");
}

#[tokio::test]
async fn desktop_tcp_registers_only_authenticated_mcp_and_keeps_control_local() {
    use super::{LIMITS, Listener, app};

    const AGENT: &str = "desktop-agent-0123456789abcdef0123456789";
    const CONTROL: &str = "server-control-0123456789abcdef01234567";
    let scratch = Scratch::new();
    let state = desktop_with_mcp(&scratch, AGENT, CONTROL);
    let tcp = app(&state, Listener::Tcp, LIMITS);
    let list = || {
        Request::post("/mcp")
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2025-11-25")
    };
    let auth = || list().header("Authorization", format!("Bearer {AGENT}"));
    for req in [
        list(),
        list().header("Authorization", format!("Bearer {CONTROL}")),
    ] {
        let result = tcp
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(result.status(), StatusCode::UNAUTHORIZED);
    }
    let foreign = auth()
        .header("Origin", "https://example.test")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        tcp.clone().oneshot(foreign).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let request = auth()
        .body(Body::from(
            r#"{"jsonrpc":"2.0","method":"tools/list","id":1,"params":{}}"#,
        ))
        .unwrap();
    let result = tcp.clone().oneshot(request).await.unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    let response = to_bytes(result.into_body(), usize::MAX).await.unwrap();
    let reply: Value = serde_json::from_slice(&response).unwrap();
    let mut names: Vec<_> = reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["act", "extract", "find", "request_help", "snapshot"]
    );

    for (method, path) in [
        ("GET", "/healthz"),
        ("GET", "/readyz"),
        ("GET", "/v1/state"),
        ("POST", "/v1/tools/snapshot"),
        ("GET", "/v1/desktop/frame"),
        ("POST", "/v1/desktop/input"),
        ("POST", "/v1/control/take"),
        ("GET", "/v1/screenshot"),
        ("GET", "/live/"),
        ("POST", "/mcp/"),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("Authorization", format!("Bearer {AGENT}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            tcp.clone().oneshot(req).await.unwrap().status(),
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    for (socket, expected) in [
        (Listener::AgentSocket, StatusCode::FORBIDDEN),
        (Listener::ControlSocket, StatusCode::OK),
    ] {
        let request = Request::get("/v1/state").body(Body::empty()).unwrap();
        assert_eq!(
            app(&state, socket, LIMITS)
                .oneshot(request)
                .await
                .unwrap()
                .status(),
            expected
        );
    }
}
