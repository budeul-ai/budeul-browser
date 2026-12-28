//! Health, info, the development-only raw CDP call, and the answers to what is not served. The
//! tools are in [`super::tools`] and [`super::help`], the control plane in [`super::control`],
//! [`super::review`] and [`super::trace`].
//!
//! Every HTTP error the daemon makes has the body `{ok: false, error}` (§8.1): unknown paths
//! (404), wrong methods (405) and refused bodies (413, 408) too.

use std::io;
use std::sync::Arc;
use std::time::Instant;

use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use nb_api::info::{
    BrowserInfo, BrowserStatus, BrowserVersion, DaemonInfo, HealthResponse, InfoResponse,
};
use nb_api::{ApiError, ErrorCode, ErrorResponse};
use nb_cdp::SessionId;
use nb_driver::{Driver, Options, Pictures};
use nb_guard::Guard;
use nb_live::{Live, LiveLimits, LiveTokens};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::watch;

use crate::browser::BrowserState;
use crate::calls::Calls;
use crate::config::Config;
use crate::control::Control;
use crate::events::Events;
use crate::input::Inputs;
use crate::rules::Rules;
use crate::trace::Trace;

/// The pictures of the trace: enough to see what the page showed, and a few tens of KiB each.
const TRACE_PICTURES: Pictures = Pictures { quality: 50 };

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    /// Shared by this workspace's routes, renewed on every reopen.
    pub(crate) generation: Arc<str>,
    pub(super) sites: Arc<super::site::Runtime>,
    pub browser: watch::Receiver<BrowserState>,
    pub driver: Driver,
    pub calls: Calls,
    /// Wakes the supervisor for a single workspace.
    pub workspace_quit: Arc<tokio::sync::Notify>,
    // A Chromium screenshot can restore the device metrics it saw at the start
    // of capture. Don't let it undo a newer desktop resize from another pipe.
    pub(super) viewport: Arc<tokio::sync::RwLock<()>>,
    pub started: Instant,
    /// Who has the browser.
    pub control: Control,
    pub events: Events,
    /// The approval guard the driver asks before a step, for preflights and approvals.
    pub guard: Arc<Guard>,
    /// The live view: its tokens are issued here and checked there.
    pub live: Arc<Live>,
    /// `None` when `BUDEUL_BROWSER_TRACE=0`.
    pub trace: Option<Trace>,
    /// The profile's requests for a person, where the daemon has an input area. Set by whoever runs
    /// the profile's workspaces.
    pub input: Option<Inputs>,
}

impl AppState {
    /// Everything the routes share, on a volume whose directories exist: the journal is
    /// opened, the driver gets the control state and the guard as its policy, and the live
    /// view gets the control state as its gate. Needs a Tokio runtime.
    pub fn open(
        config: Arc<Config>,
        browser: watch::Receiver<BrowserState>,
        started: Instant,
    ) -> io::Result<Self> {
        let journal = config.journal_dir();
        let (calls, counters) = Calls::open(&journal).map_err(|error| {
            let shown = journal.display();
            io::Error::new(
                error.kind(),
                format!("cannot open the call journal in {shown}: {error}"),
            )
        })?;
        let events = Events::default();
        let trace = config.trace.then(|| Trace::open(config.trace_dir()));
        let control = Control::new(
            (!config.desktop()).then_some(config.control_idle),
            events.clone(),
            trace.clone(),
        );
        let guard = Arc::new(Guard::new(config.guard.clone()).map_err(io::Error::other)?);
        let rules = Rules::new(control.clone(), Arc::clone(&guard), events.clone());
        let driver = Driver::new(
            Options {
                step_timeout: config.step_timeout,
                batch_timeout: config.batch_timeout(),
                tab_limit: config.tab_limit,
                desktop: config.desktop(),
                native: config.native(),
                allow_loopback: config.allow_loopback,
                intranet: config.policy.intranet.clone(),
                cookie_edits: Arc::clone(&config.cookie_edits),
                downloads_dir: config.downloads_dir(),
                pictures: config.trace.then_some(TRACE_PICTURES),
            },
            Arc::new(rules),
            counters,
        );
        let live = Arc::new(Live::new(
            Arc::new(LiveTokens::new()),
            Arc::new(control.clone()),
            config.vnc_socket(),
            LiveLimits::default(),
        ));
        Ok(Self {
            config,
            generation: nb_api::new_call_id("workspace")
                .map_err(io::Error::other)?
                .as_str()
                .into(),
            browser,
            driver,
            workspace_quit: Arc::default(),
            sites: Arc::default(),
            viewport: Arc::default(),
            calls,
            started,
            control,
            events,
            guard,
            live,
            trace,
            input: None,
        })
    }
}

pub fn router(state: AppState) -> Router {
    let mut router = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/v1/info", get(info))
        .merge(super::tools::routes(
            state.config.policy.site_tools.as_ref(),
        ))
        .merge(super::control::routes())
        .merge(super::review::routes())
        .merge(super::trace::routes());
    if state.config.desktop() {
        router = if state.config.native() {
            router.route("/v1/desktop/native", get(super::desktop::native))
        } else {
            router.route("/v1/desktop/frame", get(super::desktop::frame))
        };
        router = router
            .route("/v1/desktop/preview", get(super::desktop::preview))
            .route("/v1/desktop/input", post(super::desktop::input))
            .route("/v1/desktop/focus", post(desktop_focus))
            .route("/v1/desktop/quit", post(desktop_quit));
    } else if !state.config.multi_server() {
        router = router.merge(super::control::live_token_routes());
    }
    // One place for the whole profile: the app that shows the requests has the control token of
    // the workspace that lives with the server.
    if state.input.is_some() && state.config.initial_workspace().is_default() {
        router = router.merge(super::input::routes());
    }
    if state.config.dev_cdp {
        router = router.route("/v1/dev/cdp", post(dev_cdp));
    }
    router
        .fallback(not_served)
        .method_not_allowed_fallback(wrong_method)
        .with_state(state)
}

async fn desktop_focus(State(app): State<AppState>) -> Response {
    match app.driver.focus().await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => super::control::refused(error),
    }
}

async fn desktop_quit(State(app): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(error) = super::desktop::expected_turn(&app, &headers) {
        return super::control::refused(error);
    }
    app.workspace_quit.notify_one();
    StatusCode::NO_CONTENT.into_response()
}

/// An HTTP error with the body every error of this API has.
pub fn refusal(status: StatusCode, code: ErrorCode, message: impl Into<String>) -> Response {
    let body = ErrorResponse::from(ApiError::new(code, message));
    (status, Json(body)).into_response()
}

async fn not_served(method: Method, uri: Uri) -> Response {
    refusal(
        StatusCode::NOT_FOUND,
        ErrorCode::InvalidArgument,
        format!("there is no call {method} {}", uri.path()),
    )
}

pub(super) async fn wrong_method(method: Method, uri: Uri) -> Response {
    refusal(
        StatusCode::METHOD_NOT_ALLOWED,
        ErrorCode::InvalidArgument,
        format!("{} does not take {method}", uri.path()),
    )
}

async fn healthz(State(app): State<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        ok: true,
        browser: app.browser.borrow().status,
    })
}

/// The readiness probe: 200 only while Chromium is attached and running, 503 while it starts,
/// restarts or stops. `/healthz` stays 200 through all of that, so a browser restart does not
/// get the pod killed.
async fn readyz(State(app): State<AppState>) -> Response {
    let browser = app.browser.borrow().status;
    let ready = browser == BrowserStatus::Running;
    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(HealthResponse { ok: ready, browser })).into_response()
}

async fn info(State(app): State<AppState>) -> Json<InfoResponse> {
    let browser = app.browser.borrow();
    let config = &app.config;
    Json(InfoResponse {
        daemon: DaemonInfo {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            uptime_ms: millis(app.started),
        },
        browser: BrowserInfo {
            status: browser.status,
            version: browser.version.as_deref().map(|version| BrowserVersion {
                product: version.product.clone(),
                protocol_version: version.protocol_version.clone(),
                revision: version.revision.clone(),
                user_agent: version.user_agent.clone(),
                js_version: version.js_version.clone(),
            }),
            pid: browser.pid,
            uptime_ms: browser.ready_at.map(millis),
            restarts: browser.restarts,
        },
        screen: config.screen,
        language: config.language.clone(),
        time_zone: config.time_zone.clone(),
    })
}

/// A CDP command as `POST /v1/dev/cdp` takes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DevCdpRequest {
    method: String,
    #[serde(default = "empty_object")]
    params: Value,
    #[serde(default)]
    session_id: Option<String>,
}

fn empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

/// Sends any command to the browser and returns its `result`. Only served with
/// `BUDEUL_BROWSER_DEV_CDP=1`, for development (`crates/nb-driver/testdata/record.py` records
/// pages through it): it gives the caller the whole browser, profile and cookies included.
async fn dev_cdp(State(app): State<AppState>, Json(request): Json<DevCdpRequest>) -> Response {
    let cdp = app.browser.borrow().cdp.clone();
    let Some(cdp) = cdp else {
        return refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::Internal,
            "the browser is not running",
        );
    };
    let session = request.session_id.as_deref().map(SessionId::new);
    match cdp
        .call_raw(session.as_ref(), &request.method, &request.params)
        .await
    {
        Ok(reply) => (
            [(header::CONTENT_TYPE, "application/json")],
            reply.json().to_vec(),
        )
            .into_response(),
        Err(error) => refusal(
            StatusCode::BAD_GATEWAY,
            ErrorCode::Internal,
            error.to_string(),
        ),
    }
}

fn millis(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;
    use crate::journal::tests::Scratch;

    /// The routes of a daemon whose browser never comes up, and its list of calls.
    fn daemon(volume: &Scratch) -> (Router, Calls) {
        let data = volume.0.to_string_lossy().into_owned();
        let config =
            Config::from_lookup(|name| (name == "BUDEUL_BROWSER_DATA_DIR").then(|| data.clone()))
                .unwrap();
        std::fs::create_dir_all(config.journal_dir()).unwrap();
        let (_, browser) = watch::channel(BrowserState::default());
        let app = AppState::open(Arc::new(config), browser, Instant::now()).unwrap();
        let calls = app.calls.clone();
        (router(app), calls)
    }

    async fn send(router: &Router, method: &str, path: &str, body: &str) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::from(body.to_owned()))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn what_is_not_served_is_an_error_body_with_its_status() {
        let volume = Scratch::new();
        let (router, _) = daemon(&volume);
        for (method, path, status) in [
            ("GET", "/nowhere", StatusCode::NOT_FOUND),
            ("POST", "/v1/tools/navigate", StatusCode::NOT_FOUND),
            ("GET", "/v1/tools/act", StatusCode::METHOD_NOT_ALLOWED),
            ("POST", "/v1/info", StatusCode::METHOD_NOT_ALLOWED),
        ] {
            let (got, body) = send(&router, method, path, "").await;
            assert_eq!(got, status, "{method} {path}");
            assert_eq!(body["ok"], false, "{method} {path}: {body}");
            assert_eq!(body["error"]["code"], "invalid_argument", "{body}");
            assert!(
                body["error"]["message"].as_str().unwrap().contains(path),
                "{body}"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn closing_ends_the_running_and_the_queued_calls_at_once() {
        let volume = Scratch::new();
        let (router, calls) = daemon(&volume);
        let act = |id: &str| {
            json!({"call_id": id, "arguments": {"steps": [{"do": "wait", "ms": 50}]}}).to_string()
        };
        // The first waits for a browser that does not come, the rest for their turn.
        let mut waiting = Vec::new();
        for id in ["q1", "q2", "q3", "q4"] {
            let router = router.clone();
            let body = act(id);
            waiting.push(tokio::spawn(async move {
                send(&router, "POST", "/v1/tools/act", &body).await
            }));
            tokio::task::yield_now().await;
        }
        let reading = {
            let router = router.clone();
            tokio::spawn(async move {
                send(
                    &router,
                    "POST",
                    "/v1/tools/snapshot",
                    r#"{"call_id":"s1","arguments":{}}"#,
                )
                .await
            })
        };
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        assert!(waiting.iter().all(|call| !call.is_finished()));

        let began = tokio::time::Instant::now();
        assert_eq!(calls.close(), 5);
        for call in waiting.into_iter().chain([reading]) {
            let (status, body) = call.await.unwrap();
            assert_eq!(
                (status, body["error"]["code"].as_str()),
                (StatusCode::OK, Some("cancelled"))
            );
        }
        assert_eq!(began.elapsed(), Duration::ZERO);

        // What comes after is not run: a read ends at once, an act is not even journaled.
        let (_, body) = send(
            &router,
            "POST",
            "/v1/tools/snapshot",
            r#"{"call_id":"s2","arguments":{}}"#,
        )
        .await;
        assert_eq!(body["error"]["code"], "cancelled");
        let (_, body) = send(&router, "POST", "/v1/tools/act", &act("late")).await;
        assert!(
            body["text"].as_str().unwrap().contains("stopping"),
            "{body}"
        );
        assert_eq!(began.elapsed(), Duration::ZERO);
    }
}
