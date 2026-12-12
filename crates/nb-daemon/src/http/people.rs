//! The routes for people over a daemon without a browser, each listener with its own access
//! rule as it is served: the control state, `request_help`, the event stream, live tokens,
//! and what is refused to whom; and, over TCP with a fake Xvnc, a live connection.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use nb_api::control::{ControlState, LiveTokenId};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tower::ServiceExt;

use super::access::Listener;
use super::routes::AppState;
use super::serve::LIMITS;
use crate::browser::BrowserState;
use crate::config::Config;
use crate::journal::tests::Scratch;

const CONTROL: &str = "control-token-0123456789abcdef01234567";

struct Daemon {
    app: AppState,
    volume: Scratch,
    _browser: watch::Sender<BrowserState>,
}

impl Daemon {
    fn new() -> Self {
        Self::on(Scratch::new(), &[])
    }

    fn on(volume: Scratch, settings: &[(&str, &str)]) -> Self {
        let data = volume.0.to_string_lossy().into_owned();
        let config = Config::from_lookup(|name| match name {
            "BUDEUL_BROWSER_DATA_DIR" => Some(data.clone()),
            "BUDEUL_BROWSER_CONTROL_TOKEN" => Some(CONTROL.to_owned()),
            _ => settings
                .iter()
                .find(|(variable, _)| *variable == name)
                .map(|(_, value)| (*value).to_owned()),
        })
        .unwrap();
        std::fs::create_dir_all(config.journal_dir()).unwrap();
        let (browser, state) = watch::channel(BrowserState::default());
        let app = AppState::open(Arc::new(config), state, Instant::now()).unwrap();
        Self {
            app,
            volume,
            _browser: browser,
        }
    }

    fn router(&self, listener: Listener) -> Router {
        super::app(&self.app, listener, LIMITS)
    }

    async fn send(
        &self,
        listener: Listener,
        method: &str,
        path: &str,
        bearer: Option<&str>,
        body: &str,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = bearer {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let request = request.body(Body::from(body.to_owned())).unwrap();
        let response = self.router(listener).oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    /// A call of the control scope, on its socket.
    async fn control(&self, method: &str, path: &str, body: &Value) -> (StatusCode, Value) {
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        self.send(Listener::ControlSocket, method, path, None, &body)
            .await
    }

    /// A tool call of the agent, on its socket, in a task: the bytes of the answer.
    fn tool(&self, tool: &str, call_id: &str, arguments: &Value) -> JoinHandle<Vec<u8>> {
        let router = self.router(Listener::AgentSocket);
        let body = json!({"call_id": call_id, "arguments": arguments}).to_string();
        let request = Request::post(format!("/v1/tools/{tool}"))
            .body(Body::from(body))
            .unwrap();
        tokio::spawn(async move {
            let response = router.oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec()
        })
    }

    fn help(&self, call_id: &str) -> JoinHandle<Vec<u8>> {
        self.tool("request_help", call_id, &asking())
    }

    fn state(&self) -> ControlState {
        self.app.control.state()
    }

    /// A live token, as the control scope gets one: its secret and its id.
    async fn live_token(&self, role: &str, label: &str) -> (String, u64) {
        let (status, issued) = self
            .control(
                "POST",
                "/v1/live-tokens",
                &json!({"role": role, "label": label}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        assert_eq!(
            (&issued["role"], &issued["label"]),
            (&json!(role), &json!(label))
        );
        (
            issued["token"].as_str().unwrap().to_owned(),
            issued["id"].as_u64().unwrap(),
        )
    }
}

fn asking() -> Value {
    json!({"reason": "sign_in", "message": "로그인해 주세요"})
}

fn parsed(body: &[u8]) -> Value {
    serde_json::from_slice(body).unwrap()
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

#[tokio::test(start_paused = true)]
async fn people_pause_take_and_hand_back_and_every_answer_is_the_state() {
    let daemon = Daemon::new();
    let (status, state) = daemon.control("GET", "/v1/state", &Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (&state["control"], &state["browser"], &state["tabs"]),
        (&json!("agent"), &json!("starting"), &json!([]))
    );
    let by = json!({"by": "김철수"});
    let (status, state) = daemon.control("POST", "/v1/control/pause", &by).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (&state["control"], &state["holder"]),
        (&json!("paused"), &json!("김철수"))
    );
    // A transition the state does not allow: 409, an error body, and nothing changes.
    for path in ["/v1/control/pause", "/v1/control/release"] {
        let (status, refused) = daemon.control("POST", path, &by).await;
        assert_eq!(status, StatusCode::CONFLICT, "{path}");
        assert_eq!(refused["ok"], false);
        assert_eq!(code(&refused), "wrong_state", "{refused}");
        assert_eq!(daemon.state(), ControlState::Paused);
    }
    let (status, state) = daemon.control("POST", "/v1/control/resume", &by).await;
    assert_eq!(
        (status, &state["control"]),
        (StatusCode::OK, &json!("agent"))
    );
    assert_eq!(state["last_human"]["held"], false);
    let (status, _) = daemon.control("POST", "/v1/control/resume", &by).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // The body may be left out: then nobody is named, and nobody types through the view.
    let (status, state) = daemon
        .control("POST", "/v1/control/take", &Value::Null)
        .await;
    assert_eq!(
        (status, &state["control"]),
        (StatusCode::OK, &json!("human"))
    );
    assert_eq!(
        (&state["holder"], &state["holder_live_token"]),
        (&Value::Null, &Value::Null)
    );
    let (status, refused) = daemon.control("POST", "/v1/control/take", &by).await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::CONFLICT, "wrong_state")
    );
    let note = json!({"by": "김철수", "note": "다 했어요"});
    let (status, state) = daemon.control("POST", "/v1/control/release", &note).await;
    assert_eq!(
        (status, &state["control"]),
        (StatusCode::OK, &json!("agent"))
    );
    assert_eq!(
        (&state["last_human"]["held"], &state["last_human"]["ended"]),
        (&json!(true), &json!("release"))
    );

    // What is not a control request is a 400 and changes nothing.
    let long = "가".repeat(81);
    for bad in [json!({"by": long}), json!({"who": "김철수"}), json!([1])] {
        let (status, refused) = daemon.control("POST", "/v1/control/take", &bad).await;
        assert_eq!(
            (status, code(&refused)),
            (StatusCode::BAD_REQUEST, "invalid_argument")
        );
    }
    assert_eq!(daemon.state(), ControlState::Agent);
    // The agent's socket has no control plane.
    let (status, refused) = daemon
        .send(Listener::AgentSocket, "POST", "/v1/control/take", None, "")
        .await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::FORBIDDEN, "forbidden")
    );
}

#[tokio::test(start_paused = true)]
async fn a_controller_s_live_token_takes_the_browser_and_a_viewer_s_does_not() {
    let daemon = Daemon::new();
    let (controller, id) = daemon.live_token("controller", "김철수").await;
    let (viewer, _) = daemon.live_token("viewer", "이영희").await;
    let (other, other_id) = daemon.live_token("controller", "박민수").await;
    for bad in [
        json!({"role": "controller", "label": " "}),
        json!({"role": "controller", "label": "김철수", "ttl_s": 0}),
        json!({"role": "controller", "label": "김철수", "ttl_s": 3601}),
        json!({"role": "owner", "label": "김철수"}),
    ] {
        let (status, refused) = daemon.control("POST", "/v1/live-tokens", &bad).await;
        assert_eq!(
            (status, code(&refused)),
            (StatusCode::BAD_REQUEST, "invalid_argument"),
            "{bad}"
        );
    }
    let tcp = |path: &'static str, token: &str| {
        let token = token.to_owned();
        let daemon = &daemon;
        async move {
            daemon
                .send(Listener::Tcp, "POST", path, Some(&token), "")
                .await
        }
    };

    let (status, refused) = tcp("/v1/control/take", &viewer).await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::FORBIDDEN, "forbidden")
    );
    let (status, state) = tcp("/v1/control/take", &controller).await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(
        (
            &state["control"],
            &state["holder"],
            &state["holder_live_token"]
        ),
        (&json!("human"), &json!("김철수"), &json!(id))
    );
    let control = &daemon.app.control;
    assert!(control.may_send(LiveTokenId(id)) && !control.may_send(LiveTokenId(other_id)));
    // What the viewer page shows to each.
    let (status, mine) = daemon
        .send(
            Listener::Tcp,
            "GET",
            "/v1/live/state",
            Some(&controller),
            "",
        )
        .await;
    assert_eq!(
        (status, &mine["holds_input"]),
        (StatusCode::OK, &json!(true))
    );
    let (_, theirs) = daemon
        .send(Listener::Tcp, "GET", "/v1/live/state", Some(&viewer), "")
        .await;
    assert_eq!(
        (
            &theirs["holds_input"],
            &theirs["holder"],
            &theirs["control"]
        ),
        (&json!(false), &json!("김철수"), &json!("human"))
    );

    // Only who holds the browser hands it back with a live token.
    let (status, refused) = tcp("/v1/control/release", &other).await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::FORBIDDEN, "forbidden")
    );
    let (status, refused) = tcp("/v1/control/release", &viewer).await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::FORBIDDEN, "forbidden")
    );
    assert_eq!(daemon.state(), ControlState::Human);
    let (status, state) = tcp("/v1/control/release", &controller).await;
    assert_eq!(
        (status, &state["control"]),
        (StatusCode::OK, &json!("agent"))
    );
    assert_eq!(state["last_human"]["by"], "김철수");
    assert!(!control.may_send(LiveTokenId(id)));
}

#[tokio::test(start_paused = true)]
async fn a_live_token_is_good_for_nothing_else_and_the_control_scope_names_who_types() {
    let daemon = Daemon::new();
    let (controller, _) = daemon.live_token("controller", "김철수").await;
    let (other, other_id) = daemon.live_token("controller", "박민수").await;
    let control = &daemon.app.control;
    // A live token is good for nothing else, and for nothing on the agent's socket.
    for (method, path) in [
        ("GET", "/v1/state"),
        ("POST", "/v1/control/pause"),
        ("POST", "/v1/live-tokens"),
        ("GET", "/v1/events"),
        ("POST", "/v1/tools/snapshot"),
    ] {
        let (status, _) = daemon
            .send(Listener::Tcp, method, path, Some(&controller), "")
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
    for path in ["/v1/control/take", "/v1/live/state", "/live/", "/v1/live"] {
        let (status, _) = daemon
            .send(Listener::AgentSocket, "GET", path, Some(&controller), "")
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    // The viewer page itself needs no token: it has none until its script reads the fragment.
    for listener in [Listener::Tcp, Listener::ControlSocket] {
        let request = Request::get("/live/").body(Body::empty()).unwrap();
        let response = daemon.router(listener).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{listener:?}");
        // A wrong method there is answered like everywhere else, and only with the path.
        let (status, refused) = daemon
            .send(listener, "POST", "/v1/live?token=abc", None, "")
            .await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
        assert_eq!(refused["error"]["message"], "/v1/live does not take POST");
    }

    // The control scope names the person and the token that gets input.
    let named = json!({"by": "박민수", "live_token": other_id});
    let (status, state) = daemon.control("POST", "/v1/control/take", &named).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (&state["holder"], &state["holder_live_token"]),
        (&json!("박민수"), &json!(other_id))
    );
    assert!(control.may_send(LiveTokenId(other_id)));
    // On the control socket too, a live token says which person calls.
    let (status, state) = daemon
        .send(
            Listener::ControlSocket,
            "POST",
            "/v1/control/release",
            Some(&other),
            "",
        )
        .await;
    assert_eq!(
        (status, &state["control"]),
        (StatusCode::OK, &json!("agent"))
    );
}

#[tokio::test(start_paused = true)]
async fn request_help_waits_for_a_person_and_says_once_how_it_ended() {
    let daemon = Daemon::new();
    let asked = daemon.help("h1");
    settle().await;
    let (_, state) = daemon.control("GET", "/v1/state", &Value::Null).await;
    assert_eq!(state["control"], "help_requested");
    assert_eq!(
        (&state["help"]["reason"], &state["help"]["message"]),
        (&json!("sign_in"), &json!("로그인해 주세요"))
    );
    // While the agent waits for a person it does nothing else that acts.
    let acting = daemon
        .tool("act", "a1", &json!({"steps": [{"do": "wait", "ms": 1}]}))
        .await
        .unwrap();
    assert_eq!(code(&parsed(&acting)), "human_in_control");
    let again = daemon.help("h2").await.unwrap();
    assert_eq!(code(&parsed(&again)), "human_in_control");
    // The same call, sent again while it waits, waits with it.
    let joined = daemon.help("h1");
    settle().await;
    assert!(!asked.is_finished() && !joined.is_finished());

    tokio::time::advance(Duration::from_secs(30)).await;
    let by = json!({"by": "김철수"});
    let (status, _) = daemon.control("POST", "/v1/control/take", &by).await;
    assert_eq!(status, StatusCode::OK);
    tokio::time::advance(Duration::from_secs(90)).await;
    let note = json!({"by": "김철수", "note": "로그인했어요"});
    daemon.control("POST", "/v1/control/release", &note).await;
    let first = asked.await.unwrap();
    assert_eq!(joined.await.unwrap(), first);
    let answer = parsed(&first);
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(
        answer["data"],
        json!({"outcome": "handed_back", "by": "김철수", "waited_ms": 120_000, "note": "로그인했어요"})
    );
    let text = answer["text"].as_str().unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines[0].starts_with("[control] 김철수 had the browser from "),
        "{text}"
    );
    assert!(lines[0].contains("(1 min 30 s)"), "{text}");
    assert_eq!(
        lines[1],
        "[help] 김철수 handed the browser back after 2 min · note: \"로그인했어요\""
    );
    // The hand-back was said: the next call of the agent does not say it again.
    assert_eq!(daemon.app.control.handed_back(), None);

    // The same call_id again: the same answer, and nobody is asked a second time.
    assert_eq!(daemon.help("h1").await.unwrap(), first);
    assert_eq!(daemon.state(), ControlState::Agent);
    // Other arguments under it, or another tool: refused.
    let other = json!({"reason": "captcha", "message": "로그인해 주세요"});
    let refused = daemon.tool("request_help", "h1", &other).await.unwrap();
    assert_eq!(code(&parsed(&refused)), "call_conflict");
    let steps = json!({"steps": [{"do": "wait", "ms": 1}]});
    let refused = daemon.tool("act", "h1", &steps).await.unwrap();
    assert_eq!(code(&parsed(&refused)), "call_conflict");
    assert_eq!(daemon.state(), ControlState::Agent);
}

#[tokio::test(start_paused = true)]
async fn a_read_interrupted_by_a_person_leaves_the_input_wait_for_the_next_call() {
    use nb_cdp::CdpOptions;
    use nb_cdp::fake::{Answer, FakeBrowser};

    let daemon = Daemon::new();
    let first = daemon.tool("snapshot", "s0", &json!({}));
    settle().await;
    // A person takes the browser and hands it back while the read waits for CDP.
    let by = json!({"by": "Ada"});
    daemon.control("POST", "/v1/control/take", &by).await;
    daemon.control("POST", "/v1/control/release", &by).await;
    let released = tokio::time::Instant::now();
    tokio::time::advance(Duration::from_millis(75)).await;
    let (cdp, browser) = FakeBrowser::connect(&CdpOptions::default());
    browser.answer_the_rest(Answer::Result(json!({})));
    daemon.app.driver.attach(&cdp).await.unwrap();

    let interrupted = parsed(&first.await.unwrap());
    assert_eq!(code(&interrupted), "human_in_control");
    assert!(
        interrupted["text"]
            .as_str()
            .unwrap()
            .starts_with("[control] Ada")
    );
    assert_eq!(released.elapsed(), Duration::from_millis(75));

    // No tabs. Even this immediate lookup must wait the remaining 125 ms.
    let next = parsed(&daemon.tool("snapshot", "s1", &json!({})).await.unwrap());
    assert_eq!(code(&next), "not_found");
    assert!(!next["text"].as_str().unwrap().contains("[control]"));
    assert_eq!(released.elapsed(), Duration::from_millis(200));
}

#[tokio::test(start_paused = true)]
async fn a_help_answer_does_not_use_up_the_wait_for_the_last_input() {
    let daemon = Daemon::new();
    let asked = daemon.help("h1");
    settle().await;
    daemon.control("POST", "/v1/control/take", &json!({})).await;
    daemon
        .control("POST", "/v1/control/release", &json!({}))
        .await;
    let released = tokio::time::Instant::now();
    let help = parsed(&asked.await.unwrap());
    assert_eq!(help["data"]["outcome"], "handed_back");
    let first = daemon.tool("snapshot", "s0", &json!({}));
    settle().await;
    tokio::time::advance(Duration::from_millis(75)).await;
    first.abort();
    settle().await;

    // No browser attaches in this test. Its 15 s timeout starts only after the
    // remaining 125 ms, even when the first call was cancelled mid-wait.
    let read = parsed(&daemon.tool("snapshot", "s1", &json!({})).await.unwrap());
    assert_eq!(code(&read), "browser_restarted");
    assert!(!read["text"].as_str().unwrap().contains("[control]"));
    assert_eq!(released.elapsed(), Duration::from_millis(15_200));
}

#[tokio::test(start_paused = true)]
async fn request_help_ends_when_nobody_comes_is_cancelled_or_the_daemon_stops() {
    let daemon = Daemon::on(Scratch::new(), &[("BUDEUL_BROWSER_HELP_TIMEOUT", "5")]);
    let began = tokio::time::Instant::now();
    let nobody = parsed(&daemon.help("h1").await.unwrap());
    assert_eq!(began.elapsed(), Duration::from_secs(5));
    assert_eq!(nobody["ok"], true, "nobody came is an answer, not an error");
    assert_eq!(
        nobody["data"],
        json!({"outcome": "nobody_came", "waited_ms": 5_000})
    );
    assert!(
        nobody["text"]
            .as_str()
            .unwrap()
            .starts_with("[help] nobody took over within 5 s\n")
    );
    assert_eq!(daemon.state(), ControlState::Agent);

    // Cancelled while nobody has come: the request is withdrawn.
    let asked = daemon.help("h2");
    settle().await;
    assert_eq!(daemon.state(), ControlState::HelpRequested);
    let (status, cancelled) = daemon
        .control("POST", "/v1/cancel", &json!({"call_id": "h2"}))
        .await;
    assert_eq!(
        (status, &cancelled["cancelled"]),
        (StatusCode::OK, &json!(["h2"]))
    );
    let answer = parsed(&asked.await.unwrap());
    assert_eq!(code(&answer), "cancelled");
    assert_eq!(daemon.state(), ControlState::Agent);
    // That is the call's answer from then on.
    assert_eq!(
        code(&parsed(&daemon.help("h2").await.unwrap())),
        "cancelled"
    );
    assert_eq!(daemon.state(), ControlState::Agent);

    // The client that hangs up does not withdraw it (help.rs, `RETRY_GRACE`): the request
    // stands, and a retry under the same id joins it and gets its answer.
    let began = tokio::time::Instant::now();
    let asked = daemon.help("h3");
    settle().await;
    assert_eq!(daemon.state(), ControlState::HelpRequested);
    asked.abort();
    settle().await;
    assert_eq!(daemon.state(), ControlState::HelpRequested);
    let joined = parsed(&daemon.help("h3").await.unwrap());
    assert_eq!(joined["data"]["outcome"], "nobody_came", "{joined}");
    assert_eq!(began.elapsed(), Duration::from_secs(5));
    assert_eq!(daemon.state(), ControlState::Agent);

    // The daemon stops: the call says so, and a call that comes then is not begun.
    let asked = daemon.help("h4");
    settle().await;
    daemon.app.calls.close();
    let answer = parsed(&asked.await.unwrap());
    assert!(
        answer["text"]
            .as_str()
            .unwrap()
            .starts_with("cancelled: the browser service is stopping."),
        "{answer}"
    );
    let late = parsed(&daemon.help("h5").await.unwrap());
    assert!(
        late["text"]
            .as_str()
            .unwrap()
            .starts_with("cancelled: the browser service is stopping; nothing was done."),
        "{late}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_help_request_from_before_a_restart_is_not_asked_again() {
    let daemon = Daemon::new();
    let asked = daemon.help("h1");
    settle().await;
    // Killed: the next daemon has the volume, where the call began and never ended.
    let Daemon { volume, app, .. } = daemon;
    std::mem::forget(app);
    asked.abort();
    let daemon = Daemon::on(volume, &[]);
    assert_eq!(daemon.state(), ControlState::Agent, "the state is not kept");
    let answer = parsed(&daemon.help("h1").await.unwrap());
    assert_eq!(code(&answer), "browser_restarted");
    assert!(
        answer["text"].as_str().unwrap().starts_with(
            "browser_restarted: the request_help with call_id h1 began before the browser \
             service restarted"
        ),
        "{answer}"
    );
    assert_eq!(daemon.state(), ControlState::Agent);
    drop(daemon.volume);
}

/// The next piece of an event stream, as text.
async fn piece(stream: &mut Body) -> Option<String> {
    let frame = stream.frame().await?.unwrap();
    Some(String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap())
}

#[tokio::test(start_paused = true)]
async fn the_event_stream_says_it_is_there_then_what_happens_and_that_it_lives() {
    let daemon = Daemon::new();
    let listen = || async {
        let request = Request::get("/v1/events").body(Body::empty()).unwrap();
        let router = daemon.router(Listener::ControlSocket);
        let response = router.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/event-stream"
        );
        response.into_body()
    };
    let mut stream = listen().await;
    assert_eq!(piece(&mut stream).await.unwrap(), ": subscribed\n\n");

    let asked = daemon.help("h1");
    settle().await;
    let event = piece(&mut stream).await.unwrap();
    let (name, data) = event.trim_end().split_once('\n').unwrap();
    assert_eq!(name, "event: help_requested");
    let data: Value = serde_json::from_str(data.strip_prefix("data: ").unwrap()).unwrap();
    assert_eq!(
        (&data["type"], &data["reason"], &data["message"]),
        (
            &json!("help_requested"),
            &json!("sign_in"),
            &json!("로그인해 주세요")
        )
    );
    let event = piece(&mut stream).await.unwrap();
    assert!(
        event.starts_with("event: control_changed\ndata: {"),
        "{event}"
    );
    assert!(
        event.contains(r#""from":"agent","to":"help_requested""#),
        "{event}"
    );
    assert!(event.ends_with("\n\n"));

    daemon
        .control("POST", "/v1/control/take", &json!({"by": "김철수"}))
        .await;
    let event = piece(&mut stream).await.unwrap();
    assert!(
        event.contains(r#""to":"human","by":"김철수","reason":"take""#),
        "{event}"
    );
    // Nothing happens: a comment every quarter of a minute says the stream lives.
    let began = tokio::time::Instant::now();
    assert_eq!(piece(&mut stream).await.unwrap(), ": alive\n\n");
    assert_eq!(began.elapsed(), Duration::from_secs(15));
    daemon
        .control("POST", "/v1/control/release", &Value::Null)
        .await;
    let event = piece(&mut stream).await.unwrap();
    assert!(event.contains(r#""to":"agent""#) && event.contains(r#""reason":"release""#));
    asked.await.unwrap();

    // One stream too many ends the oldest; the daemon stopping ends them all.
    let mut newer = Vec::new();
    for _ in 0..crate::events::MAX_STREAMS {
        let mut stream = listen().await;
        assert_eq!(piece(&mut stream).await.unwrap(), ": subscribed\n\n");
        newer.push(stream);
    }
    assert_eq!(
        piece(&mut stream).await,
        None,
        "the oldest stream was not ended"
    );
    daemon.app.events.close();
    for mut stream in newer {
        assert_eq!(piece(&mut stream).await, None);
    }
    assert_eq!(
        piece(&mut listen().await).await.unwrap(),
        ": subscribed\n\n"
    );
}

#[tokio::test(start_paused = true)]
async fn what_is_not_there_or_not_to_be_seen_is_refused_with_its_status() {
    let daemon = Daemon::new();
    // The trace has nothing under an id it never saw.
    for path in [
        "/v1/trace/c1",
        "/v1/trace/c1/before.jpg",
        "/v1/trace/c1/other.png",
    ] {
        let (status, refused) = daemon.control("GET", path, &Value::Null).await;
        assert_eq!(
            (status, code(&refused)),
            (StatusCode::NOT_FOUND, "invalid_argument"),
            "{path}"
        );
    }
    // No approval waits under an id nobody was given.
    let approval = json!({"approval_id": "a1", "approved_by": "김철수"});
    let (status, refused) = daemon.control("POST", "/v1/approvals", &approval).await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::NOT_FOUND, "invalid_argument")
    );
    for bad in [
        json!({"approval_id": "a1", "approved_by": "김철수", "call_id": "c1"}),
        json!({"approval_id": "a1", "approved_by": " "}),
        json!({"approval_id": "1", "approved_by": "김철수"}),
    ] {
        let (status, refused) = daemon.control("POST", "/v1/approvals", &bad).await;
        assert_eq!(
            (status, code(&refused)),
            (StatusCode::BAD_REQUEST, "invalid_argument"),
            "{bad}"
        );
    }
    // While a person has the browser nobody else gets a picture of it, and nothing is
    // planned against what they do.
    daemon
        .control("POST", "/v1/control/take", &Value::Null)
        .await;
    let (status, refused) = daemon.control("GET", "/v1/screenshot", &Value::Null).await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::CONFLICT, "human_in_control")
    );
    let planned = json!({"call_id": "p1", "arguments": {"steps": [{"do": "click", "ref": "e1"}]}});
    let (status, refused) = daemon.control("POST", "/v1/preflight", &planned).await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::CONFLICT, "human_in_control")
    );
    daemon
        .control("POST", "/v1/control/release", &Value::Null)
        .await;
    let (status, refused) = daemon
        .control("GET", "/v1/screenshot?width=1", &Value::Null)
        .await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::BAD_REQUEST, "invalid_argument")
    );
    // No browser: there is nothing to picture.
    let (status, refused) = daemon.control("GET", "/v1/screenshot", &Value::Null).await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::SERVICE_UNAVAILABLE, "browser_restarted")
    );

    // A daemon that keeps no trace says so.
    let quiet = Daemon::on(Scratch::new(), &[("BUDEUL_BROWSER_TRACE", "0")]);
    let (status, refused) = quiet.control("GET", "/v1/trace/c1", &Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("BUDEUL_BROWSER_TRACE=0"),
        "{refused}"
    );
}

/// A fake Xvnc on `path`: its half of the RFB handshake for each connection, then it reads
/// and drops what comes.
fn fake_display(path: &std::path::Path) -> JoinHandle<()> {
    let listener = tokio::net::UnixListener::bind(path).unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buffer = [0; 4096];
                let _ = stream.write_all(b"RFB 003.008\n").await;
                let _ = stream.read_exact(&mut buffer[..12]).await;
                let _ = stream.write_all(&[1, 1]).await;
                let _ = stream.read_exact(&mut buffer[..1]).await;
                let _ = stream.write_all(&[0; 4]).await;
                while let Ok(1..) = stream.read(&mut buffer).await {}
            });
        }
    })
}

/// One binary WebSocket frame from the client (masked with a zero key, as RFC 6455 allows).
fn frame(payload: &[u8]) -> Vec<u8> {
    let length = u8::try_from(payload.len()).unwrap();
    assert!(length < 126);
    [&[0x82, 0x80 | length, 0, 0, 0, 0][..], payload].concat()
}

/// Opens the live WebSocket over TCP as a browser does, the token offered as a subprotocol,
/// and goes through the viewer's half of the RFB handshake. The connection once it is open.
async fn watch_live(address: std::net::SocketAddr, token: &str) -> TcpStream {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let request = format!(
        "GET /v1/live HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Protocol: binary, live-token.{token}\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.unwrap());
    }
    let head = String::from_utf8(head).unwrap();
    assert!(head.starts_with("HTTP/1.1 101"), "{head}");
    assert!(
        head.to_ascii_lowercase()
            .contains("sec-websocket-protocol: binary\r\n"),
        "{head}"
    );
    assert!(!head.contains(token));
    for message in [&b"RFB 003.008\n"[..], &[1], &[0]] {
        stream.write_all(&frame(message)).await.unwrap();
    }
    stream
}

/// Reads frames until a close frame; its code, or `None` if none came within `within`.
async fn close_code(stream: &mut TcpStream, within: Duration) -> Option<u16> {
    tokio::time::timeout(within, async {
        loop {
            let opcode = stream.read_u8().await.ok()? & 0x0f;
            let length = usize::from(stream.read_u8().await.ok()? & 0x7f);
            assert!(length < 126, "a long frame");
            let mut payload = vec![0; length];
            stream.read_exact(&mut payload).await.ok()?;
            if opcode == 8 {
                return Some(u16::from_be_bytes([payload[0], payload[1]]));
            }
        }
    })
    .await
    .ok()
    .flatten()
}

/// A controller link past its expiry: its connection lasts while it holds the browser, it
/// hands the browser back, and it never takes it again (in real time: the token's expiry
/// is real time).
#[tokio::test]
async fn an_expired_controller_link_hands_back_but_does_not_take() {
    let run = Scratch::new();
    let run_dir = run.0.to_string_lossy().into_owned();
    let daemon = Daemon::on(Scratch::new(), &[("BUDEUL_BROWSER_RUN_DIR", &run_dir)]);
    let _display = fake_display(&daemon.app.config.vnc_socket());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, shutdown) = watch::channel(false);
    let served = tokio::spawn(super::serve::serve(
        listener,
        daemon.router(Listener::Tcp),
        LIMITS,
        shutdown,
    ));
    let (status, issued) = daemon
        .control(
            "POST",
            "/v1/live-tokens",
            &json!({"role": "controller", "label": "김철수", "ttl_s": 1}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let token = issued["token"].as_str().unwrap().to_owned();
    let mut live = watch_live(address, &token).await;
    let tcp = |path: &'static str| {
        let token = token.clone();
        let daemon = &daemon;
        async move {
            daemon
                .send(Listener::Tcp, "POST", path, Some(&token), "")
                .await
        }
    };
    let (status, state) = tcp("/v1/control/take").await;
    assert_eq!(
        (status, &state["control"]),
        (StatusCode::OK, &json!("human"))
    );
    tokio::time::sleep(Duration::from_millis(1300)).await;
    // Expired, and still connected because it holds the browser.
    assert_eq!(
        close_code(&mut live, Duration::from_millis(500)).await,
        None
    );
    assert_eq!(daemon.state(), ControlState::Human);
    let (status, refused) = tcp("/v1/control/take").await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::UNAUTHORIZED, "unauthorized"),
        "an expired link does not take"
    );
    let (status, state) = tcp("/v1/control/release").await;
    assert_eq!(
        (status, &state["control"]),
        (StatusCode::OK, &json!("agent")),
        "it hands back"
    );
    // Handed back: the connection closes (policy), and the link is good for nothing.
    assert_eq!(
        close_code(&mut live, Duration::from_secs(3)).await,
        Some(1008)
    );
    let mut forgotten = false;
    for _ in 0..50 {
        if tcp("/v1/control/release").await.0 == StatusCode::UNAUTHORIZED {
            forgotten = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(forgotten);
    stop.send_replace(true);
    drop(live);
    served.await.unwrap();
}

/// HTTP clients may reuse JSON-RPC ids across connections. Disconnecting the waiting client
/// leaves its help request standing for the usual 30-second grace, then withdraws it.
#[tokio::test]
async fn an_external_mcp_disconnect_withdraws_its_help_request() {
    let daemon = Daemon::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, shutdown) = watch::channel(false);
    let served = tokio::spawn(super::serve::serve(
        listener,
        daemon.router(Listener::Tcp),
        LIMITS,
        shutdown,
    ));

    let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"request_help","arguments":asking()
    }})
    .to_string();
    let mut client = TcpStream::connect(address).await.unwrap();
    let wire = format!(
        "POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {CONTROL}\r\n\
        Accept: application/json, text/event-stream\r\nContent-Type: application/json\r\n\
        MCP-Protocol-Version: 2025-11-25\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    client.write_all(wire.as_bytes()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while daemon.state() != ControlState::HelpRequested {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the request reached the help handler");

    // Advance well past the retry grace while the HTTP connection still owns its waiter.
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(35)).await;
    settle().await;
    assert_eq!(daemon.state(), ControlState::HelpRequested);
    drop(client);
    // The peer close is delivered by the real socket. Drive the resulting grace timer in
    // increments to let both the network event and the help worker run.
    for _ in 0..35 {
        settle().await;
        tokio::time::advance(Duration::from_secs(1)).await;
    }
    assert_eq!(daemon.state(), ControlState::Agent);
    stop.send_replace(true);
    served.await.unwrap();
}

#[tokio::test]
async fn desktop_frames_and_input_are_local_control_only() {
    let server = Daemon::new();
    let desktop = Daemon::on(
        Scratch::new(),
        &[
            ("BUDEUL_BROWSER_DESKTOP", "1"),
            ("BUDEUL_BROWSER_RUN_DIR", "/tmp/budeul-desktop-test"),
        ],
    );
    let input = "/v1/desktop/input";
    for (method, path) in [
        ("GET", "/v1/desktop/frame"),
        ("GET", "/v1/desktop/preview"),
        ("POST", input),
    ] {
        assert_eq!(
            server.control(method, path, &Value::Null).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            desktop
                .send(Listener::AgentSocket, method, path, None, "")
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    let text = json!({"op":"text","tab":"t1","text":"fixture"});
    let (status, body) = desktop.control("POST", input, &text).await;
    assert_eq!((status, code(&body)), (StatusCode::CONFLICT, "wrong_state"));
    desktop
        .control("POST", "/v1/control/take", &json!({"by":"desktop"}))
        .await;
    let (status, body) = desktop.control("GET", "/v1/screenshot", &Value::Null).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "human_in_control")
    );
    let invalid = json!({"op":"text","text":"fixture","unexpected":true,"tab":"t1","document":1});
    let (status, body) = desktop.control("POST", input, &invalid).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!body.to_string().contains("fixture"));
}
