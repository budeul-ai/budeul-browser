//! What the agent did, for whoever may look (§11): the record of an `act` and its pictures
//! from the trace, and a picture of the screen as it is now.
//!
//! A picture of the screen is refused while a person has the browser: what they type and see
//! is theirs. The trace has no picture of such a time either ([`crate::trace`]).

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use nb_api::control::{ControlState, TRACE_AFTER, TRACE_BEFORE};
use nb_api::{ApiError, CallId, ErrorCode, TabId};

use super::control::refused;
use super::routes::AppState;
use crate::trace::{Trace, jpeg_of};

/// The JPEG quality of `GET /v1/screenshot`: for a person to read the page by.
const SCREENSHOT_QUALITY: u8 = 80;
const JPEG: &str = "image/jpeg";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/trace/{call_id}", get(record))
        .route("/v1/trace/{call_id}/{name}", get(picture))
        .route("/v1/screenshot", get(screenshot))
}

/// 404: nothing is kept under that name.
fn unknown(message: impl Into<String>) -> Response {
    super::routes::refusal(
        axum::http::StatusCode::NOT_FOUND,
        ErrorCode::InvalidArgument,
        message,
    )
}

/// The trace and the call a request names, or the 404 that says why there is none.
fn named(app: &AppState, call_id: String) -> Result<(&Trace, CallId), Response> {
    let Some(trace) = &app.trace else {
        return Err(unknown(
            "this browser keeps no trace (BUDEUL_BROWSER_TRACE=0)",
        ));
    };
    let call = CallId::try_from(call_id).map_err(|_| unknown("that is not a call_id"))?;
    Ok((trace, call))
}

fn found(kept: std::io::Result<Option<Vec<u8>>>, kind: &'static str, what: &str) -> Response {
    match kept {
        Ok(Some(bytes)) => (
            [
                (header::CONTENT_TYPE, kind),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        Ok(None) => unknown(format!("the trace has no {what}")),
        Err(error) => refused(ApiError::new(
            ErrorCode::Internal,
            format!("the trace cannot be read: {error}"),
        )),
    }
}

/// `GET /v1/trace/{call_id}`: the `TraceRecord` of the last `act` under that id.
async fn record(State(app): State<AppState>, Path(call_id): Path<String>) -> Response {
    let (trace, call) = match named(&app, call_id) {
        Ok(named) => named,
        Err(refusal) => return refusal,
    };
    let what = format!("act with call_id {}", call.as_str());
    found(trace.record(&call).await, "application/json", &what)
}

/// `GET /v1/trace/{call_id}/before.jpg` and `/after.jpg`.
async fn picture(
    State(app): State<AppState>,
    Path((call_id, name)): Path<(String, String)>,
) -> Response {
    let (trace, call) = match named(&app, call_id) {
        Ok(named) => named,
        Err(refusal) => return refusal,
    };
    if name != TRACE_BEFORE && name != TRACE_AFTER {
        return unknown(format!(
            "a call's pictures are {TRACE_BEFORE} and {TRACE_AFTER}"
        ));
    }
    let what = format!("{name} of an act with call_id {}", call.as_str());
    found(trace.picture(&call, &name).await, JPEG, &what)
}

/// `GET /v1/screenshot[?tab=tN]`: what the active tab, or the tab named, shows now, as a JPEG
/// of the page's viewport. It takes no turn, so it also answers while a call runs.
async fn screenshot(State(app): State<AppState>, uri: Uri) -> Response {
    let tab = match tab_of(uri.query().unwrap_or_default()) {
        Ok(tab) => tab,
        Err(error) => return refused(error),
    };
    let (before, taken) = {
        let _viewport = app.viewport.read().await;
        let before = app.control.people().takes;
        if let Err(error) = shown_to_others(&app, before) {
            return refused(error);
        }
        let taken = app.driver.screenshot(tab, SCREENSHOT_QUALITY).await;
        (before, taken)
    };
    // A person who took the browser while the picture was made is not shown either, even if
    // they have handed it back by now.
    let jpeg = shown_to_others(&app, before)
        .and(taken)
        .and_then(|picture| {
            jpeg_of(&picture).ok_or_else(|| {
                ApiError::new(ErrorCode::Internal, "the browser's picture was not base64")
            })
        });
    match jpeg {
        Ok(jpeg) => found(Ok(Some(jpeg)), JPEG, ""),
        Err(error) => refused(error),
    }
}

/// `before` is how often people had taken the browser when the picture was asked for.
fn shown_to_others(app: &AppState, before: u32) -> Result<(), ApiError> {
    if app.control.state() == ControlState::Human || app.control.people().takes != before {
        return Err(ApiError::new(
            ErrorCode::HumanInControl,
            "a person has the browser or had it meanwhile, and no picture of that time is given out",
        ));
    }
    Ok(())
}

/// The `tab` of the query, which has nothing else in it.
fn tab_of(query: &str) -> Result<Option<TabId>, ApiError> {
    let mut tab = None;
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let Some(id) = pair.strip_prefix("tab=") else {
            return Err(ApiError::invalid_argument(
                "the only parameter of a screenshot is tab, such as ?tab=t2",
            ));
        };
        let id: TabId = id
            .parse()
            .map_err(|_| ApiError::invalid_argument("tab is a tab id such as t2"))?;
        tab = Some(id);
    }
    Ok(tab)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screenshot_takes_one_tab_and_nothing_else() {
        assert_eq!(tab_of("").unwrap(), None);
        assert_eq!(tab_of("tab=t2").unwrap(), "t2".parse().ok());
        for bad in ["tab=2", "call_id=c1", "tab=t2&width=10"] {
            let refused = tab_of(bad).unwrap_err();
            assert_eq!(refused.code, ErrorCode::InvalidArgument, "{bad}");
        }
    }
}
