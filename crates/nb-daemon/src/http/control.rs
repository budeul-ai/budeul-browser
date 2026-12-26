//! The control plane for people and the server that speaks for them: the state, taking the
//! browser and handing it back, pausing the agent, the event stream and live tokens.
//!
//! Every answer of the four control calls is the new [`StateResponse`]. A transition the
//! state does not allow is 409 with `wrong_state`.

use std::convert::Infallible;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_util::stream;
use nb_api::control::{
    ControlRequest, ControlState, DaemonEvent, LiveRole, LiveTokenId, LiveTokenRequest,
    LiveTokenResponse, MAX_LABEL_CHARS, MAX_NOTE_CHARS, StateResponse, TabSummary,
};
use nb_api::{ApiError, ErrorCode, ErrorResponse};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{Instant, Interval, MissedTickBehavior, interval_at, timeout};

use super::access::LiveCaller;
use super::routes::AppState;
use crate::control::{Control, Link, Releaser, View, wall_ms};
use crate::events;

/// How often an event stream with nothing to say sends a comment, so that the client and
/// whatever stands between know the stream lives.
const HEARTBEAT: Duration = Duration::from_secs(15);
const SUBSCRIBED: &[u8] = b": subscribed\n\n";
const ALIVE: &[u8] = b": alive\n\n";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/state", get(state))
        .route("/v1/control/take", post(take))
        .route("/v1/control/release", post(release))
        .route("/v1/control/pause", post(pause))
        .route("/v1/control/resume", post(resume))
        .route("/v1/events", get(events))
}

pub fn live_token_routes() -> Router<AppState> {
    Router::new()
        .route("/v1/live-tokens", post(live_token))
        .route("/v1/live-tokens/{id}", delete(revoke_live_token))
}

/// The HTTP answer for an error of a call that is not a tool call: the status says what kind
/// it is, the body is the error.
pub fn refused(error: ApiError) -> Response {
    let status = match error.code {
        ErrorCode::InvalidArgument => StatusCode::BAD_REQUEST,
        ErrorCode::Forbidden => StatusCode::FORBIDDEN,
        ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::BrowserRestarted | ErrorCode::Cancelled => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::Timeout => StatusCode::GATEWAY_TIMEOUT,
        ErrorCode::Busy => StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        // The state of the browser or of who has it does not allow the call now.
        _ => StatusCode::CONFLICT,
    };
    (status, Json(ErrorResponse::from(error))).into_response()
}

/// A person can take and return control while the driver is copying the tabs.
fn state_tabs(
    control: &Control,
    read: impl FnOnce() -> Vec<TabSummary>,
) -> (View, Vec<TabSummary>) {
    let before = control.people().takes;
    let human_before = control.state() == ControlState::Human;
    let mut tabs = read();
    let view = control.view();
    if human_before || view.control == ControlState::Human || control.people().takes != before {
        for tab in &mut tabs {
            // A tab without a page title can show the address as its title.
            if tab.title == tab.url {
                crate::trace::strip_url_suffix(&mut tab.title);
            }
            crate::trace::strip_url_suffix(&mut tab.url);
        }
    }
    (view, tabs)
}

fn current(app: &AppState) -> StateResponse {
    let (view, tabs) = state_tabs(&app.control, || app.driver.tabs());
    StateResponse {
        generation: app
            .config
            .policy
            .site_tools
            .as_ref()
            .map(|_| app.generation.to_string()),
        site_tools: app.config.policy.site_tools.clone(),
        available_tools: app.config.available(),
        control: view.control,
        since_ms: view.since_ms,
        holder: view.holder,
        holder_live_token: view.holder_live_token,
        help: view.help,
        browser: app.browser.borrow().status,
        mcp_port: app.config.mcp_port(),
        tabs,
        last_human: view.last_human,
    }
}

async fn state(State(app): State<AppState>) -> Json<StateResponse> {
    Json(current(&app))
}

/// The body of a control call. It may be left out.
fn asked(body: &[u8]) -> Result<ControlRequest, ApiError> {
    if body.trim_ascii().is_empty() {
        return Ok(ControlRequest::default());
    }
    let mut request: ControlRequest = serde_json::from_slice(body)
        .map_err(|error| ApiError::invalid_argument(error.to_string()))?;
    request.by = label(request.by.as_deref(), "by", MAX_LABEL_CHARS)?;
    request.note = label(request.note.as_deref(), "note", MAX_NOTE_CHARS)?;
    Ok(request)
}

/// A label or a note as it is kept: trimmed, and `None` when nothing is left.
pub(super) fn label(
    text: Option<&str>,
    what: &str,
    most: usize,
) -> Result<Option<String>, ApiError> {
    let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    if text.chars().count() > most {
        return Err(ApiError::invalid_argument(format!(
            "{what} is at most {most} characters"
        )));
    }
    Ok(Some(text.to_owned()))
}

fn done(app: &AppState, changed: Result<(), ApiError>) -> Response {
    match changed {
        Ok(()) => Json(current(app)).into_response(),
        Err(error) => refused(error),
    }
}

/// `POST /v1/control/take`. With a `controller` live token the person is the token's label and
/// the token's connections get input; the control scope names both in the body.
async fn take(
    State(app): State<AppState>,
    person: Option<Extension<LiveCaller>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if app.config.policy.public_search {
        return refused(ApiError::new(
            ErrorCode::Forbidden,
            "public profiles do not allow direct input",
        ));
    }
    let expected = match super::desktop::expected_turn(&app, &headers) {
        Ok(turn) => turn,
        Err(error) => return refused(error),
    };
    let request = match asked(&body) {
        Ok(request) => request,
        Err(error) => return refused(error),
    };
    let taken = match person {
        Some(Extension(LiveCaller(token))) => {
            let link = Link {
                token: token.id,
                expires_at_ms: token.expires_at_ms,
            };
            app.control.take(Some(&token.label), Some(link))
        }
        None => holder(&app, request.live_token).and_then(|link| {
            app.control
                .take_checked(request.by.as_deref(), link, expected)
        }),
    };
    done(&app, taken)
}

/// The live token the control scope names in a `take` must be one whose connections can
/// type: a `controller` token this daemon holds now. Anything else would leave the state
/// `human` under an id nobody answers to, while the caller believes somebody can type.
fn holder(app: &AppState, named: Option<LiveTokenId>) -> Result<Option<Link>, ApiError> {
    let Some(id) = named else {
        return Ok(None);
    };
    match app.live.tokens().info(id) {
        Some(token) if token.role == LiveRole::Controller => Ok(Some(Link {
            token: id,
            expires_at_ms: token.expires_at_ms,
        })),
        Some(_) => Err(ApiError::invalid_argument(format!(
            "live_token {} is a viewer's token, and a viewer only watches; name a controller's \
             token, or leave live_token out to take the browser with nobody typing",
            id.0
        ))),
        None => Err(ApiError::invalid_argument(format!(
            "live_token {} is no live token this browser holds: it was never made here, has \
             expired or was revoked; make one with POST /v1/live-tokens, or leave live_token \
             out",
            id.0
        ))),
    }
}

/// `POST /v1/control/release`. A live token hands back only what it holds.
async fn release(
    State(app): State<AppState>,
    person: Option<Extension<LiveCaller>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let expected = match super::desktop::expected_turn(&app, &headers) {
        Ok(turn) => turn,
        Err(error) => return refused(error),
    };
    let request = match asked(&body) {
        Ok(request) => request,
        Err(error) => return refused(error),
    };
    let who = match &person {
        Some(Extension(LiveCaller(token))) => Releaser::Token(token.id),
        None => Releaser::Scope(request.by.as_deref()),
    };
    let note = request.note.as_deref();
    if !app.config.native() {
        return done(&app, app.control.release(who, note));
    }
    let turn = match block_native_input(&app, expected).await {
        Ok(turn) => turn,
        Err(error) => return refused(error),
    };
    done(&app, app.control.release_checked(who, note, Some(turn)))
}

#[derive(Serialize)]
struct BlockInput {
    turn: u32,
}

#[derive(Deserialize)]
struct Blocked {
    blocked: u32,
}

impl nb_cdp::Command for BlockInput {
    const METHOD: &'static str = "Budeul.blockInput";
    type Response = Blocked;
}

/// The app accepts actual OS input without passing it through the daemon.
/// Resume the agent only after the app has shielded this turn's view, even
/// when the hand-back was requested from the CLI.
async fn block_native_input(app: &AppState, expected: Option<u32>) -> Result<u32, ApiError> {
    let turn = app.control.human_turn(expected)?;
    let cdp = app.browser.borrow().cdp.clone().ok_or_else(|| {
        ApiError::new(
            ErrorCode::BrowserRestarted,
            "the desktop app is not connected. Retry the handoff",
        )
    })?;
    let command = BlockInput { turn };
    match timeout(Duration::from_secs(3), cdp.call(None, &command)).await {
        Ok(Ok(reply)) if reply.blocked == turn => Ok(turn),
        Err(_) => Err(ApiError::new(
            ErrorCode::Timeout,
            "the desktop app did not confirm the input block in time. Retry the handoff",
        )),
        _ => Err(ApiError::new(
            ErrorCode::WrongState,
            "the desktop app did not confirm the input block. Retry the handoff",
        )),
    }
}

async fn pause(State(app): State<AppState>, body: Bytes) -> Response {
    match asked(&body) {
        Ok(request) => done(&app, app.control.pause(request.by.as_deref())),
        Err(error) => refused(error),
    }
}

async fn resume(State(app): State<AppState>, body: Bytes) -> Response {
    match asked(&body) {
        Ok(request) => done(&app, app.control.resume(request.by.as_deref())),
        Err(error) => refused(error),
    }
}

/// `POST /v1/live-tokens`: a short-lived token for one person's live view.
async fn live_token(State(app): State<AppState>, body: Bytes) -> Response {
    let request: LiveTokenRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(error) => return refused(ApiError::invalid_argument(error.to_string())),
    };
    let label = match label(Some(&request.label), "label", MAX_LABEL_CHARS) {
        Ok(Some(label)) => label,
        Ok(None) => return refused(ApiError::invalid_argument("label names the person")),
        Err(error) => return refused(error),
    };
    let most = nb_live::MAX_TTL.as_secs();
    let ttl = match request.ttl_s.map(u64::from) {
        None => nb_live::DEFAULT_TTL,
        Some(seconds) if (1..=most).contains(&seconds) => Duration::from_secs(seconds),
        Some(_) => {
            return refused(ApiError::invalid_argument(format!(
                "ttl_s is from 1 to {most}"
            )));
        }
    };
    match app.live.tokens().issue(request.role, &label, ttl) {
        Ok(issued) => Json(LiveTokenResponse {
            token: issued.secret.expose().to_owned(),
            id: issued.info.id,
            role: issued.info.role,
            label: issued.info.label,
            expires_at_ms: issued.info.expires_at_ms,
        })
        .into_response(),
        Err(error) => refused(ApiError::new(ErrorCode::Internal, error.to_string())),
    }
}

/// `DELETE /v1/live-tokens/{id}`: the token opens nothing from now on and its connections
/// close. If its person has the browser, it goes back to the agent in the same call: nobody
/// can type or hand back with that link any more. The answer is the state after it.
async fn revoke_live_token(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    let Ok(id) = id.parse::<u64>() else {
        return refused(ApiError::invalid_argument(
            "the id of a live token is the number POST /v1/live-tokens answered",
        ));
    };
    let id = LiveTokenId(id);
    if !app.live.tokens().revoke(id) {
        return super::routes::refusal(
            StatusCode::NOT_FOUND,
            ErrorCode::InvalidArgument,
            format!(
                "no live token {} is held: it was never made here, has expired or was \
                 revoked before",
                id.0
            ),
        );
    }
    app.control.revoked(id);
    Json(current(&app)).into_response()
}

/// `GET /v1/events`: what happens from now on, as server-sent events. The stream begins with
/// a comment, so that a client knows it is subscribed before it sets anything off, and ends
/// when the daemon stops or when it is the oldest of too many.
async fn events(State(app): State<AppState>) -> Response {
    let mut alive = interval_at(Instant::now() + HEARTBEAT, HEARTBEAT);
    alive.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let feed = Feed {
        stream: app.events.stream(),
        begun: false,
        alive,
    };
    let body = Body::from_stream(stream::unfold(feed, Feed::next));
    let headers = [
        (header::CONTENT_TYPE, "text/event-stream"),
        (header::CACHE_CONTROL, "no-store"),
    ];
    (headers, body).into_response()
}

/// One subscriber. It keeps nothing but its place in the bus: a client that does not read
/// holds up only itself, and is told what it missed when it reads again.
struct Feed {
    stream: events::Stream,
    begun: bool,
    alive: Interval,
}

impl Feed {
    async fn next(mut self) -> Option<(Result<Bytes, Infallible>, Self)> {
        if !self.begun {
            self.begun = true;
            return Some((Ok(Bytes::from_static(SUBSCRIBED)), self));
        }
        let chunk = tokio::select! {
            () = self.stream.closed.notified() => return None,
            event = self.stream.events.recv() => match event {
                Ok(event) => written(&event),
                Err(RecvError::Lagged(missed)) => written(&DaemonEvent::Lagged {
                    missed,
                    at_ms: wall_ms(),
                }),
                Err(RecvError::Closed) => return None,
            },
            _ = self.alive.tick() => Bytes::from_static(ALIVE),
        };
        Some((Ok(chunk), self))
    }
}

/// One event as the stream carries it: its name, then its JSON on one line.
fn written(event: &DaemonEvent) -> Bytes {
    let mut out = Vec::with_capacity(256);
    out.extend_from_slice(b"event: ");
    out.extend_from_slice(event.name().as_bytes());
    out.extend_from_slice(b"\ndata: ");
    if let Err(error) = serde_json::to_writer(&mut out, event) {
        tracing::error!(%error, "an event cannot be written as JSON");
        return Bytes::from_static(ALIVE);
    }
    out.extend_from_slice(b"\n\n");
    Bytes::from(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nb_api::TabId;

    #[test]
    fn handoff_during_tab_read_returns_the_latest_holder_and_history() {
        let control = Control::new(None, events::Events::default(), None);
        let tabs = || {
            vec![TabSummary {
                id: TabId(1),
                url: "https://example.org/report?view=full".into(),
                title: "Report".into(),
                active: true,
            }]
        };
        let (taken, first) = state_tabs(&control, || {
            control.take(Some("reviewer"), None).unwrap();
            tabs()
        });
        assert_eq!(taken.control, ControlState::Human);
        assert_eq!(taken.holder.as_deref(), Some("reviewer"));
        assert_eq!(first[0].url, "https://example.org/report");
        let (released, second) = state_tabs(&control, || {
            control.release(Releaser::Scope(None), None).unwrap();
            tabs()
        });
        assert_eq!(released.control, ControlState::Agent);
        assert_eq!(released.holder, None);
        assert_eq!(released.last_human.unwrap().by.as_deref(), Some("reviewer"));
        assert_eq!(second, first);
        assert_eq!(state_tabs(&control, tabs).1, tabs());
    }

    #[test]
    fn state_masks_all_tab_urls_during_handoff_and_recovers_after_release() {
        let control = Control::new(None, events::Events::default(), None);
        let tabs = || {
            vec![
                TabSummary {
                    id: TabId(1),
                    url: "https://a.example/return?x=test#rest".into(),
                    title: "A".into(),
                    active: true,
                },
                TabSummary {
                    id: TabId(2),
                    url: "https://b.example/한글#other?code=test".into(),
                    title: "https://b.example/한글#other?code=test".into(),
                    active: false,
                },
            ]
        };
        assert_eq!(state_tabs(&control, tabs).1, tabs());
        control.take(None, None).unwrap();
        let (view, masked) = state_tabs(&control, tabs);
        assert_eq!(view.control, ControlState::Human);
        assert_eq!(masked[0].url, "https://a.example/return");
        assert_eq!(masked[1].url, "https://b.example/한글");
        assert_eq!(masked[0].title, "A");
        assert_eq!(masked[1].title, masked[1].url);
        control.release(Releaser::Scope(None), None).unwrap();
        assert_eq!(state_tabs(&control, tabs).1, tabs());
        let (_, interrupted) = state_tabs(&control, || {
            control.take(None, None).unwrap();
            let result = tabs();
            control.release(Releaser::Scope(None), None).unwrap();
            result
        });
        assert_eq!(interrupted, masked);
        assert_eq!(state_tabs(&control, tabs).1, tabs());
    }
}
