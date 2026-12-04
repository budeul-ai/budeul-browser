//! What the relay asks the daemon's control state, and what the viewer page shows.

use nb_api::control::{ControlState, HelpRequest, LiveRole, LiveTokenId};
use serde::{Deserialize, Serialize};

use crate::token::TokenInfo;

/// The control state machine as the live view sees it. The daemon implements it.
pub trait InputGate: Send + Sync + 'static {
    /// May input from connections opened with this token reach the display now? Asked for
    /// every key, pointer and clipboard message of a `controller` token's connections (a
    /// `viewer` token's input is dropped without asking), so it must be cheap, such as one
    /// atomic read.
    fn may_send(&self, token: LiveTokenId) -> bool;
    /// Input from this token went through to the display (for the idle timer). Called once
    /// per message, right after the message was passed on.
    fn input_seen(&self, token: LiveTokenId);
    /// What the viewer page shows to the person with this token.
    fn view(&self, token: LiveTokenId) -> LiveView;
    /// The token's first live connection opened.
    fn opened(&self, token: &TokenInfo);
    /// The token's last live connection closed.
    fn closed(&self, token: LiveTokenId);
}

/// The control state as one token's person sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveView {
    pub control: ControlState,
    /// The person who holds input or paused the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    /// Whether this token's connections may type now.
    pub holds_input: bool,
    /// The agent's request while it waits for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<HelpRequest>,
}

/// `GET /v1/live/state`: the [`LiveView`] of the token the request carries, with who the
/// token is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveStateResponse {
    pub label: String,
    pub role: LiveRole,
    #[serde(flatten)]
    pub view: LiveView,
}
