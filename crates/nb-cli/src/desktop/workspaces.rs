//! One live workspace per profile. The list is a read-only view of existing daemons.
//! Keep URLs, credentials, and daemon error bodies out of the native profile picker.

use std::time::Duration;

use nb_api::control::{ControlState, StateResponse};
use nb_api::{PageText, TabId};
use nb_cli::profiles;
use serde::Serialize;
use serde_json::Value;
use tokio::task::JoinSet;
use tokio::time::timeout;

use super::{Result, Target};

#[derive(Serialize)]
struct Workspace {
    profile: String,
    open: bool,
    control: Option<ControlState>,
    help: Option<String>,
    tabs: Vec<Tab>,
    error: Option<&'static str>,
}

#[derive(Serialize)]
struct Tab {
    id: TabId,
    title: String,
    active: bool,
}

impl Workspace {
    fn new(profile: String, state: Option<StateResponse>, error: Option<&'static str>) -> Self {
        let mut workspace = Self {
            profile,
            open: state.is_some(),
            control: None,
            help: None,
            tabs: Vec::new(),
            error,
        };
        if let Some(state) = state {
            workspace.control = Some(state.control);
            workspace.help = state.help.map(|h| PageText(&h.message).to_string());
            workspace.tabs = state
                .tabs
                .into_iter()
                .map(|tab| Tab {
                    id: tab.id,
                    title: if tab.title == tab.url || tab.title.trim().is_empty() {
                        "Untitled tab".to_owned()
                    } else {
                        PageText(&tab.title).to_string()
                    },
                    active: tab.active,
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

pub(super) async fn list() -> Result<Value> {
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
    Ok(serde_json::to_value(rows)?)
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
                {"id":"t2", "title":"https://example.com/secret", "url":"https://example.com/secret", "active":true}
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
                    {"id":"t2", "title":"Untitled tab", "active":true}
                ]
            })
        );
    }
}
