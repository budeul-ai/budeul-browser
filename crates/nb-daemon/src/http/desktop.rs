//! Frames and input for the local user on the private desktop control socket.
//! Never exposed on the server, agent socket, or through the trace/screenshot APIs.

use std::hash::{DefaultHasher, Hash, Hasher};

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Uri, header};
use axum::response::{IntoResponse, Response};
use nb_api::control::ControlState;
use nb_api::{ApiError, ErrorCode, PageText, TabId};
use serde::Serialize;
use serde_json::json;

use super::control::refused;
use super::routes::AppState;

#[derive(Serialize)]
struct Frame {
    tab: TabId,
    document: u64,
    url: String,
    width: u32,
    height: u32,
    jpeg: String,
    token: String,
}

impl Frame {
    // Only a cache validator. Never use this value as proof of control or a tab's identity.
    fn reply(mut self, previous: Option<&str>) -> Response {
        let mut hash = DefaultHasher::new();
        (
            self.tab,
            self.document,
            &self.url,
            self.width,
            self.height,
            &self.jpeg,
        )
            .hash(&mut hash);
        self.token = format!("{:016x}", hash.finish());
        let headers = [(header::CACHE_CONTROL, "no-store")];
        if previous == Some(&self.token) {
            (headers, Json(json!({"unchanged": true}))).into_response()
        } else {
            (headers, Json(self)).into_response()
        }
    }
}

#[derive(Serialize)]
struct NativeState<'a> {
    control: ControlState,
    generation: &'a str,
    turn: u32,
    help: Option<String>,
    mcp_port: Option<u16>,
    #[serde(flatten)]
    workspace: nb_driver::NativeDesktop,
}

/// The app sends the exact snapshot it acted on. A delayed request may have
/// reached a new owner, or even a new daemon at the same socket path. CLI
/// clients that do not use native snapshots omit both headers.
pub(super) fn expected_turn(app: &AppState, headers: &HeaderMap) -> Result<Option<u32>, ApiError> {
    const GENERATION: &str = "x-budeul-generation";
    const TURN: &str = "x-budeul-turn";
    if !headers.contains_key(GENERATION) && !headers.contains_key(TURN) {
        return Ok(None);
    }
    let matches = |key: &'static str, expected: &str| {
        let mut values = headers.get_all(key).iter();
        values
            .next()
            .is_some_and(|v| v.as_bytes() == expected.as_bytes())
            && values.next().is_none()
    };
    let turn = app.control.people().takes;
    if app.config.native()
        && matches(GENERATION, &app.generation)
        && matches(TURN, &turn.to_string())
    {
        Ok(Some(turn))
    } else {
        Err(ApiError::new(
            ErrorCode::WrongState,
            "the workspace or control turn changed",
        ))
    }
}

/// The trusted native shell needs the actual target behind each driver tab.
/// The desktop TCP router only serves MCP. The agent socket cannot read this path.
pub(super) async fn native(State(app): State<AppState>) -> Response {
    let before = app.control.people();
    let view = app.control.view();
    let Some(snapshot) = app.driver.native_desktop() else {
        return refused(ApiError::new(ErrorCode::NotFound, "no native desktop"));
    };
    if app.control.people() != before || app.control.state() != view.control {
        return refused(ApiError::new(ErrorCode::Busy, "browser control changed"));
    }
    let mcp_port = app.config.mcp_port();
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(NativeState {
            control: view.control,
            generation: &app.generation,
            turn: before.takes,
            help: view.help.map(|help| PageText(&help.message).to_string()),
            mcp_port,
            workspace: snapshot,
        }),
    )
        .into_response()
}

/// A single, non-interactive tile. A handoff during capture invalidates it even
/// if control was already returned by the time Chromium produced the image.
pub(super) async fn preview(State(app): State<AppState>, headers: HeaderMap) -> Response {
    let before = app.control.people();
    if let Err(error) = expected_turn(&app, &headers) {
        return refused(error);
    }
    if app.control.state() != ControlState::Agent {
        return axum::http::StatusCode::NO_CONTENT.into_response();
    }
    let _viewport = app.viewport.read().await;
    if app.control.people() != before {
        return axum::http::StatusCode::NO_CONTENT.into_response();
    }
    let Some(target) = app.driver.desktop_preview_target() else {
        return axum::http::StatusCode::NO_CONTENT.into_response();
    };
    let Ok(jpeg) = app.driver.screenshot(Some(target.0), 50).await else {
        return axum::http::StatusCode::NO_CONTENT.into_response();
    };
    if app.driver.desktop_preview_target() != Some(target) || app.control.people() != before {
        return axum::http::StatusCode::NO_CONTENT.into_response();
    }
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"id": target.0, "jpeg": jpeg})),
    )
        .into_response()
}

pub(super) async fn frame(State(app): State<AppState>, uri: Uri) -> Response {
    let active = || app.driver.tabs().into_iter().find(|tab| tab.active);
    let Some(tab) = active() else {
        return refused(ApiError::new(ErrorCode::NotFound, "no active tab"));
    };
    let changed = || refused(ApiError::new(ErrorCode::Busy, "the active page changed"));
    let Some(document) = app.driver.desktop_document(tab.id) else {
        return changed();
    };
    // An open dialog blocks screenshot and layout commands. Let the app show it
    // even when it opens in the middle of capturing a frame.
    let prompt = |dialog: nb_driver::DesktopDialog| {
        (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"tab":tab.id, "document": document, "url":tab.url, "dialog":dialog})),
        )
            .into_response()
    };
    if let Some(dialog) = app.driver.desktop_dialog(tab.id) {
        return prompt(dialog);
    }
    if tab.is_new_tab_page() {
        return (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"tab":tab.id,"document":document,"url":tab.url,"start":true})),
        )
            .into_response();
    }
    let result = tokio::select! {
        biased;
        dialog = app.driver.wait_desktop_frame_change(tab.id, document, &tab.url) =>
            return dialog.map_or_else(changed, prompt),
        result = async {
            let _viewport = app.viewport.read().await;
            tokio::try_join!(
                app.driver.desktop_viewport(tab.id),
                app.driver.screenshot(Some(tab.id), 75)
            )
        } => result,
    };
    let ((width, height), jpeg) = match result {
        Ok(result) => result,
        Err(error) => return refused(error),
    };
    if app.driver.desktop_document(tab.id) != Some(document)
        || !active().is_some_and(|now| now.id == tab.id && now.url == tab.url)
    {
        return changed();
    }
    Frame {
        tab: tab.id,
        document,
        url: tab.url,
        width,
        height,
        jpeg,
        token: String::new(),
    }
    .reply(uri.query().and_then(|q| q.strip_prefix("previous=")))
}

#[derive(serde::Deserialize)]
struct Input {
    document: u64,
    #[serde(flatten)]
    command: nb_driver::DesktopInput,
}

pub(super) async fn input(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let expected = match expected_turn(&app, &headers) {
        Ok(turn) => turn,
        Err(error) => return refused(error),
    };
    if app.control.state() != ControlState::Human {
        return refused(ApiError::new(
            ErrorCode::WrongState,
            "take control before sending input",
        ));
    }
    let Ok(Input { document, command }) = serde_json::from_slice(&body) else {
        return refused(ApiError::invalid_argument("invalid desktop input"));
    };
    // Keep interaction independent of slow screenshots. Only a size change
    // needs the same gate, before the driver acquires its input turn.
    let _resizing = if matches!(command, nb_driver::DesktopInput::Resize { .. }) {
        let before = app.control.people();
        let guard = app.viewport.write().await;
        if app.control.people() != before {
            return refused(ApiError::new(
                ErrorCode::WrongState,
                "browser control changed",
            ));
        }
        Some(guard)
    } else {
        None
    };
    match app
        .driver
        .desktop_input_checked(command, document, expected)
        .await
    {
        Ok(Some(id)) => Json(json!({"ok":true, "created_tab":id})).into_response(),
        Ok(None) => Json(json!({"ok":true})).into_response(),
        Err(error) => refused(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use serde_json::Value;

    async fn body(frame: Frame, previous: Option<&str>) -> Value {
        let response = frame.reply(previous);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let data = to_bytes(response.into_body(), 2048).await.unwrap();
        serde_json::from_slice(&data).unwrap()
    }

    #[tokio::test]
    async fn only_the_same_picture_on_the_same_tab_can_skip_the_jpeg() {
        let frame = || Frame {
            tab: TabId(1),
            document: 42,
            url: "https://example.org/".into(),
            width: 1280,
            height: 720,
            jpeg: "pixels".into(),
            token: String::new(),
        };
        let first = body(frame(), None).await;
        let token = first["token"].as_str().unwrap();
        assert_eq!(token.len(), 16);
        assert_eq!(body(frame(), Some(token)).await, json!({"unchanged":true}));
        for changed in [
            Frame {
                document: 43,
                ..frame()
            },
            Frame {
                tab: TabId(2),
                ..frame()
            },
            Frame {
                url: "https://example.org/other".into(),
                ..frame()
            },
            Frame {
                width: 960,
                ..frame()
            },
            Frame {
                height: 600,
                ..frame()
            },
            Frame {
                jpeg: "changed".into(),
                ..frame()
            },
        ] {
            let next = body(changed, Some(token)).await;
            assert_ne!(next["token"], token);
            assert!(next["jpeg"].is_string());
        }
    }
}

#[cfg(test)]
mod native_tests {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;
    use std::time::Instant;

    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use nb_api::tools::HelpReason;
    use nb_cdp::CdpOptions;
    use nb_cdp::fake::{Answer, FakeBrowser, FakeEvent};
    use serde_json::Value;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
    use tokio::sync::watch;
    use tower::ServiceExt;

    use super::*;
    use crate::browser::BrowserState;
    use crate::config::Config;
    use crate::control::Releaser;
    use crate::http::{LIMITS, Listener, app};
    use crate::journal::tests::Scratch;

    const PATH: &str = "/v1/desktop/native";
    const TOKEN: &str = "example-agent-token-for-native-test-only";

    fn state(scratch: &Scratch, native: bool, mcp: bool) -> AppState {
        let key = scratch.0.join("agent-token");
        if mcp {
            std::fs::write(&key, TOKEN).unwrap();
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let config = Config::from_lookup(|name| match name {
            "BUDEUL_BROWSER_DESKTOP" => Some("1".to_owned()),
            "BUDEUL_BROWSER_DESKTOP_NATIVE" if native => Some("1".to_owned()),
            "BUDEUL_BROWSER_DESKTOP_MCP_PORT" if mcp => Some("17365".to_owned()),
            "BUDEUL_BROWSER_DESKTOP_MCP_TOKEN_FILE" if mcp => {
                Some(key.to_str().unwrap().to_owned())
            }
            "BUDEUL_BROWSER_RUN_DIR" | "BUDEUL_BROWSER_DATA_DIR" => {
                Some(scratch.0.to_str().unwrap().to_owned())
            }
            _ => None,
        })
        .unwrap();
        std::fs::create_dir_all(config.journal_dir()).unwrap();
        let (_, browser) = watch::channel(BrowserState::default());
        AppState::open(Arc::new(config), browser, Instant::now()).unwrap()
    }

    async fn get(state: &AppState, listener: Listener, path: &str) -> Response {
        app(state, listener, LIMITS)
            .oneshot(
                Request::get(path)
                    .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn value(reply: Response) -> Value {
        let body = to_bytes(reply.into_body(), 64 * 1024).await.unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    async fn release(state: AppState) -> Response {
        app(&state, Listener::ControlSocket, LIMITS)
            .oneshot(
                Request::post("/v1/control/release")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    fn connect(state: &mut AppState, cdp: nb_cdp::Cdp) {
        state.browser = watch::channel(BrowserState {
            cdp: Some(cdp),
            status: nb_api::info::BrowserStatus::Running,
            ..BrowserState::default()
        })
        .1;
    }

    #[tokio::test(start_paused = true)]
    async fn native_release_needs_confirmation_for_this_turn_and_can_retry() {
        let scratch = Scratch::new();
        let mut state = state(&scratch, true, false);
        assert_eq!(release(state.clone()).await.status(), StatusCode::CONFLICT);
        state.control.take(Some("desktop"), None).unwrap();
        assert_eq!(
            release(state.clone()).await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        let (cdp, peer) = FakeBrowser::connect(&CdpOptions::default());
        connect(&mut state, cdp);
        let method = "Budeul.blockInput";
        peer.answer(method, Answer::Silent);
        let started = tokio::time::Instant::now();
        assert_eq!(
            release(state.clone()).await.status(),
            StatusCode::GATEWAY_TIMEOUT
        );
        assert_eq!(started.elapsed(), std::time::Duration::from_secs(3));
        for refusal in [json!({}), json!({"blocked":true}), json!({"blocked":2})] {
            peer.answer(method, Answer::Result(refusal));
            assert_eq!(release(state.clone()).await.status(), StatusCode::CONFLICT);
            assert_eq!(state.control.state(), ControlState::Human);
        }
        peer.answer(method, Answer::Result(json!({"blocked":1})));
        assert_eq!(release(state.clone()).await.status(), StatusCode::OK);
        assert_eq!(state.control.state(), ControlState::Agent);
        assert_eq!(release(state).await.status(), StatusCode::CONFLICT);
        let requests = peer.requests();
        assert_eq!(requests.len(), 5);
        for command in requests {
            assert_eq!(command.method, method);
            assert_eq!(command.params, json!({"turn":1}));
            assert_eq!(command.session_id, None);
        }
    }

    #[tokio::test]
    async fn compatibility_release_does_not_need_an_app_connection() {
        let scratch = Scratch::new();
        let state = state(&scratch, false, false);
        state.control.take(None, None).unwrap();
        assert_eq!(release(state.clone()).await.status(), StatusCode::OK);
        assert_eq!(state.control.state(), ControlState::Agent);
    }

    #[tokio::test(start_paused = true)]
    async fn a_delayed_ack_cannot_hand_back_a_second_take() {
        async fn command(peer: &mut BufReader<DuplexStream>) -> Value {
            let mut bytes = Vec::new();
            peer.read_until(0, &mut bytes).await.unwrap();
            assert_eq!(bytes.pop(), Some(0));
            let command: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(command["method"], "Budeul.blockInput");
            assert_eq!(command["params"], json!({"turn":1}));
            command["id"].clone()
        }
        async fn ack(peer: &mut BufReader<DuplexStream>, id: Value) {
            let mut bytes = serde_json::to_vec(&json!({"id":id, "result":{"blocked":1}})).unwrap();
            bytes.push(0);
            peer.get_mut().write_all(&bytes).await.unwrap();
        }
        let scratch = Scratch::new();
        let mut state = state(&scratch, true, false);
        let (channel, peer) = tokio::io::duplex(4096);
        let mut peer = BufReader::new(peer);
        connect(
            &mut state,
            nb_cdp::Cdp::start(channel, &CdpOptions::default()).unwrap(),
        );
        state.control.take(None, None).unwrap();
        let first = tokio::spawn(release(state.clone()));
        let earlier = command(&mut peer).await;
        let second = tokio::spawn(release(state.clone()));
        let later = command(&mut peer).await;
        assert_eq!(state.control.state(), ControlState::Human);
        assert_eq!(value(native(State(state.clone())).await).await["turn"], 1);
        ack(&mut peer, later).await;
        assert_eq!(second.await.unwrap().status(), StatusCode::OK);
        state.control.take(None, None).unwrap();
        ack(&mut peer, earlier).await;
        assert_eq!(first.await.unwrap().status(), StatusCode::CONFLICT);
        let view = value(native(State(state)).await).await;
        assert_eq!(view["turn"], 2);
        assert_eq!(view["control"], "human");
    }

    #[tokio::test]
    async fn only_the_native_control_socket_lists_render_targets() {
        for mcp in [false, true] {
            let scratch = Scratch::new();
            let state = state(&scratch, true, mcp);
            let response = get(&state, Listener::ControlSocket, PATH).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert_eq!(
                value(response).await,
                json!({
                    "control":"agent", "generation":state.generation, "turn":0, "help":null, "mcp_port":mcp.then_some(17365),
                    "tabs":[], "dialog":null
                })
            );
            assert_eq!(
                get(&state, Listener::AgentSocket, PATH).await.status(),
                StatusCode::FORBIDDEN
            );
            assert_eq!(
                get(&state, Listener::Tcp, PATH).await.status(),
                StatusCode::NOT_FOUND
            );
            assert_eq!(
                get(&state, Listener::ControlSocket, "/v1/desktop/frame")
                    .await
                    .status(),
                StatusCode::NOT_FOUND
            );
        }
        let scratch = Scratch::new();
        let external = state(&scratch, false, false);
        assert_eq!(
            get(&external, Listener::ControlSocket, PATH).await.status(),
            StatusCode::NOT_FOUND
        );
    }

    async fn attach(state: &AppState) -> FakeBrowser {
        let (cdp, browser) = FakeBrowser::connect(&CdpOptions::default());
        browser.answer_the_rest(Answer::Result(json!({})));
        browser.respond("Target.setAutoAttach", |request| {
            let events = if request.session_id.is_none() {
                vec![FakeEvent::new(None, "Target.attachedToTarget", json!({
                    "sessionId":"session","waitingForDebugger":false,
                    "targetInfo":{"type":"page","targetId":"real-target","url":"https://example.org/","title":"A\nB"}
                }))]
            } else { Vec::new() };
            (events, Answer::Result(json!({})))
        });
        browser.answer("Page.getFrameTree", Answer::Result(json!({
            "frameTree":{"frame":{"id":"real-target","loaderId":"initial","url":"https://example.org/"}}
        })));
        tokio::time::timeout(std::time::Duration::from_secs(2), state.driver.attach(&cdp))
            .await
            .unwrap()
            .unwrap();
        browser
    }

    const TAKE: &str = "/v1/control/take";
    const RELEASE: &str = "/v1/control/release";
    const INPUT: &str = "/v1/desktop/input";
    const PREVIEW: &str = "/v1/desktop/preview";
    const QUIT: &str = "/v1/desktop/quit";

    async fn shell(state: &AppState, path: &str, generation: &str, turn: u32) -> Response {
        let body = if path == INPUT {
            let doc = state.driver.desktop_document(TabId(1)).unwrap();
            json!({"op":"reload", "tab":"t1", "document":doc})
        } else {
            json!({})
        };
        let request = Request::builder()
            .method(if path == PREVIEW { "GET" } else { "POST" })
            .uri(path)
            .header("x-budeul-generation", generation)
            .header("x-budeul-turn", turn)
            .body(Body::from(body.to_string()))
            .unwrap();
        app(state, Listener::ControlSocket, LIMITS)
            .oneshot(request)
            .await
            .unwrap()
    }

    async fn conflict(response: Response) {
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(value(response).await["error"]["code"], "wrong_state");
    }

    #[tokio::test]
    async fn native_headers_are_a_pair_and_cannot_be_ambiguous() {
        let scratch = Scratch::new();
        let state = state(&scratch, true, false);
        let generation = "x-budeul-generation";
        let turn = "x-budeul-turn";
        let mut headers = HeaderMap::new();
        assert_eq!(expected_turn(&state, &headers).unwrap(), None);
        headers.insert(turn, "0".parse().unwrap());
        assert!(expected_turn(&state, &headers).is_err());
        headers.insert(generation, state.generation.parse().unwrap());
        assert_eq!(expected_turn(&state, &headers).unwrap(), Some(0));
        headers.remove(turn);
        assert!(expected_turn(&state, &headers).is_err());
        for bad in ["", "00", "+0", "1", "0,0", "4294967296"] {
            headers.insert(turn, bad.parse().unwrap());
            assert!(expected_turn(&state, &headers).is_err());
        }
        headers.insert(turn, "0".parse().unwrap());
        headers.append(turn, "0".parse().unwrap());
        assert!(expected_turn(&state, &headers).is_err());
        headers.insert(turn, "0".parse().unwrap());
        headers.append(generation, state.generation.parse().unwrap());
        assert!(expected_turn(&state, &headers).is_err());
        let request = Request::post(TAKE)
            .header(turn, "0")
            .body(Body::empty())
            .unwrap();
        conflict(
            app(&state, Listener::ControlSocket, LIMITS)
                .oneshot(request)
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(state.control.state(), ControlState::Agent);
    }

    #[tokio::test(start_paused = true)]
    async fn native_actions_are_scoped_to_a_workspace_generation_and_turn() {
        let old = Scratch::new();
        let previous = state(&old, true, false).generation;
        let new = Scratch::new();
        let mut state = state(&new, true, false);
        let (cdp, peer) = FakeBrowser::connect(&CdpOptions::default());
        connect(&mut state, cdp);
        let browser = attach(&state).await;
        let generation = state.generation.as_ref();
        assert_ne!(previous.as_ref(), generation);
        for path in [TAKE, PREVIEW, QUIT] {
            conflict(shell(&state, path, &previous, 0).await).await;
        }
        assert_eq!(
            shell(&state, TAKE, generation, 0).await.status(),
            StatusCode::OK
        );
        peer.answer("Budeul.blockInput", Answer::Result(json!({"blocked":1})));
        assert_eq!(
            shell(&state, RELEASE, generation, 1).await.status(),
            StatusCode::OK
        );
        conflict(shell(&state, TAKE, generation, 0).await).await;
        assert_eq!(state.control.state(), ControlState::Agent);
        assert_eq!(
            shell(&state, TAKE, generation, 1).await.status(),
            StatusCode::OK
        );
        for path in [RELEASE, INPUT, QUIT, PREVIEW] {
            conflict(shell(&state, path, generation, 1).await).await;
            conflict(shell(&state, path, &previous, 2).await).await;
        }
        assert_eq!(state.control.state(), ControlState::Human);
        assert_eq!(
            peer.requests().len(),
            1,
            "no stale request blocked the new holder"
        );
        assert!(!browser.requests().iter().any(|r| r.method == "Page.reload"));
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(1),
                state.workspace_quit.notified()
            )
            .await
            .is_err()
        );
        assert_eq!(
            shell(&state, INPUT, generation, 2).await.status(),
            StatusCode::OK
        );
        assert!(browser.requests().iter().any(|r| r.method == "Page.reload"));
        assert_eq!(
            shell(&state, QUIT, generation, 2).await.status(),
            StatusCode::NO_CONTENT
        );
    }

    #[tokio::test(start_paused = true)]
    async fn only_uninterrupted_agent_control_allows_a_preview() {
        let scratch = Scratch::new();
        let state = state(&scratch, true, false);
        let browser = attach(&state).await;
        let capture = "Page.captureScreenshot";
        browser.answer(capture, Answer::Result(json!({"data":"YWJj"})));
        let show = || preview(State(state.clone()), HeaderMap::new());
        assert_eq!(show().await.status(), StatusCode::OK);
        state.control.pause(None).unwrap();
        assert_eq!(show().await.status(), StatusCode::NO_CONTENT);
        state.control.resume(None).unwrap();
        let lock = state.viewport.write().await;
        let queued = show();
        tokio::pin!(queued);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(1), &mut queued)
                .await
                .is_err()
        );
        state.control.pause(None).unwrap();
        state.control.resume(None).unwrap();
        drop(lock);
        assert_eq!(queued.await.status(), StatusCode::NO_CONTENT);
        let control = state.control.clone();
        browser.respond(capture, move |_| {
            control.pause(None).unwrap();
            control.resume(None).unwrap();
            (vec![], Answer::Result(json!({"data":"YWJj"})))
        });
        assert_eq!(show().await.status(), StatusCode::NO_CONTENT);
        let _help = state
            .control
            .ask_for_help(HelpReason::Other, "Check")
            .unwrap();
        assert_eq!(show().await.status(), StatusCode::NO_CONTENT);
        state.control.take(None, None).unwrap();
        assert_eq!(show().await.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            browser
                .requests()
                .iter()
                .filter(|r| r.method == capture)
                .count(),
            2
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_screenshot_never_shows_a_person_who_came_and_left_meanwhile() {
        let scratch = Scratch::new();
        let state = state(&scratch, true, false);
        let browser = attach(&state).await;
        let capture = "Page.captureScreenshot";
        let picture = || Answer::Result(json!({"data":"YWJj"}));
        browser.answer(capture, picture());
        let show = || get(&state, Listener::ControlSocket, "/v1/screenshot");
        assert_eq!(show().await.status(), StatusCode::OK);
        let control = state.control.clone();
        browser.respond(capture, move |_| {
            control.take(None, None).unwrap();
            control.release(Releaser::Scope(None), None).unwrap();
            (vec![], picture())
        });
        let refused = show().await;
        assert_eq!(state.control.state(), ControlState::Agent);
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        assert_eq!(value(refused).await["error"]["code"], "human_in_control");
        // A pause shows nobody's typing.
        let control = state.control.clone();
        browser.respond(capture, move |_| {
            control.pause(None).unwrap();
            control.resume(None).unwrap();
            (vec![], Answer::Result(json!({"data":"YWJj"})))
        });
        assert_eq!(show().await.status(), StatusCode::OK);
    }

    fn open_second_tab(browser: &FakeBrowser) {
        browser.answer_after("Target.createTarget",vec![
            FakeEvent::new(None, "Target.attachedToTarget", json!({
                "sessionId":"next", "waitingForDebugger":true,
                "targetInfo":{"targetId":"new-target","type":"page","url":"about:blank","title":""}
            })),
            FakeEvent::new(Some("next"),"Page.frameNavigated",json!({
                "frame":{"id":"new-target","loaderId":"blank","url":"about:blank"}
            })),
        ],Answer::Result(json!({"targetId":"new-target"})));
    }

    #[tokio::test(start_paused = true)]
    async fn the_native_shell_follows_the_active_tab_and_protects_the_handoff() {
        let scratch = Scratch::new();
        let state = state(&scratch, true, false);
        let browser = attach(&state).await;
        let view = || native(State(state.clone()));
        let doc = state.driver.desktop_document(TabId(1)).unwrap();
        let first = value(view().await).await;
        assert_eq!(
            first["tabs"],
            json!([{
                "id":"t1","document":doc,"target":"real-target","active":true,
                "title":"A B","url":"https://example.org/"
            }])
        );
        assert!(state.driver.desktop_preview_target().is_some());
        let _pending = state
            .control
            .ask_for_help(HelpReason::Other, "Check this page")
            .unwrap();
        let waiting = value(view().await).await;
        assert_eq!(waiting["control"], "help_requested");
        assert_eq!(waiting["help"], "Check this page");
        state.control.take(Some("desktop"), None).unwrap();
        let command = |body: Value| {
            input(
                State(state.clone()),
                HeaderMap::new(),
                body.to_string().into(),
            )
        };
        let refused =
            command(json!({"op":"text","text":"not typed","tab":"t1","document":doc})).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        let outdated = command(json!({"op":"reload","tab":"t1","document":doc+1})).await;
        assert_eq!(outdated.status(), StatusCode::CONFLICT);

        open_second_tab(&browser);
        let reply = command(json!({"op":"new","tab":"t1","document":doc})).await;
        assert_eq!(value(reply).await, json!({"ok":true,"created_tab":"t2"}));
        let next = value(view().await).await;
        assert_eq!(next["control"], "human");
        assert_eq!(next["tabs"][0]["active"], false);
        assert_eq!(next["tabs"][1]["active"], true);
        assert_eq!(next["tabs"][1]["target"], "new-target");
        let new = state.driver.desktop_document(TabId(2)).unwrap();
        assert_eq!(next["tabs"][1]["document"], new);
        let commands = browser.requests();
        let opened = commands
            .iter()
            .find(|r| r.method == "Target.createTarget")
            .unwrap();
        assert_eq!(opened.params["url"], "about:blank");
        assert!(!commands.iter().any(|r| r.method.starts_with("Input.")));
        browser.emit(
            Some("next"),
            "Page.frameNavigated",
            json!({
                "frame":{"id":"new-target","loaderId":"private","url":"https://example.org/form"}
            }),
        );
        browser.emit(
            Some("next"),
            "Page.javascriptDialogOpening",
            json!({"type":"prompt","message":"Name"}),
        );
        let dialog = state.driver.wait_desktop_dialog(TabId(2)).await.unwrap();
        let prompted = value(view().await).await;
        assert_eq!(
            prompted["dialog"],
            json!({"id":dialog.id,"kind":"prompt","message":"Name"})
        );
        browser.answer_after(
            "Page.handleJavaScriptDialog",
            vec![FakeEvent::new(
                Some("next"),
                "Page.javascriptDialogClosed",
                json!({"result":false}),
            )],
            Answer::Result(json!({})),
        );
        let answer = command(json!({"op":"dialog","tab":"t2","document":prompted["tabs"][1]["document"],"id":dialog.id,"accept":false})).await;
        assert_eq!(answer.status(), StatusCode::OK);
        state.control.release(Releaser::Scope(None), None).unwrap();
        assert!(state.driver.desktop_preview_target().is_none());
        assert_eq!(
            preview(State(state.clone()), HeaderMap::new())
                .await
                .status(),
            StatusCode::NO_CONTENT
        );
        assert!(
            !browser
                .requests()
                .iter()
                .any(|r| r.method == "Page.captureScreenshot")
        );
    }
}
