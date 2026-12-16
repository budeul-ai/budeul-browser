//! The sign-in requests of the profile, for the app that shows them (design §8.9): the list, a
//! ticket for one person, and an end. Control scope, on the workspace that lives with the
//! server; what a person types goes to the input listener and never comes here.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use nb_api::control::{InputRequests, InputTicketRequest, MAX_LABEL_CHARS};
use nb_api::{ApiError, ErrorCode};

use super::control::{label, refused};
use super::routes::AppState;
use crate::input::Inputs;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/input/requests", get(list))
        .route("/v1/input/requests/{id}/ticket", post(ticket))
        .route("/v1/input/requests/{id}/cancel", post(cancel))
}

fn inputs(app: &AppState) -> Result<&Inputs, ApiError> {
    let none = || ApiError::new(ErrorCode::NotFound, "this browser has no input area");
    app.input.as_ref().ok_or_else(none)
}

async fn list(State(app): State<AppState>) -> Response {
    match inputs(&app) {
        Ok(input) => Json(InputRequests {
            requests: input.list(),
        })
        .into_response(),
        Err(error) => refused(error),
    }
}

async fn ticket(State(app): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let made = || {
        let asked: InputTicketRequest = serde_json::from_slice(&body)
            .map_err(|error| ApiError::invalid_argument(error.to_string()))?;
        let user = label(Some(&asked.user), "user", MAX_LABEL_CHARS)?
            .ok_or_else(|| ApiError::invalid_argument("user names the person"))?;
        inputs(&app)?.ticket(&id, &user, &asked.parent_origin)
    };
    match made() {
        Ok(ticket) => Json(ticket).into_response(),
        Err(error) => refused(error),
    }
}

async fn cancel(State(app): State<AppState>, Path(id): Path<String>) -> Response {
    match inputs(&app).and_then(|input| input.cancel(&id)) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => refused(error),
    }
}
