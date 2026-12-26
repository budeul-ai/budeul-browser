//! Explicit act conditions. A wait step only watches its tab. After the final
//! step, until may also follow a popup. A fresh outline match can finish the
//! step early only if we can return that very observation.

use std::fmt::Write;
use std::time::Duration;

use nb_api::tools::{ActArgs, Receipt, SnapshotMode, Step, TabOp, Until};
use nb_api::{ApiError, Elapsed, ErrorCode, PageText, Quoted, Ref, TabId};
use tokio::time::Instant;

use super::error;
use crate::act::{Halt, Run, Stepped, dialog_open, millis, observation_mode, refused, seconds};
use crate::address;
use crate::find::ControlQuery;
use crate::model::{NavSince, State};
use crate::settle::{End, Pace};
use crate::snapshot::{Captured, Observation, tab_gone};
use crate::tree::{Needle, Tree};
use crate::wait::{Check, Waited};

/// A wait for a text or for an element to go looks at the page again after this long even
/// when no event said it changed: some changes send none (see `crate::capture`).
const LOOK_AGAIN: Duration = Duration::from_millis(500);
/// And not sooner than this after the last look, however often the page says it changed: a
/// look reads the whole page.
const LOOK_APART: Duration = Duration::from_millis(100);

/// A condition a `wait` step or an `until` waits for.
enum Condition {
    Outline(OutlineCondition),
    Url(String),
    Gone(Ref),
}

/// Conditions checked on the accessibility tree. Compile the query once
/// for all reads, including the final confirmation of the returned page.
enum OutlineCondition {
    Text(String, Needle),
    Control(ControlQuery),
}

impl OutlineCondition {
    fn from_fields(text: Option<&str>, role: Option<&str>, name: Option<&str>) -> Option<Self> {
        match (text, role, name) {
            (Some(text), None, None) => Some(Self::Text(text.to_owned(), Needle::new(text))),
            (None, Some(role), Some(name)) => Some(Self::Control(ControlQuery::new(role, name))),
            _ => None,
        }
    }

    fn shown_by(&self, tree: &Tree) -> bool {
        match self {
            Self::Text(_, needle) => needle.shown_by(tree),
            Self::Control(query) => query.ready(tree),
        }
    }

    fn missing(&self) -> String {
        match self {
            Self::Text(text, _) => format!("{} did not appear", Quoted(text)),
            Self::Control(query) => format!(
                "no unique enabled {} named {} appeared",
                PageText(&query.role),
                Quoted(&query.name)
            ),
        }
    }
}

impl Condition {
    fn shown_by(&self, tree: &Tree) -> bool {
        matches!(self, Self::Outline(query) if query.shown_by(tree))
    }

    fn from_until(until: &Until) -> Option<Self> {
        if let Some(gone) = until.gone {
            return Some(Self::Gone(gone));
        }
        if let Some(url) = &until.url {
            return Some(Self::Url(url.clone()));
        }
        OutlineCondition::from_fields(
            until.text.as_deref(),
            until.role.as_deref(),
            until.name.as_deref(),
        )
        .map(Self::Outline)
    }
}

/// Which page may supply the final result. Clicks and keys need a trustworthy negative
/// baseline. A goto needs a different top document, committed and loaded after dispatch.
enum ResultDocument {
    Unchanged(u64),
    Destination(Option<String>),
}

pub(crate) struct ResultWatch {
    condition: Condition,
    document: ResultDocument,
    since: u64,
    noted: u64,
    mode: Option<SnapshotMode>,
    max_chars: u32,
}

/// The final observation built in the same synchronous operation that confirmed the result.
pub(crate) struct ConfirmedResult {
    pub tab: TabId,
    pub observation: Option<Observation>,
    pub check: Option<&'static str>,
    pub navigation: Option<Receipt>,
    pub waited_ms: u64,
}

impl ResultWatch {
    pub(super) fn destination(&mut self, loader: Option<String>) {
        if let ResultDocument::Destination(expected) = &mut self.document {
            *expected = loader;
        }
    }

    /// The document whose outline may satisfy the condition. None ends the shortcut;
    /// Later waits only for an explicitly requested destination to commit and load.
    fn ready(&self, state: &State, id: TabId, action_mark: u64) -> Check<Option<u64>> {
        let Some(tab) = state.tabs.get(&id) else {
            return Check::Done(None);
        };
        if state.noted != self.noted || tab.dialog.is_some() {
            return Check::Done(None);
        }
        match &self.document {
            ResultDocument::Unchanged(doc) => {
                let same =
                    tab.stamp.doc == *doc && tab.nav_since(self.since) == NavSince::default();
                Check::Done(same.then_some(*doc))
            }
            ResultDocument::Destination(None) => Check::Done(None),
            ResultDocument::Destination(Some(loader)) => {
                let nav = tab.nav_since(action_mark);
                if nav.failed.is_some() || nav.refused.is_some() {
                    return Check::Done(None);
                }
                if nav.pending {
                    return Check::Later;
                }
                let Some(commit) = nav.commit else {
                    return Check::Later;
                };
                if commit.within {
                    return Check::Done(None);
                }
                let Some(frame) = tab.main_frame() else {
                    return Check::Later;
                };
                if frame.loader.as_ref() != loader || frame.url != commit.url {
                    return Check::Done(None);
                }
                if !frame.loaded {
                    return Check::Later;
                }
                Check::Done(Some(tab.stamp.doc))
            }
        }
    }

    fn same_document(&self, state: &State, tab: TabId, mark: u64, doc: u64) -> bool {
        matches!(self.ready(state, tab, mark), Check::Done(Some(current)) if current == doc)
    }
}

impl Run<'_> {
    pub(crate) async fn wait_step(&self, tab: TabId, step: &Step) -> Stepped {
        let condition = match step {
            Step::Wait {
                gone: Some(gone), ..
            } => Condition::Gone(*gone),
            Step::Wait { ms: Some(ms), .. } => {
                // Counted from the step's start, like its limit: a wait as long as a step
                // may take is over just in time.
                let until = self.began + Duration::from_millis(u64::from(*ms));
                tokio::select! {
                    () = tokio::time::sleep_until(until.min(self.deadline)) => {}
                    () = self.cancel.cancelled() => return Err(self.cancel.error().into()),
                }
                if until > self.deadline {
                    let limit = seconds(self.options().batch_timeout);
                    return Err(error(
                        ErrorCode::Timeout,
                        format!("the call reached its limit of {limit} s during this wait"),
                    ));
                }
                return Ok(Vec::new());
            }
            Step::Wait {
                text, role, name, ..
            } => Condition::Outline(
                OutlineCondition::from_fields(text.as_deref(), role.as_deref(), name.as_deref())
                    .ok_or_else(|| ApiError::invalid_argument("missing wait condition"))?,
            ),
            _ => unreachable!("only wait steps reach wait_step"),
        };
        let began = Instant::now();
        self.wait_for(tab, &condition).await?;
        Ok(vec![Receipt::Settled {
            after_ms: millis(began.elapsed()),
        }])
    }

    /// A speculative read may use at most 50 ms of the step, before target and approval
    /// checks. An inconclusive or pre-existing match always takes the usual wait.
    pub(crate) async fn result_to_watch(&self, step: &Step, args: &ActArgs) -> Option<ResultWatch> {
        // Normalize potentially long caller input outside the tab-model lock.
        let condition @ Condition::Outline(_) = Condition::from_until(args.until.as_ref()?)? else {
            return None;
        };
        let baseline = {
            let state = self.inner.lock();
            if state.noted_popups().next().is_some() {
                return None;
            }
            let document = match step {
                Step::Click { .. } | Step::Press { .. } => {
                    let current = state.tabs.get(&self.tab?)?;
                    if current.waiting_for().is_some() || current.dialog.is_some() {
                        return None;
                    }
                    ResultDocument::Unchanged(current.stamp.doc)
                }
                Step::Goto { .. }
                | Step::Tab {
                    op: TabOp::New,
                    url: Some(_),
                    ..
                } => ResultDocument::Destination(None),
                _ => return None,
            };
            ResultWatch {
                condition,
                document,
                since: state.seq,
                noted: state.noted,
                mode: observation_mode(args.observe),
                max_chars: crate::max_chars(args.max_chars),
            }
        };
        let ResultDocument::Unchanged(doc) = baseline.document else {
            return Some(baseline);
        };
        let tab = self.tab?;
        let deadline = self
            .deadline
            .min(Instant::now() + Duration::from_millis(50));
        let found =
            tokio::time::timeout_at(deadline, self.inner.capture(tab, self.cancel, deadline))
                .await
                .ok()?
                .ok()?;
        let Captured::Page(capture) = found else {
            return None;
        };
        let absent = !capture.unstable
            && !capture.tree.truncated
            && !baseline.condition.shown_by(&capture.tree)
            && {
                let state = self.inner.lock();
                baseline.same_document(&state, tab, baseline.since, doc)
                    && state
                        .tabs
                        .get(&tab)
                        .is_some_and(|tab| tab.stamp == capture.stamp && tab.held_frames() == 0)
            };
        self.inner.keep_capture(tab, *capture);
        (absent && Instant::now() < deadline).then_some(baseline)
    }

    /// A DOM change can land between the AX request and its reply. Never
    /// render that older capture. One fresh look can still confirm a result
    /// without waiting for a continually changing document to become quiet.
    async fn matching_capture(
        &self,
        tab: TabId,
        before: &ResultWatch,
        mark: u64,
        doc: u64,
        looked: Instant,
    ) -> Option<crate::capture::Capture> {
        let mut retry_input = None;
        loop {
            let input = {
                let mut state = self.inner.lock();
                if !before.same_document(&state, tab, mark, doc) || self.cancel.is_cancelled() {
                    return None;
                }
                let current = state.tabs.get_mut(&tab)?;
                let capture = current.capture.as_ref()?;
                if capture.unstable
                    || capture.stamp.doc != current.stamp.doc
                    || capture.stamp.input != current.stamp.input
                    || retry_input.is_some_and(|input| {
                        input != current.stamp.input || current.held_frames() != 0
                    })
                {
                    return None;
                }
                if capture.stamp == current.stamp {
                    if !before.condition.shown_by(&capture.tree) {
                        return None;
                    }
                    return current.capture.take();
                }
                if retry_input.is_some() || current.held_frames() != 0 {
                    return None;
                }
                current.stamp.input
            };
            // This runs alongside settle. The original step deadline, the
            // read rate limit and cancellation still govern the second look.
            let next = looked + LOOK_APART;
            if next >= self.deadline {
                return None;
            }
            if Instant::now() < next {
                tokio::select! {
                    () = self.cancel.cancelled() => return None,
                    () = tokio::time::sleep_until(next) => {}
                }
            }
            {
                let state = self.inner.lock();
                let current = state.tabs.get(&tab)?;
                if !before.same_document(&state, tab, mark, doc)
                    || current.stamp.input != input
                    || current.held_frames() != 0
                    || self.cancel.is_cancelled()
                    || Instant::now() >= self.deadline
                {
                    return None;
                }
            }
            let Condition::Outline(query) = &before.condition else {
                return None;
            };
            if !self.outline_matches(tab, query).await.ok()? {
                return None;
            }
            retry_input = Some(input);
        }
    }

    /// Only a match from the expected document can finish the step ahead of quiet.
    /// The watcher shares the normal wait's deadline, cancellation and matching rules.
    pub(crate) async fn new_result(
        &self,
        tab: TabId,
        before: &ResultWatch,
        mark: u64,
    ) -> Option<ConfirmedResult> {
        let started = Instant::now();
        let ready = self
            .inner
            .wait(Some(self.deadline), self.cancel, |state| {
                before.ready(state, tab, mark)
            })
            .await
            .ok()?;
        let Waited::Done(Some(doc)) = ready else {
            return None;
        };
        let looked = self.find_match(tab, &before.condition).await.ok()?;
        let capture = self
            .matching_capture(tab, before, mark, doc, looked)
            .await?;
        // From final validation through rendering there is no suspension point. Never
        // carry a capture across a popup wait, or look it up under a replacement tab.
        let stamp = capture.stamp;
        let check = capture.tree.check();
        let observation = if let Some(mode) = before.mode {
            Some(
                self.inner
                    .observe_captured(
                        tab,
                        mode,
                        None,
                        before.max_chars,
                        Captured::Page(Box::new(capture)),
                    )
                    .ok()?,
            )
        } else {
            self.inner.keep_capture(tab, capture);
            None
        };
        let state = self.inner.lock();
        let current = state.tabs.get(&tab)?;
        if !before.same_document(&state, tab, mark, doc)
            || current.stamp != stamp
            || self.cancel.is_cancelled()
        {
            return None;
        }
        let navigation = current
            .nav_since(mark)
            .commit
            .map(|commit| Receipt::Navigation {
                url: commit.url,
                within_document: commit.within,
            });
        Some(ConfirmedResult {
            tab,
            observation,
            check,
            navigation,
            waited_ms: millis(started.elapsed()),
        })
    }

    /// Keep the opener's wait alive while the latest popup changes. Its deadline
    /// and errors govern the call even when a popup closes or opens a dialog.
    async fn wait_with_popups(
        &self,
        tab: TabId,
        condition: &Condition,
    ) -> Result<Option<TabId>, ApiError> {
        if matches!(condition, Condition::Gone(_)) {
            return self.wait_for(tab, condition).await.map(|()| None);
        }
        let here = self.wait_for(tab, condition);
        tokio::pin!(here);
        let mut popup = None;
        let mut ended = false;
        loop {
            let changed = self.inner.until(None, self.cancel, |state| {
                let newest = state
                    .noted_popups()
                    .last()
                    .filter(|other| other.id != tab && other.ready)
                    .map(|other| other.id);
                if newest == popup {
                    Check::Later
                } else {
                    Check::Done(newest)
                }
            });
            tokio::select! {
                biased;
                held = &mut here => {
                    return held.map(|()| None).map_err(|mut error| {
                        if error.code == ErrorCode::Timeout && let Some(id) = popup {
                            let _ = write!(error.message, "; tab {id}, which opened during the call, was looked at too");
                        }
                        error
                    });
                }
                next = changed => {
                    popup = next?.flatten();
                    ended = false;
                }
                held = self.wait_for(popup.unwrap_or(tab), condition), if popup.is_some() && !ended => {
                    if held.is_ok() {
                        return Ok(popup);
                    }
                    ended = true;
                }
            }
        }
    }

    /// The call's `until`: wait for the condition and any navigation it found.
    pub(crate) async fn until(&mut self, condition: &Until) -> Result<Option<TabId>, ApiError> {
        self.deadline = (Instant::now() + self.options().step_timeout).min(self.deadline_of_call());
        let tab = self.current()?;
        let condition = Condition::from_until(condition)
            .ok_or_else(|| ApiError::invalid_argument(Until::GUIDANCE))?;
        let begun = self.inner.begin_watching(tab);
        if let Some(popup) = self.wait_with_popups(tab, &condition).await? {
            return Ok(Some(popup));
        }
        // The condition may have held the moment a new page committed: let that page load,
        // and say so when it does not.
        let has_new_document = {
            let state = self.inner.lock();
            let nav = state.tabs.get(&tab).map(|tab| tab.nav_since(begun.mark));
            nav.is_some_and(|nav| {
                nav.pending
                    || nav.failed.is_some()
                    || nav.commit.is_some_and(|commit| !commit.within)
            })
        };
        if !has_new_document {
            return Ok(None);
        }
        self.inner
            .barrier(tab, None, self.deadline, self.cancel)
            .await;
        let settled = self
            .inner
            .settle(tab, begun, Pace::Full, self.deadline, self.cancel)
            .await;
        match settled.end {
            End::Quiet | End::Busy | End::Observable => Ok(None),
            End::Pending => Err(self.halted(tab, Halt::Timeout)),
            End::Failed { url, reason } => Err(ApiError::new(
                ErrorCode::NavigationFailed,
                format!("{url} could not be loaded ({reason})"),
            )),
            End::Refused { url, why } => Err(refused(tab, &url, &why)),
            End::Dialog => Err(self.halted(tab, Halt::Dialog)),
            End::Closed => Err(tab_gone(tab)),
            End::Cancelled => Err(self.cancel.error()),
        }
    }

    async fn outline_matches(
        &self,
        tab: TabId,
        query: &OutlineCondition,
    ) -> Result<bool, ApiError> {
        if matches!(query, OutlineCondition::Text(..)) {
            return self.reads(tab, |tree| query.shown_by(tree)).await;
        }
        let capture = self
            .inner
            .capture_with_trust(tab, self.cancel, self.deadline, Duration::ZERO)
            .await?;
        if let Captured::Page(page) = &capture {
            let state = self.inner.lock();
            let current = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?;
            if page.unstable || current.stamp.doc != page.stamp.doc || current.held_frames() != 0 {
                return Ok(false);
            }
        }
        self.read_capture(tab, capture, |tree| query.shown_by(tree))
    }

    /// Waits until `condition` holds, looking when the page changes. Errors: `timeout` at the
    /// step's deadline, `dialog_open` when a dialog takes the page, `cancelled`.
    async fn wait_for(&self, tab: TabId, condition: &Condition) -> Result<(), ApiError> {
        self.find_match(tab, condition).await.map(|_| ())
    }

    /// Keep the start, not the end, of the matching read. A large capture
    /// can already have consumed the entire minimum interval between reads.
    async fn find_match(&self, tab: TabId, condition: &Condition) -> Result<Instant, ApiError> {
        let began = Instant::now();
        loop {
            // What the model says now; what is seen is kept for the message of a timeout.
            let (stamp, url, title, going) = {
                let state = self.inner.lock();
                let tab_state = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?;
                if let Some(dialog) = &tab_state.dialog {
                    return Err(dialog_open(tab, &dialog.open));
                }
                (
                    tab_state.stamp,
                    tab_state.url().to_owned(),
                    tab_state.title.clone(),
                    tab_state.waiting_for().map(str::to_owned),
                )
            };
            let looked = Instant::now();
            let on_its_way = going.is_some();
            let waiting_for = match condition {
                // A tab on its way elsewhere does not show the page the condition is about
                // (design §5.6), and answers nothing either: the wait is for it to arrive.
                _ if on_its_way => {
                    let going = going.unwrap_or_default();
                    format!("tab {tab} got no answer from {going}")
                }
                Condition::Url(glob) => {
                    if address::glob(glob, &url) {
                        return Ok(looked);
                    }
                    format!("the address did not match {}", Quoted(glob))
                }
                Condition::Outline(query) => {
                    if self.outline_matches(tab, query).await? {
                        return Ok(looked);
                    }
                    query.missing()
                }
                Condition::Gone(target) => {
                    let bound = self.inner.lock().refs.resolve(*target, tab).cloned();
                    let binding = match bound {
                        Ok(binding) => binding,
                        // Its document is gone, and the element with it.
                        Err(stale) if stale.code == ErrorCode::StaleRef => return Ok(looked),
                        Err(unknown) => return Err(unknown),
                    };
                    let there = |tree: &Tree| tree.index_of(binding.node, binding.doc).is_some();
                    if !self.reads(tab, there).await? {
                        return Ok(looked);
                    }
                    format!(
                        "{target} ({} {}) did not go away",
                        binding.role,
                        Quoted(&binding.name)
                    )
                }
            };
            let by_address = matches!(condition, Condition::Url(_));
            let changed = |state: &mut State| {
                let Some(tab) = state.tabs.get(&tab) else {
                    return Check::Done(());
                };
                if tab.dialog.is_some() {
                    return Check::Done(());
                }
                let leaving = tab.waiting_for().is_some();
                if on_its_way || by_address {
                    let moved = leaving != on_its_way || tab.url() != url;
                    return if moved { Check::Done(()) } else { Check::Later };
                }
                // A page that keeps changing is read at most every `LOOK_APART`; one that
                // says nothing is read again after `LOOK_AGAIN`.
                let moved = leaving || !tab.stamp.same_structure(&stamp);
                let at = looked + if moved { LOOK_APART } else { LOOK_AGAIN };
                if Instant::now() >= at {
                    Check::Done(())
                } else {
                    Check::At(at)
                }
            };
            match self
                .inner
                .wait(Some(self.deadline), self.cancel, changed)
                .await?
            {
                Waited::Done(()) => {}
                Waited::TimedOut => {
                    let waited = Elapsed(millis(began.elapsed()));
                    return Err(ApiError::new(
                        ErrorCode::Timeout,
                        format!(
                            "{waiting_for} within {waited}; the page is {} at {url}",
                            Quoted(&title)
                        ),
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
