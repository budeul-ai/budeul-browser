//! The input area: where a person types what a site asks for, without the agent, the chat app
//! or anything between them and the daemon seeing it (design §8.9).
//!
//! This crate owns the tickets, the sessions, the keys, the page and its routes. It knows
//! nothing of tabs or of who has the browser: the daemon gives it a [`Door`] per request,
//! through which it passes on what the person does ([`Knock`]) and learns what they see
//! ([`Sees`]).
//!
//! ```text
//! app --issue()--> ticket --postMessage--> page --open--> session
//! page <--state-- Shown <--watch-- daemon        page --submit--> What::Submit --> daemon
//! page <--scene-- Scene <--watch-- daemon        page ----act---> What::Act -----> daemon
//! ```
//!
//! The second line is the fields of a registered sign-in, the third the tab itself.

mod area;
mod http;
mod seal;
mod settings;

pub use area::{Door, Input};
pub use http::{MAX_BODY, router};
pub use settings::{Settings, SettingsError};

use nb_api::Credentials;
use nb_api::view::{Act, Scene};
use serde::Serialize;
use tokio::sync::{oneshot, watch};

/// What the page shows. `version` moves whenever something is sent or changes, so that a
/// message typed for an earlier one does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    pub version: u32,
    pub stage: Stage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Stage {
    Login {
        tries_left: u8,
        #[serde(skip_serializing_if = "Option::is_none")]
        note: Option<Note>,
    },
    Code {
        min: u8,
        max: u8,
        tries_left: u8,
        #[serde(skip_serializing_if = "Option::is_none")]
        note: Option<Note>,
    },
    /// The site waits for the person's phone.
    Approve,
    /// The tab itself, as the [`Scene`] has it.
    View,
    /// The daemon types, or waits for the site, or cleans up.
    Working,
    Ended {
        how: Ended,
    },
}

/// Why the same fields are shown again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Note {
    /// The site shows its page again: it did not take what it got.
    Again,
    /// Nothing was sent, since the page changed.
    Unsent,
    /// Nothing was sent, since the agent was still busy.
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    LeftLoginPage,
    StillOnLoginPage,
    Unknown,
    /// The person was done with the tab and gave it back.
    Done,
    /// The person or their app ended it.
    Closed,
    /// Its time was over.
    Expired,
    /// The tab could not be cleared, and the browser closed the workspace.
    Failed,
}

/// What a person who was let in sees, now and from now on.
#[derive(Debug)]
pub struct Sees {
    pub shown: watch::Receiver<Shown>,
    pub scene: watch::Receiver<Scene>,
}

/// What a person does, for the daemon. `session` is who did it: the daemon listens to the last
/// one it let in.
#[derive(Debug)]
pub struct Knock {
    pub session: String,
    pub what: What,
}

#[derive(Debug)]
pub enum What {
    Open {
        user: String,
        /// What to show from now on. Dropped when the person may not come in.
        reply: oneshot::Sender<Sees>,
    },
    Submit {
        version: u32,
        values: Credentials,
        /// Whether it was taken. Taken means that `version` is over.
        reply: oneshot::Sender<bool>,
    },
    /// What the person does in the tab, in order.
    Act(Vec<Act>),
    /// The person is done with the tab.
    Done,
    /// The person typed something.
    Touch,
    Close,
}
