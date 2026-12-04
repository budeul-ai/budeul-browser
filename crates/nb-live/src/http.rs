//! The live routes: the WebSocket, the viewer's state, and the viewer page with its files.
//!
//! Nothing here logs a request's address, query or headers, and nothing logs a token. A browser
//! cannot set headers on a WebSocket other than its subprotocols, so the viewer offers the
//! token as one (`live-token.<token>`) beside `binary`, which is the one the server answers;
//! the token is never in the address, where proxies and servers log it.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use bytes::Bytes;
use nb_api::control::LiveRole;
use nb_api::{ApiError, ErrorCode, ErrorResponse};
use tokio::net::UnixStream;
use tokio::sync::{OwnedSemaphorePermit, watch};
use tokio::time::Instant;

use crate::Live;
use crate::filter::Input;
use crate::gate::LiveStateResponse;
use crate::relay::{End, Viewer, open_display, relay};
use crate::token::{Connected, NotConnected, TokenInfo};
use crate::viewer;

/// How long opening the display may take: the wait for the turn, the connection and Xvnc's
/// half of the handshake.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a close frame gets to go out.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
/// How often a connection whose token expired while it holds control looks whether it still
/// does.
const HOLDING_CHECK: Duration = Duration::from_secs(1);
/// The subprotocol the relay speaks, and the one the server answers.
const BINARY: &str = "binary";
/// The subprotocol that carries the live token: this, then the token's 64 hex digits.
const TOKEN_PROTOCOL: &str = "live-token.";
/// Larger than any message a viewer sends: noVNC flushes at 10 KiB, a pasted text is at most
/// 64 KiB.
const MAX_INCOMING: usize = 128 * 1024;
/// How much of the viewer's socket is read at once.
const READ_BUFFER: usize = 16 * 1024;
/// The WebSocket's own write buffer may grow to this only while writes fail; each message is
/// flushed before the next is read from the display.
const MAX_WRITE_BUFFER: usize = 256 * 1024;

/// The page's policy: its own files only, the state and control calls and the WebSocket to the
/// same origin, images from data URLs (noVNC draws JPEG rectangles and the cursor with them),
/// and no framing.
const PAGE_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
     img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; \
     frame-ancestors 'none'";

pub fn router<S: Clone + Send + Sync + 'static>(live: Arc<Live>) -> Router<S> {
    Router::new()
        .route("/v1/live", get(socket))
        .route("/v1/live/state", get(state))
        .route("/live", get(|| async { Redirect::permanent("live/") }))
        .route("/live/", get(page))
        .route("/live/{*path}", get(file))
        .with_state(live)
}

/// `GET /v1/live`: the RFB WebSocket.
async fn socket(
    State(live): State<Arc<Live>>,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let token = match protocol_token(&headers) {
        Ok(token) => token.or_else(|| bearer(&headers)),
        Err(refused) => return refused,
    };
    let Some(info) = token.and_then(|token| live.tokens.check(token)) else {
        return unauthorized();
    };
    let Ok(upgrade) = upgrade else {
        return refusal(
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidArgument,
            "this address takes a WebSocket that carries RFB in binary messages",
        );
    };
    let watching = match Watching::start(Arc::clone(&live), info) {
        Ok(watching) => watching,
        Err(refused) => return refused,
    };
    let display = match open_display(&live.display, &live.connecting, CONNECT_TIMEOUT).await {
        Ok(display) => display,
        Err(error) => {
            tracing::warn!(%error, "cannot open the display for a live connection");
            return display_unavailable();
        }
    };
    upgrade
        .protocols([BINARY])
        .read_buffer_size(READ_BUFFER)
        .write_buffer_size(0)
        .max_write_buffer_size(MAX_WRITE_BUFFER)
        .max_message_size(MAX_INCOMING)
        .max_frame_size(MAX_INCOMING)
        .on_failed_upgrade(|error| tracing::debug!(%error, "a live WebSocket upgrade failed"))
        .on_upgrade(move |socket| watching.serve(socket, display))
}

/// `GET /v1/live/state`: what the viewer page shows; the live token as a bearer token. It
/// answers after the token expired while a connection of it still holds control.
async fn state(State(live): State<Arc<Live>>, headers: HeaderMap) -> Response {
    let Some(info) = bearer(&headers).and_then(|token| live.tokens.check_connected(token)) else {
        return unauthorized();
    };
    let view = live.gate.view(info.id);
    let mut response = Json(LiveStateResponse {
        label: info.label,
        role: info.role,
        view,
    })
    .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// `GET /live/`: the viewer page. It holds nothing secret; it reads its token from the URL
/// fragment, which the browser never sends.
async fn page() -> Response {
    let mut response = served(viewer::PAGE, "text/html; charset=utf-8");
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(PAGE_POLICY),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    response
}

/// `GET /live/{path}`: the page's script and style and the vendored noVNC. Each has an `ETag`
/// of its content, so a browser asks again every time (`no-cache`) and gets 304 while the file
/// is the same.
async fn file(Path(path): Path<String>, headers: HeaderMap) -> Response {
    let Some(asset) = viewer::find(&path) else {
        return refusal(
            StatusCode::NOT_FOUND,
            ErrorCode::InvalidArgument,
            "the viewer has no such file",
        );
    };
    let tag = viewer::etag(asset);
    let mut response = if unchanged(&headers, tag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        served(asset.bytes, viewer::content_type(asset.path))
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(header::ETAG, HeaderValue::from_static(tag));
    response
}

/// Whether `If-None-Match` names `tag` (or is `*`).
fn unchanged(headers: &HeaderMap, tag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(|named| named.trim().trim_start_matches("W/"))
        .any(|named| named == tag || named == "*")
}

fn served(bytes: &'static [u8], content_type: &'static str) -> Response {
    let mut response = Bytes::from_static(bytes).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// One open live connection: counted for its token, and holding its slots, until it is
/// dropped.
struct Watching {
    live: Arc<Live>,
    info: TokenInfo,
    expires: Instant,
    revoked: watch::Receiver<bool>,
    /// The connection's slot among all, and a `viewer`'s among the viewers'.
    _slots: Vec<OwnedSemaphorePermit>,
    since: Instant,
}

impl Watching {
    /// Takes the connection's slots and counts it for its token, or answers why it may not
    /// open: every slot is taken (503), or the token has as many connections as its role may
    /// (409).
    fn start(live: Arc<Live>, info: TokenInfo) -> Result<Self, Response> {
        let (most, role, pools) = match info.role {
            LiveRole::Controller => (live.limits.per_controller, "controller", 1),
            LiveRole::Viewer => (live.limits.per_viewer, "viewer", 2),
        };
        let mut slots = Vec::with_capacity(pools);
        for pool in [&live.slots, &live.viewer_slots].into_iter().take(pools) {
            let Ok(slot) = Arc::clone(pool).try_acquire_owned() else {
                return Err(full(&live));
            };
            slots.push(slot);
        }
        let Connected {
            first,
            expires,
            revoked,
        } = match live.tokens.connect(info.id, most) {
            Ok(connected) => connected,
            Err(NotConnected::Gone) => return Err(unauthorized()),
            Err(NotConnected::Full(most)) => {
                return Err(refusal(
                    StatusCode::CONFLICT,
                    ErrorCode::WrongState,
                    format!(
                        "this {role} link has {most} live connection{} open already, the most \
                         it may have; close {} first",
                        if most == 1 { "" } else { "s" },
                        if most == 1 { "it" } else { "one" }
                    ),
                ));
            }
        };
        if first {
            live.gate.opened(&info);
        }
        tracing::info!(token = info.id.0, role = ?info.role, "live connection opened");
        // Counted from here on: dropping it uncounts the connection.
        Ok(Self {
            live,
            info,
            expires,
            revoked,
            _slots: slots,
            since: Instant::now(),
        })
    }

    async fn serve(self, socket: WebSocket, mut display: UnixStream) {
        let mut viewer = Socket(socket);
        let input = Admit {
            live: &self.live,
            info: &self.info,
        };
        let limits = self.live.limits;
        let stop = ended(&self.live, &self.info, self.expires, self.revoked.clone());
        let end = relay(
            &mut viewer,
            &mut display,
            &input,
            limits.stall,
            limits.handshake,
            stop,
        )
        .await;
        drop(display);
        viewer.close(&end).await;
        tracing::info!(
            token = self.info.id.0,
            role = ?self.info.role,
            seconds = self.since.elapsed().as_secs(),
            reason = %end,
            "live connection closed"
        );
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        if self.live.tokens.disconnected(self.info.id) {
            self.live.gate.closed(self.info.id);
        }
    }
}

/// Resolves when the connection must end although nothing went wrong: its token was revoked,
/// or it expired and the connection does not hold control. One that holds control lasts until
/// the browser is handed back, by the person or because they sent nothing for too long.
async fn ended(
    live: &Live,
    info: &TokenInfo,
    expires: Instant,
    mut revoked: watch::Receiver<bool>,
) -> End {
    let past_expiry = async {
        tokio::time::sleep_until(expires).await;
        while holds_control(live, info) {
            tokio::time::sleep(HOLDING_CHECK).await;
        }
    };
    tokio::select! {
        () = past_expiry => End::Expired,
        // Also when the token is gone, which it is not while a connection is counted.
        _ = revoked.wait_for(|revoked| *revoked) => End::Revoked,
    }
}

fn holds_control(live: &Live, info: &TokenInfo) -> bool {
    info.role == LiveRole::Controller && live.gate.may_send(info.id)
}

fn full(live: &Live) -> Response {
    refusal(
        StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::Internal,
        format!(
            "{} live connections are open, the most this browser serves; close one and retry",
            live.limits.connections
        ),
    )
}

/// Input passes from a `controller` token while the gate lets it; never from a `viewer` token.
struct Admit<'a> {
    live: &'a Live,
    info: &'a TokenInfo,
}

impl Input for Admit<'_> {
    fn may_send(&self) -> bool {
        holds_control(self.live, self.info)
    }

    fn seen(&self) {
        self.live.gate.input_seen(self.info.id);
    }
}

/// The WebSocket as a [`Viewer`].
struct Socket(WebSocket);

impl Socket {
    /// Sends a close frame that says why, if the viewer takes it in time.
    async fn close(mut self, end: &End) {
        let mut reason = end.to_string();
        // A close frame's reason is at most 123 bytes.
        while reason.len() > 123 {
            reason.pop();
        }
        let frame = CloseFrame {
            code: end.close_code(),
            reason: Utf8Bytes::from(reason),
        };
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, self.0.send(Message::Close(Some(frame)))).await;
    }
}

impl Viewer for Socket {
    async fn recv(&mut self) -> Option<Result<Bytes, End>> {
        loop {
            return match self.0.recv().await? {
                Ok(Message::Binary(data)) => Some(Ok(data)),
                Ok(Message::Text(_)) => Some(Err(End::Text)),
                // Pings are answered by the WebSocket itself.
                Ok(Message::Ping(_) | Message::Pong(_)) => continue,
                Ok(Message::Close(_)) => None,
                Err(error) => Some(Err(End::Viewer(error.to_string()))),
            };
        }
    }

    async fn send(&mut self, data: Bytes) -> Result<(), End> {
        self.0
            .send(Message::Binary(data))
            .await
            .map_err(|error| End::Viewer(error.to_string()))
    }
}

/// The token of `Authorization: Bearer <token>`.
fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let scheme = value.get(..7)?;
    scheme
        .eq_ignore_ascii_case("bearer ")
        .then(|| value[7..].trim())
        .filter(|token| !token.is_empty())
}

/// The token of a `live-token.` subprotocol the client offered, if it offered one. A client
/// that offers it must offer `binary` too, the one the server answers: a browser fails a
/// WebSocket whose answer names none of the subprotocols it offered.
fn protocol_token(headers: &HeaderMap) -> Result<Option<&str>, Response> {
    let mut token = None;
    let mut binary = false;
    let offered = headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim);
    for protocol in offered {
        if protocol == BINARY {
            binary = true;
        } else if let Some(offered) = protocol.strip_prefix(TOKEN_PROTOCOL) {
            token = token.or(Some(offered));
        }
    }
    match token {
        Some(_) if !binary => Err(refusal(
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidArgument,
            "a WebSocket that offers the live token as a subprotocol offers \"binary\" too",
        )),
        token => Ok(token),
    }
}

fn unauthorized() -> Response {
    let mut response = refusal(
        StatusCode::UNAUTHORIZED,
        ErrorCode::Unauthorized,
        "this call needs a live token that is known and has not expired",
    );
    response
        .headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    response
}

fn display_unavailable() -> Response {
    refusal(
        StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::Internal,
        "the display is not available",
    )
}

/// An HTTP error with the body every error of the daemon's API has.
fn refusal(status: StatusCode, code: ErrorCode, message: impl Into<String>) -> Response {
    let body = ErrorResponse::from(ApiError::new(code, message));
    (status, Json(body)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_comes_from_the_bearer_header() {
        let mut headers = HeaderMap::new();
        assert_eq!(bearer(&headers), None);
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("bearer  abc "),
        );
        assert_eq!(bearer(&headers), Some("abc"));
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Basic abc"));
        assert_eq!(bearer(&headers), None);
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer "));
        assert_eq!(bearer(&headers), None);
    }

    fn offered(values: &[&'static str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(
                header::SEC_WEBSOCKET_PROTOCOL,
                HeaderValue::from_static(value),
            );
        }
        headers
    }

    #[test]
    fn the_token_comes_from_a_subprotocol_offered_beside_binary() {
        let token = |values: &[&'static str]| {
            protocol_token(&offered(values))
                .ok()
                .map(|token| token.map(str::to_owned))
        };
        let some = |token: &str| Some(Some(token.to_owned()));
        assert_eq!(token(&[]), Some(None));
        assert_eq!(token(&["binary"]), Some(None));
        assert_eq!(token(&["binary, live-token.abc"]), some("abc"));
        assert_eq!(token(&["live-token.abc ,binary"]), some("abc"));
        assert_eq!(token(&["live-token.abc", "binary"]), some("abc"));
        assert_eq!(token(&["binary,live-token.a,live-token.b"]), some("a"));
        assert_eq!(token(&["binary, xlive-token.abc"]), Some(None));
        let refused = protocol_token(&offered(&["live-token.abc"])).unwrap_err();
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        assert!(protocol_token(&offered(&["base64, live-token.abc"])).is_err());
    }

    #[test]
    fn if_none_match_names_the_tag_or_everything() {
        let with = |value: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static(value));
            headers
        };
        assert!(!unchanged(&HeaderMap::new(), "\"a\""));
        assert!(unchanged(&with("\"a\""), "\"a\""));
        assert!(unchanged(&with("\"b\", W/\"a\""), "\"a\""));
        assert!(unchanged(&with("*"), "\"a\""));
        assert!(!unchanged(&with("\"b\""), "\"a\""));
        assert!(!unchanged(&with("a"), "\"a\""));
    }
}
