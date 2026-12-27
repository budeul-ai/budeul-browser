//! Read the profile catalogs once per poll. The trusted host gets private
//! paths. The picker gets only display text and current workspace state.
use std::path::PathBuf;
use std::time::Duration;

use nb_api::control::{ControlState, StateResponse};
use nb_api::workspace::{Catalog, WorkspaceId, WorkspaceSpec};
use nb_api::{PageText, TabId};
use nb_cli::client::Endpoint;
use nb_cli::profiles::{self, Profile, WorkspacePaths};
use serde::Serialize;
use serde_json::Value;
use tokio::task::JoinSet;
use tokio::time::timeout;

use super::{Result, Target, state_at};

#[derive(Serialize)]
pub(super) struct Entry {
    #[serde(skip)]
    storage_id: Option<WorkspaceId>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    public_search: bool,
    profile: String,
    workspace: WorkspaceId,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    thread_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_instance_id: Option<String>,
}

impl Entry {
    pub(super) fn new(
        profile: String,
        spec: WorkspaceSpec,
        agent_instance_id: Option<String>,
    ) -> Self {
        Self {
            storage_id: None,
            public_search: false,
            profile,
            workspace: spec.id,
            name: spec.name,
            thread_id: spec.thread_id,
            agent_instance_id,
        }
    }
}

/// An unavailable profile occupies a single error row. An inaccessible workspace
/// does not prevent discovery of its siblings. Missing catalogs are legacy profiles.
fn entries(only: Option<String>) -> Result<Vec<(Entry, Option<WorkspacePaths>)>> {
    let mut rows = Vec::new();
    let ids = if let Some(id) = only {
        Profile::existing(&id)?;
        vec![id]
    } else {
        profiles::list()?
    };
    for id in ids {
        let loaded = Profile::existing(&id).and_then(|p| Ok((Catalog::read(&p.data)?, p)));
        let Ok((catalog, profile)) = loaded else {
            rows.push((Entry::new(id, WorkspaceSpec::default(), None), None));
            continue;
        };
        for spec in catalog.workspaces {
            let paths = profile.paths(&spec).ok();
            let mut entry = Entry::new(id.clone(), spec, catalog.agent_instance_id.clone());
            entry.public_search = catalog.public_search;
            entry.storage_id.clone_from(&catalog.storage_id);
            rows.push((entry, paths));
        }
    }
    Ok(rows)
}

/// Trusted app process only. No IPC while discovering sockets: the daemon
/// cannot finish opening a workspace until the app connects to native.sock.
#[derive(Serialize)]
pub(super) struct Host {
    #[serde(skip_serializing_if = "Option::is_none")]
    storage_id: Option<WorkspaceId>,
    #[serde(flatten)]
    entry: Entry,
    data: PathBuf,
    run: PathBuf,
    profile_data: PathBuf,
}

pub(super) fn hosts() -> Result<Vec<Host>> {
    Ok(entries(None)?
        .into_iter()
        .filter_map(|(entry, paths)| {
            let paths = paths?;
            paths.socket("native.sock").ok()?;
            paths.socket("control.sock").ok()?;
            Some(Host {
                storage_id: entry.storage_id.clone(),
                entry,
                profile_data: paths.profile_data,
                data: paths.data,
                run: paths.run,
            })
        })
        .collect())
}

#[derive(Serialize)]
pub(super) struct Workspace {
    #[serde(flatten)]
    entry: Entry,
    open: bool,
    control: Option<ControlState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mcp_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    generation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<nb_api::site::SiteTools>,
    #[serde(skip_serializing_if = "Option::is_none")]
    available_tools: Option<Vec<nb_api::ToolName>>,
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
    fn new(entry: Entry, state: Option<StateResponse>, error: Option<&'static str>) -> Self {
        let mut workspace = Self {
            entry,
            open: state.is_some(),
            control: None,
            mcp_port: None,
            generation: None,
            tools: None,
            available_tools: None,
            help: None,
            tabs: Vec::new(),
            error,
        };
        if let Some(state) = state {
            workspace.control = Some(state.control);
            workspace.mcp_port = state.mcp_port;
            workspace.generation = state.generation;
            workspace.tools = state.site_tools;
            workspace.available_tools = state.available_tools;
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

    async fn read(entry: Entry, paths: Option<WorkspacePaths>) -> Self {
        let Some(socket) = paths.and_then(|p| p.socket("control.sock").ok()) else {
            return Self::new(entry, None, Some("Cannot read this profile"));
        };
        let endpoint = Endpoint::Unix(socket);
        match timeout(Duration::from_millis(800), state_at(&endpoint)).await {
            Ok(Ok(state)) => Self::new(entry, state, None),
            Ok(Err(_)) => Self::new(entry, None, Some("Cannot read this profile")),
            Err(_) => Self::new(entry, None, Some("Profile did not respond")),
        }
    }
}

pub(super) async fn list(only: Option<String>) -> Result<Vec<Workspace>> {
    // Bound simultaneous socket use. One stalled daemon should not delay every other read.
    let mut pending = JoinSet::new();
    let mut rows = Vec::new();
    for (entry, paths) in entries(only)? {
        pending.spawn(Workspace::read(entry, paths));
        if pending.len() == 16
            && let Some(row) = pending.join_next().await
        {
            rows.push(row?);
        }
    }
    while let Some(row) = pending.join_next().await {
        rows.push(row?);
    }
    rows.sort_unstable_by(|a, b| {
        a.entry
            .profile
            .cmp(&b.entry.profile)
            .then_with(|| {
                b.entry
                    .workspace
                    .is_default()
                    .cmp(&a.entry.workspace.is_default())
            })
            .then_with(|| a.entry.workspace.cmp(&b.entry.workspace))
    });
    Ok(rows)
}

async fn preview(entry: Entry, tab: Tab) -> Option<(String, Value)> {
    let key = entry.workspace.key(&entry.profile);
    let target = Target {
        profile: entry.profile,
        workspace: Some(entry.workspace),
    };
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
    Some((key, image))
}

/// Only the explicit overview request reads images. Keep the profile state poll
/// independent of slow renderers and cap concurrent captures and aggregate output.
pub(super) async fn overview() -> Result<Value> {
    let mut pictures = serde_json::Map::new();
    let mut pending = JoinSet::new();
    let active = list(None).await?.into_iter().filter_map(|row| {
        if row.control != Some(ControlState::Agent) {
            return None;
        }
        let tab = row.tabs.into_iter().find(|tab| tab.active)?;
        Some((row.entry, tab))
    });
    for (entry, tab) in active.take(12) {
        pending.spawn(preview(entry, tab));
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
        let row = Workspace::new(
            Entry::new("work".into(), WorkspaceSpec::default(), None),
            Some(state),
            None,
        );
        assert_eq!(
            serde_json::to_value(row).unwrap(),
            json!({
                "profile":"work", "workspace":"default", "name":"default", "control":"help_requested", "open":true,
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
