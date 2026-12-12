//! Who may call what.
//!
//! Each listener has a scope of its own: the agent socket gives the agent scope, the control
//! socket the control scope, and on TCP the bearer token decides. The agent scope may call the
//! five tools (`/v1/tools/*` and, on TCP, `/mcp`) and nothing else; the control scope may call everything.
//! `/healthz` and `/readyz` need nothing. Desktop TCP registers only `/mcp`,
//! with a dedicated agent token and no control token or probe routes.
//!
//! A person who watches through the live view has a live token and no other. A `controller`
//! live token stands for the control scope in two calls only, taking the browser and handing
//! it back, and never on the agent socket; the handler is told whose token it was
//! ([`LiveCaller`]). Taking needs a token that has not expired; handing back also takes one
//! that expired while its live connection holds the browser (`nb_live::LiveTokens::
//! check_connected`). The live view's own routes are not behind this check: they are served
//! beside it and check live tokens themselves (`nb-live`).
//!
//! On TCP the agent scope has [`AGENT_CALLS`] calls in flight at most; one more is refused at
//! once with 503, so that the agent's calls, however long they wait, never take every
//! connection of the listener: a person's take, the live view and the health checks always
//! find one. The agent's own socket has no such limit; it serves nobody else.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use hyper::body::{Frame, SizeHint};
use nb_api::ErrorCode;
use nb_api::control::LiveRole;
use nb_live::{LiveTokens, TokenInfo};
use subtle::ConstantTimeEq;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::routes::refusal;
use crate::config::Tokens;

/// The probes: Kubernetes calls them without a token.
const PUBLIC_PATHS: [&str; 2] = ["/healthz", "/readyz"];
const AGENT_PATHS: &str = "/v1/tools/";
const TAKE: &str = "/v1/control/take";
const RELEASE: &str = "/v1/control/release";
/// Calls of the agent scope in flight at once on TCP: far more than one agent makes (its
/// tools run one at a time), and a quarter of the listener's connections
/// (`serve::LIMITS`).
pub const AGENT_CALLS: usize = 16;

/// The person whose live token a call came with, for the handler.
#[derive(Debug, Clone)]
pub struct LiveCaller(pub TokenInfo);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listener {
    Tcp,
    AgentSocket,
    ControlSocket,
}

/// What a caller may do. The control scope includes the agent scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    Agent,
    Control,
}

/// The access rule of one listener.
#[derive(Clone)]
pub struct Access {
    listener: Listener,
    tokens: Arc<Tokens>,
    live: Arc<LiveTokens>,
    /// The agent scope's calls in flight on TCP.
    agent_calls: Arc<Semaphore>,
}

/// Who a call that may be made comes from.
#[derive(Debug, PartialEq, Eq)]
enum Caller {
    /// A probe, a listener's own scope, or the control token.
    Other,
    /// The agent token on TCP.
    AgentOnTcp,
    /// A person with a `controller` live token.
    Person(TokenInfo),
}

#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    /// TCP without a token, or with one that matches neither.
    Unauthorized,
    /// The scope is known but too small for the path.
    Forbidden(Scope),
    /// A live token that may only watch.
    Viewer,
}

impl Access {
    pub fn new(listener: Listener, tokens: Arc<Tokens>, live: Arc<LiveTokens>) -> Self {
        Self {
            listener,
            tokens,
            live,
            agent_calls: Arc::new(Semaphore::new(AGENT_CALLS)),
        }
    }

    /// Whether the call may be made, and who it came from.
    fn check(&self, path: &str, headers: &HeaderMap) -> Result<Caller, Refusal> {
        if PUBLIC_PATHS.contains(&path) {
            return Ok(Caller::Other);
        }
        let presented = headers.get(header::AUTHORIZATION).and_then(bearer);
        let person = || {
            let token = presented.and_then(|token| std::str::from_utf8(token).ok())?;
            match path {
                TAKE => self.live.check(token),
                RELEASE => self.live.check_connected(token),
                _ => None,
            }
        };
        let scope = match self.listener {
            Listener::AgentSocket => Scope::Agent,
            // The socket is the control scope by itself; a live token on it says which
            // person calls.
            Listener::ControlSocket => match person() {
                Some(person) => return may_take(person),
                None => Scope::Control,
            },
            Listener::Tcp => match presented.and_then(|token| self.scope_of(token)) {
                Some(scope) => scope,
                None => return may_take(person().ok_or(Refusal::Unauthorized)?),
            },
        };
        let needed = if path.starts_with(AGENT_PATHS)
            || (path == "/mcp" && self.listener == Listener::Tcp)
        {
            Scope::Agent
        } else {
            Scope::Control
        };
        if scope < needed {
            Err(Refusal::Forbidden(scope))
        } else if self.listener == Listener::Tcp && scope == Scope::Agent {
            Ok(Caller::AgentOnTcp)
        } else {
            Ok(Caller::Other)
        }
    }

    /// The scope a presented token grants. Compared in constant time.
    fn scope_of(&self, presented: &[u8]) -> Option<Scope> {
        let matches = |secret: Option<&crate::config::Secret>| {
            secret.is_some_and(|secret| bool::from(secret.bytes().ct_eq(presented)))
        };
        if matches(self.tokens.control.as_ref()) {
            Some(Scope::Control)
        } else if matches(self.tokens.agent.as_ref()) {
            Some(Scope::Agent)
        } else {
            None
        }
    }
}

/// Only a `controller` takes the browser and hands it back.
fn may_take(person: TokenInfo) -> Result<Caller, Refusal> {
    match person.role {
        LiveRole::Controller => Ok(Caller::Person(person)),
        LiveRole::Viewer => Err(Refusal::Viewer),
    }
}

/// The token of `Authorization: Bearer <token>`.
fn bearer(value: &HeaderValue) -> Option<&[u8]> {
    let value = value.as_bytes();
    let scheme = value.get(..7)?;
    scheme
        .eq_ignore_ascii_case(b"bearer ")
        .then(|| value[7..].trim_ascii())
        .filter(|token| !token.is_empty())
}

pub async fn authorize(State(access): State<Access>, mut request: Request, next: Next) -> Response {
    if request.uri().path() == "/mcp" && request.headers().contains_key(header::ORIGIN) {
        return refusal(
            StatusCode::FORBIDDEN,
            ErrorCode::Forbidden,
            "browser origins are not allowed on the agent MCP endpoint",
        );
    }
    match access.check(request.uri().path(), request.headers()) {
        Ok(Caller::Other) => next.run(request).await,
        Ok(Caller::Person(person)) => {
            request.extensions_mut().insert(LiveCaller(person));
            next.run(request).await
        }
        Ok(Caller::AgentOnTcp) => match Arc::clone(&access.agent_calls).try_acquire_owned() {
            Ok(permit) => next.run(request).await.map(|body| {
                Body::new(Holding {
                    body,
                    _permit: permit,
                })
            }),
            Err(_) => busy(),
        },
        Err(Refusal::Unauthorized) => {
            let mut refused = refusal(
                StatusCode::UNAUTHORIZED,
                ErrorCode::Unauthorized,
                if request.uri().path() == "/mcp" && access.tokens.control.is_none() {
                    "this call needs the agent token"
                } else {
                    "this call needs the agent or the control token"
                },
            );
            refused
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
            refused
        }
        Err(Refusal::Forbidden(_)) => refusal(
            StatusCode::FORBIDDEN,
            ErrorCode::Forbidden,
            "the agent scope may only call the browser tools",
        ),
        Err(Refusal::Viewer) => refusal(
            StatusCode::FORBIDDEN,
            ErrorCode::Forbidden,
            "a viewer's live token only watches; taking the browser needs a controller's",
        ),
    }
}

/// The answer to an agent call beyond [`AGENT_CALLS`].
fn busy() -> Response {
    let mut refused = refusal(
        StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::Busy,
        format!(
            "the agent has {AGENT_CALLS} calls in flight on TCP, the most this browser takes at \
             once; this one was not run; send it again when one has ended"
        ),
    );
    refused
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
    refused
}

/// A response's body that holds an agent call's place until the last of it is handed to the
/// connection or it is dropped.
struct Holding {
    body: Body,
    _permit: OwnedSemaphorePermit,
}

impl hyper::body::Body for Holding {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        Pin::new(&mut self.body).poll_frame(context)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::body::Body;
    use axum::middleware::from_fn_with_state;
    use axum::routing::{get, post};
    use nb_api::ErrorResponse;
    use tower::ServiceExt;

    use super::*;
    use crate::config::Secret;

    const AGENT: &str = "agent-token-0123456789abcdef0123456789";
    const CONTROL: &str = "control-token-0123456789abcdef01234567";

    fn tokens() -> Arc<Tokens> {
        Arc::new(Tokens {
            agent: Some(Secret::new(AGENT)),
            control: Some(Secret::new(CONTROL)),
        })
    }

    fn access(listener: Listener) -> Access {
        Access::new(listener, tokens(), Arc::default())
    }

    fn headers(authorization: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        if let Some(value) = authorization {
            headers.insert(header::AUTHORIZATION, HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    #[test]
    fn sockets_grant_their_own_scope() {
        let agent = access(Listener::AgentSocket);
        let control = access(Listener::ControlSocket);
        let none = headers(None);
        assert_eq!(agent.check("/v1/tools/act", &none), Ok(Caller::Other));
        assert_eq!(
            agent.check("/v1/info", &none),
            Err(Refusal::Forbidden(Scope::Agent))
        );
        assert_eq!(
            agent.check("/v1/control/take", &none),
            Err(Refusal::Forbidden(Scope::Agent))
        );
        assert_eq!(
            agent.check("/v1/toolsX", &none),
            Err(Refusal::Forbidden(Scope::Agent))
        );
        assert_eq!(agent.check("/healthz", &none), Ok(Caller::Other));
        for path in [
            "/v1/tools/act",
            "/v1/info",
            "/v1/approvals",
            "/v1/live",
            "/healthz",
        ] {
            assert_eq!(control.check(path, &none), Ok(Caller::Other), "{path}");
        }
    }

    #[test]
    fn tcp_needs_a_token_and_the_token_decides() {
        let tcp = access(Listener::Tcp);
        let agent = headers(Some(&format!("Bearer {AGENT}")));
        let control = headers(Some(&format!("bearer {CONTROL}")));
        assert_eq!(tcp.check("/healthz", &headers(None)), Ok(Caller::Other));
        assert_eq!(
            tcp.check("/v1/tools/snapshot", &headers(None)),
            Err(Refusal::Unauthorized)
        );
        assert_eq!(
            tcp.check("/v1/tools/snapshot", &agent),
            Ok(Caller::AgentOnTcp)
        );
        assert_eq!(
            tcp.check("/v1/info", &agent),
            Err(Refusal::Forbidden(Scope::Agent))
        );
        assert_eq!(tcp.check("/v1/info", &control), Ok(Caller::Other));
        assert_eq!(tcp.check("/v1/tools/act", &control), Ok(Caller::Other));
        for wrong in [
            format!("Bearer {AGENT}x"),
            format!("Bearer {}", &CONTROL[1..]),
            format!("Basic {CONTROL}"),
            CONTROL.to_owned(),
            "Bearer ".to_owned(),
        ] {
            assert_eq!(
                tcp.check("/v1/info", &headers(Some(&wrong))),
                Err(Refusal::Unauthorized),
                "{wrong}"
            );
        }
    }

    #[test]
    fn a_controller_live_token_takes_and_hands_back_and_does_nothing_else() {
        let live = Arc::new(LiveTokens::new());
        let minute = std::time::Duration::from_secs(60);
        let controller = live.issue(LiveRole::Controller, "김철수", minute).unwrap();
        let viewer = live.issue(LiveRole::Viewer, "이영희", minute).unwrap();
        let bearer =
            |issued: &nb_live::Issued| headers(Some(&format!("Bearer {}", issued.secret.expose())));
        let on = |listener| Access::new(listener, tokens(), Arc::clone(&live));
        for listener in [Listener::Tcp, Listener::ControlSocket] {
            let access = on(listener);
            for path in [TAKE, RELEASE] {
                assert_eq!(
                    access.check(path, &bearer(&controller)),
                    Ok(Caller::Person(controller.info.clone())),
                    "{listener:?} {path}"
                );
                assert_eq!(access.check(path, &bearer(&viewer)), Err(Refusal::Viewer));
            }
        }
        let tcp = on(Listener::Tcp);
        for path in [
            "/v1/control/pause",
            "/v1/control/resume",
            "/v1/control/take/",
            "/v1/state",
            "/v1/events",
            "/v1/live-tokens",
            "/v1/approvals",
            "/v1/screenshot",
            "/v1/tools/act",
        ] {
            assert_eq!(
                tcp.check(path, &bearer(&controller)),
                Err(Refusal::Unauthorized),
                "{path}"
            );
        }
        // Never on the agent's socket, whatever the token.
        assert_eq!(
            on(Listener::AgentSocket).check("/v1/control/take", &bearer(&controller)),
            Err(Refusal::Forbidden(Scope::Agent))
        );
        // The control scope names nobody by itself.
        let control = headers(Some(&format!("Bearer {CONTROL}")));
        assert_eq!(tcp.check("/v1/control/take", &control), Ok(Caller::Other));
        assert_eq!(
            on(Listener::ControlSocket).check("/v1/control/take", &headers(None)),
            Ok(Caller::Other)
        );
    }

    #[test]
    fn tcp_without_tokens_serves_only_the_health_check() {
        let tcp = Access::new(Listener::Tcp, Arc::new(Tokens::default()), Arc::default());
        assert_eq!(tcp.check("/healthz", &headers(None)), Ok(Caller::Other));
        assert_eq!(
            tcp.check("/v1/tools/act", &headers(Some("Bearer "))),
            Err(Refusal::Unauthorized)
        );
        assert_eq!(
            tcp.check("/v1/tools/act", &headers(Some(&format!("Bearer {AGENT}")))),
            Err(Refusal::Unauthorized)
        );
    }

    async fn status(
        listener: Listener,
        method: &str,
        path: &str,
        token: Option<&str>,
    ) -> (StatusCode, String) {
        let app = Router::new()
            .route("/healthz", get(|| async { "healthy" }))
            .route("/v1/info", get(|| async { "info" }))
            .route("/v1/tools/{tool}", post(|| async { "tool" }))
            .layer(from_fn_with_state(access(listener), authorize));
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let response = app
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 1 << 16)
            .await
            .unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    /// The agent's calls on TCP wait as long as they like, but only so many at once: one more
    /// is refused at once and says so, while the control scope and the probes are served.
    #[tokio::test]
    async fn on_tcp_the_agent_has_a_limit_of_its_own_and_the_others_room() {
        let turns = Arc::new(Semaphore::new(0));
        let waiting = Arc::clone(&turns);
        let app = Router::new()
            .route("/healthz", get(|| async { "healthy" }))
            .route("/v1/info", get(|| async { "info" }))
            .route(
                "/v1/tools/{tool}",
                post(move || {
                    let waiting = Arc::clone(&waiting);
                    async move {
                        let _turn = waiting.acquire().await;
                        "tool"
                    }
                }),
            )
            .layer(from_fn_with_state(access(Listener::Tcp), authorize));
        let call = |method: &'static str, path: &'static str, token: Option<&'static str>| {
            let app = app.clone();
            async move {
                let mut request = Request::builder().method(method).uri(path);
                if let Some(token) = token {
                    request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
                }
                let response = app
                    .oneshot(request.body(Body::empty()).unwrap())
                    .await
                    .unwrap();
                let (parts, body) = response.into_parts();
                let body = axum::body::to_bytes(body, 1 << 16).await.unwrap();
                (parts.status, parts.headers, body)
            }
        };
        let running: Vec<_> = (0..AGENT_CALLS)
            .map(|_| tokio::spawn(call("POST", "/v1/tools/act", Some(AGENT))))
            .collect();
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
        let soon = std::time::Duration::from_secs(1);
        let (status, headers, body) =
            tokio::time::timeout(soon, call("POST", "/v1/tools/act", Some(AGENT)))
                .await
                .expect("refused at once");
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(headers[header::RETRY_AFTER], "1");
        let refused: ErrorResponse = serde_json::from_slice(&body).unwrap();
        assert_eq!(refused.error.code, ErrorCode::Busy);
        assert!(refused.error.message.contains("was not run"), "{refused:?}");
        for (path, token) in [("/v1/info", Some(CONTROL)), ("/healthz", None)] {
            let (status, _, _) = tokio::time::timeout(soon, call("GET", path, token))
                .await
                .expect("answered at once");
            assert_eq!(status, StatusCode::OK, "{path}");
        }
        // A call that ends gives its place back.
        turns.add_permits(1);
        let mut ended = false;
        for _ in 0..100 {
            if running.iter().any(tokio::task::JoinHandle::is_finished) {
                ended = true;
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(ended);
        let next = tokio::spawn(call("POST", "/v1/tools/act", Some(AGENT)));
        turns.add_permits(AGENT_CALLS);
        for call in running.into_iter().chain([next]) {
            assert_eq!(call.await.unwrap().0, StatusCode::OK);
        }
    }

    #[tokio::test]
    async fn the_middleware_answers_refusals_with_an_error_body() {
        assert_eq!(
            status(Listener::Tcp, "GET", "/healthz", None).await,
            (StatusCode::OK, "healthy".to_owned())
        );
        let (code, body) = status(Listener::Tcp, "GET", "/v1/info", None).await;
        assert_eq!(code, StatusCode::UNAUTHORIZED);
        let body: ErrorResponse = serde_json::from_str(&body).unwrap();
        assert_eq!(body.error.code, ErrorCode::Unauthorized);
        let (code, body) = status(Listener::AgentSocket, "GET", "/v1/info", None).await;
        assert_eq!(code, StatusCode::FORBIDDEN);
        assert!(body.contains("\"forbidden\""));
        assert_eq!(
            status(Listener::AgentSocket, "POST", "/v1/tools/act", None)
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            status(Listener::Tcp, "GET", "/v1/info", Some(CONTROL))
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            status(Listener::Tcp, "POST", "/v1/tools/find", Some(AGENT))
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            status(Listener::ControlSocket, "GET", "/v1/info", None)
                .await
                .0,
            StatusCode::OK
        );
    }
}
