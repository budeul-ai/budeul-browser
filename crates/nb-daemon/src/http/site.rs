//! Site tool invocation. There is one runtime per workspace generation and policy binding.
use axum::{
    Json,
    body::Bytes,
    response::{IntoResponse, Response},
};
use nb_api::{ApiError, ToolName, ToolRequest};
use nb_driver::site::{Request, Session};
use nb_plugin::{Invocation, Pinned, Store};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use super::{control::refused, routes::AppState, tools::journaled};
use crate::calls::Ticket;

#[derive(Default)]
pub(super) struct Runtime {
    session: Mutex<Session>,
}

fn response(data: &Value) -> Value {
    let ok = matches!(data["status"].as_str(), Some("ok" | "partial" | "empty"));
    json!({"ok":ok,"text":data.to_string(),"data":data,"structuredContent":data,"error":null})
}
pub(super) fn stop(status: &str) -> Response {
    Json(response(&json!({"status":status}))).into_response()
}
fn error(status: &str, pin: &Pinned, store: &Store) -> Value {
    match status {
        "layout_changed" | "unverified_query" => {
            json!({"status":status,"plugin_version":pin.manifest.version(),"update":store.update_status(pin)})
        }
        "page_check" | "dialog" | "file_chooser" | "download" => {
            json!({"status":"blocked","reason":status})
        }
        "needs_user" => json!({"status":status,"reason":"sign_in"}),
        "obscured" | "disabled" | "not_visible" => {
            json!({"status":"not_interactable","reason":status})
        }
        _ => json!({"status":status}),
    }
}
pub(super) async fn run(app: AppState, tool: ToolName, body: Bytes) -> Response {
    let Ok(request) = serde_json::from_slice::<ToolRequest<Value>>(&body) else {
        return refused(ApiError::invalid_argument("invalid site request"));
    };
    if let Err(error) = request.check_caller() {
        return refused(error);
    }
    let store = app.config.plugins();
    let check = store.clone();
    // The last verified index remains usable only until its signed expiration.
    let _ = tokio::task::spawn_blocking(move || check.refresh_for(&[tool], None)).await;
    let pin = match store.pin(tool) {
        Ok(pin) => pin,
        Err(status) => return stop(status),
    };
    if !app.config.permitted(tool, &pin) {
        return stop("forbidden");
    }
    let args = match pin.manifest.invocation(tool, &request.arguments) {
        Ok(v) => v,
        Err(e) => return refused(e),
    };
    if app.control.admit(tool).is_err() {
        return stop("forbidden");
    }
    let id = request.call_id;
    let Ok(bytes) = serde_json::to_vec(&(
        tool,
        &args,
        &pin.installation,
        &pin.digest,
        pin.epoch_for(tool),
        pin.revision,
        &app.generation,
    )) else {
        return stop("unavailable");
    };
    let hash = Sha256::digest(bytes);
    let mut prefix = [0; 8];
    prefix.copy_from_slice(&hash[..8]);
    let reply = journaled(
        &app,
        tool,
        &id,
        u64::from_be_bytes(prefix),
        None,
        |ticket| execute(app.clone(), id.clone(), tool, args, pin.clone(), ticket),
    )
    .await;
    if let Err(status) = store.recheck(tool, &pin) {
        return stop(status);
    }
    if !app.config.permitted(tool, &pin) || app.control.admit(tool).is_err() {
        return stop("forbidden");
    }
    reply
}
async fn execute(
    app: AppState,
    id: nb_api::CallId,
    tool: ToolName,
    args: Invocation,
    pin: Pinned,
    ticket: Ticket,
) {
    let store = app.config.plugins();
    let authorize = || {
        if !app.config.permitted(tool, &pin) {
            return Err("forbidden");
        }
        app.control.admit(tool).map_err(|_| "forbidden")?;
        store.recheck(tool, &pin)
    };
    let request = Request {
        visitor: app.config.policy.public_search,
        call: &id,
        tool,
        pin: &pin,
        cancel: &ticket.listed.cancel,
        authorize: &authorize,
    };
    let budget = app.config.plugin_timeout(&args);
    let result = async {
        let mut session = app.sites.session.lock().await;
        if app.calls.cover(app.driver.counters()).is_err() {
            return json!({"status":"unavailable"});
        }
        let result = app.driver.plugin_action(&mut session, &request, args).await;
        if app.calls.cover(app.driver.counters()).is_err() {
            return json!({"status":"outcome_unknown"});
        }
        drop(session);
        match result {
            Ok(value) => value,
            Err(e) => {
                if e.0 == "layout_changed" {
                    let copy = store.clone();
                    let site = pin.manifest.id();
                    let _ =
                        tokio::task::spawn_blocking(move || copy.refresh_for(&[tool], Some(site)))
                            .await;
                }
                if e.0 == "unexpected_session" {
                    app.workspace_quit.notify_one();
                    return json!({"status":"forbidden"});
                }
                error(e.0, &pin, &store)
            }
        }
    };
    let data = tokio::time::timeout(budget, result)
        .await
        .unwrap_or_else(|_| json!({"status":"outcome_unknown"}));
    let data = match authorize() {
        Ok(()) => data,
        Err(code) => json!({"status":code}),
    };
    app.calls
        .finish(ticket, response(&data).to_string().into_bytes());
}
