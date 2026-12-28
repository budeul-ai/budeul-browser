//! `act`: the steps of a call in order, each followed by the wait for what it caused, then the
//! call's `until`, the events of the browser and the page as it is afterwards.
//!
//! A batch stops at the first step that fails; the steps after it are listed as not run. A
//! step that never began is not run either, whatever kept it from beginning: the call was
//! cancelled, its time was up, a person took the browser, or the page closed the batch's tab.
//! The waits a step makes by itself never fail it: only `wait`, `until` and an address that
//! does not answer run out of time.

use std::future::Future;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use nb_api::control::{GuardedStep, PictureSkipped, StepFacts, TargetFacts};
use nb_api::tools::{
    ActArgs, ActData, DialogOp, Observe, OpenDialog, PageEvent, Receipt, SnapshotMode, Step,
    StepOutcome, StepStatus, TabOp, ToolResponse, Until, UntilOutcome,
};
use nb_api::{ApiError, CallId, ErrorCode, Quoted, TabId, ToolName};
use nb_cdp::protocol::target::GetTargetInfo;
use nb_cdp::{Cdp, CdpError, SessionId};
use tokio::time::Instant;

use crate::element::{Aim, FormRead, Site};
use crate::model::{BotCheck, Opener, State, Tab};
use crate::picture::{self, Traced};
use crate::policy::{Action, Held, StepSite, TargetSite};
use crate::settle::{Begun, End, Pace, SECOND_LOOK};
use crate::snapshot::{Captured, Observation, Prepared, tab_gone};
use crate::steps::{ConfirmedResult, ResultWatch};
use crate::wait::{Check, Waited};
use crate::{Cancel, Inner, address, cdp_error, failure, keys, max_chars};

/// How long the events of a call wait for a tab a page just opened to say what it shows.
const POPUP_WAIT: Duration = Duration::from_secs(2);
/// How long the observation at the end of a call waits for a tab that is still on its way to
/// another page; after that it says so instead of showing the page.
const OBSERVE_WAIT: Duration = Duration::from_secs(1);

/// Why a step did not finish, and what it had caused by then.
#[derive(Debug)]
pub(crate) struct Stop {
    pub error: ApiError,
    pub receipts: Vec<Receipt>,
    /// The facts for a person and why, when the guard stopped the step.
    pub approval: Option<Box<GuardedStep>>,
}

impl From<ApiError> for Stop {
    fn from(error: ApiError) -> Self {
        Self {
            error,
            receipts: Vec::new(),
            approval: None,
        }
    }
}

impl Stop {
    pub(crate) fn after(error: ApiError, receipts: Vec<Receipt>) -> Self {
        Self {
            error,
            receipts,
            approval: None,
        }
    }
}

/// What a step that ran caused.
pub(crate) type Stepped = Result<Vec<Receipt>, Stop>;

/// Why a command to the page got no answer the step can use.
#[derive(Debug)]
pub(crate) enum Halt {
    /// A JavaScript dialog opened; the page answers nothing until it is answered.
    Dialog,
    /// The tab closed.
    Closed,
    /// The session the command went to detached: the tab closed, or the frame the step
    /// worked in left the page or moved to another process.
    Detached,
    /// The step's time ran out.
    Timeout,
    Cancelled,
    Cdp(CdpError),
}

/// What a step expects the page to do about it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Expect<'s> {
    /// Nothing the next step would depend on: the step wrote or moved (`fill`, `type` without
    /// Enter, `hover`, `scroll`).
    Little,
    /// Whatever the page does.
    Anything,
    /// Whatever the page does, where the step asks the page for something (a click on what
    /// is no field, Enter): when the page was not seen to do anything, the step's line says
    /// so.
    Answer,
    /// A new document or address; `0` says what was asked for, for the message when it does
    /// not come in time.
    Navigation(&'s str),
}

/// What the caller wants to observe at the end of this step.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StepWait {
    Between,
    PluginObservation,
    Full,
    Adaptive,
    Load { confirmed: bool },
}

impl StepWait {
    fn for_step(args: &ActArgs, index: usize) -> Self {
        if index + 1 != args.steps.len() {
            return Self::Between;
        }
        if args
            .until
            .as_ref()
            .is_some_and(|until| until.load == Some(true))
        {
            return Self::Load { confirmed: false };
        }
        if args.until.is_none()
            && args.observe != Observe::None
            && matches!(
                args.steps[index],
                Step::Click { .. }
                    | Step::Press { .. }
                    | Step::Goto { .. }
                    | Step::Tab {
                        op: TabOp::New,
                        url: Some(_),
                        ..
                    }
                    | Step::Fill { .. }
                    | Step::Type { .. }
                    | Step::Check { .. }
                    | Step::Select { .. }
            )
        {
            Self::Adaptive
        } else {
            Self::Full
        }
    }

    fn pace(self, expect: Expect<'_>) -> Pace {
        match self {
            Self::Load { .. } => Pace::Load,
            Self::Adaptive => Pace::Adaptive {
                wait_for_answer: matches!(expect, Expect::Answer),
            },
            Self::Full => Pace::Full,
            Self::PluginObservation => Pace::Skip,
            Self::Between if matches!(expect, Expect::Little) => Pace::Skip,
            Self::Between => Pace::Brief,
        }
    }
}

/// One `act` call while it runs.
pub(crate) struct Run<'a> {
    restriction: Option<&'a crate::site::Restriction<'a>>,
    pub inner: &'a Inner,
    pub cdp: Cdp,
    /// The id of the call, for the guard.
    pub call: &'a CallId,
    pub cancel: &'a Cancel,
    /// For waits a cancel does not end.
    pub never: Cancel,
    /// The tab the steps act on; only `tab` steps change it. When the page closes it, the
    /// steps left do not go to another tab.
    pub tab: Option<TabId>,
    /// When the step that runs now began, and when it must be done.
    pub began: Instant,
    pub deadline: Instant,
    batch_deadline: Instant,
    wait: StepWait,
    /// A condition known to be absent before the final input, and the exact capture that
    /// confirmed it after dispatch, if it beat the usual wait for quiet.
    pub(crate) result_watch: Option<ResultWatch>,
    confirmed_result: Option<ConfirmedResult>,
    /// Work for this call's final observation only. No refs exist yet.
    prepared: Option<Prepared>,
    /// The call's approval token, handed to the guard.
    approval: Option<&'a str>,
    /// What the guard had the step that runs now say, such as who approved it.
    passed: Mutex<Vec<Receipt>>,
    /// The elements the steps of this call have found so far: the driver's number of the
    /// document and the browser's number of the element.
    pub(crate) found: Mutex<Vec<(u64, i64)>>,
    /// A wait inside a step ended because the call was cancelled.
    cut_short: bool,
}

pub(crate) fn seconds(duration: Duration) -> u64 {
    duration.as_secs()
}

pub(crate) fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

pub(crate) fn dialog_open(tab: TabId, open: &OpenDialog) -> ApiError {
    ApiError::new(
        ErrorCode::DialogOpen,
        format!(
            "tab {tab} shows {} dialog {}",
            article(&open.kind.to_string()),
            Quoted(&open.message)
        ),
    )
}

/// What a step says when the page it acted on went to an address this browser does not open
/// (design §8.6). `why` is the sentence of the address rule.
pub(crate) fn refused(tab: TabId, url: &str, why: &str) -> ApiError {
    ApiError::new(
        ErrorCode::BlockedUrl,
        format!("tab {tab} went to {url}: {why}; the tab shows about:blank instead"),
    )
}

pub(crate) fn observation_mode(observe: Observe) -> Option<SnapshotMode> {
    match observe {
        Observe::Viewport => Some(SnapshotMode::Viewport),
        Observe::Full => Some(SnapshotMode::Full),
        Observe::Interactive => Some(SnapshotMode::Interactive),
        Observe::None => None,
    }
}

fn article(noun: &str) -> String {
    let an = noun.starts_with(['a', 'e', 'i', 'o', 'u']);
    format!("{} {noun}", if an { "an" } else { "a" })
}

impl Inner {
    /// Checks what only this daemon's settings can say about the arguments of an `act`; the
    /// daemon answers a failure with HTTP 400 like any other bad argument.
    pub(crate) fn validate(&self, args: &ActArgs) -> Result<(), ApiError> {
        let limit = self.options.step_timeout;
        for (index, step) in args.steps.iter().enumerate() {
            let number = index + 1;
            match step {
                Step::Wait { ms: Some(ms), .. }
                    if Duration::from_millis(u64::from(*ms)) > limit =>
                {
                    return Err(ApiError::invalid_argument(format!(
                        "step {number}: a wait of {ms} ms is longer than a step may take ({} s); wait \
                         for a text, or use until",
                        seconds(limit)
                    )));
                }
                Step::Press { key } => {
                    keys::chord(key).map_err(|error| {
                        ApiError::invalid_argument(format!("step {number}: {}", error.message))
                    })?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The browser, and the tab an `act` starts with. A call that names no tab may start
    /// with none open and open one.
    fn starts_with(&self, wanted: Option<TabId>) -> Result<(Cdp, Option<TabId>), ApiError> {
        let state = self.lock();
        let cdp = state
            .cdp
            .clone()
            .ok_or_else(|| cdp_error(CdpError::Closed))?;
        let tab = match wanted {
            Some(_) => Some(state.pick_tab(wanted)?),
            None => state.pick_tab(None).ok(),
        };
        Ok((cdp, tab))
    }

    /// The address and the picture of the screen as a call that ends with `error` leaves
    /// them; never a picture while a person has the browser.
    fn picture_at_the_end(
        &self,
        cdp: &Cdp,
        shown: Option<TabId>,
        error: Option<&ApiError>,
    ) -> (String, picture::Shot) {
        let agent_has_it = error.is_none_or(|error| {
            !matches!(error.code, ErrorCode::HumanInControl | ErrorCode::Paused)
        });
        if agent_has_it {
            return self.picture_after(cdp, shown);
        }
        let state = self.lock();
        let url = shown.and_then(|tab| state.tabs.get(&tab));
        let url = url.map_or_else(String::new, |tab| tab.url().to_owned());
        (url, Err(Some(PictureSkipped::PersonHasBrowser)))
    }

    pub(crate) async fn act(
        &self,
        call: &CallId,
        args: &ActArgs,
        cancel: &Cancel,
    ) -> (ToolResponse<ActData>, Traced) {
        let _turn = match self.enter(ToolName::Act, cancel).await {
            Ok(turn) => turn,
            Err(error) => return (failure(error), Traced::default()),
        };
        self.act_held(call, args, cancel, None).await
    }

    /// All actions of a site call share the one turn held by its outer state machine.
    pub(crate) async fn act_held(
        &self,
        call: &CallId,
        args: &ActArgs,
        cancel: &Cancel,
        restriction: Option<&crate::site::Restriction<'_>>,
    ) -> (ToolResponse<ActData>, Traced) {
        let mut traced = Traced::default();
        // The call's clock starts with its turn: the wait for another call is not its time.
        let started = Instant::now();
        let (cdp, tab) = match self.starts_with(args.tab) {
            Ok(found) => found,
            Err(error) => return (failure(error), traced),
        };
        if let Some(tab) = tab
            && let Err(error) = self.ready_tab(Some(tab), cancel).await
        {
            return (failure(error), traced);
        }
        let approval = args.approval.as_deref();
        let mut run = Run::new(self, cdp, call, cancel, tab, started, approval);
        run.restriction = restriction;
        // The tab its first step acts on is brought to the front first: a tab behind
        // another is not drawn and gives no picture. A `tab` step picks its own.
        if let Some(tab) = tab
            && !matches!(args.steps.first(), Some(Step::Tab { .. }) | None)
        {
            run.deadline = started + self.options.step_timeout;
            run.front(tab).await;
        }
        if restriction.is_none() {
            let (url, before) = self.picture_before(&run.cdp, tab).await;
            traced.url_before = url;
            (traced.before, traced.before_skipped) = split(before);
        }
        let (outcomes, mut error) = run.steps(args).await;
        // Every step ran, and the call was cancelled while the last one waited; or a person
        // took the browser meanwhile.
        if error.is_none() {
            error = run.held_back();
        }
        let mut until = None;
        if error.is_none()
            && let Some(condition) = &args.until
        {
            let outcome = run.waited_for(condition).await;
            error = outcome.error.clone().or_else(|| run.held_back());
            until = Some(outcome);
        }
        // Every step ran and what the call waited for is there: a cancel that comes now
        // stops nothing, and the call does not say it was cancelled (it may still say so
        // when the cancel came a moment before this line).
        if error.is_none() && restriction.is_none() && !cancel.past_steps() {
            error = Some(cancel.error());
        }
        // Cancelled, the browser gone, or a person at the controls: there is no page to wait
        // for, and what a person does with the browser is not shown.
        let cancelled = error.as_ref().is_some_and(|error| {
            matches!(
                error.code,
                ErrorCode::Cancelled
                    | ErrorCode::BrowserRestarted
                    | ErrorCode::HumanInControl
                    | ErrorCode::Paused
            )
        });
        if !cancelled && run.confirmed_result.is_none() {
            run.popups_known().await;
        }
        // The batch's tab, or when the page closed it the tab the browser shows instead.
        let shown = run
            .confirmed_result
            .as_ref()
            .map(|confirmed| confirmed.tab)
            .or_else(|| {
                let state = self.lock();
                run.tab
                    .filter(|tab| state.tabs.contains_key(tab))
                    .or_else(|| state.pick_tab(None).ok())
            });
        // A cancelled call ends at once; the page is looked at by whoever comes next.
        let (mut observation, mut bot_check) = match (shown, run.confirmed_result.take()) {
            (_, _) if cancelled => (None, None),
            (_, Some(confirmed)) => (confirmed.observation, confirmed.check),
            (Some(tab), None) => {
                let prepared = run.prepared.take().filter(|_| error.is_none());
                self.page_at_the_end(tab, args, cancel, prepared).await
            }
            (None, None) => (None, None),
        };
        let events = run.last_look(&mut error);
        if events.is_none() {
            observation = None;
            bot_check = None;
        }
        let events = events.unwrap_or_default();
        if restriction.is_none() {
            let (url, after) = self.picture_at_the_end(&run.cdp, shown, error.as_ref());
            traced.url_after = url;
            (traced.after, traced.after_skipped) = split(after);
        }
        let data = ActData {
            steps: outcomes,
            elapsed_ms: millis(started.elapsed()),
            until,
            events,
            observation: observation
                .as_ref()
                .map(|observation| observation.data.clone()),
            bot_check: bot_check.map(str::to_owned),
        };
        // What ended the call without failing a step is said in a line of its own.
        let mut text = data.account(error.as_ref());
        if let Some(observation) = &observation {
            text.push_str(&observation.text());
        }
        (ToolResponse::new(text, Some(data), error), traced)
    }
}

impl Inner {
    /// What a call shows of `tab`, the tab it ended on, as `observe` asks, and whose bot check
    /// or block page that is. The check is said whatever the call shows. The outline knows; a
    /// call that shows no page asks [`Inner::check_at_the_end`].
    async fn page_at_the_end(
        &self,
        tab: TabId,
        args: &ActArgs,
        cancel: &Cancel,
        prepared: Option<Prepared>,
    ) -> (Option<Observation>, Option<&'static str>) {
        let Some(mode) = observation_mode(args.observe) else {
            return (None, self.check_at_the_end(tab, cancel).await);
        };
        // A tab that still waits for an answer after its steps had their time gets a moment
        // more.
        let patience = Instant::now() + OBSERVE_WAIT;
        let max = max_chars(args.max_chars);
        let observation = if let Some(prepared) = prepared
            && let Some(page) = prepared.revalidate(self, tab, cancel, patience).await
        {
            self.observe_captured(tab, mode, None, max, page)
        } else {
            self.observe(tab, mode, None, max, cancel, patience).await
        }
        .ok();
        let check = observation
            .as_ref()
            .and_then(|observation| observation.check);
        (observation, check)
    }

    /// Whose bot check or block page `tab` shows at the end of a call that shows no page. What
    /// the tab's model knows answers without a word to the browser ([`Tab::check_known`]):
    /// the answer to the top document, or the last capture while nothing moved. Else the
    /// page is read once, and the capture is kept for the next look, which then costs
    /// little. Nothing is said of a tab that cannot be read now: one that waits for an
    /// answer, holds a dialog or shows the empty page in place of a refused address.
    async fn check_at_the_end(&self, tab: TabId, cancel: &Cancel) -> Option<&'static str> {
        let known = {
            let state = self.lock();
            let tab_state = state.tabs.get(&tab)?;
            if tab_state.blocked_note().is_some() {
                return None;
            }
            tab_state.check_known()
        };
        match known {
            BotCheck::Shown(whose) => Some(whose),
            BotCheck::None => None,
            BotCheck::Unread => match self.capture(tab, cancel, Instant::now()).await {
                Ok(Captured::Page(capture)) => {
                    let whose = capture.tree.check();
                    self.keep_capture(tab, *capture);
                    whose
                }
                _ => None,
            },
        }
    }
}

/// A picture and why there is none, as [`Traced`] holds them.
fn split(shot: picture::Shot) -> (Option<picture::Picture>, Option<PictureSkipped>) {
    match shot {
        Ok(picture) => (Some(picture), None),
        Err(skipped) => (None, skipped),
    }
}

/// Bind approval to the bytes or screen coordinates, even on the same control.
fn bind_target(step: &Step, target: &mut TargetSite) {
    match step {
        Step::Upload {
            filename,
            content_base64,
            ..
        } => {
            use sha2::{Digest, Sha256};
            target.option = Some(format!(
                "{filename} SHA256(base64)={:x}",
                Sha256::digest(content_base64)
            ));
        }
        Step::Pointer { .. } => target.option = Some(step.to_string()),
        _ => {}
    }
}

/// What kind of step the guard is asked about.
fn action_of(step: &Step) -> Action {
    match step {
        Step::Pointer { .. } | Step::Click { .. } => Action::Click,
        Step::Upload { .. } => Action::Upload,
        Step::Press { key } => match keys::chord(key) {
            Ok((0, key)) if key.key == "Enter" => Action::PressEnter,
            Ok((0, key)) if key.key == " " => Action::PressSpace,
            // An Enter with a modifier is no plain Enter: Control+Enter sends where a plain
            // one adds a line.
            Ok((held, _)) => Action::PressKey(Held {
                ctrl: held & keys::CONTROL != 0,
                meta: held & keys::META != 0,
                alt: held & keys::ALT != 0,
                shift: held & keys::SHIFT != 0,
            }),
            Err(_) => Action::PressKey(Held::default()),
        },
        Step::Select { .. } => Action::Select,
        Step::Check { checked, .. } => Action::Check { checked: *checked },
        Step::Fill { .. } => Action::Fill,
        Step::Type { .. } => Action::Type,
        Step::Dialog { op, .. } => Action::Dialog {
            accept: *op == DialogOp::Accept,
        },
        Step::Goto { .. }
        | Step::Back {}
        | Step::Forward {}
        | Step::Reload {}
        | Step::Diagnostics { .. }
        | Step::Cookie(_)
        | Step::Tab { .. }
        // Not asked about: they change nothing.
        | Step::Hover { .. }
        | Step::Scroll { .. }
        | Step::Wait { .. } => Action::Navigate,
    }
}

impl<'a> Run<'a> {
    /// The run of a call that got its turn at `started`.
    pub(crate) fn new(
        inner: &'a Inner,
        cdp: Cdp,
        call: &'a CallId,
        cancel: &'a Cancel,
        tab: Option<TabId>,
        started: Instant,
        approval: Option<&'a str>,
    ) -> Self {
        Self {
            restriction: None,
            inner,
            cdp,
            call,
            cancel,
            never: Cancel::new(),
            tab,
            began: started,
            deadline: started,
            batch_deadline: started + inner.options.batch_timeout,
            wait: StepWait::Between,
            result_watch: None,
            confirmed_result: None,
            prepared: None,
            approval,
            passed: Mutex::new(Vec::new()),
            found: Mutex::new(Vec::new()),
            cut_short: false,
        }
    }
}

impl Run<'_> {
    pub(crate) fn waits_for_load(&self) -> bool {
        matches!(self.wait, StepWait::Load { .. })
    }

    pub(crate) fn options(&self) -> &crate::Options {
        &self.inner.options
    }

    /// Runs the steps in order until one fails or something keeps the next from beginning.
    /// The steps after that are listed as not run. A step's text is written back only when
    /// the step ran to its end (see [`Step::echo`]).
    async fn steps(&mut self, args: &ActArgs) -> (Vec<StepOutcome>, Option<ApiError>) {
        let steps = &args.steps;
        let mut outcomes: Vec<StepOutcome> = Vec::with_capacity(steps.len());
        let mut error: Option<ApiError> = None;
        for (index, step) in steps.iter().enumerate() {
            let mut outcome = StepOutcome {
                step: step.echo(false),
                status: StepStatus::NotRun,
                receipts: Vec::new(),
                error: None,
                approval: None,
            };
            if error.is_none() {
                error = self
                    .held_back()
                    .or_else(|| self.out_of_time())
                    .or_else(|| self.tab_closed(step));
            }
            if error.is_none() {
                if self.inner.options.native && self.restriction.is_none() {
                    self.inner.lock().begin_step(step);
                }
                // A verified place action is followed by a read bound to the
                // requested document. Its evidence is a stronger signal than
                // network idle on a constantly updating map.
                self.wait = if index + 1 == steps.len()
                    && matches!(
                        step,
                        Step::Click { .. }
                            | Step::Press { .. }
                            | Step::Fill { .. }
                            | Step::Scroll { .. }
                    )
                    && self
                        .restriction
                        .is_some_and(crate::site::Restriction::verifies_place)
                {
                    StepWait::PluginObservation
                } else {
                    StepWait::for_step(args, index)
                };
                let ran = self.step(index + 1, step, args).await;
                // A person who has the browser by the time the step ended, or had it while
                // it ran: what the step says it caused, and why it failed, may be of the
                // person's doing (an address, a title, a dialog's text) and is not told.
                let came = self.taken();
                // An approval the step used up is said even when the step then failed.
                let passed = self
                    .passed
                    .get_mut()
                    .unwrap_or_else(PoisonError::into_inner);
                outcome.receipts = std::mem::take(passed);
                match (ran, came) {
                    (Ok(receipts), None) => {
                        outcome.step = step.echo(true);
                        outcome.status = StepStatus::Ok;
                        outcome.receipts.extend(receipts);
                    }
                    (Ok(_), Some(came)) => {
                        outcome.step = step.echo(true);
                        outcome.status = StepStatus::Ok;
                        error = Some(came);
                    }
                    (Err(stop), None) => {
                        let stopped = self.cancel.explain(stop.error);
                        outcome.status = StepStatus::Failed;
                        outcome.receipts.extend(stop.receipts);
                        outcome.approval = stop.approval.map(|facts| *facts);
                        outcome.error = Some(stopped.clone());
                        error = Some(stopped);
                    }
                    (Err(_), Some(came)) => {
                        outcome.status = StepStatus::Failed;
                        outcome.error = Some(came.clone());
                        error = Some(came);
                    }
                }
            }
            outcomes.push(outcome);
        }
        (outcomes, error)
    }

    /// Waits for what the call's `until` names, and says how that went.
    async fn waited_for(&mut self, condition: &Until) -> UntilOutcome {
        if let StepWait::Load { confirmed } = self.wait {
            // The step already spent its budget waiting for this exact navigation.
            let error = self.page().err().or_else(|| {
                (!confirmed).then(|| self.timeout_error("the destination did not finish loading"))
            });
            return UntilOutcome {
                waited_ms: millis(self.began.elapsed()),
                error,
                tab: None,
            };
        }
        if let Some(confirmed) = &self.confirmed_result {
            return UntilOutcome {
                waited_ms: confirmed.waited_ms,
                error: None,
                tab: None,
            };
        }
        let began = Instant::now();
        let (held_in, failed) = match self.until(condition).await {
            Ok(held_in) => (held_in, None),
            Err(mut failed) => {
                if failed.code == ErrorCode::Timeout
                    && (condition.text.is_some() || condition.role.is_some())
                {
                    failed.message.push_str(
                        ". The steps already ran; inspect their result before repeating any input",
                    );
                    if let Some(tab) = self.tab {
                        self.inner
                            .lock()
                            .suggest_result_panels(tab, &mut failed.message);
                    }
                }
                (None, Some(failed))
            }
        };
        // What a wait that ended in a person's time says of the page is not told.
        let failed = match (failed, self.taken()) {
            (Some(_), Some(came)) => Some(came),
            (failed, _) => failed,
        };
        UntilOutcome {
            waited_ms: millis(began.elapsed()),
            error: failed,
            tab: held_in,
        }
    }

    /// The last look of a call, with nothing awaited after it: what happened in the browser
    /// while it ran. `None` when a person has the browser by now, or had it at any time
    /// since the call was admitted: then nothing is shown, not the page and not what
    /// happened in the browser, which may be of the person's doing (a dialog's text, a
    /// popup's title and address, a download's name), and the call says that a person came
    /// unless it says so already.
    fn last_look(&self, error: &mut Option<ApiError>) -> Option<Vec<PageEvent>> {
        let came = self.taken();
        let mut state = self.inner.lock();
        let Some(came) = came else {
            return Some(state.take_events());
        };
        state.drop_events();
        let said = error.as_ref().is_some_and(|error| {
            matches!(error.code, ErrorCode::HumanInControl | ErrorCode::Paused)
        });
        if !said {
            *error = Some(came);
        }
        None
    }

    /// What keeps the call from going on between two steps and before the page is read at
    /// its end: the call was cancelled, or a person has taken the browser.
    fn held_back(&self) -> Option<ApiError> {
        if self.cut_short || self.cancel.is_cancelled() {
            return Some(self.cancel.error());
        }
        self.taken()
    }

    /// A person has the browser now, or had it since this call was admitted and has given it
    /// back already. Either way the call is over: its refs are from before that time.
    fn taken(&self) -> Option<ApiError> {
        self.inner.person_since(ToolName::Act, self.cancel)
    }

    /// Asked right before anything is sent to the page that changes it: input, a value, a
    /// navigation. Nothing more is sent once a person has the browser or has paused the
    /// agent, also in the middle of a step.
    pub(crate) fn still_ours(&self) -> Result<(), Stop> {
        match self.taken() {
            Some(came) => Err(came.into()),
            None => Ok(()),
        }
    }

    /// The call has no time left for another step.
    fn out_of_time(&self) -> Option<ApiError> {
        let limit = seconds(self.options().batch_timeout);
        (Instant::now() >= self.batch_deadline).then(|| {
            ApiError::new(
                ErrorCode::Timeout,
                format!("the call reached its limit of {limit} s before this step"),
            )
        })
    }

    /// The page closed the batch's tab: the steps left were written for that page and do not
    /// go to another. A `tab` step may still pick one.
    fn tab_closed(&self, step: &Step) -> Option<ApiError> {
        let tab = self.tab.filter(|_| !matches!(step, Step::Tab { .. }))?;
        if self.inner.lock().tabs.contains_key(&tab) {
            return None;
        }
        Some(ApiError::new(
            ErrorCode::NotFound,
            format!("tab {tab} closed during the call, and the steps left were for its page"),
        ))
    }

    fn timeout_error(&self, what: &str) -> ApiError {
        let limit = seconds(self.options().step_timeout);
        ApiError::new(ErrorCode::Timeout, format!("{what} within {limit} s"))
    }

    pub(crate) fn awaiting_plugin_observation(&self) -> bool {
        self.wait == StepWait::PluginObservation
    }

    /// When the whole call must be done.
    pub(crate) fn deadline_of_call(&self) -> Instant {
        self.batch_deadline
    }

    /// One step.
    async fn step(&mut self, number: usize, step: &Step, args: &ActArgs) -> Stepped {
        self.began = Instant::now();
        self.deadline = (self.began + self.options().step_timeout).min(self.batch_deadline);
        if crate::steps::puts_into_page(step) {
            let tab = self.page()?;
            self.no_bot_check(tab).await?;
        }
        if self.wait == StepWait::Full && args.until.is_some() {
            self.result_watch = self.result_to_watch(step, args).await;
        }
        match step {
            Step::Tab { op, id, url } => {
                self.tab_step(number, step, *op, *id, url.as_deref()).await
            }
            Step::Dialog { op, text } => self.answer(number, step, *op, text.as_deref()).await,
            Step::Goto { url } => {
                let tab = self.page()?;
                self.goto(tab, number, step, url).await
            }
            Step::Pointer { .. } => self.pointer(self.page()?, number, step).await,
            Step::Upload { target, .. } => {
                let tab = self.page()?;
                let target = self.action_ref(tab, target).await?;
                self.upload(tab, number, step, target).await
            }
            Step::Click { target } => {
                let tab = self.page()?;
                let reference = self.action_ref(tab, target).await?;
                self.point_at(tab, number, step, reference, true).await
            }
            Step::Hover { target } => {
                let tab = self.page()?;
                let reference = self.action_ref(tab, target).await?;
                self.point_at(tab, number, step, reference, false).await
            }
            Step::Fill { target, text } => {
                let tab = self.page()?;
                let reference = self.action_ref(tab, target).await?;
                self.fill(tab, number, step, reference, text).await
            }
            Step::Type { text } => {
                let tab = self.page()?;
                self.type_text(tab, number, step, text).await
            }
            Step::Press { key } => {
                let tab = self.page()?;
                self.press(tab, number, step, key).await
            }
            Step::Select { target, option } => {
                let tab = self.page()?;
                let reference = self.action_ref(tab, target).await?;
                self.select(tab, number, step, reference, option).await
            }
            Step::Check { target, checked } => {
                let tab = self.page()?;
                let reference = self.action_ref(tab, target).await?;
                self.check(tab, number, step, reference, *checked).await
            }
            Step::Scroll { to, by, within } => {
                let tab = self.page()?;
                self.scroll(tab, *to, *by, *within).await
            }
            Step::Back {} => {
                let tab = self.page()?;
                self.history(tab, number, step, false).await
            }
            Step::Forward {} => {
                let tab = self.page()?;
                self.history(tab, number, step, true).await
            }
            Step::Reload {}
            | Step::Diagnostics {
                op:
                    nb_api::tools::DiagnosticOp::ReloadNoCache | nb_api::tools::DiagnosticOp::ReloadSlow,
                ..
            } => {
                let tab = self.page()?;
                self.reload(tab, number, step).await
            }
            Step::Diagnostics { op, .. } => self.recording(self.current()?, number, step, *op),
            Step::Cookie(edit) => self.edit_cookie(self.page()?, number, step, edit).await,
            Step::Wait { .. } => self.wait_step(self.page()?, step).await,
        }
    }

    /// The tab the steps act on.
    pub(crate) fn current(&self) -> Result<TabId, ApiError> {
        let state = self.inner.lock();
        match self.tab {
            Some(tab) if state.tabs.contains_key(&tab) => Ok(tab),
            Some(tab) => Err(tab_gone(tab)),
            None => state.pick_tab(None),
        }
    }

    /// The tab the steps act on, for a step that needs its page: not while a dialog holds it.
    pub(crate) fn page(&self) -> Result<TabId, ApiError> {
        let tab = self.current()?;
        match self
            .inner
            .lock()
            .tabs
            .get(&tab)
            .and_then(|tab| tab.dialog.as_ref())
        {
            Some(dialog) => Err(dialog_open(tab, &dialog.open)),
            None => Ok(tab),
        }
    }

    /// The session of the tab itself, which takes its input.
    pub(crate) fn top_session(&self, tab: TabId) -> Result<SessionId, ApiError> {
        self.inner
            .lock()
            .tabs
            .get(&tab)
            .map(|tab| tab.session.clone())
            .ok_or_else(|| tab_gone(tab))
    }

    /// Runs a command of `tab`'s page. It ends early when a dialog opens in the tab or the tab
    /// closes, at the step's deadline, and when `cancellable` with the call's cancellation.
    /// The command is not sent at all once a person has the browser or has paused the
    /// agent: from that moment the call neither acts on the page nor reads it. That is one
    /// look per command, so a `type` stops between two units of its text.
    pub(crate) async fn raced<T>(
        &self,
        tab: Option<TabId>,
        cancellable: bool,
        call: impl Future<Output = Result<T, CdpError>>,
    ) -> Result<T, Halt> {
        if self.taken().is_some() {
            return Err(Halt::Cancelled);
        }
        self.race(tab, cancellable, call).await
    }

    /// [`Run::raced`] without the look at who has the browser: for the release of a press
    /// that went out, which follows it whoever has the browser by then.
    pub(crate) async fn race<T>(
        &self,
        tab: Option<TabId>,
        cancellable: bool,
        call: impl Future<Output = Result<T, CdpError>>,
    ) -> Result<T, Halt> {
        let cancel = if cancellable {
            self.cancel
        } else {
            &self.never
        };
        let stuck = self
            .inner
            .wait(Some(self.deadline), cancel, |state: &mut State| {
                let Some(tab) = tab else {
                    return Check::Later;
                };
                match state.tabs.get(&tab) {
                    None => Check::Done(Halt::Closed),
                    Some(tab) if tab.dialog.is_some() => Check::Done(Halt::Dialog),
                    Some(_) => Check::Later,
                }
            });
        tokio::select! {
            biased;
            answer = call => answer.map_err(|error| match error {
                CdpError::Detached { .. } => Halt::Detached,
                other => Halt::Cdp(other),
            }),
            waited = stuck => Err(match waited {
                Ok(Waited::Done(halt)) => halt,
                Ok(Waited::TimedOut) => Halt::Timeout,
                Err(_) => Halt::Cancelled,
            }),
        }
    }

    /// A command of `tab`'s page that only a dialog or the deadline keeps from its answer.
    pub(crate) async fn page_call<T>(
        &self,
        tab: TabId,
        call: impl Future<Output = Result<T, CdpError>>,
    ) -> Result<T, Halt> {
        self.raced(Some(tab), false, call).await
    }

    /// What a halt means for a step that needed the answer.
    pub(crate) fn halted(&self, tab: TabId, halt: Halt) -> ApiError {
        match halt {
            Halt::Dialog => {
                let state = self.inner.lock();
                match state.tabs.get(&tab).and_then(|tab| tab.dialog.as_ref()) {
                    Some(dialog) => dialog_open(tab, &dialog.open),
                    None => ApiError::new(
                        ErrorCode::DialogOpen,
                        format!("a dialog opened in tab {tab}"),
                    ),
                }
            }
            // The model may not have heard yet which of the two it was.
            Halt::Detached if self.inner.lock().tabs.contains_key(&tab) => ApiError::new(
                ErrorCode::NotFound,
                format!("tab {tab} or the frame the step worked in went away under the step"),
            ),
            Halt::Closed | Halt::Detached => tab_gone(tab),
            Halt::Timeout => {
                let state = self.inner.lock();
                match state.tabs.get(&tab).and_then(|tab| tab.waiting_for()) {
                    Some(url) => self.timeout_error(&format!(
                        "tab {tab} is waiting for {url} to answer and did nothing else"
                    )),
                    None => self.timeout_error("the page did not answer"),
                }
            }
            Halt::Cancelled => self.cancel.error(),
            Halt::Cdp(error) => cdp_error(error),
        }
    }

    /// Makes `tab` the one Chromium shows, if it is not: a hidden tab draws nothing, and input
    /// goes where a person watching would see it.
    pub(crate) async fn front(&self, tab: TabId) {
        {
            let mut state = self.inner.lock();
            if self.options().native && state.active != Some(tab) {
                // The app refreshes selection when it receives Page.bringToFront.
                // Publish the target of an explicit act before that notification.
                if self.cancel.is_cancelled()
                    || self.inner.policy.admit(ToolName::Act).is_err()
                    || !state.tabs.contains_key(&tab)
                {
                    return;
                }
                state.active = Some(tab);
                self.inner.changed.notify_waiters();
            } else if state.front == Some(tab) {
                return;
            }
        }
        let Ok(session) = self.top_session(tab) else {
            return;
        };
        let shown = self
            .raced(
                None,
                false,
                self.cdp
                    .call(Some(&session), &nb_cdp::protocol::page::BringToFront {}),
            )
            .await;
        match shown {
            Ok(_) => self.inner.lock().front = Some(tab),
            Err(halt) => tracing::debug!(?halt, %tab, "Page.bringToFront"),
        }
    }

    /// Asks the guard about a step that is about to change something. `aim` is what the step
    /// is aimed at, as the page said in the round trip in which the step checked it; `tab` is
    /// `None` for a `tab new` while no tab is open. Every step that changes something comes
    /// through here, so the guard has one place to stand.
    pub(crate) fn guard(
        &self,
        tab: Option<TabId>,
        number: usize,
        step: &Step,
        aim: Option<Aim<'_>>,
    ) -> Result<(), Stop> {
        self.still_ours()?;
        let site = self.site(tab, number, step, aim);
        if let Some(check) = self.restriction {
            check.before(&site)?;
        }
        let said = self
            .inner
            .policy
            .before_step(&site)
            .map_err(|refused| Stop {
                error: refused.error,
                receipts: Vec::new(),
                approval: refused.facts,
            })?;
        if let Some(receipt) = said {
            let mut passed = self.passed.lock().unwrap_or_else(PoisonError::into_inner);
            passed.push(receipt);
        }
        // A dialog that opens from here on is this step's doing: an approval of its answer
        // is bound to what the step acted on.
        self.inner.lock().acting = aim.map(|aim| Opener {
            role: aim.role.to_owned(),
            name: aim.name.to_owned(),
            text: aim.text.to_owned(),
            context: aim.context.map(str::to_owned),
            doc: aim.doc,
            node: aim.node,
        });
        Ok(())
    }

    /// What the guard is told of step `number`: the page as the model has it now, and the
    /// target as the page script read it a moment ago.
    pub(crate) fn site(
        &self,
        tab: Option<TabId>,
        number: usize,
        step: &Step,
        aim: Option<Aim<'_>>,
    ) -> StepSite {
        let state = self.inner.lock();
        let tab = tab.and_then(|tab| state.tabs.get(&tab));
        let url = tab.map_or("", |tab| tab.url());
        let dialog = tab
            .filter(|_| matches!(step, Step::Dialog { .. }))
            .and_then(|tab| tab.dialog.as_ref());
        let origin = address::origin(url);
        // The frames around the target, its own first. A frame element is aimed at for
        // what is in the frame it holds, so that frame comes before them.
        let frames_of = |aim: &Aim<'_>| {
            let Some(tab) = tab else {
                return Vec::new();
            };
            let held = (aim.role == "iframe")
                .then(|| tab.frame_held_by(aim.frame, aim.node))
                .flatten();
            tab.frames_around(held.map_or(aim.frame, |held| held))
        };
        // The origin of the frame the target is in, when it is another than the page's.
        let frame_origin = |frames: &[String]| {
            frames
                .first()
                .filter(|of_frame| **of_frame != origin)
                .cloned()
        };
        let key = match step {
            Step::Press { key } => keys::chord(key).map_or_else(
                |_| key.clone(),
                |(_, key)| match &*key.key {
                    " " => "Space".to_owned(),
                    name => name.to_owned(),
                },
            ),
            _ => String::new(),
        };
        // A dialog is answered for the element whose step opened it, and judged with the
        // frames of the document that raised it.
        let opened = dialog.map(|dialog| {
            let frames = match (tab, &dialog.frame) {
                (Some(tab), Some(frame)) => tab.frames_around(frame),
                _ => Vec::new(),
            };
            let opener = dialog.opener.as_ref();
            let facts = TargetFacts {
                role: opener.map_or_else(String::new, |opener| opener.role.clone()),
                name: opener.map_or_else(String::new, |opener| opener.name.clone()),
                text: opener
                    .filter(|opener| !opener.text.is_empty() && opener.text != opener.name)
                    .map(|opener| opener.text.clone()),
            };
            let target = TargetSite {
                context: opener.and_then(|opener| opener.context.clone()),
                frame_origin: frame_origin(&frames),
                frames,
                document: opener.map_or(0, |opener| opener.doc),
                node: opener.map_or(0, |opener| opener.node),
                ..TargetSite::default()
            };
            (facts, target)
        });
        let (opened_facts, opened_target) = opened.unzip();
        StepSite {
            call: self.call.clone(),
            action: action_of(step),
            document: tab
                .and_then(|tab| tab.main_frame())
                .map_or(0, |top| top.doc),
            target: opened_target.or_else(|| {
                aim.map(|aim| {
                    let frames = frames_of(&aim);
                    let mut target = aim.target_site(frame_origin(&frames), frames);
                    bind_target(step, &mut target);
                    target
                })
            }),
            facts: StepFacts {
                step: u32::try_from(number).unwrap_or(u32::MAX),
                origin: origin.clone(),
                url: url.to_owned(),
                title: tab.map_or_else(String::new, |tab| tab.title.clone()),
                target: opened_facts.or_else(|| {
                    aim.map(|aim| TargetFacts {
                        role: aim.role.to_owned(),
                        name: aim.name.to_owned(),
                        text: (!aim.text.is_empty() && aim.text != aim.name)
                            .then(|| aim.text.to_owned()),
                    })
                }),
                category: None,
                approval_id: None,
            },
            // Without the text the step carries: the guard decides on what is acted on.
            step: step.echo(true).to_string(),
            form: aim.and_then(|aim| aim.form.map(FormRead::site)),
            dialog: dialog.map(|dialog| dialog.open.clone()),
            key,
            opener_origin: tab.and_then(Tab::opener_origin),
            approval: self.approval.map(str::to_owned),
        }
    }

    /// After a step's action: the barrier, the wait, and what they say the action caused.
    /// `at` is where the input went, when it went to an element. In the middle of a batch the
    /// wait is as short as the step allows (see [`Pace`]).
    pub(crate) async fn finish(
        &mut self,
        tab: TabId,
        begun: Begun,
        at: Option<&Site>,
        mut receipts: Vec<Receipt>,
        expect: Expect<'_>,
    ) -> Stepped {
        let also = at.map(Site::frame_and_session);
        let pace = self.wait.pace(expect);
        self.inner
            .barrier(tab, also, self.deadline, self.cancel)
            .await;
        if pace == Pace::Brief {
            // What the action started in a later task (a timer, a submission the browser
            // schedules) has reached the model after one more look a moment later.
            let again = (Instant::now() + SECOND_LOOK).min(self.deadline);
            let open = |state: &mut State| match state.tabs.get(&tab) {
                Some(tab) if tab.dialog.is_none() => Check::<()>::Later,
                _ => Check::Done(()),
            };
            if let Ok(Waited::TimedOut) = self.inner.wait(Some(again), self.cancel, open).await {
                self.inner
                    .barrier(tab, also, self.deadline, self.cancel)
                    .await;
            }
        }
        let settle = self
            .inner
            .settle(tab, begun, pace, self.deadline, self.cancel);
        tokio::pin!(settle);
        let settled = if let Some(before) = self.result_watch.take() {
            tokio::select! {
                biased;
                settled = &mut settle => settled,
                match_result = self.new_result(tab, &before, begun.mark) => {
                    if let Some(mut confirmed) = match_result {
                        receipts.extend(confirmed.navigation.take());
                        self.confirmed_result = Some(confirmed);
                        // The requested result is present in the capture returned to the caller.
                        // No quiet interval was observed, so there is no settled receipt.
                        return Ok(receipts);
                    }
                    settle.await
                }
            }
        } else if self.wait == StepWait::Adaptive
            && matches!(expect, Expect::Navigation(_))
            && self.restriction.is_none()
        {
            let (settled, prepared) = self
                .inner
                .prepare_during_wait(tab, begun, self.cancel, settle)
                .await;
            self.prepared = prepared;
            settled
        } else {
            settle.await
        };
        if let Some(commit) = &settled.commit {
            receipts.push(Receipt::Navigation {
                url: commit.url.clone(),
                within_document: commit.within,
            });
        }
        let after_ms = millis(settled.after);
        match settled.end {
            End::Quiet => {
                receipts.push(Receipt::Settled { after_ms });
                // The page may answer later than the wait looks: the model is told that
                // what it reads next can still be the page from before.
                if matches!(expect, Expect::Answer) && !settled.answered {
                    receipts.push(Receipt::NoChange);
                }
            }
            End::Observable => {
                if let StepWait::Load { confirmed } = &mut self.wait {
                    *confirmed = true;
                }
                if matches!(expect, Expect::Answer) && !settled.answered {
                    receipts.push(Receipt::NoChange);
                }
            }
            End::Busy => receipts.push(Receipt::Unsettled { after_ms }),
            End::Pending => match expect {
                Expect::Navigation(what) => {
                    self.give_up_load(tab).await;
                    let limit = seconds(self.options().step_timeout);
                    let error = ApiError::new(
                        ErrorCode::Timeout,
                        format!("{what} did not answer within {limit} s, and the load was stopped"),
                    );
                    return Err(Stop::after(error, receipts));
                }
                Expect::Anything | Expect::Answer | Expect::Little => {
                    receipts.push(Receipt::Unsettled { after_ms });
                }
            },
            End::Failed { url, reason } => {
                let error = ApiError::new(
                    ErrorCode::NavigationFailed,
                    format!("{url} could not be loaded ({reason})"),
                );
                return Err(Stop::after(error, receipts));
            }
            End::Refused { url, why } => {
                return Err(Stop::after(refused(tab, &url, &why), receipts));
            }
            // A tab the page closed stays the batch's tab: the next step finds it gone.
            End::Dialog | End::Closed => {}
            End::Cancelled => self.cut_short = true,
        }
        Ok(receipts)
    }

    /// Waits a moment for the tabs that pages opened during the call to load, and asks the
    /// browser for their titles, so the event that reports a popup says what it shows.
    async fn popups_known(&mut self) {
        self.deadline = Instant::now() + POPUP_WAIT;
        let known = |state: &mut State| {
            let waiting = state
                .noted_popups()
                .any(|tab| tab.dialog.is_none() && !tab.popup_ready());
            if waiting {
                Check::Later
            } else {
                Check::Done(())
            }
        };
        let _ = self
            .inner
            .wait(Some(self.deadline), &self.never, known)
            .await;
        let popups: Vec<_> = {
            let state = self.inner.lock();
            state
                .noted_popups()
                .map(|tab| (tab.id, tab.target.clone(), tab.stamp))
                .collect()
        };
        for (tab, target, stamp) in popups {
            let ask = GetTargetInfo { target_id: &target };
            match self.raced(None, false, self.cdp.call(None, &ask)).await {
                Ok(told) => {
                    if let Some(tab) = self.inner.lock().tabs.get_mut(&tab)
                        && tab.stamp.same_title(&stamp)
                    {
                        tab.title = told.target_info.title;
                    }
                }
                Err(halt) => tracing::debug!(?halt, %tab, "Target.getTargetInfo"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use nb_api::tools::PageEvent;
    use nb_api::{ErrorCode, TabId};
    use nb_cdp::fake::{Answer, FakeEvent, Request};
    use serde_json::{Value, json};
    use tokio::time::{Duration, sleep};

    use crate::testkit::{Recorded, expect_text, settle};
    use crate::{Cancel, Options};

    const NEXT: &str = "https://example.com/next";

    fn event(method: &str, params: Value) -> FakeEvent {
        FakeEvent::new(Some("page"), method, params)
    }

    fn started(frame: &str, url: &str) -> FakeEvent {
        let started = json!({"frameId": frame, "url": url, "loaderId": "L2", "navigationType": "differentDocument"});
        event("Page.frameStartedNavigating", started)
    }

    fn popup_load(frame: &str, loader: &str) -> FakeEvent {
        FakeEvent::new(
            Some("popup"),
            "Page.lifecycleEvent",
            json!({"frameId":frame,"loaderId":loader,"name":"load"}),
        )
    }

    /// A native popup can finish before attachment. Enabling lifecycle
    /// events then replays load but there is no frameNavigated event.
    async fn popup(url: &str, loader: &str, replay: Vec<FakeEvent>) -> Recorded {
        let page = Recorded::open("form-post").await;
        settle().await;
        page.browser.answer_after(
            "Page.setLifecycleEventsEnabled",
            replay,
            Answer::Result(json!({})),
        );
        let frame = json!({"id":"P","loaderId":loader,"url":url});
        page.browser.answer(
            "Page.getFrameTree",
            Answer::Result(json!({"frameTree":{"frame":frame}})),
        );
        page.browser.answer(
            "Target.getTargetInfo",
            Answer::Result(json!({"targetInfo":{"title":"Child"}})),
        );
        page.browser.emit(
            None,
            "Target.attachedToTarget",
            json!({"sessionId":"popup","waitingForDebugger":true,"targetInfo":{
                "type":"page","targetId":"P","title":"","url":NEXT,"openerId":page.frame()
            }}),
        );
        settle().await;
        page
    }

    async fn reported_popup(page: &Recorded, title: &str, expected_url: &str) -> u64 {
        let args = json!({"steps":[{"do":"wait","ms":10}],"observe":"none"});
        let response = page.act(args, &Cancel::new()).await;
        assert!(response.ok, "{}", response.text);
        let data = response.data.unwrap();
        assert_eq!(
            data.events,
            [PageEvent::Popup {
                tab: TabId(2),
                title: title.into(),
                url: expected_url.into(),
            }]
        );
        assert_eq!(page.driver.inner.lock().active, Some(TabId(1)));
        data.elapsed_ms
    }

    #[tokio::test(start_paused = true)]
    async fn a_loaded_popup_is_known_in_either_order_of_load_and_frame_tree() {
        let page = popup(NEXT, "L", vec![popup_load("P", "L")]).await;
        assert_eq!(reported_popup(&page, "Child", NEXT).await, 10);

        let page = popup(NEXT, "L", vec![]).await;
        let load = async {
            sleep(Duration::from_millis(75)).await;
            page.browser.emit(
                Some("popup"),
                "Page.lifecycleEvent",
                json!({"frameId":"P","loaderId":"L","name":"load"}),
            );
        };
        let (elapsed, ()) = tokio::join!(reported_popup(&page, "Child", NEXT), load);
        assert_eq!(elapsed, 75);
    }

    #[tokio::test(start_paused = true)]
    async fn a_popup_needs_a_real_document_and_its_own_load_event() {
        for (url, loader, events) in [
            ("about:blank", "L", vec![popup_load("P", "L")]),
            ("about:blank#wait", "L", vec![popup_load("P", "L")]),
            (NEXT, "", vec![popup_load("P", "")]),
            (NEXT, "L", vec![popup_load("P", "old")]),
            (NEXT, "L", vec![popup_load("subframe", "L")]),
            (NEXT, "L", vec![]),
        ] {
            let page = popup(url, loader, events).await;
            assert_eq!(reported_popup(&page, "", url).await, 2_010, "{url}");
        }

        let page = popup(NEXT, "L", vec![]).await;
        page.browser.emit(
            Some("popup"),
            "Target.attachedToTarget",
            json!({"sessionId":"child","waitingForDebugger":false,"targetInfo":{
                "type":"iframe","targetId":"F","parentFrameId":"P","title":"","url":NEXT
            }}),
        );
        page.browser.emit(
            Some("child"),
            "Page.lifecycleEvent",
            json!({"frameId":"P","loaderId":"L","name":"load"}),
        );
        assert_eq!(reported_popup(&page, "", NEXT).await, 2_010);
    }

    #[tokio::test(start_paused = true)]
    async fn a_popup_redirect_waits_for_the_next_document_to_load() {
        let final_url = "https://example.com/final";
        for initial in ["about:blank", NEXT] {
            let page = popup(initial, "L", vec![popup_load("P", "L")]).await;
            if initial == NEXT {
                page.browser.emit(
                    Some("popup"),
                    "Page.frameStartedNavigating",
                    json!({"frameId":"P","url":final_url,"loaderId":"new","navigationType":"differentDocument"}),
                );
            }
            let redirect = async {
                sleep(Duration::from_millis(100)).await;
                page.browser.emit(
                    Some("popup"),
                    "Page.frameNavigated",
                    json!({"frame":{"id":"P","url":final_url,"loaderId":"new"}}),
                );
                sleep(Duration::from_millis(100)).await;
                page.browser.emit(
                    Some("popup"),
                    "Page.lifecycleEvent",
                    json!({"frameId":"P","loaderId":"new","name":"load"}),
                );
            };
            let (elapsed, ()) = tokio::join!(reported_popup(&page, "Child", final_url), redirect);
            assert_eq!(elapsed, 200);
        }
    }

    /// A browser that takes `Page.navigate` to a document that loads at once.
    fn navigates(recorded: &Recorded) {
        let frame = recorded.frame().to_owned();
        recorded.browser.respond("Page.navigate", move |request: &Request| {
            let url = request.params["url"].as_str().unwrap();
            let events = vec![
                started(&frame, url),
                event("Page.frameNavigated", json!({"frame": {"id": frame, "loaderId": "L2", "url": url}, "type": "Navigation"})),
                event("Page.lifecycleEvent", json!({"frameId": frame, "loaderId": "L2", "name": "load"})),
            ];
            (events, Answer::Result(json!({"frameId": frame, "loaderId": "L2"})))
        });
    }

    /// A browser that takes every `Page.navigate` elsewhere, as a redirect does: the document
    /// commits at `lands`, answered by the server at `server`. The empty page the driver
    /// sends a tab to is the one address that lands where it was sent.
    fn redirects(recorded: &Recorded, lands: &'static str, server: &'static str) {
        let frame = recorded.frame().to_owned();
        let mut documents = 1;
        recorded.browser.respond("Page.navigate", move |request: &Request| {
            let asked = request.params["url"].as_str().unwrap();
            documents += 1;
            let loader = format!("L{documents}");
            let mut events = vec![started(&frame, asked)];
            let url = if asked == "about:blank" {
                asked
            } else {
                let response = json!({"url": lands, "status": 200, "remoteIPAddress": server});
                events.push(event(
                    "Network.responseReceived",
                    json!({"requestId": loader, "loaderId": loader, "frameId": frame, "type": "Document", "response": response}),
                ));
                lands
            };
            events.push(event("Page.frameNavigated", json!({"frame": {"id": frame, "loaderId": loader, "url": url}, "type": "Navigation"})));
            events.push(event("Page.lifecycleEvent", json!({"frameId": frame, "loaderId": loader, "name": "load"})));
            (events, Answer::Result(json!({"frameId": frame, "loaderId": loader})))
        });
    }

    fn navigated_to(recorded: &Recorded) -> Vec<String> {
        let requests = recorded.browser.requests();
        let navigations = requests
            .iter()
            .filter(|request| request.method == "Page.navigate");
        navigations
            .map(|request| request.params["url"].as_str().unwrap().to_owned())
            .collect()
    }

    /// A document that commits at an address `goto` would refuse is not shown, whoever sent
    /// the tab there. The tab goes to `about:blank` and the step says why.
    #[tokio::test(start_paused = true)]
    async fn a_redirect_to_a_refused_address_is_not_shown() {
        let recorded = Recorded::open("form-post").await;
        redirects(
            &recorded,
            "http://169.254.169.254/latest/meta-data/",
            "169.254.169.254",
        );
        let arguments = json!({"steps": [{"do": "goto", "url": NEXT}, {"do": "wait", "ms": 10}]});
        let response = recorded.act(arguments, &Cancel::new()).await;
        assert_eq!(response.error.as_ref().unwrap().code, ErrorCode::BlockedUrl);
        let said = "\n1 goto https://example.com/next failed: blocked_url: tab t1 went to \
                    http://169.254.169.254/latest/meta-data/: 169.254.169.254 is a link-local \
                    address, which this browser never opens; the tab shows about:blank instead. ";
        assert!(response.text.contains(said), "{}", response.text);
        assert!(
            response
                .text
                .starts_with("[act] stopped at step 1 of 2 · step 2 not run")
        );
        let event = "\n[events] blocked: tab t1 went to http://169.254.169.254/latest/meta-data/, \
                     which this browser does not open, and shows about:blank instead\n";
        assert!(response.text.contains(event), "{}", response.text);
        assert_eq!(navigated_to(&recorded), [NEXT, "about:blank"]);

        // For as long as the tab shows that empty page, a look at it says why it is empty.
        let note = "\n[note] this tab went to http://169.254.169.254/latest/meta-data/: \
                    169.254.169.254 is a link-local address, which this browser never opens; it \
                    shows about:blank instead\n";
        assert!(response.text.contains(note), "{}", response.text);
        assert!(recorded.snapshot(json!({})).await.contains(note));

        // The next document the tab commits is a page like any other.
        redirects(&recorded, NEXT, "93.184.216.34");
        let arguments = json!({"steps": [{"do": "goto", "url": NEXT}]});
        let response = recorded.act(arguments, &Cancel::new()).await;
        assert!(response.ok, "{}", response.text);
        assert!(!response.text.contains("[note]"), "{}", response.text);
    }

    /// A name that passes the rule and resolves to an address inside is caught by the server
    /// that answered, and this machine's own address is opened only when the setting says so.
    #[tokio::test(start_paused = true)]
    async fn a_document_is_judged_by_the_server_that_answered_it_too() {
        let recorded = Recorded::open("form-post").await;
        redirects(&recorded, "https://intranet.example.com/wiki", "10.0.0.5");
        let arguments = json!({"steps": [{"do": "goto", "url": NEXT}], "observe": "none"});
        let response = recorded.act(arguments.clone(), &Cancel::new()).await;
        assert_eq!(response.error.as_ref().unwrap().code, ErrorCode::BlockedUrl);
        let said = "blocked_url: tab t1 went to https://intranet.example.com/wiki: it was \
                    answered by 10.0.0.5, a private address, which this browser never opens; \
                    the tab shows about:blank instead. ";
        assert!(response.text.contains(said), "{}", response.text);

        for (allow_loopback, lands, server) in [
            (false, "http://localhost:7310/readyz", "[::1]"),
            (false, "https://rebind.example.com/", "127.0.0.1"),
            (true, "http://localhost:7310/readyz", "[::1]"),
            (true, "https://rebind.example.com/", "127.0.0.1"),
        ] {
            let options = Options {
                allow_loopback,
                ..Options::default()
            };
            let recorded = Recorded::open_with("form-post", options).await;
            redirects(&recorded, lands, server);
            let response = recorded.act(arguments.clone(), &Cancel::new()).await;
            assert_eq!(response.ok, allow_loopback, "{lands}: {}", response.text);
            let expected: &[&str] = if allow_loopback {
                &[NEXT]
            } else {
                &[NEXT, "about:blank"]
            };
            assert_eq!(navigated_to(&recorded), expected);
        }
    }

    /// Between the refused document and the empty page nothing is read from the tab: not
    /// when the browser is slow to take the tab there, and not when the page's own events
    /// say it has finished loading.
    #[tokio::test(start_paused = true)]
    async fn nothing_is_read_from_a_tab_at_a_refused_address() {
        let recorded = Recorded::open("form-post").await;
        recorded.snapshot(json!({})).await;
        let read = recorded.sent("Accessibility.getFullAXTree");
        // The empty page does not come.
        recorded.browser.answer("Page.navigate", Answer::Silent);
        let frame = recorded.frame().to_owned();
        let inside = "http://192.168.0.1/status";
        recorded.browser.emit(
            Some("page"),
            "Page.frameNavigated",
            json!({"frame": {"id": frame, "loaderId": "L2", "url": inside}, "type": "Navigation"}),
        );
        recorded.browser.emit(
            Some("page"),
            "Page.frameStoppedLoading",
            json!({"frameId": frame}),
        );
        settle().await;
        let text = recorded.snapshot(json!({})).await;
        assert_eq!(navigated_to(&recorded), ["about:blank"]);
        assert_eq!(recorded.sent("Accessibility.getFullAXTree"), read);
        assert!(!text.contains("\n- "), "{text}");
        assert!(
            text.contains("\n[note] this tab went to http://192.168.0.1/status: 192.168.0.1 is a private address, which this browser never opens; it shows about:blank instead\n"),
            "{text}"
        );
        let found = recorded.find(json!({"text": "이름"})).await;
        assert_eq!(found.error.unwrap().code, ErrorCode::Timeout);
        assert_eq!(recorded.sent("Accessibility.getFullAXTree"), read);
    }

    /// A browser whose `Page.navigate` gets no answer until the load is stopped.
    fn hangs(recorded: &Recorded) {
        let frame = recorded.frame().to_owned();
        let stopped = event("Page.frameStoppedLoading", json!({"frameId": frame}));
        recorded
            .browser
            .respond("Page.navigate", move |request: &Request| {
                (
                    vec![started(&frame, request.params["url"].as_str().unwrap())],
                    Answer::Silent,
                )
            });
        recorded
            .browser
            .answer_after("Page.stopLoading", vec![stopped], Answer::Result(json!({})));
    }

    /// A call that ended on a bot check or a block page says so whatever it shows, once, in
    /// the words of the outline's note. A call that shows no page reads the page for it
    /// when the tab's model does not know, and the next look uses that read again; a call
    /// that shows the page reads it no more than a snapshot does.
    #[tokio::test(start_paused = true)]
    async fn a_call_that_ended_on_a_bot_check_says_so_whatever_it_shows() {
        let wait = |observe: &str| json!({"steps": [{"do": "wait", "ms": 10}], "observe": observe});
        let reads = |recorded: &Recorded| {
            (
                recorded.sent("Accessibility.getFullAXTree"),
                recorded.sent("DOMSnapshot.captureSnapshot"),
            )
        };
        for (whose, _, page) in crate::tree::CHALLENGES {
            let note = format!("[note] {}\n", crate::snapshot::bot_check_note(whose));
            let recorded = Recorded::open(page).await;
            let response = recorded.act(wait("none"), &Cancel::new()).await;
            assert!(response.ok, "{page}: {}", response.text);
            assert_eq!(
                response.text.matches("[note]").count(),
                1,
                "{page}: {}",
                response.text
            );
            assert!(response.text.ends_with(&note), "{page}: {}", response.text);
            assert_eq!(response.data.unwrap().bot_check.as_deref(), Some(whose));
            // The page was read for it, and the next look reads it no more.
            let read = reads(&recorded);
            assert!(read.0 > 0 && read.1 > 0, "{page}");
            let outline = recorded.snapshot(json!({})).await;
            assert!(outline.contains(&note), "{page}: {outline}");
            assert_eq!(reads(&recorded), read, "{page}");

            // With the page, its head says it and nothing else does; the page is read as
            // often as for a snapshot.
            let snapshot = Recorded::open(page).await;
            snapshot.snapshot(json!({})).await;
            let observed = Recorded::open(page).await;
            let response = observed.act(wait("viewport"), &Cancel::new()).await;
            assert_eq!(
                response.text.matches("[note]").count(),
                1,
                "{page}: {}",
                response.text
            );
            assert!(
                response
                    .text
                    .contains(&format!(" · control: agent\n{note}")),
                "{page}"
            );
            assert_eq!(response.data.unwrap().bot_check.as_deref(), Some(whose));
            assert_eq!(reads(&observed), reads(&snapshot), "{page}");
        }
        for observe in ["none", "viewport", "interactive"] {
            let recorded = Recorded::open("form-post").await;
            let response = recorded.act(wait(observe), &Cancel::new()).await;
            assert!(
                !response.text.contains("[note]"),
                "{observe}: {}",
                response.text
            );
            assert_eq!(response.data.unwrap().bot_check, None, "{observe}");
        }
    }

    /// Whether a tab ended on a bot check: what the tab's model knows answers without a look
    /// at the page. A document the server answered as a challenge is known from its answer,
    /// and an ordinary page that was read and changed since without a frame of a check is
    /// known to be none.
    #[tokio::test(start_paused = true)]
    async fn a_call_that_shows_no_page_knows_a_check_without_reading_when_it_can() {
        let options = Options {
            allow_loopback: true,
            ..Options::default()
        };
        let recorded = Recorded::open_with("form-post", options).await;
        let blind = json!({"steps": [{"do": "wait", "ms": 10}], "observe": "none"});
        recorded.snapshot(json!({})).await;
        let report =
            json!({"name": crate::model::BINDING, "payload": "1,0", "executionContextId": 1});
        recorded
            .browser
            .emit(Some("page"), "Runtime.bindingCalled", report);
        settle().await;
        let read = recorded.sent("DOMSnapshot.captureSnapshot");
        let response = recorded.act(blind.clone(), &Cancel::new()).await;
        assert!(!response.text.contains("[note]"), "{}", response.text);
        assert_eq!(recorded.sent("DOMSnapshot.captureSnapshot"), read);

        let frame = recorded.frame().to_owned();
        let url = "http://127.0.0.1:18080/forms/form-post.html";
        for (method, params) in [
            (
                "Network.responseReceived",
                json!({
                    "requestId": "L2", "loaderId": "L2", "frameId": frame, "type": "Document",
                    "response": {"url": url, "status": 403, "headers": {"cf-mitigated": "challenge"}},
                }),
            ),
            (
                "Page.frameNavigated",
                json!({"frame": {"id": frame, "loaderId": "L2", "url": url}, "type": "Navigation"}),
            ),
            (
                "Page.lifecycleEvent",
                json!({"frameId": frame, "loaderId": "L2", "name": "load"}),
            ),
        ] {
            recorded.browser.emit(Some("page"), method, params);
        }
        settle().await;
        let read = recorded.sent("DOMSnapshot.captureSnapshot");
        let response = recorded.act(blind, &Cancel::new()).await;
        assert!(response.ok, "{}", response.text);
        let note = format!("[note] {}\n", crate::snapshot::bot_check_note("Cloudflare"));
        assert!(response.text.ends_with(&note), "{}", response.text);
        assert_eq!(recorded.sent("DOMSnapshot.captureSnapshot"), read);
    }

    /// `observe: "full"` shows what a `full` snapshot shows, the notes and what is out of
    /// view included, and is cut and continued as that snapshot is.
    #[tokio::test(start_paused = true)]
    async fn observe_full_shows_what_a_full_snapshot_shows() {
        let wait = |max_chars: u32| json!({"steps": [{"do": "wait", "ms": 10}], "observe": "full", "max_chars": max_chars});
        let page_of = |text: &str| text[text.find("[browser]").unwrap()..].to_owned();
        let acted = Recorded::open("secrets").await;
        let response = acted.act(wait(20_000), &Cancel::new()).await;
        assert!(response.ok, "{}", response.text);
        let page = page_of(&response.text);
        let snapshot = Recorded::open("secrets").await;
        assert_eq!(page, snapshot.snapshot(json!({"mode": "full"})).await);
        // Below the view, and so no line of `viewport`.
        assert!(page.contains("- button \"시험 값 채우기\""), "{page}");
        assert!(!page.contains("[below]"), "{page}");
        assert!(page.contains("\n[note] fields marked secret"), "{page}");

        let acted = Recorded::open("secrets").await;
        let response = acted.act(wait(1_000), &Cancel::new()).await;
        let observation = response.data.unwrap().observation.unwrap();
        let cut = observation.cut.unwrap();
        let snapshot = Recorded::open("secrets").await;
        let first = snapshot
            .snapshot(json!({"mode": "full", "max_chars": 1_000}))
            .await;
        assert_eq!(page_of(&response.text), first);
        assert!(first.contains("[cut] showed "), "{first}");
        let id = observation.view.snapshot_id.to_string();
        let rest = json!({"snapshot_id": id, "offset": cut.next_offset});
        let acted_rest = acted.snapshot(rest.clone()).await;
        assert_eq!(acted_rest, snapshot.snapshot(rest).await);
        assert!(
            acted_rest.contains("- button \"시험 값 채우기\""),
            "{acted_rest}"
        );
    }

    /// A call's time counts from its turn, and the wait for the turn has a limit of its own.
    #[tokio::test(start_paused = true)]
    async fn a_call_counts_its_time_from_its_turn_and_does_not_wait_for_it_forever() {
        let options = crate::Options {
            batch_timeout: Duration::from_secs(200),
            ..crate::Options::default()
        };
        let recorded = Recorded::open_with("form-post", options).await;
        let cancel = Cancel::new();
        let wait = |ms: u64, times: usize| {
            let steps = vec![json!({"do": "wait", "ms": ms}); times];
            json!({"steps": steps, "observe": "none"})
        };
        let second = async {
            sleep(Duration::from_secs(1)).await;
            recorded.act(wait(100, 1), &cancel).await
        };
        let (first, second) = tokio::join!(recorded.act(wait(3_000, 1), &cancel), second);
        assert_eq!(first.data.unwrap().elapsed_ms, 3_000);
        // Two seconds of waiting for the first call are not its own time.
        assert_eq!(second.data.unwrap().elapsed_ms, 100);

        let began = tokio::time::Instant::now();
        let second = async {
            sleep(Duration::from_secs(1)).await;
            recorded.act(wait(100, 1), &cancel).await
        };
        let (first, second) = tokio::join!(recorded.act(wait(10_000, 13), &cancel), second);
        assert!(first.ok, "{}", first.text);
        assert_eq!(began.elapsed(), Duration::from_secs(130));
        assert_eq!(
            second.text,
            "timeout: another call was still running after 120 s and this one did not begin. \
             It did not happen in time; decide the next step from the page in this result, or \
             take a snapshot if it has none.\n"
        );
    }

    /// A frame of the new page that gets no answer does not fail the `goto`, and a page with
    /// many frames is still reported by its own address.
    #[tokio::test(start_paused = true)]
    async fn frames_neither_fail_a_goto_nor_take_its_place_in_the_result() {
        for frames in [1usize, 60] {
            let recorded = Recorded::open("form-post").await;
            let frame = recorded.frame().to_owned();
            recorded.browser.respond("Page.navigate", move |request: &Request| {
                let url = request.params["url"].as_str().unwrap();
                let mut events = vec![
                    started(&frame, url),
                    event("Page.frameNavigated", json!({"frame": {"id": frame, "loaderId": "L2", "url": url}, "type": "Navigation"})),
                ];
                for number in 0..frames {
                    let id = format!("C{number}");
                    let loader = format!("LC{number}");
                    let ad = "https://ads.example/slow";
                    events.push(event("Page.frameAttached", json!({"frameId": id, "parentFrameId": frame})));
                    events.push(event("Page.frameStartedNavigating", json!({"frameId": id, "url": ad, "loaderId": loader, "navigationType": "differentDocument"})));
                    // All but the first get their document; the first gets no answer.
                    if number > 0 {
                        events.push(event("Page.frameNavigated", json!({"frame": {"id": id, "parentId": frame, "loaderId": loader, "url": ad}, "type": "Navigation"})));
                    }
                }
                events.push(event("Page.lifecycleEvent", json!({"frameId": frame, "loaderId": "L2", "name": "load"})));
                (events, Answer::Result(json!({"frameId": frame, "loaderId": "L2"})))
            });
            let arguments = json!({"steps": [{"do": "goto", "url": NEXT}], "observe": "none"});
            let response = recorded.act(arguments, &Cancel::new()).await;
            assert_eq!(
                response.text,
                "[act] 1 of 1 steps ok · 500 ms\n\
                 1 goto https://example.com/next ok -> navigation, new document \
                 https://example.com/next; settled after 500 ms\n",
                "{frames} frames"
            );
            assert_eq!(recorded.sent("Page.stopLoading"), 0);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn goto_reports_the_navigation_and_shows_the_page_it_reached() {
        let recorded = Recorded::open("form-post").await;
        navigates(&recorded);
        let arguments = json!({"steps": [{"do": "goto", "url": NEXT}], "observe": "interactive"});
        let response = recorded.act(arguments, &Cancel::new()).await;
        assert!(response.ok, "{}", response.text);
        expect_text("form-post.act-goto", &response.text);
        assert_eq!(recorded.sent("Page.navigate"), 1);
        assert_eq!(recorded.sent("Page.stopLoading"), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn steps_after_a_failed_one_are_listed_as_not_run() {
        let recorded = Recorded::open("form-post").await;
        navigates(&recorded);
        let arguments = json!({
            "steps": [
                {"do": "goto", "url": NEXT},
                {"do": "goto", "url": "http://10.0.0.7/admin"},
                {"do": "goto", "url": "https://example.com/third"},
                {"do": "wait", "ms": 100},
            ],
            "observe": "none",
        });
        let response = recorded.act(arguments, &Cancel::new()).await;
        assert_eq!(response.error.as_ref().unwrap().code, ErrorCode::BlockedUrl);
        expect_text("form-post.act-stopped", &response.text);
        assert_eq!(recorded.sent("Page.navigate"), 1);
        let ran: Vec<bool> = response
            .data
            .unwrap()
            .steps
            .iter()
            .map(|step| step.error.is_some())
            .collect();
        assert_eq!(ran, [false, true, false, false]);
    }

    #[tokio::test(start_paused = true)]
    async fn an_address_that_does_not_answer_is_given_up_at_the_step_limit() {
        let recorded = Recorded::open("form-post").await;
        hangs(&recorded);
        let arguments = json!({"steps": [{"do": "goto", "url": "https://example.com/slow"}], "observe": "none"});
        let response = recorded.act(arguments, &Cancel::new()).await;
        assert_eq!(response.error.as_ref().unwrap().code, ErrorCode::Timeout);
        assert_eq!(
            response.text,
            "[act] stopped at step 1 of 1 · 10,000 ms\n\
             1 goto https://example.com/slow failed: timeout: https://example.com/slow did not answer within 10 s, and the load was stopped. \
             It did not happen in time; decide the next step from the page in this result, or take a snapshot if it has none.\n"
        );
        // Stopped, so the tab is the page it was and can be read at once.
        assert_eq!(recorded.sent("Page.stopLoading"), 1);
        let began = tokio::time::Instant::now();
        assert!(
            recorded
                .snapshot(json!({}))
                .await
                .contains("forms/form-post.html")
        );
        assert_eq!(began.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_goto_stops_the_load_and_runs_nothing_more() {
        let recorded = Recorded::open("form-post").await;
        hangs(&recorded);
        let cancel = Cancel::new();
        let arguments = json!({
            "steps": [{"do": "goto", "url": "https://example.com/slow"}, {"do": "wait", "ms": 100}],
            "observe": "viewport",
        });
        let caller = async {
            sleep(Duration::from_secs(2)).await;
            assert!(cancel.cancel());
        };
        let (response, ()) = tokio::join!(recorded.act(arguments, &cancel), caller);
        assert_eq!(response.error.as_ref().unwrap().code, ErrorCode::Cancelled);
        assert_eq!(
            response.text,
            "[act] stopped at step 1 of 2 · step 2 not run · 2,000 ms\n\
             1 goto https://example.com/slow failed: cancelled: stopped on request. \
             The call was cancelled; do not run its steps again unless you are asked to.\n"
        );
        assert_eq!(recorded.sent("Page.stopLoading"), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_navigation_the_browser_says_failed_is_the_steps_failure() {
        let recorded = Recorded::open("form-post").await;
        let frame = recorded.frame().to_owned();
        let down = "https://example.com/down";
        recorded.browser.respond("Page.navigate", move |_: &Request| {
            let events = vec![
                started(&frame, down),
                event("Network.requestWillBeSent", json!({"requestId": "L2", "loaderId": "L2", "frameId": frame, "type": "Document"})),
                event("Network.loadingFailed", json!({"requestId": "L2", "errorText": "net::ERR_CONNECTION_REFUSED"})),
                event(
                    "Page.frameNavigated",
                    json!({"frame": {"id": frame, "loaderId": "L2", "url": "chrome-error://chromewebdata/", "unreachableUrl": down}}),
                ),
                event("Page.lifecycleEvent", json!({"frameId": frame, "loaderId": "L2", "name": "load"})),
            ];
            let answer = json!({"frameId": frame, "loaderId": "L2", "errorText": "net::ERR_CONNECTION_REFUSED"});
            (events, Answer::Result(answer))
        });
        let arguments = json!({"steps": [{"do": "goto", "url": down}], "observe": "none"});
        let response = recorded.act(arguments, &Cancel::new()).await;
        assert_eq!(
            response.error.as_ref().unwrap().code,
            ErrorCode::NavigationFailed
        );
        assert!(
            response.text.contains("1 goto https://example.com/down failed: navigation_failed: https://example.com/down could not be loaded (net::ERR_CONNECTION_REFUSED)."),
            "{}",
            response.text
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_dialog_that_opens_on_the_way_ends_the_step_and_is_reported() {
        let recorded = Recorded::open("form-post").await;
        let frame = recorded.frame().to_owned();
        recorded
            .browser
            .respond("Page.navigate", move |request: &Request| {
                let events = vec![
                    started(&frame, request.params["url"].as_str().unwrap()),
                    event(
                        "Page.javascriptDialogOpening",
                        json!({"message": "작성 중인 내용이 있습니다", "type": "beforeunload"}),
                    ),
                ];
                (events, Answer::Silent)
            });
        let arguments = json!({"steps": [{"do": "goto", "url": NEXT}, {"do": "wait", "ms": 100}], "observe": "viewport"});
        let response = recorded.act(arguments, &Cancel::new()).await;
        expect_text("form-post.act-dialog", &response.text);
        assert_eq!(response.error.as_ref().unwrap().code, ErrorCode::DialogOpen);
        assert_eq!(recorded.sent("Page.stopLoading"), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_ends_with_browser_restarted_when_the_browser_goes_away_under_it() {
        let recorded = Recorded::open("form-post").await;
        let arguments = json!({"steps": [{"do": "wait", "ms": 5_000}, {"do": "wait", "ms": 100}], "observe": "viewport"});
        let browser = async {
            sleep(Duration::from_secs(1)).await;
            // What the daemon does when Chromium exits.
            recorded.driver.detach();
        };
        let cancel = Cancel::new();
        let (response, ()) = tokio::join!(recorded.act(arguments, &cancel), browser);
        assert_eq!(
            response.error.as_ref().unwrap().code,
            ErrorCode::BrowserRestarted
        );
        assert_eq!(
            response.text,
            "[act] stopped at step 1 of 2 · step 2 not run · 1,000 ms\n\
             1 wait 5000 ms failed: browser_restarted: the browser stopped while the call was running. \
             The browser restarted and refs are gone; take a new snapshot and check the page before repeating any step.\n"
        );

        // A call that comes while no browser is attached waits for one, and says so if none comes.
        let began = tokio::time::Instant::now();
        let response = recorded
            .act(
                json!({"steps": [{"do": "wait", "ms": 100}]}),
                &Cancel::new(),
            )
            .await;
        assert_eq!(
            response.error.as_ref().unwrap().code,
            ErrorCode::BrowserRestarted
        );
        assert_eq!(began.elapsed(), Duration::from_secs(15));
        assert!(response.text.starts_with(
            "browser_restarted: the browser is not running and did not start within 15 s."
        ));
    }
}
