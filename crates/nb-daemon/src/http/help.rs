//! `POST /v1/tools/request_help`: the agent asks for a person and waits for one (§4.6).
//!
//! The call sets the control state to `HELP_REQUESTED`, which tells whoever listens for events,
//! and ends when a person took the browser and it came back, when nobody took it within
//! `BUDEUL_BROWSER_HELP_TIMEOUT`, or when it is cancelled. It never has the browser's turn:
//! `snapshot` goes on working while it waits, and a person's `take` waits for nothing.
//!
//! It is journaled like `act`: the same `call_id` joins the call that waits, and gets the same
//! answer once it has one, so that a retry does not call a person twice. A request whose
//! client hung up stands for [`RETRY_GRACE`] more, so that the retry finds it; a request that
//! is refused because the agent may not ask now leaves nothing in the journal.
//!
//! Where the daemon has an input area (§8.9), a request for a sign-in or a code is answered at
//! once and goes on without the call ([`crate::input`]); asking how it stands is a read.

use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::response::{IntoResponse, Response};
use nb_api::tools::{HelpData, HelpReason, RequestHelpArgs, ToolResponse};
use nb_api::{ApiError, CallId, ErrorCode, ToolName};
use nb_driver::Cancel;

use super::routes::AppState;
use super::tools::{accepted, body_of, failed, journaled, unfinished};
use crate::calls::Ticket;
use crate::journal::fingerprint;

const TOOL: &str = "request_help";

/// For how long a request for help stands when the client that waits for its answer has
/// gone and no other waits: long enough for a client whose connection broke to come again
/// under the same `call_id` and join the wait, instead of finding the person called off.
/// `POST /v1/cancel` withdraws the request at once.
const RETRY_GRACE: Duration = Duration::from_secs(30);

pub(super) async fn request_help(app: AppState, body: Bytes) -> Response {
    let request = match accepted::<RequestHelpArgs>(&app, &body, |_, _| Ok(())) {
        Ok(request) => request,
        Err(refusal) => return refusal,
    };
    if let RequestHelpArgs::Status { request_id } = &request.arguments {
        let listed = app.calls.list(&request.call_id);
        let stands = match &app.input {
            Some(input) => {
                let workspace = app.config.initial_workspace();
                input.status(workspace, request_id, &listed.cancel).await
            }
            None => Err(ApiError::new(
                ErrorCode::NotFound,
                "this browser has no sign-in requests; call request_help with reason and message",
            )),
        };
        return Json(told(stands)).into_response();
    }
    // The tool is part of what a call is: an `act` cannot come again as a request for help.
    let mut printed = TOOL.as_bytes().to_vec();
    if let Err(error) = serde_json::to_writer(&mut printed, &request.arguments) {
        return super::tools::json(failed(TOOL, &error.to_string()));
    }
    let (id, arguments) = (request.call_id, request.arguments);
    let args = fingerprint(&printed);
    journaled(
        &app,
        ToolName::RequestHelp,
        &id,
        args,
        Some(RETRY_GRACE),
        |ticket| run(app.clone(), id.clone(), arguments, ticket),
    )
    .await
}

/// Asks, waits, and records how it ended.
async fn run(app: AppState, id: CallId, args: RequestHelpArgs, ticket: Ticket) {
    let response = help(&app, &args, &ticket.listed.cancel).await;
    let body = serde_json::to_vec(&response).unwrap_or_else(|error| {
        tracing::error!(%error, "a help request's result cannot be written as JSON");
        body_of(&unfinished(
            TOOL,
            &id,
            "ended, and its result could not be written",
        ))
    });
    app.calls.finish(ticket, body);
}

async fn help(app: &AppState, args: &RequestHelpArgs, cancel: &Cancel) -> ToolResponse<HelpData> {
    if let Some(error) = cancel.stopped() {
        return only(error);
    }
    let RequestHelpArgs::Ask { reason, message } = args else {
        return only(ApiError::new(
            ErrorCode::Internal,
            "a status is not a request",
        ));
    };
    if let (Some(input), HelpReason::SignIn | HelpReason::TwoFactor) = (&app.input, reason) {
        return told(input.ask(app, *reason, message.trim(), cancel).await);
    }
    let pending = match app.control.ask_for_help(*reason, message.trim()) {
        Ok(pending) => pending,
        Err(error) => return only(error),
    };
    let limit = app.config.help_timeout;
    let Some(answer) = app.control.helped(pending, limit, cancel).await else {
        let lost = || ApiError::new(ErrorCode::Internal, "the help request was lost");
        return only(cancel.stopped().unwrap_or_else(lost));
    };
    let mut text = answer
        .span
        .map_or_else(String::new, |span| format!("{span}\n"));
    text.push_str(&answer.data.to_string());
    ToolResponse::new(text, Some(answer.data), None)
}

fn told(stands: Result<HelpData, ApiError>) -> ToolResponse<HelpData> {
    match stands {
        Ok(data) => ToolResponse::new(data.to_string(), Some(data), None),
        Err(error) => only(error),
    }
}

fn only(error: ApiError) -> ToolResponse<HelpData> {
    ToolResponse::new(format!("{error}\n"), None, Some(error))
}
