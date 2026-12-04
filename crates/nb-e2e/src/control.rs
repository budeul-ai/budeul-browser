//! The control plane with the control token: state, take and release, live tokens, approvals,
//! preflight, traces and screenshots. Tokens stay in memory; nothing here prints one.

use std::time::{Duration, Instant};

use nb_api::control::{
    ApprovalResponse, ControlState, LiveRole, LiveTokenResponse, PreflightResponse, StateResponse,
    TraceRecord, WaitingApprovals,
};
use nb_api::{ApprovalId, CallId, ErrorCode, ErrorResponse};
use nb_cli::client::{Answer, Endpoint, Token};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::env::env;

/// A refusal as the daemon sent it: the HTTP status and its error.
#[derive(Debug)]
pub struct Refusal {
    pub status: u16,
    pub code: ErrorCode,
    pub message: String,
}

/// Reads an answer as `T` when it is 200, as the daemon's error otherwise; fails the test on
/// anything else.
pub fn read<T: DeserializeOwned>(what: &str, answer: &Answer) -> Result<T, Refusal> {
    let body = String::from_utf8_lossy(&answer.body);
    if answer.status == 200 {
        return Ok(serde_json::from_slice(&answer.body)
            .unwrap_or_else(|error| panic!("{what}: not the nb-api type ({error}): {body}")));
    }
    let error: ErrorResponse = serde_json::from_slice(&answer.body).unwrap_or_else(|error| {
        panic!(
            "{what}: HTTP {} without the daemon's error body ({error}): {body}",
            answer.status
        )
    });
    Err(Refusal {
        status: answer.status.as_u16(),
        code: error.error.code,
        message: error.error.message,
    })
}

async fn get(endpoint: &Endpoint, path: &str) -> Answer {
    endpoint
        .get(path)
        .await
        .unwrap_or_else(|error| panic!("GET {path}: {error}"))
}

async fn post(endpoint: &Endpoint, path: &str, body: &Value) -> Answer {
    endpoint
        .post(path, body.to_string().into_bytes())
        .await
        .unwrap_or_else(|error| panic!("POST {path} {body}: {error}"))
}

/// `GET /v1/state` with the control token.
pub async fn state() -> StateResponse {
    let answer = get(&env().control, "/v1/state").await;
    read("GET /v1/state", &answer).unwrap_or_else(|refusal| panic!("{refusal:?}"))
}

/// Waits up to 10 s for a tab on `url` in the state: a tab the browser restored after a
/// restart, which the daemon has attached to. Panics with the tabs it saw last.
pub async fn restored(url: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let tabs = state().await.tabs;
        if tabs.iter().any(|tab| tab.url == url) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "no tab on {url} came back: {tabs:?}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// `POST /v1/control/{action}` with `body`, through `endpoint` (the control token, or a live
/// token as the bearer token).
pub async fn control_with(
    endpoint: &Endpoint,
    action: &str,
    body: &Value,
) -> Result<StateResponse, Refusal> {
    let path = format!("/v1/control/{action}");
    let answer = post(endpoint, &path, body).await;
    read(&format!("POST {path}"), &answer)
}

/// `POST /v1/control/{action}` with the control token.
pub async fn control(action: &str, body: &Value) -> Result<StateResponse, Refusal> {
    control_with(&env().control, action, body).await
}

/// Takes the browser for `by` with the control token, from any state that allows it.
pub async fn take(by: &str) -> StateResponse {
    control("take", &json!({"by": by}))
        .await
        .unwrap_or_else(|refusal| panic!("take: {refusal:?}"))
}

/// Hands the browser back with the control token.
pub async fn release(by: &str, note: Option<&str>) -> StateResponse {
    let mut body = json!({"by": by});
    if let Some(note) = note {
        body["note"] = json!(note);
    }
    control("release", &body)
        .await
        .unwrap_or_else(|refusal| panic!("release: {refusal:?}"))
}

/// A live token kept in memory: the daemon's answer and an endpoint that sends it as the
/// bearer token.
pub struct LiveToken {
    pub answer: LiveTokenResponse,
    pub bearer: Endpoint,
}

impl LiveToken {
    #[must_use]
    pub fn token(&self) -> &str {
        &self.answer.token
    }
}

/// `POST /v1/live-tokens`.
pub async fn live_token(role: LiveRole, label: &str, ttl_s: Option<u32>) -> LiveToken {
    let mut body = json!({"role": role, "label": label});
    if let Some(ttl) = ttl_s {
        body["ttl_s"] = json!(ttl);
    }
    let answer = post(&env().control, "/v1/live-tokens", &body).await;
    let answer: LiveTokenResponse = read("POST /v1/live-tokens", &answer)
        .unwrap_or_else(|refusal| panic!("a live token: {refusal:?}"));
    let bearer = Endpoint::tcp(&env().address, Some(Token::new(&answer.token)))
        .unwrap_or_else(|error| panic!("{error}"));
    LiveToken { answer, bearer }
}

/// Takes the browser with `token` as the bearer token and checks that its holder is the
/// token's label.
pub async fn take_with(token: &LiveToken) {
    let state = control_with(&token.bearer, "take", &json!({}))
        .await
        .unwrap_or_else(|refusal| panic!("take with a controller token: {refusal:?}"));
    assert_eq!(state.control, ControlState::Human);
    assert_eq!(state.holder.as_deref(), Some(token.answer.label.as_str()));
    assert_eq!(state.holder_live_token, Some(token.answer.id));
}

/// Hands the browser back with `token` as the bearer token.
pub async fn release_with(token: &LiveToken, body: &Value) -> StateResponse {
    control_with(&token.bearer, "release", body)
        .await
        .unwrap_or_else(|refusal| panic!("release with a controller token: {refusal:?}"))
}

/// `POST /v1/approvals`, unbound or bound to a step of a call.
pub async fn approve(
    approval_id: ApprovalId,
    by: &str,
    bound: Option<(&CallId, u32)>,
) -> Result<ApprovalResponse, Refusal> {
    let mut body = json!({"approval_id": approval_id, "approved_by": by});
    if let Some((call_id, step)) = bound {
        body["call_id"] = json!(call_id);
        body["step"] = json!(step);
    }
    let answer = post(&env().control, "/v1/approvals", &body).await;
    read("POST /v1/approvals", &answer)
}

/// The refusal of an approval that must not be given. If it is given after all, the panic
/// says so without the token, which `expect_err` would print.
pub async fn approve_refused(approval_id: ApprovalId, by: &str) -> Refusal {
    match approve(approval_id, by, None).await {
        Ok(_) => panic!("approval {approval_id} was given; it should have been refused"),
        Err(refusal) => refusal,
    }
}

/// `GET /v1/approvals`: the approvals that wait for a person.
pub async fn waiting() -> WaitingApprovals {
    let answer = get(&env().control, "/v1/approvals").await;
    read("GET /v1/approvals", &answer).unwrap_or_else(|refusal| panic!("{refusal:?}"))
}

/// `DELETE /v1/live-tokens/{id}` with the control token, for an id as the daemon takes it in
/// its path: a number, or anything else to see it refused.
pub async fn revoke(id: &str) -> Result<StateResponse, Refusal> {
    let path = format!("/v1/live-tokens/{id}");
    let answer = env()
        .control
        .delete(&path)
        .await
        .unwrap_or_else(|error| panic!("DELETE {path}: {error}"));
    read(&format!("DELETE {path}"), &answer)
}

/// `POST /v1/preflight` for an act's arguments.
pub async fn preflight(call_id: &CallId, arguments: &Value) -> Result<PreflightResponse, Refusal> {
    let body = json!({"call_id": call_id, "arguments": arguments});
    let answer = post(&env().control, "/v1/preflight", &body).await;
    read("POST /v1/preflight", &answer)
}

/// `GET /v1/trace/{call_id}`.
pub async fn trace(call_id: &CallId) -> Result<TraceRecord, Refusal> {
    let path = format!("/v1/trace/{call_id}");
    let answer = get(&env().control, &path).await;
    read(&format!("GET {path}"), &answer)
}

/// `GET` of a route that answers with bytes (a picture), with the control token.
pub async fn bytes(path: &str) -> Answer {
    get(&env().control, path).await
}
