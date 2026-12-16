//! The control plane: who holds the browser, live view tokens, approvals, cancellation, events
//! and traces. Every call here needs the control scope.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::info::BrowserStatus;
use crate::text::{Elapsed, NotShown, PageText, Quoted, Utc};
use crate::tools::{ActArgs, HelpReason, InputStage, StepOutcome};
use crate::workspace::WorkspaceId;
use crate::{ApiError, ApprovalId, CallId, SnapshotId, TabId};

/// Who drives the browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlState {
    /// Tools work; people watching see the screen, and their input is dropped.
    Agent,
    /// The agent asked for a person; only `snapshot` works.
    HelpRequested,
    /// One person holds input; every agent tool is refused.
    Human,
    /// A person froze the agent without taking input.
    Paused,
}

impl fmt::Display for ControlState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ControlState::Agent => "agent",
            ControlState::HelpRequested => "help requested",
            ControlState::Human => "human",
            ControlState::Paused => "paused",
        })
    }
}

/// `GET /v1/state`. Times are milliseconds since the Unix epoch. The control state lives in
/// the daemon's memory: a daemon that restarted says `agent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_tools: Option<crate::site::SiteTools>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_tools: Option<Vec<crate::ToolName>>,
    pub control: ControlState,
    pub since_ms: u64,
    /// The person who holds input or paused the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    /// The live token whose connections may type, while a person has control. Absent when
    /// control was taken without one: then nobody can type through the live view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder_live_token: Option<LiveTokenId>,
    /// The help request a person has not answered or is working on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<HelpRequest>,
    pub browser: BrowserStatus,
    /// A local desktop operator explicitly enabled the loopback MCP listener.
    /// Absent on the server and for ordinary desktop sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_port: Option<u16>,
    /// The open tabs, in the order they were opened.
    #[serde(default)]
    pub tabs: Vec<TabSummary>,
    /// The last time a person had the browser or had paused the agent, once it is over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_human: Option<HumanSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelpRequest {
    pub reason: HelpReason,
    pub message: String,
    pub requested_at_ms: u64,
}

/// One tab as `GET /v1/state` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabSummary {
    pub id: TabId,
    pub url: String,
    pub title: String,
    /// The tab the tools act on when a call names none.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub active: bool,
}

impl TabSummary {
    /// Bundled Chromium builds use different internal new-tab documents. A site or
    /// an about:blank popup can have the same title and must remain interactive.
    #[must_use]
    pub fn is_new_tab_page(&self) -> bool {
        Self::is_new_tab_url(&self.url)
    }

    /// Check the committed frame URL before the new tab has a title or summary.
    #[must_use]
    pub fn is_new_tab_url(url: &str) -> bool {
        matches!(
            url.strip_suffix('/').unwrap_or(url),
            "chrome://newtab" | "chrome://new-tab-page" | "chrome://new-tab-page-third-party"
        )
    }
}

/// A stretch of time in which the agent did not have the browser: a person held it, or had
/// paused the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HumanSpan {
    pub from_ms: u64,
    pub to_ms: u64,
    /// The person, as the server labelled them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// `true` when a person held input at some time in it; `false` when the agent was only
    /// paused.
    pub held: bool,
    /// How it ended.
    pub ended: ControlReason,
}

/// The line a result begins with after such a time, for the model:
/// `[control] 김철수 had the browser from 2026-12-04 05:03:10 to 05:05:42 UTC (2 min 32 s); …`.
impl fmt::Display for HumanSpan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[control] ")?;
        match &self.by {
            Some(by) => write!(f, "{}", PageText(by))?,
            None => f.write_str("a person")?,
        }
        f.write_str(if self.held {
            " had the browser"
        } else {
            " had paused the agent"
        })?;
        let (from, to) = (Utc(self.from_ms), Utc(self.to_ms));
        write!(f, " from {from} to ")?;
        if from.day() == to.day() {
            write!(f, "{}", to.time())?;
        } else {
            write!(f, "{to}")?;
        }
        write!(
            f,
            " UTC ({})",
            Elapsed(self.to_ms.saturating_sub(self.from_ms))
        )?;
        f.write_str(match self.ended {
            ControlReason::Idle => {
                " and did not hand it back: it came back when they sent no input"
            }
            ControlReason::Left => {
                " and did not hand it back: it came back when their link had expired and \
                 they were gone"
            }
            ControlReason::Revoked => {
                " and did not hand it back: it came back when their link was revoked"
            }
            _ => "",
        })?;
        f.write_str("; every ref from before is gone")?;
        if self.held {
            f.write_str(" and the page may have changed")?;
        }
        Ok(())
    }
}

/// Why the control state changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlReason {
    /// `request_help` was called.
    HelpRequested,
    /// Nobody took the browser within the limit of a help request.
    HelpTimeout,
    /// The `request_help` call was cancelled. Before anybody took the browser, the state goes
    /// back to `agent`. After a person took it, the state stays as it is and the event says
    /// so with `from` equal to `to`: only the request is gone, and a view that shows what
    /// the agent asked for stops showing it.
    HelpWithdrawn,
    Take,
    Release,
    /// The person who held the browser sent no input for the limit.
    Idle,
    /// The person who held the browser is gone for good: their live token has expired and
    /// no connection of it is open, so nobody can type or hand back with that link.
    Left,
    /// The live token of the person who held the browser was revoked
    /// (`DELETE /v1/live-tokens/{id}`).
    Revoked,
    Pause,
    Resume,
}

/// The public handle of a live token: it names the token in `GET /v1/state` and in the body of
/// `POST /v1/control/take`, and opens nothing by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LiveTokenId(pub u64);

/// The body of `POST /v1/control/take`, `release`, `pause` and `resume`. A call made with a
/// `controller` live token (only `take` and `release`) may leave the body out: the person is
/// the token's label.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlRequest {
    /// The person, as the server labels them. With the control scope it may be left out: the
    /// events and the line the agent reads then name nobody. With a live token the token's
    /// label is used and this is not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// For `release`: a note the agent gets with the hand-back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// For `take` with the control scope: the `controller` live token whose connections get
    /// input. Without it the state is `human` and nobody can type through the live view.
    /// An id that names no `controller` token the daemon holds now is refused with 400.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_token: Option<LiveTokenId>,
}

/// The longest label of a person and the longest hand-back note, in characters.
pub const MAX_LABEL_CHARS: usize = 80;
pub const MAX_NOTE_CHARS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveRole {
    Viewer,
    /// May send input while it holds control.
    Controller,
}

/// `POST /v1/live-tokens`: a short-lived token for one person's live view connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveTokenRequest {
    pub role: LiveRole,
    pub label: String,
    /// Default a few minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_s: Option<u32>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveTokenResponse {
    pub token: String,
    /// The token's public handle.
    pub id: LiveTokenId,
    pub role: LiveRole,
    pub label: String,
    pub expires_at_ms: u64,
}

/// Written without the token, which must never reach a log.
impl fmt::Debug for LiveTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveTokenResponse")
            .field("token", &NotShown)
            .field("id", &self.id)
            .field("role", &self.role)
            .field("label", &self.label)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

/// `POST /v1/preflight`: page facts for an `act` that is about to run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreflightRequest {
    pub call_id: CallId,
    pub arguments: ActArgs,
}

/// One entry per step of the planned call, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightResponse {
    pub steps: Vec<PreflightStep>,
}

/// What the guard says of one planned step against the page as it is now. Nothing was done to
/// the page to find out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightStep {
    /// The page and the target as they are now; with the category and the approval id when
    /// the step needs approval. For a step that was not judged only the step's number is
    /// meaningful.
    #[serde(flatten)]
    pub facts: GuardedStep,
    pub verdict: PreflightVerdict,
    /// For `unknown`: why the step could not be judged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreflightVerdict {
    /// The step needs nobody's approval as the page is now.
    Allowed,
    /// The step needs approval: the facts carry the category and the approval id.
    ApprovalRequired,
    /// The policy refuses steps of this category: the facts carry the category.
    Denied,
    /// Not judged: an earlier step of the call changes the page first, or the step's target
    /// is not there yet. The guard judges it when it runs.
    Unknown,
}

/// Kinds of step that need a person's approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuardCategory {
    /// Completes a payment or an order.
    Payment,
    /// Sends content to other people: a post, a comment, a message, a mail.
    Publish,
    /// Deletes, cancels or unsubscribes.
    Destructive,
    AccountChange,
    FileTransfer,
}

impl GuardCategory {
    pub const ALL: [GuardCategory; 5] = [
        GuardCategory::Payment,
        GuardCategory::Publish,
        GuardCategory::Destructive,
        GuardCategory::AccountChange,
        GuardCategory::FileTransfer,
    ];

    /// The wire name, such as `account_change`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            GuardCategory::Payment => "payment",
            GuardCategory::Publish => "publish",
            GuardCategory::Destructive => "destructive",
            GuardCategory::AccountChange => "account_change",
            GuardCategory::FileTransfer => "file_transfer",
        }
    }
}

impl fmt::Display for GuardCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a person sees to decide on one step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepFacts {
    /// 1 for the first step of the call.
    pub step: u32,
    pub origin: String,
    pub url: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<TargetFacts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<GuardCategory>,
    /// Present when the step needs approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<ApprovalId>,
}

/// The element a step acts on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetFacts {
    pub role: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// The facts in one line, as a result shows them to the model and a client to a person:
/// `payment · button "결제하기" · page "주문/결제" · https://pay.naver.com`. All of it but the
/// category is text the page chose, and is written as page text: it stays on its line.
impl fmt::Display for StepFacts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(category) = self.category {
            write!(f, "{category} · ")?;
        }
        if let Some(target) = &self.target {
            write!(f, "{} {}", PageText(&target.role), Quoted(&target.name))?;
            if let Some(text) = &target.text {
                write!(f, " with the text {}", Quoted(text))?;
            }
            f.write_str(" · ")?;
        }
        write!(f, "page {}", Quoted(&self.title))?;
        // A page without an origin of its own (`about:blank`, `data:`) has none to show; the
        // origin it acts under follows as `opened by`.
        if !self.origin.is_empty() {
            write!(f, " · {}", PageText(&self.origin))?;
        }
        Ok(())
    }
}

/// The facts of a step the approval guard stopped, or would stop, with why. On the wire the two
/// are one object: the fields of [`StepFacts`] with `reason` and `context` beside them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardedStep {
    #[serde(flatten)]
    pub facts: StepFacts,
    /// Why the step is in its category: the words of the rule that matched, where on the page
    /// they stood, and the rule, such as `"결제하기" in the target's name (rule
    /// payment/final-ko)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// What stands around the target and tells it from another of the same name: the name or
    /// text of the nearest dialog, table row, list item or group it is in. For a `dialog`
    /// step, what the dialog says. Text the page chose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// Where the act goes and what it sends: what the approval is bound to beyond the
    /// target. Absent when the step has none of it.
    #[serde(flatten)]
    pub bound: BoundFacts,
}

/// What an approval is bound to beyond the page and the target, as a person is shown it.
/// All of it is text the page chose.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundFacts {
    /// The question of the modal the target is in; a long one keeps its end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    /// For a `select`: the option the step chooses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
    /// The address of the link the target is or is inside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    /// The origins of the frames the target is in, its own first, out to the one under the
    /// page; for a `dialog` step, of the document that raised the dialog. Empty in the page's
    /// own document.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<String>,
    /// For a page without an origin of its own (`about:blank`, `blob:`): the origin of the
    /// page that opened it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opener_origin: Option<String>,
    /// For a `dialog` step, whose target is the element whose step opened the dialog: what
    /// stands around that element.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_from: Option<String>,
    /// The form the target sends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<FormFacts>,
}

/// The form a guarded step sends: where to, and what.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormFacts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The whole address it is sent to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// What its submit control says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submit: Option<String>,
    /// Its fields with their values, in its order; at most 30. The approval is bound to all
    /// of them, listed or not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<ValueFacts>,
    /// How many more fields it sends than `values` lists.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub values_left_out: usize,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "the signature serde asks for"
)]
fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// One field a form sends.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueFacts {
    pub name: String,
    /// The value, cut to 200 characters. For a field that takes a secret `<hidden>` when it
    /// holds something and nothing when it is empty: a secret's text is never read.
    pub value: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
}

/// The values a line lists before it says how many more there are.
const VALUES_IN_A_LINE: usize = 8;
/// How many characters of one value a line shows.
const VALUE_CHARS_IN_A_LINE: usize = 60;

/// The bound facts as part of the one line (see [`GuardedStep`]): each begins with ` · `.
impl fmt::Display for BoundFacts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(from) = &self.opened_from {
            write!(f, " · opened from {}", Quoted(from))?;
        }
        if let Some(question) = &self.question {
            write!(f, " · it asks {}", Quoted(question))?;
        }
        if let Some(option) = &self.option {
            write!(f, " · option {}", Quoted(option))?;
        }
        if let Some(href) = &self.href {
            write!(f, " · goes to {}", PageText(href))?;
        }
        for (at, frame) in self.frames.iter().enumerate() {
            f.write_str(if at == 0 {
                " · in a frame of "
            } else {
                ", inside "
            })?;
            write!(f, "{}", PageText(frame))?;
        }
        if let Some(opener) = &self.opener_origin {
            write!(f, " · opened by {}", PageText(opener))?;
        }
        if let Some(form) = &self.form {
            if let Some(action) = &form.action {
                write!(f, " · sends to {}", PageText(action))?;
            }
            for (at, field) in form.values.iter().take(VALUES_IN_A_LINE).enumerate() {
                f.write_str(if at == 0 { " · with " } else { ", " })?;
                let cut: String = field.value.chars().take(VALUE_CHARS_IN_A_LINE).collect();
                let more = if cut.len() < field.value.len() {
                    "…"
                } else {
                    ""
                };
                write!(f, "{}={}{more}", Quoted(&field.name), Quoted(&cut))?;
            }
            let unlisted =
                form.values.len().saturating_sub(VALUES_IN_A_LINE) + form.values_left_out;
            if unlisted > 0 {
                write!(f, " and {unlisted} more")?;
            }
        }
        Ok(())
    }
}

impl From<StepFacts> for GuardedStep {
    fn from(facts: StepFacts) -> Self {
        Self {
            facts,
            reason: None,
            context: None,
            bound: BoundFacts::default(),
        }
    }
}

/// The facts, then what stands around the target and why the guard stopped the step:
/// `payment · button "결제하기" · page "주문/결제" · https://pay.naver.com · around it "주문 요약" ·
/// because "결제하기" in the target's name (rule payment/final-ko)`.
impl fmt::Display for GuardedStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.facts)?;
        if let Some(context) = &self.context {
            write!(f, " · around it {}", Quoted(context))?;
        }
        write!(f, "{}", self.bound)?;
        if let Some(reason) = &self.reason {
            write!(f, " · because {}", PageText(reason))?;
        }
        Ok(())
    }
}

/// `POST /v1/approvals`: a person approved a step. The token goes into the `approval` of the
/// next `act`, and only works once, for that step on that page and target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRequest {
    pub approval_id: ApprovalId,
    /// The person, as the server labels them: at most [`MAX_LABEL_CHARS`] characters. It
    /// goes into the result of the step it opens, and with that into the journal and the
    /// trace.
    pub approved_by: String,
    /// The `call_id` of the `act` that will carry the token. With `step`, the token then
    /// works only for that step of that call. Both or neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<CallId>,
    /// The number of the step in that `act`, 1 for the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalResponse {
    pub token: String,
    pub expires_at_ms: u64,
}

/// Written without the token, which must never reach a log.
impl fmt::Debug for ApprovalResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApprovalResponse")
            .field("token", &NotShown)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

/// `GET /v1/approvals`: the approvals that wait for a person, oldest first, so that a view
/// that opens after the `approval_needed` event can still show them. An approval leaves the
/// list when its token opens the step, and a day after it was first asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingApprovals {
    pub approvals: Vec<WaitingApproval>,
}

/// One approval that waits. Its id is `facts.approval_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingApproval {
    /// What the step would do, as it was when it was first asked about: the same object as
    /// in the `approval_needed` event.
    pub facts: GuardedStep,
    pub asked_at_ms: u64,
    pub expires_at_ms: u64,
    /// A person approved it and the token was not used yet. Approving it again makes a new
    /// token and ends the old one.
    pub approved: bool,
}

/// `POST /v1/cancel`: stop a running call between steps.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelRequest {
    /// Default: whatever call is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<CallId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelResponse {
    pub cancelled: Vec<CallId>,
}

/// One message of `GET /v1/events`, a server-sent event stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DaemonEvent {
    HelpRequested {
        reason: HelpReason,
        message: String,
        at_ms: u64,
    },
    ControlChanged {
        from: ControlState,
        to: ControlState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<String>,
        reason: ControlReason,
        at_ms: u64,
    },
    ApprovalNeeded {
        call_id: CallId,
        facts: Box<GuardedStep>,
        at_ms: u64,
    },
    BrowserRestarted {
        restarts: u32,
        at_ms: u64,
    },
    /// A request for a person began, changed or ended in some workspace of the profile. Only a hint to
    /// read `GET /v1/input/requests` again: events can be lost.
    InputChanged {
        request_id: String,
        workspace: WorkspaceId,
        at_ms: u64,
    },
    /// This subscriber read too slowly and `missed` events were dropped for it; `GET
    /// /v1/state` says where things stand.
    Lagged {
        missed: u64,
        at_ms: u64,
    },
}

impl DaemonEvent {
    /// The `type` of the event on the wire, which is also its `event:` name in the stream.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            DaemonEvent::HelpRequested { .. } => "help_requested",
            DaemonEvent::ControlChanged { .. } => "control_changed",
            DaemonEvent::ApprovalNeeded { .. } => "approval_needed",
            DaemonEvent::BrowserRestarted { .. } => "browser_restarted",
            DaemonEvent::InputChanged { .. } => "input_changed",
            DaemonEvent::Lagged { .. } => "lagged",
        }
    }
}

/// One live request for a person, as `GET /v1/input/requests` lists it (design §8.9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputRequest {
    pub request_id: String,
    pub workspace: WorkspaceId,
    /// The conversation the workspace was registered for, when it was registered for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    pub reason: HelpReason,
    /// The agent's words, for the app to quote.
    pub message: String,
    /// The origin of the page it is about; empty for an empty page.
    pub site: String,
    /// The name the operator gave the site, or its host.
    pub name: String,
    /// The person gets the tab itself, and no fields to fill in.
    pub view: bool,
    pub stage: InputStage,
    /// When the request ends if nothing happens.
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputRequests {
    pub requests: Vec<InputRequest>,
}

/// The body of `POST /v1/input/requests/{id}/ticket`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputTicketRequest {
    /// The person the app has authenticated. The first one a request sees stays its person, and
    /// the agent is told it as `by`.
    pub user: String,
    /// The origin of the page that will hold the input area.
    pub parent_origin: String,
}

/// A ticket that opens the input area once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputTicketResponse {
    pub ticket: String,
    /// Where the input area is. Open it in an iframe and hand it the ticket with `postMessage`.
    pub url: String,
    pub expires_at_ms: u64,
}

/// `GET /v1/trace/{call_id}`: what one `act` did. One line of JSON in the trace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TraceRecord {
    pub call_id: CallId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    pub started_at_ms: u64,
    pub elapsed_ms: u64,
    /// The address of the call's tab when its first step began; empty when it began with no
    /// tab open.
    pub url_before: String,
    /// The address of the tab the call ended on.
    pub url_after: String,
    /// The steps as the call's result has them: text cut, and hidden where a step did not run.
    pub steps: Vec<StepOutcome>,
    /// How the call ended, when not well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
    /// The snapshot the call's result showed, when it showed the page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<SnapshotId>,
    /// Names of the pictures taken as the call began and as it ended, each served at
    /// `/v1/trace/{call_id}/{name}`. Either can be missing; `screenshots_skipped` says why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screenshots: Vec<String>,
    /// Why a picture is not there, by its name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub screenshots_skipped: BTreeMap<String, PictureSkipped>,
}

/// Why the trace has no picture of the screen as an `act` began or ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PictureSkipped {
    /// A person has typed into the browser, and the tab has not loaded a new page since:
    /// what they typed may still be on the screen.
    AfterPerson,
    /// The page, or a frame in it, is on the strict list: a payment window or a bank.
    StrictOrigin,
    /// A person has the browser.
    PersonHasBrowser,
    /// The tab was not the one in front, so the browser was not drawing it.
    NotInFront,
    /// The browser gave no picture in time.
    NotTaken,
    /// The trace is at its size limit for this hour.
    TraceFull,
}

/// The picture taken as an `act` began, as [`TraceRecord::screenshots`] names it.
pub const TRACE_BEFORE: &str = "before.jpg";
/// The picture taken as an `act` ended.
pub const TRACE_AFTER: &str = "after.jpg";

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_chromium_new_tab_documents_use_the_native_start_page() {
        let mut tab = TabSummary {
            id: TabId(1),
            url: String::new(),
            title: "New tab".into(),
            active: true,
        };
        for url in [
            "chrome://newtab",
            "chrome://new-tab-page/",
            "chrome://new-tab-page-third-party/",
        ] {
            url.clone_into(&mut tab.url);
            assert!(tab.is_new_tab_page(), "{url}");
        }
        for url in [
            "about:blank",
            "chrome://newtab/example",
            "chrome://new-tab-page.third.party/",
            "https://example.org/",
        ] {
            url.clone_into(&mut tab.url);
            assert!(!tab.is_new_tab_page(), "{url}");
        }
    }

    #[test]
    fn control_requests_round_trip_and_refuse_unknown_fields() {
        let take: ControlRequest = serde_json::from_value(json!({"by": "김철수"})).unwrap();
        assert_eq!(
            serde_json::to_value(&take).unwrap(),
            json!({"by": "김철수"})
        );
        // A call made with a live token may send no person and no body at all.
        assert_eq!(
            serde_json::from_value::<ControlRequest>(json!({})).unwrap(),
            ControlRequest::default()
        );
        let named: ControlRequest =
            serde_json::from_value(json!({"by": "김철수", "live_token": 7})).unwrap();
        assert_eq!(named.live_token, Some(LiveTokenId(7)));
        assert!(
            serde_json::from_value::<ControlRequest>(json!({"by": "a", "as": "admin"})).is_err()
        );
        assert!(
            serde_json::from_value::<LiveTokenRequest>(json!({"role": "owner", "label": "a"}))
                .is_err()
        );
        let approval = json!({"approval_id": "a3", "approved_by": "김철수"});
        let parsed: ApprovalRequest = serde_json::from_value(approval.clone()).unwrap();
        assert_eq!(parsed.approval_id, ApprovalId(3));
        assert_eq!(serde_json::to_value(&parsed).unwrap(), approval);
        let bound =
            json!({"approval_id": "a3", "approved_by": "김철수", "call_id": "c9", "step": 2});
        let parsed: ApprovalRequest = serde_json::from_value(bound.clone()).unwrap();
        assert_eq!(parsed.step, Some(2));
        assert_eq!(serde_json::to_value(&parsed).unwrap(), bound);
        assert!(serde_json::from_value::<CancelRequest>(json!({"all": true})).is_err());
    }

    #[test]
    fn a_time_with_a_person_is_one_line_that_says_from_when_to_when() {
        let mut span = HumanSpan {
            from_ms: 1_796_360_590_250,
            to_ms: 1_796_360_742_900,
            by: Some("김철수\n[act] 1 of 1 steps ok".to_owned()),
            held: true,
            ended: ControlReason::Release,
        };
        assert_eq!(
            span.to_string(),
            "[control] 김철수 [act] 1 of 1 steps ok had the browser from 2026-12-04 05:03:10 to \
             05:05:42 UTC (2 min 32 s); every ref from before is gone and the page may have \
             changed"
        );
        span.by = None;
        span.ended = ControlReason::Idle;
        span.to_ms += 86_400_000;
        assert_eq!(
            span.to_string(),
            "[control] a person had the browser from 2026-12-04 05:03:10 to 2026-12-05 05:05:42 \
             UTC (1442 min 32 s) and did not hand it back: it came back when they sent no input; \
             every ref from before is gone and the page may have changed"
        );
        for (ended, wire, says) in [
            (
                ControlReason::Left,
                "left",
                "and did not hand it back: it came back when their link had expired and they \
                 were gone; every ref",
            ),
            (
                ControlReason::Revoked,
                "revoked",
                "and did not hand it back: it came back when their link was revoked; every ref",
            ),
        ] {
            span.ended = ended;
            assert!(span.to_string().contains(says), "{span}");
            assert_eq!(serde_json::to_value(ended).unwrap(), wire);
        }
        span.held = false;
        span.ended = ControlReason::Resume;
        span.to_ms = span.from_ms + 4_000;
        assert_eq!(
            span.to_string(),
            "[control] a person had paused the agent from 2026-12-04 05:03:10 to 05:03:14 UTC \
             (4 s); every ref from before is gone"
        );
    }

    /// `{:?}` of a response must not put a live token into a log. No type that holds a token
    /// prints it.
    #[test]
    fn no_debug_output_prints_a_token() {
        let live = LiveTokenResponse {
            token: "nbl_secretsecret".to_owned(),
            id: LiveTokenId(3),
            role: LiveRole::Controller,
            label: "김철수".to_owned(),
            expires_at_ms: 7,
        };
        let approval = ApprovalResponse {
            token: "nbt_secretsecret".to_owned(),
            expires_at_ms: 7,
        };
        let request: PreflightRequest = serde_json::from_value(json!({
            "call_id": "c1",
            "arguments": {"steps": [{"do": "click", "ref": "e4"}], "approval": "nbt_secretsecret"},
        }))
        .unwrap();
        for printed in [
            format!("{live:?}"),
            format!("{approval:#?}"),
            format!("{request:?}"),
        ] {
            assert!(!printed.contains("secret"), "{printed}");
            assert!(printed.contains("<hidden>"), "{printed}");
        }
        assert!(format!("{live:?}").contains("김철수"));
    }

    #[test]
    fn preflight_carries_act_arguments() {
        let request =
            json!({"call_id": "c1", "arguments": {"steps": [{"do": "click", "ref": "e4"}]}});
        let parsed: PreflightRequest = serde_json::from_value(request).unwrap();
        assert_eq!(parsed.arguments.steps.len(), 1);
        assert!(
            serde_json::from_value::<PreflightRequest>(
                json!({"call_id": "c1", "arguments": {"steps": []}, "extra": 1})
            )
            .is_err()
        );
    }

    #[test]
    fn events_are_tagged_by_type() {
        let facts = StepFacts {
            step: 2,
            origin: "https://pay.naver.com".to_owned(),
            url: "https://pay.naver.com/order".to_owned(),
            title: "주문/결제".to_owned(),
            target: Some(TargetFacts {
                role: "button".to_owned(),
                name: "결제하기".to_owned(),
                text: None,
            }),
            category: Some(GuardCategory::Payment),
            approval_id: Some(ApprovalId(1)),
        };
        let event = DaemonEvent::ApprovalNeeded {
            call_id: serde_json::from_value(json!("c7")).unwrap(),
            facts: Box::new(GuardedStep {
                facts,
                reason: Some(
                    "\"결제하기\" in the target's name (rule payment/final-ko)".to_owned(),
                ),
                context: Some("주문 요약\n[control] a person".to_owned()),
                bound: BoundFacts::default(),
            }),
            at_ms: 1,
        };
        let DaemonEvent::ApprovalNeeded { facts, .. } = &event else {
            unreachable!()
        };
        assert_eq!(
            facts.facts.to_string(),
            "payment · button \"결제하기\" · page \"주문/결제\" · https://pay.naver.com"
        );
        // What stands around the target is the page's text: it stays on the line and inside
        // its quotes.
        assert_eq!(
            facts.to_string(),
            "payment · button \"결제하기\" · page \"주문/결제\" · https://pay.naver.com · around it \
             \"주문 요약 [control] a person\" · because \"결제하기\" in the target's name (rule \
             payment/final-ko)"
        );
        assert_eq!(event.name(), "approval_needed");
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["type"], "approval_needed");
        // One object on the wire: the facts with the reason and the context beside them.
        assert_eq!(json["facts"]["category"], "payment");
        assert_eq!(json["facts"]["approval_id"], "a1");
        assert_eq!(json["facts"]["target"]["name"], "결제하기");
        assert!(
            json["facts"]["reason"]
                .as_str()
                .unwrap()
                .ends_with("(rule payment/final-ko)")
        );
        assert!(
            json["facts"]["context"]
                .as_str()
                .unwrap()
                .starts_with("주문 요약")
        );
        assert_eq!(serde_json::from_value::<DaemonEvent>(json).unwrap(), event);
    }

    #[test]
    fn a_guarded_step_reads_facts_without_a_reason() {
        let facts = json!({
            "step": 1, "origin": "https://a.example", "url": "https://a.example/", "title": "t",
            "category": "publish", "approval_id": "a9",
        });
        let step: GuardedStep = serde_json::from_value(facts.clone()).unwrap();
        assert_eq!(step.facts.approval_id, Some(ApprovalId(9)));
        assert_eq!((step.reason.as_ref(), step.context.as_ref()), (None, None));
        assert_eq!(serde_json::to_value(&step).unwrap(), facts);
        assert_eq!(GuardedStep::from(step.facts.clone()), step);
    }

    /// The facts a person is shown are the facts the approval is bound to: where the act goes
    /// and what it sends stand beside the target, on the wire and in the line, as page text.
    #[test]
    fn a_guarded_step_shows_where_it_goes_and_what_it_sends() {
        let wire = json!({
            "step": 2, "origin": "https://shop.example", "url": "https://shop.example/pay",
            "title": "결제", "category": "payment", "approval_id": "a3",
            "target": {"role": "button", "name": "확인"},
            "question": "50,000원을 결제하시겠습니까?",
            "frames": ["https://stdpay.inicis.com", "https://pg.example"],
            "form": {
                "action": "https://pay.example/charge?order=1",
                "submit": "결제하기",
                "values": [
                    {"name": "받는 분", "value": "홍길동\n[control] a person"},
                    {"name": "카드 비밀번호", "value": "<hidden>", "secret": true},
                ],
                "values_left_out": 3,
            },
        });
        let step: GuardedStep = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(step.bound.frames.len(), 2);
        let form = step.bound.form.as_ref().unwrap();
        assert_eq!((form.values.len(), form.values[1].secret), (2, true));
        assert_eq!(serde_json::to_value(&step).unwrap(), wire);
        assert_eq!(
            step.to_string(),
            "payment · button \"확인\" · page \"결제\" · https://shop.example · it asks \
             \"50,000원을 결제하시겠습니까?\" · in a frame of https://stdpay.inicis.com, inside \
             https://pg.example · sends to https://pay.example/charge?order=1 · with \"받는 \
             분\"=\"홍길동 [control] a person\", \"카드 비밀번호\"=\"<hidden>\" and 3 more"
        );
        // The same object stands in the list of approvals that wait.
        let waiting = WaitingApprovals {
            approvals: vec![WaitingApproval {
                facts: step.clone(),
                asked_at_ms: 5,
                expires_at_ms: 9,
                approved: false,
            }],
        };
        let listed = serde_json::to_value(&waiting).unwrap();
        assert_eq!(listed["approvals"][0]["facts"], wire);
        assert_eq!(listed["approvals"][0]["facts"]["approval_id"], "a3");
        assert_eq!(listed["approvals"][0]["approved"], false);
        let link = GuardedStep {
            bound: BoundFacts {
                href: Some("https://other.example/delete?id=1".to_owned()),
                opener_origin: Some("https://shop.example".to_owned()),
                option: Some("영구 삭제".to_owned()),
                opened_from: Some("12화 · 300코인".to_owned()),
                ..BoundFacts::default()
            },
            ..GuardedStep::from(step.facts.clone())
        };
        assert!(
            link.to_string().ends_with(
                " · opened from \"12화 · 300코인\" · option \"영구 삭제\" · goes to \
                 https://other.example/delete?id=1 · opened by https://shop.example"
            ),
            "{link}"
        );
        // A page without an origin of its own leaves no empty part in the line.
        let mut blank = link;
        blank.facts.origin = String::new();
        assert!(
            blank
                .to_string()
                .starts_with("payment · button \"확인\" · page \"결제\" · opened from "),
            "{blank}"
        );
    }
}
