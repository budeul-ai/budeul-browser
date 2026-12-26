//! Built-in tool types and the request envelope shared with public site tools.

mod act;
mod diagnostics;
mod extract;
mod find;
mod request_help;
mod snapshot;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub use act::{
    ActArgs, ActData, DialogOp, ECHO_CHARS, ElementTarget, HIDDEN, MAX_STEPS, Observe, PageEvent,
    Receipt, ScrollTo, Step, StepOutcome, StepStatus, TabOp, Until, UntilOutcome,
};
pub use diagnostics::{CookieEdit, CookieOp, DiagnosticOp, SameSite};
pub use extract::{ExtractArgs, ExtractData, ExtractWhat};
pub use find::{DEFAULT_FIND_LIMIT, FindArgs, FindData, FindMatch, MAX_FIND_LIMIT, Position};
pub use request_help::{
    HelpData, HelpReason, InputStage, MAX_HELP_MESSAGE_CHARS, RequestHelpArgs, SiteSeen,
};
pub use snapshot::{
    Cut, DialogKind, OpenDialog, OutOfView, PageHeader, SnapshotArgs, SnapshotData, SnapshotMode,
    View, bot_check_note,
};

use crate::{ApiError, CallId};

/// The toolset name: a model sees each tool as `browser__{tool}`.
pub const TOOLSET: &str = "browser";

/// The text budget of an observation when the call does not set `max_chars`.
pub const DEFAULT_MAX_CHARS: u32 = 20_000;
/// The largest `max_chars` a call may ask for.
pub const MAX_MAX_CHARS: u32 = 60_000;
/// The smallest `max_chars` a call may ask for.
pub const MIN_MAX_CHARS: u32 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum ToolName {
    Snapshot,
    Act,
    Find,
    Extract,
    RequestHelp,
    Plugin(crate::site::PluginTool),
}

impl TryFrom<String> for ToolName {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl From<ToolName> for String {
    fn from(value: ToolName) -> Self {
        value.as_str().to_owned()
    }
}

impl std::str::FromStr for ToolName {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if let Some(name) = Self::ALL.into_iter().find(|tool| tool.as_str() == value) {
            return Ok(name);
        }
        value.parse().map(Self::Plugin)
    }
}

impl ToolName {
    /// Ordinary workspaces keep the five native tools.
    pub const ALL: [ToolName; 5] = [
        ToolName::Snapshot,
        ToolName::Act,
        ToolName::Find,
        ToolName::Extract,
        ToolName::RequestHelp,
    ];

    /// The bare name, also the last segment of `POST /v1/tools/{tool}`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            ToolName::Snapshot => "snapshot",
            ToolName::Act => "act",
            ToolName::Find => "find",
            ToolName::Extract => "extract",
            ToolName::RequestHelp => "request_help",
            Self::Plugin(name) => name.as_str(),
        }
    }

    #[must_use]
    pub const fn is_plugin(self) -> bool {
        matches!(self, Self::Plugin(_))
    }

    /// The name a model sees, such as `browser__snapshot`.
    #[must_use]
    pub fn model_name(self) -> String {
        format!("{TOOLSET}__{}", self.as_str())
    }
}

/// The arguments of one tool, tied to its name and its result data.
pub trait Arguments: Serialize + DeserializeOwned {
    const TOOL: ToolName;
    type Data: Serialize + DeserializeOwned;

    /// Checks what the JSON schema cannot say, such as "exactly one of".
    fn check(&self) -> Result<(), ApiError>;
}

/// One tool call as the daemon receives it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolRequest<A> {
    pub call_id: CallId,
    /// Who calls, for logs and traces, for example `stonetread` or `claude-code`. At most
    /// [`MAX_CALLER_CHARS`] characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    pub arguments: A,
}

/// The longest `caller` of a tool call, in characters. It is kept with the call's trace.
pub const MAX_CALLER_CHARS: usize = 128;

impl<A> ToolRequest<A> {
    /// Check the shared envelope even when the tool name selects the argument type.
    pub fn check_caller(&self) -> Result<(), ApiError> {
        let caller = self.caller.as_deref().unwrap_or_default();
        if caller.len() > MAX_CALLER_CHARS && caller.chars().count() > MAX_CALLER_CHARS {
            return Err(ApiError::invalid_argument(format!(
                "caller is at most {MAX_CALLER_CHARS} characters"
            )));
        }
        Ok(())
    }
}

impl<A: Arguments> ToolRequest<A> {
    /// Checks what the JSON schema cannot say, of the call and of the tool's arguments.
    pub fn check(&self) -> Result<(), ApiError> {
        self.check_caller()?;
        self.arguments.check()
    }
}

/// Binary content only returned for explicit read requests.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Attachment {
    Image { base64: String },
    File { file_id: String, base64: String },
}

impl std::fmt::Debug for Attachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Attachment(<hidden>)")
    }
}

/// The result of a tool call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolResponse<D> {
    pub ok: bool,
    /// What the model reads.
    pub text: String,
    /// The same result for programs. Absent when the call failed before it produced one.
    pub data: Option<D>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachment: Option<Attachment>,
    pub error: Option<ApiError>,
}

impl<D> ToolResponse<D> {
    /// `ok` is `true` exactly when there is no error. The text keeps its line breaks and
    /// carries no other control character, whatever wrote it.
    pub fn new(text: String, data: Option<D>, error: Option<ApiError>) -> Self {
        Self {
            ok: error.is_none(),
            text: crate::text::guarded(text),
            data,
            attachment: None,
            error,
        }
    }
}

fn check_max_chars(max_chars: Option<u32>) -> Result<(), ApiError> {
    match max_chars {
        Some(max) if !(MIN_MAX_CHARS..=MAX_MAX_CHARS).contains(&max) => {
            Err(ApiError::invalid_argument(format!(
                "max_chars must be between {MIN_MAX_CHARS} and {MAX_MAX_CHARS}, not {max}"
            )))
        }
        _ => Ok(()),
    }
}

/// `Ok` when exactly one of `present` is true; else an error naming `fields`.
fn exactly_one(what: &str, fields: &str, present: &[bool]) -> Result<(), ApiError> {
    if present.iter().filter(|&&is| is).count() == 1 {
        Ok(())
    } else {
        Err(ApiError::invalid_argument(format!(
            "{what} needs exactly one of {fields}"
        )))
    }
}
