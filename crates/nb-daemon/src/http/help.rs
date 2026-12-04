//! `POST /v1/tools/request_help`: the agent asks for a person and waits for one (§4.6).
//!
//! The call sets the control state to `HELP_REQUESTED`, which tells whoever listens for events,
//! and ends when a person took the browser and it came back, when nobody took it within
//! `NODEUL_BROWSER_HELP_TIMEOUT`, or when it is cancelled. It never has the browser's turn:
//! `snapshot` goes on working while it waits, and a person's `take` waits for nothing.
//!
//! It is journaled like `act`: the same `call_id` joins the call that waits, and gets the same
//! answer once it has one, so that a retry does not call a person twice. A request whose
//! client hung up stands for [`RETRY_GRACE`] more, so that the retry finds it; a request that
//! is refused because the agent may not ask now leaves nothing in the journal.

use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use axum::routing::post;
use nb_api::tools::{HelpData, RequestHelpArgs, ToolResponse};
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

pub fn routes() -> Router<AppState> {
    Router::new().route("/v1/tools/request_help", post(request_help))
}

async fn request_help(State(app): State<AppState>, body: Bytes) -> Response {
    let request = match accepted::<RequestHelpArgs>(&app, &body, |_, _| Ok(())) {
        Ok(request) => request,
        Err(refusal) => return refusal,
    };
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
    let number = match app.control.ask_for_help(args.reason, args.message.trim()) {
        Ok(number) => number,
        Err(error) => return only(error),
    };
    let limit = app.config.help_timeout;
    let Some(data) = app.control.helped(number, limit, cancel).await else {
        let lost = || ApiError::new(ErrorCode::Internal, "the help request was lost");
        return only(cancel.stopped().unwrap_or_else(lost));
    };
    let mut text = String::new();
    if !matches!(data, HelpData::NobodyCame { .. }) {
        // A person had the browser: this result is the one that says from when to when, and
        // nothing the agent knew of the page holds any more.
        if let Some(span) = app.control.handed_back() {
            text = format!("{span}\n");
        }
        app.driver.person_had_browser(true);
    }
    text.push_str(&data.to_string());
    ToolResponse::new(text, Some(data), None)
}

fn only(error: ApiError) -> ToolResponse<HelpData> {
    ToolResponse::new(format!("{error}\n"), None, Some(error))
}
