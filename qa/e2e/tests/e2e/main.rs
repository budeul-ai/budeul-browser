//! The end-to-end cases, one module per group of fixture pages. `scripts/e2e.sh` runs them one at a
//! time against the container; see the crate's documentation.

mod adaptive;
mod api;
mod approvals;
mod blocked;
mod cli;
mod control;
mod covered;
mod dialogs;
mod forms;
mod frames;
mod guard;
mod help;
mod http;
mod image;
mod index;
mod live;
mod long_page;
mod mcp;
mod navigation;
mod policy;
mod popups;
mod reading;
mod real;
mod refs;
mod secrets;
mod selects;
mod shadow;
mod states;
mod trace;
mod unnamed;
mod users;
mod waits;

use std::process::Output;

use nb_api::tools::{ActData, PageEvent, PageHeader, Receipt, StepOutcome};
use nb_api::{Ref, TabId};
use nb_e2e::env;
use tokio::process::Command;

/// The user that stands in for the agent inside the container: nobody, as in `scripts/common.sh`.
const AGENT_USER: &str = "65534:65534";

/// The container under test.
fn container() -> String {
    env()
        .container
        .clone()
        .expect("NODEUL_BROWSER_E2E_CONTAINER names the container under test")
}

/// `podman exec` in the container under test, as `user` or as the image's user (the daemon's).
async fn exec(user: Option<&str>, args: &[&str]) -> Output {
    let mut command = Command::new("podman");
    command.arg("exec");
    if let Some(user) = user {
        command.args(["--user", user]);
    }
    command
        .arg(container())
        .args(args)
        .output()
        .await
        .unwrap_or_else(|error| panic!("cannot run podman: {error}"))
}

/// Calls `check` with every string in `value`, keys left out.
fn strings(value: &serde_json::Value, check: &mut impl FnMut(&str)) {
    match value {
        serde_json::Value::String(string) => check(string),
        serde_json::Value::Array(items) => items.iter().for_each(|item| strings(item, check)),
        serde_json::Value::Object(map) => map.values().for_each(|item| strings(item, check)),
        _ => {}
    }
}

/// The page an `act` ended on, from its observation.
fn page(data: &ActData) -> &PageHeader {
    &data
        .observation
        .as_ref()
        .expect("an observation; the act asked for one")
        .page
}

/// The navigation a step reports: its URL and whether it stayed in the document.
fn navigation(step: &StepOutcome) -> Option<(&str, bool)> {
    step.receipts.iter().find_map(|receipt| match receipt {
        Receipt::Navigation {
            url,
            within_document,
        } => Some((url.as_str(), *within_document)),
        _ => None,
    })
}

/// The ref a step was rebound from and to.
fn rebound(step: &StepOutcome) -> Option<(Ref, Ref)> {
    step.receipts.iter().find_map(|receipt| match receipt {
        Receipt::Rebound { from, to } => Some((*from, *to)),
        _ => None,
    })
}

/// The tabs the batch saw open as popups, with their URLs.
fn popups(data: &ActData) -> Vec<(TabId, &str)> {
    data.events
        .iter()
        .filter_map(|event| match event {
            PageEvent::Popup { tab, url, .. } => Some((*tab, url.as_str())),
            _ => None,
        })
        .collect()
}
