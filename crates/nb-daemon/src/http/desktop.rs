//! Frames and input for the local user on the private desktop control socket.
//! Never exposed on the server, agent socket, or through the trace/screenshot APIs.

use std::hash::{DefaultHasher, Hash, Hasher};

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{Uri, header};
use axum::response::{IntoResponse, Response};
use nb_api::control::ControlState;
use nb_api::{ApiError, ErrorCode, TabId};
use serde::Serialize;
use serde_json::json;

use super::control::refused;
use super::routes::AppState;

#[derive(Serialize)]
struct Frame {
    tab: TabId,
    document: u64,
    url: String,
    width: u32,
    height: u32,
    jpeg: String,
    token: String,
}

impl Frame {
    // Only a cache validator. Never use this value as proof of control or a tab's identity.
    fn reply(mut self, previous: Option<&str>) -> Response {
        let mut hash = DefaultHasher::new();
        (
            self.tab,
            self.document,
            &self.url,
            self.width,
            self.height,
            &self.jpeg,
        )
            .hash(&mut hash);
        self.token = format!("{:016x}", hash.finish());
        let headers = [(header::CACHE_CONTROL, "no-store")];
        if previous == Some(&self.token) {
            (headers, Json(json!({"unchanged": true}))).into_response()
        } else {
            (headers, Json(self)).into_response()
        }
    }
}

/// A single, non-interactive tile. A handoff during capture invalidates it even
/// if control was already returned by the time Chromium produced the image.
pub(super) async fn preview(State(app): State<AppState>) -> Response {
    let _viewport = app.viewport.read().await;
    let before = app.control.people();
    let Some(target) = app.driver.desktop_preview_target() else {
        return axum::http::StatusCode::NO_CONTENT.into_response();
    };
    let Ok(jpeg) = app.driver.screenshot(Some(target.0), 50).await else {
        return axum::http::StatusCode::NO_CONTENT.into_response();
    };
    if app.driver.desktop_preview_target() != Some(target) || app.control.people() != before {
        return axum::http::StatusCode::NO_CONTENT.into_response();
    }
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"id": target.0, "jpeg": jpeg})),
    )
        .into_response()
}

pub(super) async fn frame(State(app): State<AppState>, uri: Uri) -> Response {
    let active = || app.driver.tabs().into_iter().find(|tab| tab.active);
    let Some(tab) = active() else {
        return refused(ApiError::new(ErrorCode::NotFound, "no active tab"));
    };
    let changed = || refused(ApiError::new(ErrorCode::Busy, "the active page changed"));
    let Some(document) = app.driver.desktop_document(tab.id) else {
        return changed();
    };
    // An open dialog blocks screenshot and layout commands. Let the app show it
    // even when it opens in the middle of capturing a frame.
    let prompt = |dialog: nb_driver::DesktopDialog| {
        (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"tab":tab.id, "document": document, "url":tab.url, "dialog":dialog})),
        )
            .into_response()
    };
    if let Some(dialog) = app.driver.desktop_dialog(tab.id) {
        return prompt(dialog);
    }
    if tab.is_new_tab_page() {
        return (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"tab":tab.id,"document":document,"url":tab.url,"start":true})),
        )
            .into_response();
    }
    let result = tokio::select! {
        biased;
        dialog = app.driver.wait_desktop_frame_change(tab.id, document, &tab.url) =>
            return dialog.map_or_else(changed, prompt),
        result = async {
            let _viewport = app.viewport.read().await;
            tokio::try_join!(
                app.driver.desktop_viewport(tab.id),
                app.driver.screenshot(Some(tab.id), 75)
            )
        } => result,
    };
    let ((width, height), jpeg) = match result {
        Ok(result) => result,
        Err(error) => return refused(error),
    };
    if app.driver.desktop_document(tab.id) != Some(document)
        || !active().is_some_and(|now| now.id == tab.id && now.url == tab.url)
    {
        return changed();
    }
    Frame {
        tab: tab.id,
        document,
        url: tab.url,
        width,
        height,
        jpeg,
        token: String::new(),
    }
    .reply(uri.query().and_then(|q| q.strip_prefix("previous=")))
}

#[derive(serde::Deserialize)]
struct Input {
    document: u64,
    #[serde(flatten)]
    command: nb_driver::DesktopInput,
}

pub(super) async fn input(State(app): State<AppState>, body: Bytes) -> Response {
    if app.control.state() != ControlState::Human {
        return refused(ApiError::new(
            ErrorCode::WrongState,
            "take control before sending input",
        ));
    }
    let Ok(Input { document, command }) = serde_json::from_slice(&body) else {
        return refused(ApiError::invalid_argument("invalid desktop input"));
    };
    // Keep interaction independent of slow screenshots. Only a size change
    // needs the same gate, before the driver acquires its input turn.
    let _resizing = if matches!(command, nb_driver::DesktopInput::Resize { .. }) {
        let before = app.control.people();
        let guard = app.viewport.write().await;
        if app.control.people() != before {
            return refused(ApiError::new(
                ErrorCode::WrongState,
                "browser control changed",
            ));
        }
        Some(guard)
    } else {
        None
    };
    match app.driver.desktop_input(command, document).await {
        Ok(Some(id)) => Json(json!({"ok":true, "created_tab":id})).into_response(),
        Ok(None) => Json(json!({"ok":true})).into_response(),
        Err(error) => refused(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use serde_json::Value;

    async fn body(frame: Frame, previous: Option<&str>) -> Value {
        let response = frame.reply(previous);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let data = to_bytes(response.into_body(), 2048).await.unwrap();
        serde_json::from_slice(&data).unwrap()
    }

    #[tokio::test]
    async fn only_the_same_picture_on_the_same_tab_can_skip_the_jpeg() {
        let frame = || Frame {
            tab: TabId(1),
            document: 42,
            url: "https://example.org/".into(),
            width: 1280,
            height: 720,
            jpeg: "pixels".into(),
            token: String::new(),
        };
        let first = body(frame(), None).await;
        let token = first["token"].as_str().unwrap();
        assert_eq!(token.len(), 16);
        assert_eq!(body(frame(), Some(token)).await, json!({"unchanged":true}));
        for changed in [
            Frame {
                document: 43,
                ..frame()
            },
            Frame {
                tab: TabId(2),
                ..frame()
            },
            Frame {
                url: "https://example.org/other".into(),
                ..frame()
            },
            Frame {
                width: 960,
                ..frame()
            },
            Frame {
                height: 600,
                ..frame()
            },
            Frame {
                jpeg: "changed".into(),
                ..frame()
            },
        ] {
            let next = body(changed, Some(token)).await;
            assert_ne!(next["token"], token);
            assert!(next["jpeg"].is_string());
        }
    }
}
