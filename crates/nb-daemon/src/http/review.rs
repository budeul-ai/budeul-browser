//! A person's say over single steps: what a planned `act` would need approval for
//! (`POST /v1/preflight`), the approvals that wait (`GET /v1/approvals`), and the approval
//! itself (`POST /v1/approvals`).
//!
//! A preflight reads the page as it is and does nothing to it; a step that cannot be judged
//! before the steps ahead of it ran is left without a verdict, and is judged when it runs.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use nb_api::control::{
    ApprovalRequest, ApprovalResponse, MAX_LABEL_CHARS, PreflightRequest, PreflightResponse,
    PreflightStep, PreflightVerdict, WaitingApproval, WaitingApprovals,
};
use nb_api::tools::Arguments;
use nb_api::{ApiError, ErrorCode};
use nb_driver::{Judged, Planned};
use nb_guard::{ApproveError, Guard, Verdict};

use super::control::{label, refused};
use super::routes::AppState;
use crate::rules::{self, denied, judge};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/preflight", post(preflight))
        .route("/v1/approvals", post(approve).get(waiting))
}

/// `POST /v1/preflight`. It waits for its turn like a tool call, and is refused while the
/// agent may not act: what a person does with the browser is not read.
async fn preflight(State(app): State<AppState>, body: Bytes) -> Response {
    let request: PreflightRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(error) => return refused(ApiError::invalid_argument(error.to_string())),
    };
    let args = &request.arguments;
    if let Err(error) = args.check().and_then(|()| app.driver.validate(args)) {
        return refused(error);
    }
    // Listed like a tool call while it waits for its turn and reads, so that `POST
    // /v1/cancel` reaches it and a daemon that stops tells it so. A client that hangs up
    // drops this handler, and with it the reads and the turn.
    let listed = app.calls.list(&request.call_id);
    let planned = app
        .driver
        .preflight(&request.call_id, args, &listed.cancel)
        .await;
    drop(listed);
    match planned {
        Ok(planned) => {
            let now = Instant::now();
            let steps = planned
                .into_iter()
                .map(|step| verdict(&app.guard, step, now));
            Json(PreflightResponse {
                steps: steps.collect(),
            })
            .into_response()
        }
        Err(error) => refused(error),
    }
}

fn verdict(guard: &Guard, planned: Planned, now: Instant) -> PreflightStep {
    let Planned { site, judged } = planned;
    let judged = match judged {
        Judged::Free => None,
        Judged::Unknown(why) => {
            return PreflightStep {
                facts: site.facts.into(),
                verdict: PreflightVerdict::Unknown,
                why: Some(why),
            };
        }
        Judged::Ask => Some(judge(&site, |site| guard.preflight(site, now))),
    };
    let (facts, verdict) = match judged {
        None | Some(Verdict::Free | Verdict::Allowed { .. } | Verdict::Approved { .. }) => {
            (site.facts.into(), PreflightVerdict::Allowed)
        }
        Some(Verdict::Denied { reason }) => (denied(&site, &reason), PreflightVerdict::Denied),
        Some(
            Verdict::ApprovalRequired {
                approval_id,
                facts: asked,
                ..
            }
            | Verdict::PageChanged {
                approval_id,
                facts: asked,
                ..
            },
        ) => (
            rules::asked(&asked, Some(approval_id)),
            PreflightVerdict::ApprovalRequired,
        ),
    };
    PreflightStep {
        facts,
        verdict,
        why: None,
    }
}

/// `GET /v1/approvals`: the approvals that wait for a person, oldest first, each with the
/// facts the `approval_needed` event carried. For a view that opened after the event.
async fn waiting(State(app): State<AppState>) -> Json<WaitingApprovals> {
    let now = Instant::now();
    let approvals = app.guard.waiting(now).into_iter().map(|waiting| {
        let asked = now.saturating_duration_since(waiting.made_at);
        WaitingApproval {
            facts: rules::asked(&waiting.facts, Some(waiting.approval_id)),
            asked_at_ms: before(asked),
            expires_at_ms: after(waiting.expires_at.saturating_duration_since(now)),
            approved: waiting.approved,
        }
    });
    Json(WaitingApprovals {
        approvals: approvals.collect(),
    })
}

/// `POST /v1/approvals`: a person approved the step a pending approval stands for. The token
/// of the answer opens that step once, on the page and the target as they were shown.
async fn approve(State(app): State<AppState>, body: Bytes) -> Response {
    let request: ApprovalRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(error) => return refused(ApiError::invalid_argument(error.to_string())),
    };
    // Who approved goes into the step's result, the journal and the trace: a label, not a
    // text of any length.
    let approved_by = match label(Some(&request.approved_by), "approved_by", MAX_LABEL_CHARS) {
        Ok(by) => by.unwrap_or_default(),
        Err(error) => return refused(error),
    };
    let bind = match (&request.call_id, request.step) {
        (Some(call), Some(step)) => Some((call, step)),
        (None, None) => None,
        _ => {
            return refused(ApiError::invalid_argument(
                "call_id and step bind the approval to one step of one call: give both or \
                 neither",
            ));
        }
    };
    let issued = app
        .guard
        .approve(request.approval_id, &approved_by, bind, Instant::now());
    match issued {
        Ok(issued) => Json(ApprovalResponse {
            token: issued.token,
            expires_at_ms: after(issued.ttl),
        })
        .into_response(),
        Err(error @ ApproveError::Unknown(_)) => super::routes::refusal(
            axum::http::StatusCode::NOT_FOUND,
            ErrorCode::InvalidArgument,
            error.to_string(),
        ),
        // 429: the approval was asked while too many others were, and was not kept.
        Err(error @ ApproveError::Throttled(_)) => {
            refused(ApiError::new(ErrorCode::Busy, error.to_string()))
        }
        Err(error @ ApproveError::Randomness(_)) => {
            refused(ApiError::new(ErrorCode::Internal, error.to_string()))
        }
        Err(error @ (ApproveError::NoApprover | ApproveError::BadStep)) => {
            refused(ApiError::invalid_argument(error.to_string()))
        }
    }
}

/// The wall clock `ttl` from now, in milliseconds since the Unix epoch.
fn after(ttl: Duration) -> u64 {
    wall(SystemTime::now() + ttl)
}

/// The wall clock `ago` before now, in milliseconds since the Unix epoch.
fn before(ago: Duration) -> u64 {
    SystemTime::now().checked_sub(ago).map_or(0, wall)
}

fn wall(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}
