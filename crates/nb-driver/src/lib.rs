//! Drives one Chromium for an agent.
//!
//! [`Driver`] keeps a model of the browser's tabs that CDP events alone keep current, and
//! runs the four page tools on it: `snapshot`, `act`, `find` and `extract`. One tool call runs
//! at a time; a second waits for the first. Every result is the text a model reads and the
//! same result as data.
//!
//! The daemon gives the driver each browser it starts ([`Driver::attach`]) and tells it when
//! one is gone ([`Driver::detach`]). A person's say comes in through [`Policy`].

mod act;
mod address;
mod capture;
mod desktop;
mod diagnostics;
mod dispatch;
mod element;
mod extract;
mod files;
mod find;
mod keys;
mod layout;
mod model;
mod picture;
mod plan;
mod policy;
mod refs;
mod render;
mod roles;
mod script;
mod settle;
pub mod signin;
pub mod site;
mod snapshot;
mod steps;
#[cfg(test)]
mod testkit;
mod tree;
pub mod view;
mod wait;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use nb_api::control::TabSummary;
use nb_api::tools::{
    ActArgs, ActData, DEFAULT_MAX_CHARS, ExtractArgs, ExtractData, FindArgs, FindData,
    SnapshotArgs, SnapshotData, ToolResponse,
};
use nb_api::{ApiError, CallId, ErrorCode, TabId, ToolName};
use nb_cdp::protocol::browser::SetDownloadBehavior;
use nb_cdp::protocol::target::SetAutoAttach;
use nb_cdp::{Cdp, CdpError};
use tokio::sync::Notify;
use tokio::time::Instant;

pub use crate::address::{Intranet, origin};
pub use crate::desktop::{DesktopDialog, DesktopInput, DesktopMouseKind, NativeDesktop, NativeTab};
use crate::model::State;
pub use crate::picture::{Picture, Pictures, Traced};
pub use crate::plan::{Judged, Planned};
pub use crate::policy::{
    Action, AgentOnly, FieldSite, FormSite, Held, MAX_FIELD_KINDS, MAX_VALUES, Policy, Refused,
    StepSite, TargetSite, ValueSite,
};
use crate::wait::Check;
pub use crate::wait::{Cancel, People};

/// How long a call waits for its turn while another call has the browser: as long as the
/// longest `act` a daemon may allow. The call's own limits count from its turn.
const TURN_WAIT: Duration = Duration::from_secs(120);
/// How long a call waits for a browser that is starting or restarting.
const BROWSER_WAIT: Duration = Duration::from_secs(15);
/// How long a call waits for a tab that was just opened to be set up.
const TAB_WAIT: Duration = Duration::from_secs(10);

/// The limits and rules a daemon sets.
#[derive(Debug, Clone)]
pub struct Options {
    /// How long one step may take, waits included.
    pub step_timeout: Duration,
    /// How long one `act` may take.
    pub batch_timeout: Duration,
    /// The most tabs the agent may have open; `tab new` fails at this many.
    pub tab_limit: usize,
    /// Follow the selected native browser tab when the caller omits a tab id.
    pub desktop: bool,
    /// The desktop app renders the tabs and receives human input directly.
    pub native: bool,
    /// Whether `goto` and `tab new` may open this machine's own loopback (127.0.0.0/8, `::1`,
    /// `localhost`, `*.localhost`).
    pub allow_loopback: bool,
    pub intranet: Intranet,
    /// Shared by the workspaces of one browser profile. Only tool-initiated
    /// cookie edits take this lock, never page actions or control changes.
    pub cookie_edits: Arc<tokio::sync::Mutex<()>>,
    /// Where the browser saves downloads.
    pub downloads_dir: PathBuf,
    /// How the pictures of the screen for the trace are taken as an `act` begins and ends;
    /// `None` takes none.
    pub pictures: Option<Pictures>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            step_timeout: Duration::from_secs(10),
            batch_timeout: Duration::from_secs(30),
            tab_limit: 8,
            desktop: false,
            native: false,
            allow_loopback: false,
            intranet: Intranet::default(),
            cookie_edits: Arc::default(),
            downloads_dir: PathBuf::from("/data/downloads"),
            pictures: None,
        }
    }
}

/// The numbers the next ref, snapshot and tab get. They only grow, also over restarts of the
/// daemon: the daemon stores them and starts the next driver from them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counters {
    pub next_ref: u64,
    pub next_snapshot: u64,
    pub next_tab: u64,
}

impl Default for Counters {
    fn default() -> Self {
        Self {
            next_ref: 1,
            next_snapshot: 1,
            next_tab: 1,
        }
    }
}

#[derive(Clone)]
pub struct Driver {
    inner: Arc<Inner>,
}

pub(crate) struct Inner {
    state: Mutex<State>,
    /// Wakes the calls that wait for the model to change.
    changed: Notify,
    /// One call at a time. Keep the deadline for the last human input here so that
    /// cancelling a call while it waits does not let the next one skip the wait.
    turn: tokio::sync::Mutex<Option<Instant>>,
    options: Options,
    policy: Arc<dyn Policy>,
}

/// A call's turn with the browser.
pub(crate) struct Turn<'a> {
    inner: &'a Inner,
    _turn: tokio::sync::MutexGuard<'a, Option<Instant>>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut state = self.inner.lock();
        if self.inner.options.native {
            state.finish_activity();
        }
        state.call = None;
        // A dialog that opens after the call is no step's doing.
        state.acting = None;
    }
}

impl Driver {
    #[must_use]
    pub fn new(options: Options, policy: Arc<dyn Policy>, counters: Counters) -> Self {
        let inner = Arc::new(Inner {
            state: Mutex::new(State::new(
                counters.next_ref,
                counters.next_snapshot,
                counters.next_tab,
                options.allow_loopback,
                options.intranet.clone(),
            )),
            changed: Notify::new(),
            turn: tokio::sync::Mutex::new(None),
            options,
            policy,
        });
        // The policy does not keep the driver alive.
        let driver = Arc::downgrade(&inner);
        inner.policy.on_change(Box::new(move || {
            if let Some(inner) = driver.upgrade() {
                inner.control_changed();
            }
        }));
        if inner.options.native {
            inner.control_changed();
        }
        Self { inner }
    }

    /// Takes over a browser that just started: forgets the old one's tabs and refs, attaches
    /// to every tab it has and to every tab it opens from now on. Needs a Tokio runtime.
    pub async fn attach(&self, cdp: &Cdp) -> Result<(), CdpError> {
        self.attach_mode(cdp, self.inner.options.desktop).await
    }

    /// A workspace supervisor promises a usable first tab at readiness.
    pub async fn attach_workspace(&self, cdp: &Cdp) -> Result<(), CdpError> {
        self.attach_mode(cdp, true).await
    }

    async fn attach_mode(&self, cdp: &Cdp, wait_for_tab: bool) -> Result<(), CdpError> {
        // Subscribe first. Chromium can announce an existing tab either side of
        // the reply, especially when restoring a desktop session.
        let events = cdp.subscribe_all();
        let (generation, retired) = self.inner.lock().attach(cdp.clone());
        tokio::spawn(dispatch::run(
            Arc::downgrade(&self.inner),
            cdp.clone(),
            events,
            generation,
            retired,
        ));
        cdp.call(
            None,
            &SetAutoAttach {
                auto_attach: true,
                wait_for_debugger_on_start: true,
                flatten: true,
            },
        )
        .await?;
        let downloads = self.inner.options.downloads_dir.to_string_lossy();
        let behaviour = SetDownloadBehavior {
            behavior: "allow",
            download_path: &downloads,
            events_enabled: true,
        };
        if let Err(error) = cdp.call(None, &behaviour).await {
            tracing::warn!(%error, "downloads will not be reported");
        }
        self.inner.changed.notify_waiters();
        if wait_for_tab {
            // The daemon applies its startup timeout to the entire attach.
            // Returning before the first target is set up races the first CLI
            // command even when /readyz and the launcher both reported success.
            let usable = self
                .inner
                .until(None, &Cancel::new(), |state| {
                    if state.generation != generation || state.cdp.is_none() {
                        return Check::Done(false);
                    }
                    // An attached target has a placeholder frame until Chromium
                    // supplies its frame tree or first navigation.
                    let frame = state
                        .active
                        .and_then(|id| state.tabs.get(&id))
                        .filter(|tab| tab.ready)
                        .and_then(model::Tab::main_frame);
                    if frame.is_some_and(|frame| !frame.loader.is_empty()) {
                        state.desktop_ready = true;
                        Check::Done(true)
                    } else {
                        Check::Later
                    }
                })
                .await;
            if !matches!(usable, Ok(Some(true))) {
                return Err(CdpError::Closed);
            }
            self.inner.changed.notify_waiters();
        }
        Ok(())
    }

    /// The browser is gone: every tab and ref with it. Calls in flight end with
    /// `browser_restarted`.
    pub fn detach(&self) {
        self.inner.lock().detach();
        self.inner.changed.notify_waiters();
    }

    /// Brings this profile's selected tab to the front on a native desktop.
    pub async fn focus(&self) -> Result<(), ApiError> {
        let (cdp, session) = {
            let state = self.inner.lock();
            let tab = state.pick_tab(None)?;
            let cdp = state
                .cdp
                .clone()
                .ok_or_else(|| ApiError::new(ErrorCode::BrowserRestarted, "browser is starting"))?;
            let session = state
                .tabs
                .get(&tab)
                .ok_or_else(|| snapshot::tab_gone(tab))?
                .session
                .clone();
            (cdp, session)
        };
        cdp.call(Some(&session), &nb_cdp::protocol::page::BringToFront {})
            .await
            .map(|_| ())
            .map_err(cdp_error)
    }

    /// Resolves after the last page in this native browser closes (including on
    /// macOS, where the application process can outlive its last window).
    pub async fn all_tabs_closed(&self, first_tab: u64) {
        loop {
            let changed = self.inner.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let state = self.inner.lock();
                if state.cdp.is_some() && state.next_tab > first_tab && state.tabs.is_empty() {
                    return;
                }
            }
            changed.await;
        }
    }

    /// The numbers the next ref, snapshot and tab would get.
    #[must_use]
    pub fn counters(&self) -> Counters {
        let state = self.inner.lock();
        Counters {
            next_ref: state.refs.next(),
            next_snapshot: state.next_snapshot,
            next_tab: state.next_tab,
        }
    }

    /// The open tabs, in the order they were opened, for `GET /v1/state`.
    #[must_use]
    pub fn tabs(&self) -> Vec<TabSummary> {
        let state = self.inner.lock();
        let active = state.pick_tab(None).ok();
        let tabs = state.tabs.values().map(|tab| TabSummary {
            id: tab.id,
            url: tab.url().to_owned(),
            title: tab.title.clone(),
            active: active == Some(tab.id),
        });
        tabs.collect()
    }

    /// A person had the browser and an external caller was told of it. For policies that
    /// report this through [`Policy::take_release_time`], the driver does this on the next turn.
    /// `held` as in [`nb_api::control::HumanSpan::held`].
    pub fn person_had_browser(&self, held: bool) {
        self.inner.lock().person_drove(held);
    }

    pub async fn snapshot(
        &self,
        args: &SnapshotArgs,
        cancel: &Cancel,
    ) -> ToolResponse<SnapshotData> {
        let read = self.inner.snapshot(args, cancel).await;
        let mut image = None;
        let read = read.map(|(observation, bytes)| {
            image = bytes;
            let text = observation.text();
            (observation.data, text)
        });
        let mut response = self.inner.read(ToolName::Snapshot, cancel, read);
        if response.ok {
            response.attachment = image.map(|base64| nb_api::tools::Attachment::Image { base64 });
        }
        response
    }
}

impl Driver {
    /// What only this driver's settings can say against the arguments of an `act`: a `wait`
    /// longer than a step may take, a key `press` does not know. The error is
    /// `invalid_argument`, to be answered like any other bad argument.
    pub fn validate(&self, args: &ActArgs) -> Result<(), ApiError> {
        self.inner.validate(args)
    }

    /// Runs the steps of the `act` with the id `call` in order and returns what they did,
    /// what happened in the browser meanwhile, and the page as it is afterwards; beside the
    /// result, what the call leaves for the trace.
    pub async fn act(
        &self,
        call: &CallId,
        args: &ActArgs,
        cancel: &Cancel,
    ) -> (ToolResponse<ActData>, Traced) {
        let (response, traced) = self.inner.act(call, args, cancel).await;
        (led(cancel, response), traced)
    }

    /// What the steps of a planned `act` are aimed at on the page as it is, for the approval
    /// guard to judge before the call is made. Nothing is done to the page: nothing is
    /// scrolled, focused or clicked.
    pub async fn preflight(
        &self,
        call: &CallId,
        args: &ActArgs,
        cancel: &Cancel,
    ) -> Result<Vec<Planned>, ApiError> {
        self.inner.preflight(call, args, cancel).await
    }

    /// A picture of what `tab`, or the active tab, shows now, as a JPEG in base64.
    pub async fn screenshot(&self, tab: Option<TabId>, quality: u8) -> Result<String, ApiError> {
        self.inner.screenshot(tab, quality).await
    }
}

impl Driver {
    /// Looks for elements anywhere in a tab by text and role.
    pub async fn find(&self, args: &FindArgs, cancel: &Cancel) -> ToolResponse<FindData> {
        let read = self.inner.find(args, cancel).await;
        self.inner.read(ToolName::Find, cancel, read)
    }

    /// Reads a part of a tab as text, links, table rows or form fields.
    pub async fn extract(&self, args: &ExtractArgs, cancel: &Cancel) -> ToolResponse<ExtractData> {
        if args.what == nb_api::tools::ExtractWhat::Downloads {
            let mut attachment = None;
            let read = self
                .inner
                .downloads(args, cancel)
                .await
                .map(|(data, text, body)| {
                    attachment = body;
                    (data, text)
                });
            let mut result = self.inner.read(ToolName::Extract, cancel, read);
            if result.ok {
                result.attachment = attachment;
            }
            return result;
        }
        let read = self.inner.extract(args, cancel).await;
        self.inner.read(ToolName::Extract, cancel, read)
    }
}

/// The response of a call that failed before it had a result.
fn failure<D>(error: ApiError) -> ToolResponse<D> {
    ToolResponse::new(format!("{error}\n"), None, Some(error))
}

/// The response as it leaves: when the call was the first after a person had the browser, it
/// begins with the line that says from when to when.
fn led<D>(cancel: &Cancel, mut response: ToolResponse<D>) -> ToolResponse<D> {
    if let Some(span) = cancel.take_hand_back() {
        response.text.insert_str(0, &format!("{span}\n"));
    }
    response
}

impl Inner {
    /// The model. The lock is never held across an await.
    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The start of every tool call: asks whether the agent may use the tool now, so that a
    /// refusal does not wait behind the call that runs; waits for the call's turn (for
    /// [`TURN_WAIT`] at most); asks again, for the answer may be another by then; and waits
    /// for a browser if none is attached. From here until the turn is given back, the
    /// browser going away ends the call's waits, and so does a person who takes the browser
    /// or pauses the agent.
    pub(crate) async fn enter(
        &self,
        tool: ToolName,
        cancel: &Cancel,
    ) -> Result<Turn<'_>, ApiError> {
        self.policy.admit(tool)?;
        let mut turn = tokio::select! {
            turn = self.turn.lock() => turn,
            () = cancel.cancelled() => return Err(cancel.error()),
            () = tokio::time::sleep(TURN_WAIT) => {
                return Err(ApiError::new(
                    ErrorCode::Timeout,
                    format!(
                        "another call was still running after {} s and this one did not begin",
                        TURN_WAIT.as_secs()
                    ),
                ));
            }
        };
        // Counted before the question: a person who comes between the two is seen by the
        // call's next look, whatever the answer was.
        cancel.admitted(self.policy.people());
        self.policy.admit(tool)?;
        let released = self.policy.take_release_time();
        self.hear_of_a_person(cancel, released.is_some());
        if let Some(at) = released {
            *turn = Some(at + wait::INPUT_TAIL);
        }
        // The person's last keys and clicks may still be on their way through the display
        // to the page: the first call after they held the browser lets them land before it
        // reads or acts. A wait only then, and only for what is left of the moment.
        if let Some(until) = *turn
            && until > Instant::now()
        {
            tokio::select! {
                () = tokio::time::sleep_until(until) => {}
                () = cancel.cancelled() => return Err(cancel.error()),
            }
        }
        *turn = None;
        let turn = Turn {
            inner: self,
            _turn: turn,
        };
        let deadline = Instant::now() + BROWSER_WAIT;
        let attached = |state: &mut State| {
            if state.cdp.is_some() && (!self.options.desktop || state.desktop_ready) {
                // From here the browser going away ends the call's waits, and so does a
                // change of who has the browser.
                state.call = Some((tool, cancel.clone()));
                if self.options.native {
                    // Act announces the actual step, plugins the authorized operation.
                    state.native_activity = desktop::Activity::for_tool(tool);
                }
                state.refs.begin_call();
                Check::Done(())
            } else {
                Check::Later
            }
        };
        match self.until(Some(deadline), cancel, attached).await? {
            // A person may have come while the browser was waited for.
            Some(()) => match self.person_since(tool, cancel) {
                Some(came) => Err(came),
                None => Ok(turn),
            },
            None => Err(ApiError::new(
                ErrorCode::BrowserRestarted,
                format!(
                    "the browser is not running and did not start within {} s",
                    BROWSER_WAIT.as_secs()
                ),
            )),
        }
    }

    /// A new turn after a release discards old refs even when a help request
    /// or an interrupted call has already told the agent about the person.
    fn hear_of_a_person(&self, cancel: &Cancel, input_released: bool) {
        let new = self.policy.handed_back();
        let mut state = self.lock();
        if input_released {
            state.person_drove(true);
        } else if let Some(span) = &new {
            state.person_drove(span.held);
        }
        // What a preflight heard and could tell no agent is told now, as one time with what
        // came after it.
        let span = match (state.unsaid.take(), new) {
            (Some(kept), Some(new)) => nb_api::control::HumanSpan {
                from_ms: kept.from_ms,
                held: kept.held || new.held,
                ..new
            },
            (Some(span), None) | (None, Some(span)) => span,
            (None, None) => return,
        };
        drop(state);
        cancel.handed_back(span);
    }

    /// A person has the browser now or has paused the agent, or did since the call `cancel`
    /// belongs to was admitted and has gone again. Either way the call is over: what it read
    /// or would read is of a time that is not the agent's, and its refs are from before.
    /// When no call has been told of that time yet, this one's result begins with the line
    /// that says so. Two atomic reads while nobody came.
    pub(crate) fn person_since(&self, tool: ToolName, cancel: &Cancel) -> Option<ApiError> {
        let came = if let Err(refused) = self.policy.admit(tool) {
            refused
        } else {
            let held = cancel.person_since(self.policy.people())?;
            self.hear_of_a_person(cancel, false);
            wait::person_came(held)
        };
        // The call's waits end with it, and whatever is asked next gets the same answer.
        Some(cancel.person(came))
    }

    /// Who has the browser changed. The call that runs ends its waits when it may not go on;
    /// every waiter looks again.
    fn control_changed(&self) {
        let mut state = self.lock();
        // Any change of holder ends a recording. The policy may be notifying
        // us while changing state, so do not query it to decide whether to purge.
        for tab in state.tabs.values_mut() {
            tab.recording = None;
            tab.simulated_latency_ms = None;
            tab.reloads = None;
        }
        if self.options.native {
            let control = self.policy.control();
            if control != nb_api::control::ControlState::Agent {
                state.native_activity = None;
            }
            state.native_control(control == nb_api::control::ControlState::Human);
        }
        if let Some((tool, call)) = &state.call {
            let ended = match self.policy.admit(*tool) {
                Err(refused) => Some(refused),
                Ok(()) => call
                    .person_since(self.policy.people())
                    .map(wait::person_came),
            };
            if let Some(error) = ended {
                let _ = call.person(error);
            }
        }
        drop(state);
        self.changed.notify_waiters();
    }

    /// For a call that is not the agent's and has no result to say it in: what it heard of
    /// a person is kept for the agent's next call.
    pub(crate) fn keep_for_the_agent(&self, cancel: &Cancel) {
        if let Some(span) = cancel.take_hand_back() {
            self.lock().unsaid = Some(span);
        }
    }

    /// The response of a tool that only reads. What it read is not returned when a person
    /// has the browser by now, or had it while the call read: a person may have typed what
    /// no model is to see, and the refs the call wrote are gone with that time.
    fn read<D>(
        &self,
        tool: ToolName,
        cancel: &Cancel,
        read: Result<(D, String), ApiError>,
    ) -> ToolResponse<D> {
        // Also what a failed read says, such as the address a tab waits for.
        let read = match self.person_since(tool, cancel) {
            Some(came) => Err(came),
            None => read,
        };
        let response = match read {
            Ok((data, text)) => ToolResponse::new(text, Some(data), None),
            Err(error) => failure(cancel.explain(error)),
        };
        led(cancel, response)
    }

    /// The tab a call means, once it is set up: `wanted`, or the active tab.
    pub(crate) async fn ready_tab(
        &self,
        wanted: Option<TabId>,
        cancel: &Cancel,
    ) -> Result<TabId, ApiError> {
        let tab = self.lock().pick_tab(wanted)?;
        let deadline = Instant::now() + TAB_WAIT;
        let ready = |state: &mut State| match state.tabs.get(&tab) {
            Some(tab) if !tab.ready => Check::Later,
            _ => Check::Done(()),
        };
        self.until(Some(deadline), cancel, ready).await?;
        // Closed in the meantime, or still not set up: say which.
        match self.lock().tabs.get(&tab) {
            Some(state) if state.ready => Ok(tab),
            Some(_) => Err(ApiError::new(
                ErrorCode::Timeout,
                format!(
                    "tab {tab} did not become ready within {} s",
                    TAB_WAIT.as_secs()
                ),
            )),
            None => Err(snapshot::tab_gone(tab)),
        }
    }
}

impl State {
    /// The tab a call means: `wanted`, or the active tab.
    pub(crate) fn pick_tab(&self, wanted: Option<TabId>) -> Result<TabId, ApiError> {
        let open = || {
            let ids: Vec<String> = self.tabs.keys().map(ToString::to_string).collect();
            if ids.is_empty() {
                "no tab is open; open one with a tab step (op new)".to_owned()
            } else {
                format!("the open tabs are {}", ids.join(", "))
            }
        };
        match wanted {
            Some(tab) if self.tabs.contains_key(&tab) => Ok(tab),
            Some(tab) => Err(ApiError::new(
                ErrorCode::NotFound,
                format!("there is no tab {tab}; {}", open()),
            )),
            None => self
                .active
                .filter(|tab| self.tabs.contains_key(tab))
                .ok_or_else(|| ApiError::new(ErrorCode::NotFound, open())),
        }
    }
}

/// The text budget of a result.
pub(crate) fn max_chars(asked: Option<u32>) -> u32 {
    asked.unwrap_or(DEFAULT_MAX_CHARS)
}

/// What a failed command means for the call that sent it.
pub(crate) fn cdp_error(error: CdpError) -> ApiError {
    match error {
        CdpError::Closed => wait::browser_gone(),
        CdpError::Timeout { method, after } => ApiError::new(
            ErrorCode::Timeout,
            format!(
                "the browser did not answer {method} within {} s",
                after.as_secs()
            ),
        ),
        other => ApiError::new(ErrorCode::Internal, other.to_string()),
    }
}
