//! One live workspace per profile. The list is a read-only view of existing daemons.
//! Keep URLs, credentials, and daemon error bodies out of the native profile picker.

use std::path::PathBuf;
use std::time::Duration;

use nb_api::control::{ControlState, StateResponse};
use nb_api::{PageText, TabId};
use nb_cli::profiles;
use serde::Serialize;
use serde_json::Value;
use tokio::task::JoinSet;
use tokio::time::timeout;

use super::{Result, Target};

/// Trusted app process only. This is deliberately separate from the profile
/// picker, which must never receive absolute paths or wait on a starting daemon.
#[derive(Serialize)]
pub(super) struct Host {
    profile: String,
    data: PathBuf,
    run: PathBuf,
}

pub(super) fn hosts() -> Result<Vec<Host>> {
    // An unavailable profile must not prevent the app from serving the rest.
    // Use metadata only: open waits for the app's connection on native.sock.
    Ok(profiles::list()?
        .into_iter()
        .filter_map(|profile| {
            let existing = profiles::Profile::existing(&profile).ok()?;
            let run = existing.native_run_dir().ok()?;
            Some(Host {
                profile,
                data: existing.data,
                run,
            })
        })
        .collect())
}

#[derive(Serialize)]
pub(super) struct Workspace {
    profile: String,
    open: bool,
    control: Option<ControlState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mcp_port: Option<u16>,
    help: Option<String>,
    tabs: Vec<Tab>,
    error: Option<&'static str>,
}

#[derive(Serialize)]
struct Tab {
    id: TabId,
    title: String,
    // Localize our labels, never a site's title, even when both strings match.
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
    active: bool,
}

impl Workspace {
    fn new(profile: String, state: Option<StateResponse>, error: Option<&'static str>) -> Self {
        let mut workspace = Self {
            profile,
            open: state.is_some(),
            control: None,
            mcp_port: None,
            help: None,
            tabs: Vec::new(),
            error,
        };
        if let Some(state) = state {
            workspace.control = Some(state.control);
            workspace.mcp_port = state.mcp_port;
            workspace.help = state.help.map(|h| PageText(&h.message).to_string());
            workspace.tabs = state
                .tabs
                .into_iter()
                .map(|tab| {
                    let (title, kind) = if tab.is_new_tab_page() {
                        ("New tab".to_owned(), Some("start"))
                    } else if tab.title == tab.url || tab.title.trim().is_empty() {
                        ("Untitled tab".to_owned(), Some("untitled"))
                    } else {
                        (PageText(&tab.title).to_string(), None)
                    };
                    Tab {
                        id: tab.id,
                        title,
                        kind,
                        active: tab.active,
                    }
                })
                .collect();
        }
        workspace
    }

    async fn read(profile: String) -> Self {
        let target = Target { profile };
        match timeout(Duration::from_millis(800), target.state()).await {
            Ok(Ok(state)) => Self::new(target.profile, state, None),
            Ok(Err(_)) => Self::new(target.profile, None, Some("Cannot read this profile")),
            Err(_) => Self::new(target.profile, None, Some("Profile did not respond")),
        }
    }
}

pub(super) async fn list() -> Result<Vec<Workspace>> {
    // Bound simultaneous socket use. One stalled daemon should not delay every other read.
    let mut pending = JoinSet::new();
    let mut rows = Vec::new();
    for profile in profiles::list()? {
        pending.spawn(Workspace::read(profile));
        if pending.len() == 16
            && let Some(row) = pending.join_next().await
        {
            rows.push(row?);
        }
    }
    while let Some(row) = pending.join_next().await {
        rows.push(row?);
    }
    rows.sort_unstable_by(|a, b| a.profile.cmp(&b.profile));
    Ok(rows)
}

async fn preview(profile: String, tab: Tab) -> Option<(String, Value)> {
    let target = Target { profile };
    let endpoint = target.endpoint().ok()?;
    let answer = timeout(
        Duration::from_millis(1200),
        endpoint.get("/v1/desktop/preview"),
    )
    .await
    .ok()?
    .ok()?;
    if !answer.status.is_success() || answer.body.len() > 2 * 1024 * 1024 {
        return None;
    }
    let mut image: Value = serde_json::from_slice(&answer.body).ok()?;
    if image["id"] != tab.id.to_string() || !image["jpeg"].is_string() {
        return None;
    }
    image["title"] = Value::String(tab.title);
    Some((target.profile, image))
}

/// Only the explicit overview request reads images. Keep the profile state poll
/// independent of slow renderers and cap concurrent captures and aggregate output.
pub(super) async fn overview() -> Result<Value> {
    let mut pictures = serde_json::Map::new();
    let mut pending = JoinSet::new();
    let active = list().await?.into_iter().filter_map(|row| {
        if row.control == Some(ControlState::Human) {
            return None;
        }
        let tab = row.tabs.into_iter().find(|tab| tab.active)?;
        Some((row.profile, tab))
    });
    for (profile, tab) in active.take(12) {
        pending.spawn(preview(profile, tab));
        if pending.len() == 4
            && let Some(Ok(Some((id, picture)))) = pending.join_next().await
        {
            pictures.insert(id, picture);
        }
    }
    while let Some(row) = pending.join_next().await {
        if let Ok(Some((id, picture))) = row {
            pictures.insert(id, picture);
        }
    }
    Ok(Value::Object(pictures))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_workspace_exposes_display_text_and_never_uses_a_url_as_a_title() {
        let state = serde_json::from_value(json!({
            "control": "help_requested", "since_ms": 0, "browser": "running",
            "help": {"reason":"other", "message":"Review\nthis", "requested_at_ms":0},
            "tabs": [
                {"id":"t1", "title":"A\nB", "url":"https://example.com/private"},
                {"id":"t2", "title":"https://example.com/secret", "url":"https://example.com/secret", "active":true},
                {"id":"t3", "title":"새 탭", "url":"chrome://new-tab-page/"},
                {"id":"t4", "title":"New tab", "url":"https://example.com/news"}
            ]
        })).unwrap();
        let row = Workspace::new("work".into(), Some(state), None);
        assert_eq!(
            serde_json::to_value(row).unwrap(),
            json!({
                "profile":"work", "control":"help_requested", "open":true,
                "help":"Review this", "error":null,
                "tabs":[
                    {"id":"t1", "title":"A B", "active":false},
                    {"id":"t2", "title":"Untitled tab", "kind":"untitled", "active":true},
                    {"id":"t3", "title":"New tab", "kind":"start", "active":false},
                    {"id":"t4", "title":"New tab", "active":false}
                ]
            })
        );
    }
}
