//! The places where a person's say comes in. [`AgentOnly`] always says yes; the daemon puts
//! the control state machine and the approval guard behind the same trait.

use nb_api::control::{ControlState, GuardedStep, HumanSpan, StepFacts};
use nb_api::tools::{OpenDialog, Receipt};
use nb_api::{ApiError, CallId, ToolName};

use crate::wait::People;

/// What an `act` step is about to do, for the approval guard. Everything here was read from
/// the live page in the round trip in which the step checked its target, not from an earlier
/// capture: an approval is about what is about to be clicked.
#[derive(Clone, PartialEq, Eq)]
pub struct StepSite {
    /// The call the step belongs to.
    pub call: CallId,
    /// The facts a person would be shown: the step's number, the page, the target. The guard
    /// adds the category and the approval id. A `tab new` with no tab open has no page: its
    /// origin, address and title are empty.
    pub facts: StepFacts,
    /// What the step is, such as `click e12` or `press Enter`. The Enter inside the text of
    /// a `type` step is asked about by itself, as `press Enter`, with the element that has
    /// the focus at that moment.
    pub step: String,
    /// What kind of step it is.
    pub action: Action,
    /// The driver's number of the top document of the step's tab; 0 when there is no page. A
    /// new document, also at the same address, has a new number, and numbers are not used
    /// again while the daemon runs.
    pub document: u64,
    /// More of the target than the facts say, when the step has one.
    pub target: Option<TargetSite>,
    /// The form the target belongs to, when it is in one; for an Enter in a field outside
    /// any form, what the nearest button after it says ([`FormSite::implied`]).
    pub form: Option<FormSite>,
    /// For a `dialog` step: the dialog it answers. Its `target` is then the element whose
    /// step opened the dialog, with the frames of the document that raised it; a dialog no
    /// step is known to have opened has a target with nothing but those frames.
    pub dialog: Option<OpenDialog>,
    /// For a `press`: the key as the step wrote it, without its modifiers (`Enter`, `e`).
    pub key: String,
    /// For a page without an origin of its own (`about:blank`, `blob:`, `data:`): the origin
    /// of the page that opened it.
    pub opener_origin: Option<String>,
    /// The token the call brought for its guarded step, if any.
    pub approval: Option<String>,
}

/// Written without the token, which must never reach a log.
impl std::fmt::Debug for StepSite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StepSite")
            .field("call", &self.call)
            .field("facts", &self.facts)
            .field("step", &self.step)
            .field("action", &self.action)
            .field("document", &self.document)
            .field("target", &self.target)
            .field("form", &self.form)
            .field("dialog", &self.dialog)
            .field("key", &self.key)
            .field("opener_origin", &self.opener_origin)
            .field(
                "approval",
                &self.approval.as_ref().map(|_| nb_api::NotShown),
            )
            .finish()
    }
}

/// What kind of step the guard is asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Click,
    Upload,
    /// An Enter without modifiers with the focus in the target: of a `press`, or inside the
    /// text of a `type`.
    PressEnter,
    /// A Space without modifiers of a `press`, which presses the button that has the focus.
    PressSpace,
    /// Any other key or chord of a `press`, an Enter with modifiers included (`Control+Enter`
    /// sends in most fields people write messages in). [`StepSite::key`] names the key.
    PressKey(Held),
    Select,
    /// The box or switch is clicked to become `checked`.
    Check {
        checked: bool,
    },
    Fill,
    Type,
    /// The answer to the dialog in [`StepSite::dialog`]; `accept` says which answer.
    Dialog {
        accept: bool,
    },
    /// `goto`, `back`, `forward`, `reload` and `tab new`: the page is left or a tab opened.
    Navigate,
}

/// The modifier keys held with the key of a `press`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one for each modifier key, as the guard takes them"
)]
pub struct Held {
    pub ctrl: bool,
    pub meta: bool,
    pub alt: bool,
    pub shift: bool,
}

/// What the page script read of a step's target beyond its role, name and text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TargetSite {
    /// The element's tag, such as `button` or `a`.
    pub tag: String,
    /// The `type` attribute of an `input` or a `button`, lower case; empty without one.
    pub input_type: String,
    /// The address of the link the target is or is inside, resolved.
    pub href: Option<String>,
    /// The `download` attribute of that link: the file name it asks for, empty when the
    /// attribute has no value.
    pub download: Option<String>,
    /// What stands around the target and tells it from another of the same name: the name,
    /// or else the text, of the nearest dialog, table row, list item, group or article it is
    /// in.
    pub context: Option<String>,
    /// The origin of the frame the target is in, when that is not the page's own.
    pub frame_origin: Option<String>,
    /// The origins of the frames that hold the target, from its own frame out to the one
    /// right under the top page; empty in the top document. A frame without an origin of
    /// its own (`about:blank`, `srcdoc`) is listed by the origin of the frame around it. For
    /// a target that is a frame element itself, the frame it holds comes first: a click on
    /// it goes in there.
    pub frames: Vec<String>,
    /// The question of the modal the target is in: what its `aria-describedby` names, else
    /// its text without its title and its buttons; a long one keeps its end.
    pub question: Option<String>,
    /// For a `select`: the label of the option the step chooses.
    pub option: Option<String>,
    /// An Enter in it adds a line and sends nothing: a `textarea`, or content that is edited
    /// in place.
    pub multiline: bool,
    /// The driver's number of the document the target is in (see [`StepSite::document`]),
    /// and the browser's number of the element in it. Together they name this element and
    /// no other for as long as the daemon runs.
    pub document: u64,
    pub node: i64,
}

/// The form a step's target belongs to, as the page script read it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormSite {
    /// The form's accessible name; empty without one.
    pub name: String,
    /// Where the form sends what it holds, resolved, with a submit button's own `formaction`
    /// when the target is one. Empty when there is no form element.
    pub action: String,
    /// `get`, `post` or `dialog`; empty when there is no form element.
    pub method: String,
    /// The kinds of field in it, each once, in the order met; at most [`MAX_FIELD_KINDS`],
    /// from the first 200 controls.
    pub fields: Vec<FieldSite>,
    /// What the form sends: its fields with their values, in the order of the document; at
    /// most [`MAX_VALUES`].
    pub values: Vec<ValueSite>,
    /// What the form's submit control says: its text, value or label.
    pub submit: String,
    /// There is no form element: the target is a field outside any form, and `submit` is
    /// what the nearest button that comes after it says.
    pub implied: bool,
}

impl FormSite {
    /// The origin the form sends to, such as `https://pay.naver.com`; empty when there is no
    /// form element or its address has none.
    #[must_use]
    pub fn action_origin(&self) -> String {
        crate::address::origin(&self.action)
    }
}

/// One kind of field in a form.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct FieldSite {
    /// `input`, `select` or `textarea`.
    pub tag: String,
    /// The `type` attribute of an `input`, lower case; empty without one.
    #[serde(rename = "type")]
    pub input_type: String,
    /// The `autocomplete` attribute, lower case, such as `cc-number` or `shipping postal-code`.
    pub autocomplete: String,
}

/// The most kinds of field a [`FormSite`] lists.
pub const MAX_FIELD_KINDS: usize = 32;

/// One field a form sends, with its value as the page holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct ValueSite {
    /// The field's label, else its `name` attribute.
    pub name: String,
    /// The text; for a select the label of the chosen option; `on` or nothing for a box.
    /// Empty for a field that takes a secret: its text never leaves the page.
    pub value: String,
    /// A hidden input may hold an amount or recipient. Only the reviewer sees its value.
    pub hidden: bool,
    /// The field takes a secret; `filled` says whether it holds something.
    pub secret: bool,
    pub filled: bool,
}

/// The most fields a [`FormSite`] lists with their values.
pub const MAX_VALUES: usize = 200;

/// Why the guard stopped a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// `approval_required`, `page_changed` or `denied_by_policy`.
    pub error: ApiError,
    /// For `approval_required` and `page_changed`: the facts a person decides on, with the
    /// category and the approval id, and why the guard asks. For `denied_by_policy`: the
    /// facts with the category, and why. They go into the step's result.
    pub facts: Option<Box<GuardedStep>>,
}

pub trait Policy: Send + Sync {
    /// Who drives the browser now; every observation's `[view]` line says it.
    fn control(&self) -> ControlState;

    /// May the agent use `tool` now? Asked at the start of every tool call, where an error
    /// (`human_in_control`, `paused`) ends the call before it touches the browser; again
    /// when a tool that reads has read, where an error keeps what it read from being
    /// returned; and for an `act` before every step and before and after the page is read at
    /// its end, where an error ends the batch after the step that ran, with the rest listed
    /// as not run and no observation: what a person does with the browser is not shown to
    /// the model. It must be cheap: one atomic read.
    fn admit(&self, tool: ToolName) -> Result<(), ApiError>;

    /// Asked before each `act` step that changes something (every step but `hover`, `scroll`,
    /// `wait` and the `focus` and `close` of `tab`), after the step's target was found and
    /// checked and before any input is sent. A refusal stops the batch at that step. What a
    /// step that may run is to say of it, such as who approved it, comes back as a receipt
    /// and stands first among the step's own.
    fn before_step(&self, site: &StepSite) -> Result<Option<Receipt>, Refused>;

    /// The time a person held the browser or paused the agent, once per unreported
    /// span. An interrupted call can report this before the next browser turn begins.
    fn handed_back(&self) -> Option<HumanSpan> {
        None
    }

    /// When a person last gave up input, taken once at the start of a browser turn.
    /// Keep this separate from [`Policy::handed_back`]: the next turn must discard
    /// old refs and let the last input land even if another call reported the span.
    /// Pausing and resuming the agent leaves this time unchanged.
    fn take_release_time(&self) -> Option<tokio::time::Instant> {
        None
    }

    /// How often a person has taken the browser and how often one has paused the agent since
    /// the daemon began. A call notes the answer when it is admitted and asks again at every
    /// later check: an answer that differs says a person came in between, also when they
    /// have gone again and another call was told of it. One atomic read.
    fn people(&self) -> People {
        People::default()
    }

    /// Gives the policy what to call at every change of who has the browser, so that a call
    /// that waits looks again at once instead of at its next step. `wake` is cheap and does
    /// not block.
    fn on_change(&self, _wake: Box<dyn Fn() + Send + Sync>) {}

    /// Whether pictures of a document at `url` are kept out of the trace: a page people type
    /// into what nobody keeps, such as a payment window or a bank (the daemon's strict
    /// list). Asked for a tab's page and for each of its frames when they change.
    fn no_pictures_of(&self, _url: &str) -> bool {
        false
    }
}

/// The policy without people: the agent always holds the browser and no step needs approval.
#[derive(Debug, Default, Clone, Copy)]
pub struct AgentOnly;

impl Policy for AgentOnly {
    fn control(&self) -> ControlState {
        ControlState::Agent
    }

    fn admit(&self, _tool: ToolName) -> Result<(), ApiError> {
        Ok(())
    }

    fn before_step(&self, _site: &StepSite) -> Result<Option<Receipt>, Refused> {
        Ok(None)
    }
}
