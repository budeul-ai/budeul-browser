//! Observations: a capture of a tab written as the text and data of a `snapshot`, and the
//! texts kept so that a cut result can be continued.

use std::collections::VecDeque;
use std::fmt::Write;
use std::sync::Arc;
use std::time::Duration;

use nb_api::control::ControlState;
use nb_api::tools::{Cut, PageHeader, SnapshotArgs, SnapshotData, SnapshotMode, View};
use nb_api::{ApiError, ErrorCode, Ref, SnapshotId, TabId, ToolName};

use tokio::time::Instant;

use crate::capture::{self, Capture, Plan};
use crate::model::State;
use crate::refs::Binding;
use crate::render::{self, Slice};
use crate::tree::{FormHint, Node, Place, Tree, flag};
use crate::wait::Check;
use crate::{Cancel, Inner, cdp_error, max_chars};

mod prepare;
mod visual;
pub(crate) use prepare::Prepared;

/// How many cut outlines are kept for continuation.
const MAX_KEPT: usize = 8;
/// And how many bytes of text they may hold together; the oldest go first.
const MAX_KEPT_BYTES: usize = 4 * 1024 * 1024;
/// A ref remembers this much of the name its element had.
pub(crate) const BOUND_NAME_CHARS: usize = 500;
/// A capture is taken at most this often when documents change under it; the last is read
/// through and may mix two states of the page.
const CAPTURE_ATTEMPTS: usize = 3;
/// The longest the last of them is waited for.
const LAST_ATTEMPT: Duration = Duration::from_secs(10);
/// A capture checked against the page less than this ago is used as it is, as long as no event
/// said the page changed: it is what a capture taken that much earlier would be.
const TRUST: Duration = Duration::from_millis(300);

/// An outline that did not fit its result, kept to be read on.
struct Kept {
    tab: TabId,
    /// The result's data without its `cut`.
    data: SnapshotData,
    text: Arc<str>,
}

#[derive(Default)]
pub(crate) struct CutStore {
    kept: VecDeque<Kept>,
}

impl CutStore {
    /// Return the first page and retain the original outline only when there is more.
    fn first_page(&mut self, text: String, max_chars: u32, data: &mut SnapshotData) -> String {
        let slice = render::slice(&text, 0, max_chars);
        let Some(cut) = cut_of(&slice) else {
            return text;
        };
        let body = text[slice.start..slice.end].to_owned();
        self.keep(Kept {
            tab: data.page.tab,
            data: data.clone(),
            text: text.into(),
        });
        data.cut = Some(cut);
        body
    }

    fn keep(&mut self, kept: Kept) {
        self.kept.push_back(kept);
        let bytes = |kept: &VecDeque<Kept>| kept.iter().map(|kept| kept.text.len()).sum::<usize>();
        while self.kept.len() > MAX_KEPT
            || (self.kept.len() > 1 && bytes(&self.kept) > MAX_KEPT_BYTES)
        {
            self.kept.pop_front();
        }
    }

    fn get(&self, id: SnapshotId) -> Option<&Kept> {
        self.kept
            .iter()
            .find(|kept| kept.data.view.snapshot_id == id)
    }

    pub fn forget_tab(&mut self, tab: TabId) {
        self.kept.retain(|kept| kept.tab != tab);
    }

    pub fn clear(&mut self) {
        self.kept.clear();
    }
}

/// A tab as a result shows it: the data, and the part of the outline that fits.
pub(crate) struct Observation {
    pub data: SnapshotData,
    pub body: String,
    /// Whose bot check or block page the page looks like, as a note of `data` says it. Not
    /// kept for the rest of a cut outline, which no `act` shows.
    pub check: Option<&'static str>,
}

#[derive(Clone, Copy)]
struct Outline {
    tab: TabId,
    mode: SnapshotMode,
    scope: Option<Ref>,
    max_chars: u32,
}

impl Outline {
    fn header(
        self,
        tab_state: &crate::model::Tab,
        id: SnapshotId,
        control: ControlState,
        tabs: u32,
    ) -> SnapshotData {
        SnapshotData {
            scope: self.scope,
            page: PageHeader {
                tab: self.tab,
                tabs,
                url: tab_state.url().to_owned(),
                title: tab_state.title.clone(),
                dialog: tab_state.dialog.as_ref().map(|dialog| dialog.open.clone()),
                file_chooser: tab_state.file_chooser,
            },
            view: View {
                top: 0,
                bottom: 0,
                page_height: 0,
                snapshot_id: id,
                control,
            },
            above: None,
            below: None,
            beside: None,
            cut: None,
            notes: Vec::new(),
        }
    }
}

impl Observation {
    /// A pending page or dialog keeps the last viewport position, never the old body.
    fn unread(mut data: SnapshotData, last: Option<&Capture>) -> Self {
        if let Some(last) = last {
            data.view.top = last.view.top();
            data.view.bottom = last.view.bottom();
            data.view.page_height = last.view.page_height();
        }
        Self {
            data,
            body: String::new(),
            check: None,
        }
    }

    /// The text of the observation: the lines above the outline, the outline, the lines below.
    pub fn text(&self) -> String {
        format!("{}{}{}", self.data.head(), self.body, self.data.tail())
    }
}

/// A capture, or the reason there is none.
pub(crate) enum Captured {
    Page(Box<Capture>),
    /// A JavaScript dialog is open: the page answers nothing until the dialog is answered.
    Dialog,
    /// The tab is on its way to this address and the answer has not come: Chromium holds every
    /// command to the page until it does.
    Loading(String),
}

/// What keeps a tab from being read, when something does.
enum Held {
    Nothing,
    Dialog,
    Gone,
}

fn cut_of(slice: &Slice) -> Option<Cut> {
    slice.next_offset().map(|next_offset| Cut {
        shown: slice.shown,
        total: slice.total,
        next_offset,
    })
}

impl Inner {
    pub(crate) async fn snapshot(
        &self,
        args: &SnapshotArgs,
        cancel: &Cancel,
    ) -> Result<(Observation, Option<String>), ApiError> {
        let _turn = self.enter(ToolName::Snapshot, cancel).await?;
        let max = max_chars(args.max_chars);
        if let Some(id) = args.snapshot_id {
            return self
                .lock()
                .continued(id, args.offset.unwrap_or(0), max)
                .map(|o| (o, None));
        }
        let tab = self.ready_tab(args.tab, cancel).await?;
        let patience = Instant::now() + self.options.step_timeout;
        if !args.visual {
            let observation = self
                .observe(tab, args.mode, args.scope, max, cancel, patience)
                .await?;
            return Ok((observation, None));
        }
        let outline = Outline {
            tab,
            mode: args.mode,
            scope: args.scope,
            max_chars: max,
        };
        let (observation, bytes) = self.visual_snapshot(outline, cancel, patience).await?;
        Ok((observation, Some(bytes)))
    }

    /// The tab as it is now, in `mode`, with at most `max_chars` characters of outline. A tab
    /// that waits for the answer to a navigation is waited for until `patience`.
    pub(crate) async fn observe(
        &self,
        tab: TabId,
        mode: SnapshotMode,
        scope: Option<Ref>,
        max_chars: u32,
        cancel: &Cancel,
        patience: Instant,
    ) -> Result<Observation, ApiError> {
        let captured = self.capture(tab, cancel, patience).await?;
        self.observe_captured(tab, mode, scope, max_chars, captured)
    }

    /// Render the capture on which the caller has just checked its result condition.
    pub(crate) fn observe_captured(
        &self,
        tab: TabId,
        mode: SnapshotMode,
        scope: Option<Ref>,
        max_chars: u32,
        captured: Captured,
    ) -> Result<Observation, ApiError> {
        let control = self.policy.control();
        self.render_locked(
            &mut self.lock(),
            control,
            Outline {
                tab,
                mode,
                scope,
                max_chars,
            },
            captured,
        )
    }

    /// Only final observations allocate snapshot IDs, references or continuation data.
    fn render_locked(
        &self,
        state: &mut State,
        control: ControlState,
        outline: Outline,
        captured: Captured,
    ) -> Result<Observation, ApiError> {
        let Outline {
            tab,
            mode,
            scope,
            max_chars,
        } = outline;
        let id = SnapshotId(state.next_snapshot);
        state.next_snapshot += 1;
        let tabs = u32::try_from(state.tabs.len()).unwrap_or(u32::MAX);
        let State {
            tabs: all,
            refs,
            cuts,
            ..
        } = state;
        let tab_state = all.get_mut(&tab).ok_or_else(|| tab_gone(tab))?;
        let bound = scope.map(|root| refs.resolve(root, tab)).transpose()?;
        let mut data = outline.header(tab_state, id, control, tabs);
        let blocked = tab_state.blocked_note();
        let capture = match captured {
            Captured::Page(capture) => capture,
            held => {
                match (held, blocked) {
                    (_, Some(blocked)) => data.notes.push(blocked),
                    (Captured::Loading(url), None) => {
                        let prior = tab_state.note_pending(&url);
                        data.notes
                            .push(loading_note(tab, &url, self.options.step_timeout, prior));
                    }
                    _ => {}
                }
                return Ok(Observation::unread(data, tab_state.capture.as_ref()));
            }
        };
        // A popup may have already changed the opener's title while CDP
        // was collecting the rest of this snapshot.
        if tab_state.stamp.same_title(&capture.stamp) {
            tab_state.title.clone_from(&capture.title);
            data.page.title.clone_from(&capture.title);
        }
        data.view.top = capture.view.top();
        data.view.bottom = capture.view.bottom();
        data.view.page_height = capture.view.page_height();
        let tree = &capture.tree;
        let root = if let (Some(reference), Some(bound)) = (scope, bound) {
            let Some(index) = tree.index_of(bound.node, bound.doc) else {
                if tab_state.stamp.doc == capture.stamp.doc {
                    tab_state.capture = Some(*capture);
                }
                return Err(ApiError::new(
                    ErrorCode::NotFound,
                    format!("{reference} is no longer in this page's outline"),
                ));
            };
            Some(index)
        } else {
            None
        };
        let outline = render::outline(tree, mode, root, &capture.view, &mut |_, node| {
            refs.issue(binding(tab, tree, node))
        });
        data.notes = capture_notes(&capture, outline.more_button_labels);
        data.notes.extend(blocked);
        data.above = outline.above;
        data.below = outline.below;
        data.beside = outline.beside;
        let body = cuts.first_page(outline.text, max_chars, &mut data);
        let (unstable, check) = (capture.unstable, capture.tree.check());
        // The capture goes back to the tab for the next call, unless a document changed.
        if tab_state.stamp.doc == capture.stamp.doc {
            for frame in &capture.frames {
                if let (Some(owner), Some(known)) =
                    (frame.owner, tab_state.frames.get_mut(&frame.id))
                    && known.doc == frame.doc
                {
                    known.owner = Some(owner);
                }
            }
            tab_state.capture = Some(*capture);
        }
        if unstable {
            state.forget_refs_of_gone_docs();
        }
        Ok(Observation { data, body, check })
    }

    /// A capture of the tab that is current. The tab's last capture is used again when no
    /// event said the DOM changed and a new layout snapshot, far cheaper than the accessibility
    /// trees, shows the same DOM; within [`TRUST`] of such a check it is used unchecked. Else a
    /// new capture is taken. The capture is taken out of the tab; [`Inner::observe`] and the
    /// other readers put it back.
    ///
    /// A tab that waits for the answer to a navigation of its top frame cannot be read: the
    /// capture waits for the answer until `patience` and says [`Captured::Loading`] after that.
    pub(crate) async fn capture(
        &self,
        tab: TabId,
        cancel: &Cancel,
        patience: Instant,
    ) -> Result<Captured, ApiError> {
        self.capture_with_trust(tab, cancel, patience, TRUST).await
    }

    /// Resolving a named action must also notice changes during the normal
    /// read cache window, e.g. when a second matching button just appeared.
    pub(crate) async fn capture_with_trust(
        &self,
        tab: TabId,
        cancel: &Cancel,
        patience: Instant,
        trust: Duration,
    ) -> Result<Captured, ApiError> {
        let mut attempt = 0;
        loop {
            let held = self
                .until(Some(patience), cancel, |state| {
                    match state.tabs.get_mut(&tab) {
                        None => Check::Done(Held::Gone),
                        Some(tab) if tab.dialog.is_some() => Check::Done(Held::Dialog),
                        Some(tab) => tab
                            .wait_to_read(patience)
                            .map_or(Check::Done(Held::Nothing), Check::At),
                    }
                })
                .await?;
            match held {
                Some(Held::Nothing) => {}
                Some(Held::Dialog) => return Ok(Captured::Dialog),
                Some(Held::Gone) => return Err(tab_gone(tab)),
                None => {
                    let state = self.lock();
                    let tab_state = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?;
                    if let Some(url) = tab_state.waiting_for() {
                        return Ok(Captured::Loading(url.to_owned()));
                    }
                    // The commit raced the last deadline check. Read what is available.
                    continue;
                }
            }
            attempt += 1;
            let last = attempt >= CAPTURE_ATTEMPTS;
            let (plan, mut lent, held_frames) = {
                let mut state = self.lock();
                let tab_state = state.tabs.get_mut(&tab).ok_or_else(|| tab_gone(tab))?;
                let lent = Lent {
                    inner: self,
                    tab,
                    capture: tab_state.capture.take(),
                };
                let held_frames = tab_state.held_frames();
                let mut plan = Plan::of(&state, tab).ok_or_else(|| tab_gone(tab))?;
                plan.native_plugin = self.options.native
                    && matches!(&state.call, Some((ToolName::Plugin(_), call)) if !call.is_cancelled());
                (plan, lent, held_frames)
            };
            let stamp = plan.stamp;
            let work = async {
                match lent.capture.as_mut() {
                    // A frame began to go elsewhere, or one that did is back: the capture is
                    // of other frames than are read now.
                    Some(capture) if !plan.reads_the_frames_of(capture) => lent.capture = None,
                    Some(capture)
                        if capture.stamp == stamp && capture.verified.elapsed() < trust => {}
                    // No event said the DOM changed: one cheap look tells whether that is so,
                    // and brings where everything is now.
                    Some(capture) if capture.stamp.same_structure(&stamp) => {
                        if !capture::refresh(&plan, capture).await? {
                            lent.capture = None;
                        }
                    }
                    _ => lent.capture = None,
                }
                match lent.capture.take() {
                    Some(capture) => Ok(capture),
                    None => capture::take(plan).await,
                }
            };
            // Commands to a page with an open dialog get no answer, nor do those to a page or a
            // frame that began to go elsewhere: stop waiting for them and look again. A frame
            // that got a new document means the same: what is being read is no longer the
            // page. The last attempt is read through whatever the frames do, so that a page
            // whose frames never rest is read at all; what it gives says so in a note.
            let interrupted = self.until(None, cancel, |state| match state.tabs.get(&tab) {
                Some(tab)
                    if tab.dialog.is_none()
                        && tab.waiting_for().is_none()
                        && (last
                            || (tab.held_frames() == held_frames
                                && tab.stamp.doc == stamp.doc)) =>
                {
                    Check::Later
                }
                _ => Check::Done(()),
            });
            let mut capture = tokio::select! {
                capture = work => capture.map_err(cdp_error)?,
                waited = interrupted => {
                    waited?;
                    continue;
                }
                // A frame that began to go elsewhere during the last attempt may answer
                // nothing for as long as its server takes.
                () = tokio::time::sleep(LAST_ATTEMPT), if last => {
                    return Err(ApiError::new(
                        ErrorCode::Timeout,
                        format!(
                            "tab {tab} kept loading new documents and could not be read in \
                             {CAPTURE_ATTEMPTS} attempts"
                        ),
                    ));
                }
            };
            let state = self.lock();
            let now = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?.stamp;
            if now.doc == capture.stamp.doc {
                return Ok(Captured::Page(Box::new(capture)));
            }
            if last {
                capture.unstable = true;
                return Ok(Captured::Page(Box::new(capture)));
            }
        }
    }

    /// Puts a capture back for the next call, unless a document changed since it was taken.
    pub(crate) fn keep_capture(&self, tab: TabId, capture: Capture) {
        let mut state = self.lock();
        // Refs issued from a capture that was taken while a document went point into that
        // document: nothing forgets them later, since the document is already gone.
        if capture.unstable {
            state.forget_refs_of_gone_docs();
        }
        if let Some(tab_state) = state.tabs.get_mut(&tab)
            && tab_state.stamp.doc == capture.stamp.doc
        {
            if tab_state.stamp.same_title(&capture.stamp) {
                tab_state.title.clone_from(&capture.title);
            }
            tab_state.capture = Some(capture);
        }
    }
}

/// A tab's last capture while a new look at the tab is under way. When the look ends without
/// having used it up (it was interrupted or cancelled, or the browser did not answer), the
/// capture goes back to its tab, so that the next look is a cheap one again.
struct Lent<'a> {
    inner: &'a Inner,
    tab: TabId,
    capture: Option<Capture>,
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        let Some(capture) = self.capture.take() else {
            return;
        };
        let mut state = self.inner.lock();
        if let Some(tab) = state.tabs.get_mut(&self.tab)
            && tab.capture.is_none()
            && tab.stamp.doc == capture.stamp.doc
        {
            tab.capture = Some(capture);
        }
    }
}

impl State {
    /// A textual condition timed out after input. Offer scoped reads from the same page
    /// using the last capture; never start another CDP operation just to explain a timeout.
    pub(crate) fn suggest_result_panels(&mut self, tab: TabId, message: &mut String) {
        let Some(page) = self.tabs.get(&tab) else {
            return;
        };
        if page.frames.len() < 2
            || page.dialog.is_some()
            || page.waiting_for().is_some()
            || page.blocked.is_some()
        {
            return;
        }
        if let Some(capture) = &page.capture
            && !capture.unstable
            && capture.stamp == page.stamp
            && capture.tree.check().is_none()
        {
            let mut count = 0;
            let panels = capture
                .tree
                .nodes
                .iter()
                .filter(|node| {
                    node.role.as_ref() == "iframe"
                        && node.place == Place::InView
                        && node.has(flag::REFABLE)
                        && !node.name.is_empty()
                })
                .take(3);
            for panel in panels {
                message.push_str(if count == 0 {
                    ". Read a panel with snapshot by ref: "
                } else {
                    ", "
                });
                render::push_quoted(message, &panel.name, 60);
                let reference = self.refs.issue(binding(tab, &capture.tree, panel));
                let _ = write!(message, " [ref={reference}]");
                count += 1;
            }
            if count != 0 {
                return;
            }
        }
        message.push_str(". Use find with role iframe, then snapshot the result panel by ref");
    }

    /// The next part of a cut outline.
    fn continued(
        &self,
        id: SnapshotId,
        offset: u32,
        max_chars: u32,
    ) -> Result<Observation, ApiError> {
        let kept = self.cuts.get(id).ok_or_else(|| {
            ApiError::new(
                ErrorCode::NotFound,
                format!("snapshot {id} was not cut or is no longer kept; take a new snapshot"),
            )
        })?;
        let slice = render::slice(&kept.text, offset, max_chars);
        let mut data = kept.data.clone();
        data.cut = cut_of(&slice);
        Ok(Observation {
            data,
            body: kept.text[slice.start..slice.end].to_owned(),
            check: None,
        })
    }
}

/// As much of a name as a ref remembers.
pub(crate) fn bound_name(name: &str) -> &str {
    match name.char_indices().nth(BOUND_NAME_CHARS) {
        Some((end, _)) => &name[..end],
        None => name,
    }
}

/// What a ref of `node` is bound to.
pub(crate) fn binding(tab: TabId, tree: &Tree, node: &Node) -> Binding {
    let frame = &tree.frames[usize::from(node.frame)];
    Binding {
        tab,
        frame: Arc::clone(&frame.id),
        doc: frame.doc,
        node: node.backend,
        role: (&*node.role).into(),
        name: bound_name(&node.name).into(),
    }
}

/// What a reader must know about how far a capture can be trusted.
fn capture_notes(capture: &Capture, more_button_labels: bool) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(whose) = capture.tree.check() {
        notes.push(bot_check_note(whose));
    } else if more_button_labels {
        notes.push(
            "More same-name buttons are offscreen. Use find with the desired visible text to match a hint, then verify its ref.".to_owned(),
        );
    }
    if capture.unstable {
        notes.push(
            "the page kept loading new documents while it was read; this may mix two states"
                .to_owned(),
        );
    }
    if capture.tree.truncated {
        notes.push(format!(
            "the page is very large; only its first {} nodes are in this outline",
            capture.tree.nodes.len()
        ));
    }
    match capture.tree.form_hint() {
        Some(FormHint::Secret) => notes.push(SECRET_NOTE.to_owned()),
        Some(FormHint::SignIn) if capture.tree.check().is_none() => {
            notes.push(SIGN_IN_NOTE.to_owned());
        }
        _ => {}
    }
    notes
}

/// What a result says of a page that looks like a bot check or a block page
/// ([`crate::tree::CHALLENGES`]): such a page is for a person.
pub(crate) use nb_api::tools::bot_check_note;

/// What an observation says when a secret field is in view outside the page's header, menus,
/// sidebars and footer ([`crate::tree::Tree::form_hint`]). A condition, so that a
/// page that merely offers a sign-in does not send the reader to a person.
pub(crate) const SECRET_NOTE: &str =
    "fields marked secret are for a person; if the task needs them filled, call request_help";

const SIGN_IN_NOTE: &str = "If the owner must sign in, call request_help with reason=sign_in and a message before clicking login. Continue public tasks without signing in.";

/// What an observation says of a tab that cannot be read because it waits for an answer.
fn loading_note(tab: TabId, url: &str, limit: Duration, prior: u8) -> String {
    let next = match prior {
        0 => format!(
            "Call snapshot with {{\"tab\":\"{tab}\"}} now. It waits up to {} s. Check the new page before acting.",
            limit.as_secs_f64()
        ),
        1 => format!(
            "The first follow-up read ended before the response arrived. \
             Call snapshot with {{\"tab\":\"{tab}\"}} one last time now to verify the outcome."
        ),
        _ => "The response is still pending after two follow-up reads. Report the outcome as unconfirmed.".to_owned(),
    };
    format!("the tab is waiting for {url} to answer. {next} Do not resubmit or wait a fixed time.")
}

/// The error of a call that needs to read a tab which waits for the answer to a navigation.
pub(crate) fn still_loading(tab: TabId, url: &str) -> ApiError {
    ApiError::new(
        ErrorCode::Timeout,
        format!("tab {tab} is waiting for {url} to answer and cannot be read until it does"),
    )
}

pub(crate) fn tab_gone(tab: TabId) -> ApiError {
    ApiError::new(ErrorCode::NotFound, format!("tab {tab} is closed"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use nb_cdp::fake::{Answer, FakeEvent, Request};

    use super::{SECRET_NOTE, TRUST};
    use crate::Cancel;
    use crate::testkit::{Recorded, expect_text, lines_of, settle};
    use crate::tree::{CHALLENGES, Node, Place, flag};

    const BOT_CHECK: &str = "[note] this looks like a bot check or a block page (";

    /// The outline of each recorded fixture page, pinned: the files are the grammar.
    #[tokio::test]
    async fn writes_the_recorded_pages_as_the_files_say() {
        for (page, mode) in [
            ("form-post", "viewport"),
            ("form-post", "interactive"),
            ("unnamed", "full"),
            ("secrets", "full"),
            ("secret-names", "full"),
            ("text-security", "full"),
            ("scroll", "viewport"),
            // A page wider than the window: what is beside the view is counted.
            ("sideways", "viewport"),
            ("frame-nested", "full"),
            ("shadow-dom", "full"),
            ("states", "full"),
            ("selects", "full"),
            ("covered-modal", "viewport"),
            // Pages built after real ones (`fixtures/real`); the tests below say what each
            // is there for.
            ("real-place-panel", "viewport"),
            ("real-place-panel", "interactive"),
            ("real-place-hours", "viewport"),
            ("real-directions", "viewport"),
            ("real-result-list", "viewport"),
            ("real-collapsed-selects", "full"),
        ] {
            let recorded = Recorded::open(page).await;
            let text = recorded.snapshot(json!({"mode": mode})).await;
            expect_text(&format!("{page}.{mode}"), &text);
        }
    }

    /// Every bot check and block page the outline knows has a page built after it
    /// (`fixtures/real`, one per row of the table): the result says once that it looks like
    /// one, whose, that it is for a person and what to call, and nothing inside the frame
    /// of a check has a ref, in the outline or from `find`.
    #[tokio::test]
    async fn a_bot_check_or_a_block_page_says_that_it_is_for_a_person() {
        for (whose, _, page) in CHALLENGES {
            let recorded = Recorded::open(page).await;
            let text = recorded.snapshot(json!({"mode": "viewport"})).await;
            let notes: Vec<&str> = text
                .lines()
                .filter(|line| line.starts_with(BOT_CHECK))
                .collect();
            assert_eq!(
                notes,
                [format!(
                    "{BOT_CHECK}{whose}); it is for a person, not for you: do not try to pass \
                     it, call request_help"
                )],
                "{page}: {text}"
            );
            let mut inside = None;
            for line in text.lines() {
                let indent = line.len() - line.trim_start().len();
                if inside.is_some_and(|frame| indent <= frame) {
                    inside = None;
                }
                if line.contains("[bot check: for a person]") {
                    inside = Some(indent);
                }
                assert!(
                    inside.is_none() || !line.contains("[ref="),
                    "{page}: {line}"
                );
            }
            for mode in ["full", "interactive"] {
                let other = recorded.snapshot(json!({"mode": mode})).await;
                assert!(other.contains(notes[0]), "{page} {mode}: {other}");
            }
            // `extract` says it too, under its first line, whatever it reads.
            for what in ["text", "links", "table", "form"] {
                let read = recorded.extract(json!({"what": what})).await;
                assert!(read.ok, "{page} {what}: {}", read.text);
                let second = read.text.lines().nth(1);
                assert_eq!(second, Some(notes[0]), "{page} {what}: {}", read.text);
                assert_eq!(read.text.matches("[note]").count(), 1, "{page} {what}");
            }
            for words in ["사람", "로봇", "이미지", "확인", "Cloudflare", "reCAPTCHA"] {
                let found = recorded.find(json!({"text": words, "limit": 100})).await;
                let refs: Vec<String> = found
                    .data
                    .iter()
                    .flat_map(|data| &data.matches)
                    .map(|found| format!("[ref={}]", found.target))
                    .collect();
                let full = recorded.snapshot(json!({"mode": "full"})).await;
                let mut inside = None;
                for line in full.lines() {
                    let indent = line.len() - line.trim_start().len();
                    if inside.is_some_and(|frame| indent <= frame) {
                        inside = None;
                    }
                    if line.contains("[bot check: for a person]") {
                        inside = Some(indent);
                    }
                    assert!(
                        inside.is_none() || !refs.iter().any(|found| line.contains(found)),
                        "{page}: find {words} gave a ref of {line}"
                    );
                }
            }
            expect_text(&format!("{page}.viewport"), &text);
        }
    }

    /// A secret field in view says once, under the head, that such fields are for a person
    /// and what to call when the task needs them filled, so that a model calls for a person
    /// instead of asking for the password in chat (the QA task `fixture-sign-in-help`). A page
    /// without one says nothing. The same field out of view, not drawn, disabled, or inside
    /// the page's header, menus, sidebar or footer says nothing either: a sign-in box that a
    /// site puts on every page leaves a search a search.
    #[tokio::test]
    async fn a_secret_field_in_view_says_who_fills_it() {
        let note = format!("[note] {SECRET_NOTE}\n");
        assert_eq!(
            note,
            "[note] fields marked secret are for a person; if the task needs them filled, call \
             request_help\n"
        );
        let recorded = Recorded::open("secrets").await;
        for mode in ["viewport", "interactive", "full"] {
            let text = recorded.snapshot(json!({"mode": mode})).await;
            assert_eq!(text.matches(&note).count(), 1, "{mode}: {text}");
            assert!(
                text.contains(&format!(" · control: agent\n{note}- ")),
                "{mode}: {text}"
            );
        }
        let ordinary = Recorded::open("form-post").await;
        for mode in ["viewport", "interactive", "full"] {
            let text = ordinary.snapshot(json!({"mode": mode})).await;
            assert!(!text.contains("[note]"), "{mode}: {text}");
        }

        let mut capture = {
            let mut state = recorded.driver.inner.lock();
            let tab = state.pick_tab(None).unwrap();
            state.tabs.get_mut(&tab).unwrap().capture.take().unwrap()
        };
        let tree = &mut capture.tree;
        let secret: Vec<usize> = (0..tree.nodes.len())
            .filter(|&index| tree.nodes[index].has(flag::SECRET))
            .collect();
        assert_eq!(secret.len(), 4);
        let original = tree.nodes.clone();
        assert!(tree.asks_for_a_secret());
        let mut asks = |change: &dyn Fn(&mut Node)| {
            tree.nodes.clone_from(&original);
            for &index in &secret {
                change(&mut tree.nodes[index]);
            }
            tree.asks_for_a_secret()
        };
        for place in [
            Place::Above,
            Place::Below,
            Place::Aside,
            Place::Clipped,
            Place::Unknown,
        ] {
            assert!(!asks(&|node| node.place = place), "{place:?}");
        }
        assert!(!asks(&|node| node.flags |= flag::DISABLED));
        // One field in view is enough; the ones out of view count for nothing.
        let password = secret[0];
        tree.nodes.clone_from(&original);
        for &index in &secret[1..] {
            tree.nodes[index].place = Place::Below;
        }
        assert!(tree.asks_for_a_secret());
        tree.nodes[password].place = Place::Below;
        assert!(!tree.asks_for_a_secret());
        // Where the form is: the landmarks around every page of a site, or the page itself.
        let form = original[password].parent as usize;
        for (role, counts) in [
            ("banner", false),
            ("navigation", false),
            ("complementary", false),
            ("contentinfo", false),
            ("main", true),
            ("region", true),
            ("dialog", true),
            ("form", true),
        ] {
            // The field's own parent, or one further up.
            for holder in [form, original[form].parent as usize] {
                tree.nodes.clone_from(&original);
                tree.nodes[holder].role = role.into();
                assert_eq!(tree.asks_for_a_secret(), counts, "{role} at {holder}");
            }
        }
    }

    /// The other side of the bot check: no other recorded page is taken for one. Among
    /// them are a page with the badge of an invisible reCAPTCHA and the frame of its picture
    /// question out of sight (`recaptcha-badge.html`), and a long article that quotes what
    /// block pages say (`about-blocks.html`).
    #[tokio::test]
    async fn an_ordinary_page_is_not_taken_for_a_bot_check() {
        let known: Vec<&str> = CHALLENGES.iter().map(|&(_, _, page)| page).collect();
        let mut names: Vec<String> = std::fs::read_dir(crate::testkit::pages_dir())
            .unwrap()
            .filter_map(|entry| entry.unwrap().file_name().into_string().ok())
            .filter_map(|file| file.strip_suffix(".json").map(str::to_owned))
            .filter(|name| !known.contains(&name.as_str()))
            .collect();
        names.sort();
        assert!(
            names.iter().any(|name| name == "real-recaptcha-badge")
                && names.iter().any(|name| name == "real-about-blocks")
                && names.len() > 20,
            "{names:?}"
        );
        for name in names {
            let recorded = Recorded::open(&name).await;
            for mode in ["viewport", "full"] {
                let text = recorded.snapshot(json!({"mode": mode})).await;
                assert!(
                    !text.contains(BOT_CHECK) && !text.contains("[bot check"),
                    "{name}: {text}"
                );
            }
            let read = recorded.extract(json!({"what": "text"})).await;
            assert!(!read.text.contains(BOT_CHECK), "{name}: {}", read.text);
        }
    }

    /// The lines of `text` without their indent.
    fn flat(text: &str) -> Vec<&str> {
        text.lines().map(str::trim_start).collect()
    }

    /// The panel of a place as a map service draws it (`qa/fixtures/site/real/place-panel.html`). The
    /// rows of the panel are labelled by texts in boxes of one pixel that only screen readers
    /// get; judged by its box, each would be "scrolled out of sight", and the phone number,
    /// joined to its label, would go with it.
    #[tokio::test]
    async fn a_label_for_screen_readers_is_in_view_where_its_row_is() {
        let recorded = Recorded::open("real-place-panel").await;
        let text = recorded.snapshot(json!({"mode": "viewport"})).await;
        let lines = flat(&text);
        for line in [
            "- text \"주소\"",
            "- text \"영업시간\"",
            "- text \"전화번호 · 02-749-4500\"",
            "- text \"홈페이지\"",
            "- text \"편의 · 남/녀 화장실 구분, 무선 인터넷, 주차\"",
        ] {
            assert!(lines.contains(&line), "{line}\n{text}");
        }
        // A label and the text it labels are one part; the icon badges after a name are
        // parts of their own.
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("- button \"영업 중 · 별점 4.87 · 리뷰 2,351\" [ref=")),
            "{text}"
        );
    }

    /// The list of places of the same page: an advertisement says so on the line of its item,
    /// and the name of a place stands apart from its badges and its kind.
    /// The ref is bound to the browser's name, which `find` takes with or without the marks.
    #[tokio::test]
    async fn an_advertisement_is_marked_on_its_item_and_a_name_is_not_fused_with_its_badges() {
        let recorded = Recorded::open("real-place-panel").await;
        let text = recorded.snapshot(json!({"mode": "full"})).await;
        let lines = flat(&text);
        let items = |line: &str| lines.iter().filter(|&&other| other == line).count();
        assert_eq!(
            (items("- listitem ad"), items("- listitem")),
            (3, 5),
            "{text}"
        );
        let name = "모래내 커피로스터스 역삼점 · 간편결제 · 주문 · 배달 · 쿠폰 · 카페,디저트";
        let line = lines
            .iter()
            .find(|line| line.starts_with(&format!("- button \"{name}\" [ref=")));
        let line = line.unwrap_or_else(|| panic!("{text}"));
        for asked in [
            name,
            "모래내 커피로스터스 역삼점 간편결제 주문 배달 쿠폰 카페,디저트",
        ] {
            let found = recorded.find(json!({"text": asked})).await.data.unwrap();
            assert_eq!(found.total, 1, "{asked}");
            assert_eq!(
                found.matches[0].name,
                "모래내 커피로스터스 역삼점 간편결제 주문 배달 쿠폰 카페,디저트"
            );
            assert!(line.contains(&format!("[ref={}]", found.matches[0].target)));
        }
    }

    /// The hours of a week, opened (`place-panel.html?hours=open`). The button's name says
    /// them, and the same text is not written again on a line below it.
    #[tokio::test]
    async fn an_opened_row_of_hours_is_written_once() {
        let recorded = Recorded::open("real-place-hours").await;
        let text = recorded.snapshot(json!({"mode": "viewport"})).await;
        assert_eq!(text.matches("10:00 - 22:00").count(), 2, "{text}");
        let lines = flat(&text);
        let at = lines
            .iter()
            .position(|line| {
                line.starts_with("- button \"운영 중 · 21시 0분에 운영 종료 · 금 · 10:00")
            })
            .unwrap_or_else(|| panic!("{text}"));
        assert!(lines[at].ends_with("expanded"), "{}", lines[at]);
        assert!(lines[at + 1].starts_with("- button \"영업시간 수정 제안하기\""));
    }

    /// A closed select says its value and how many options it has
    /// (`qa/fixtures/site/real/collapsed-selects.html`). Which they are is for `extract` and `find`
    /// to say; written out, a search page would print 57 of them before its answer.
    #[tokio::test]
    async fn a_closed_select_says_how_many_options_it_has_and_not_which() {
        let recorded = Recorded::open("real-collapsed-selects").await;
        let text = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(!text.contains("- option"), "{text}");
        for select in [
            "combobox \"환율을 계산할 국가를 선택\" [ref=e4] collapsed value=\"미국\" options=30",
            "combobox \"전환 환율을 계산할 국가를 선택\" [ref=e6] collapsed value=\"대한민국\" options=27",
            "combobox \"은행\" [ref=e8] collapsed value=\"하나은행\" options=3",
        ] {
            assert!(text.contains(select), "{select}\n{text}");
        }
        let form = recorded.extract(json!({"what": "form"})).await.text;
        assert_eq!(form.matches("- option").count(), 60, "{form}");
        // An option has no ref: its line names the select, which `select` takes.
        let found = recorded.find(json!({"text": "일본"})).await;
        let data = found.data.unwrap();
        let refs: Vec<String> = data
            .matches
            .iter()
            .map(|found| found.target.to_string())
            .collect();
        assert_eq!(refs, ["e4", "e6"], "{}", found.text);
        assert!(
            found.text.contains(
                "- option \"일본\" · in combobox \"환율을 계산할 국가를 선택\" [ref=e4] · "
            ),
            "{}",
            found.text
        );
    }

    /// The signs a map draws all over a city are pictures nobody described, each listening
    /// for a click; 60 of them here, 3 in view. They are no lines of the mode that lists
    /// what to act on, and an item of a list has no name made of everything in it.
    #[tokio::test]
    async fn pictures_nobody_described_are_not_lines_of_the_interactive_mode() {
        let recorded = Recorded::open("real-place-panel").await;
        let signs = |text: &str| {
            flat(text)
                .iter()
                .filter(|line| line.starts_with("- img [ref="))
                .count()
        };
        let full = recorded.snapshot(json!({"mode": "full"})).await;
        let viewport = recorded.snapshot(json!({"mode": "viewport"})).await;
        let interactive = recorded.snapshot(json!({"mode": "interactive"})).await;
        assert_eq!(
            (signs(&full), signs(&viewport), signs(&interactive)),
            (60, 3, 0),
            "{interactive}"
        );
        let lines = flat(&interactive);
        let items: Vec<&&str> = lines
            .iter()
            .filter(|line| line.starts_with("- listitem"))
            .collect();
        assert_eq!(items.len(), 8, "{interactive}");
        assert!(
            items
                .iter()
                .all(|&&line| line == "- listitem" || line == "- listitem ad"),
            "{items:?}"
        );
        // A box that takes clicks and has no name says what it holds: the places on the map.
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("- generic \"플레이스 노들섬 라이브하우스\" [ref=")),
            "{interactive}"
        );
    }

    /// A place the map only paints as a dot is a point of no size with a name for screen
    /// readers. A click on it is refused as not visible; the outline of what is in view does
    /// not offer it, and where it is listed, in the outline or by `find`, it says so.
    #[tokio::test]
    async fn a_control_the_page_does_not_draw_is_not_in_view() {
        let recorded = Recorded::open("real-place-panel").await;
        let viewport = recorded.snapshot(json!({"mode": "viewport"})).await;
        assert!(!viewport.contains("노들섬마켓뜰"), "{viewport}");
        for mode in ["full", "interactive"] {
            let text = recorded.snapshot(json!({"mode": mode})).await;
            let line = flat(&text)
                .into_iter()
                .find(|line| line.contains("노들섬마켓뜰"))
                .unwrap_or_else(|| panic!("{text}"));
            assert!(
                line.starts_with("- generic \"노들섬마켓뜰\" [ref=")
                    && line.ends_with("] clickable [not shown]"),
                "{line}"
            );
        }
        let found = recorded.find(json!({"text": "노들섬마켓뜰"})).await;
        assert!(
            found.text.ends_with("] clickable · not shown\n"),
            "{}",
            found.text
        );
        // The search button is drawn, though all it holds is a label of one pixel.
        assert!(viewport.contains("- button \"검색\" [ref="), "{viewport}");
    }

    /// On the pages built after the real ones, no hint is the name of a file or carries a
    /// number a machine made, and the one button of the panel that has only a picture says
    /// where it leads.
    #[tokio::test]
    async fn no_hint_is_a_file_name_or_a_generated_id() {
        let mut hints = Vec::new();
        for page in [
            "real-place-panel",
            "real-result-list",
            "real-collapsed-selects",
            "real-directions",
        ] {
            let recorded = Recorded::open(page).await;
            let text = recorded.snapshot(json!({"mode": "full"})).await;
            for line in text.lines() {
                let Some((_, hint)) = line.split_once(" hint=\"") else {
                    continue;
                };
                let hint = hint.split('"').next().unwrap_or_default().to_owned();
                // A hint of one word is a name somebody gave; one of several is text of the
                // page, which may hold any number.
                let digits = hint.chars().filter(char::is_ascii_digit).count();
                let name = !hint.contains(' ');
                let file = [".png", ".svg", ".jpg", ".gif", ".webp"]
                    .iter()
                    .any(|extension| hint.contains(extension));
                assert!(!(file || name && digits >= 3), "{page}: {line}");
                hints.push(hint);
            }
            assert!(!text.contains("ordCnt_") && !text.contains("input_search"));
        }
        for kept in ["map", "_list_scroll_container", "photo", "stat_gb"] {
            assert!(hints.iter().any(|hint| hint == kept), "{kept}: {hints:?}");
        }
    }

    /// A map as map libraries draw it (`qa/fixtures/site/real/map.html`): each of its 15 tiles is a
    /// `draggable="false"` box around a picture nobody described, which the browser calls a
    /// group. Naver Map had 48 such lines in every outline.
    #[tokio::test]
    async fn the_tiles_of_a_map_are_not_lines_of_its_outline() {
        let recorded = Recorded::open("real-map").await;
        for mode in ["viewport", "full"] {
            let text = recorded.snapshot(json!({"mode": mode})).await;
            assert!(!text.lines().any(|line| line.trim() == "- group"), "{text}");
            assert_eq!(text.matches("clickable").count(), 3, "{text}");
        }
        let text = recorded.snapshot(json!({"mode": "full"})).await;
        expect_text("real-map.full", &text);
    }

    /// Two skip links stand above the start of the page until one has the focus
    /// (`qa/fixtures/site/real/skip-links.html`). No scrolling shows them, so they are not what is
    /// left above the view; `find` still finds them.
    #[tokio::test]
    async fn what_no_scrolling_shows_is_not_counted_above_the_view() {
        let recorded = Recorded::open("real-skip-links").await;
        let text = recorded.snapshot(json!({"mode": "viewport"})).await;
        assert!(!text.contains("[above]"), "{text}");
        assert!(text.contains("\n[below] "), "{text}");
        let found = recorded
            .find(json!({"text": "바로가기", "role": "link"}))
            .await;
        assert!(
            found.text.contains("link \"본문 바로가기\""),
            "{}",
            found.text
        );
        expect_text("real-skip-links.viewport", &text);
    }

    /// Buttons whose parts a margin sets apart, with no white space between them in the markup
    /// (`qa/fixtures/site/real/joined-names.html`): the browser's name runs them together, and the
    /// text read from the page said the same again below it with the gap.
    #[tokio::test]
    async fn a_name_the_browser_ran_together_gets_the_gaps_the_page_draws() {
        let recorded = Recorded::open("real-joined-names").await;
        let text = recorded.snapshot(json!({"mode": "full"})).await;
        let outline = lines_of(&text, |line| {
            line.contains("- button") || line.contains("- text")
        });
        let lines: Vec<&str> = outline.lines().map(str::trim_start).collect();
        let refless = |line: &str| line.split(" [ref=").next().unwrap_or_default().to_owned();
        let lines: Vec<String> = lines.into_iter().map(refless).collect();
        assert_eq!(
            lines,
            [
                // Eight pixels of margin: two parts, as the page draws them.
                "- button \"노들섬 · 복합문화공간\"",
                "- button \"운영 중 · 21:00에 운영 종료\"",
                // The picture's description is part of the name; the text is the rest of it.
                "- button \"사진 노들서가 · 문화시설\"",
                // The name has more gaps than the text, some of which is drawn out of sight:
                // a label nobody sees and the text next to it are one part.
                "- button \"날씨 흐림 · 7° 기온 · 미세 보통\"",
                // A label of its own: what the button shows is not in it and stays.
                "- button \"길찾기 열기\"",
                "- text \"출발 · 도착\"",
            ],
            "{text}"
        );
        expect_text("real-joined-names.full", &text);
    }

    /// Page text cannot pass for the tool's own lines or carry controls (design §4.1), on a
    /// page written to break that (`qa/fixtures/site/outline/hostile-text.html`): its paragraphs,
    /// cells and names begin like the tool's lines and hold escape sequences for a
    /// terminal, line separators and the characters that turn the direction of text.
    #[tokio::test]
    async fn page_text_cannot_pass_for_the_tools_own_lines() {
        let recorded = Recorded::open("hostile-text").await;
        let mut texts = Vec::new();
        for mode in ["viewport", "full", "interactive"] {
            texts.push(recorded.snapshot(json!({"mode": mode})).await);
        }
        for what in ["text", "links", "table", "form"] {
            texts.push(recorded.extract(json!({"what": what})).await.text);
        }
        texts.push(recorded.find(json!({"text": "가짜"})).await.text);
        // The lines these results have of their own; the page writes `[cut]`, `[note]`,
        // `[stopped]`, `[view]` and a `[browser]` line for another address.
        let own = [
            "[browser] tab t1 of 1 · http://127.0.0.1:18080/outline/hostile-text.html · \"",
            "[view] 0-",
            "[below] ",
            "[extract] ",
            "[find] 4 matches for text \"가짜\"",
        ];
        for text in &texts {
            for c in text.chars() {
                let plain = c == '\n' || nb_api::page_char(c) == nb_api::PageChar::Plain;
                assert!(plain, "U+{:04X} in {text}", u32::from(c));
            }
            for line in text.lines().filter(|line| line.starts_with('[')) {
                assert!(own.iter().any(|own| line.starts_with(own)), "{line}");
            }
        }
        expect_text("hostile-text.full", &texts[1]);
        expect_text("hostile-text.extract-text", &texts[3]);
        expect_text("hostile-text.extract-table", &texts[5]);
    }

    const AX: &str = "Accessibility.getFullAXTree";
    const LAYOUT: &str = "DOMSnapshot.captureSnapshot";

    #[tokio::test(start_paused = true)]
    async fn only_an_active_native_plugin_marks_top_level_layouts_including_refreshes() {
        use crate::{Options, snapshot::Captured};
        use nb_api::{TabId, ToolName};
        use tokio::time::Instant;

        const PLUGIN: &str = "Budeul.capturePluginLayout";
        for native in [false, true] {
            let r = Recorded::open_with(
                "frame-nested",
                Options {
                    desktop: native,
                    native,
                    ..Options::default()
                },
            )
            .await;
            r.browser.answer(
                PLUGIN,
                Answer::Result(r.page["sessions"]["page"]["snapshot"].clone()),
            );
            let inner = &r.driver.inner;
            let tab = TabId(1);
            let plugin = "sample_places_detail".parse().unwrap();
            for tool in [plugin, ToolName::Snapshot] {
                let cancel = Cancel::new();
                let _turn = inner.enter(tool, &cancel).await.unwrap();
                for _ in 0..2 {
                    let page = inner
                        .capture_with_trust(
                            tab,
                            &cancel,
                            Instant::now() + Duration::from_secs(2),
                            Duration::ZERO,
                        )
                        .await
                        .unwrap();
                    let Captured::Page(page) = page else {
                        panic!("expected a page")
                    };
                    inner.keep_capture(tab, *page);
                }
            }
            let marked = if native { 2 } else { 0 };
            assert_eq!(r.sent(PLUGIN), marked);
            assert_eq!(
                r.sent(LAYOUT) + marked,
                4 * 3,
                "one layout per session per read"
            );
            for request in r.browser.requests().iter().filter(|r| r.method == PLUGIN) {
                assert_eq!(request.session_id.as_deref(), Some("page"));
                assert_eq!(
                    request.params,
                    json!({"computedStyles":crate::layout::COMPUTED_STYLES})
                );
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_capture_is_used_again_until_the_page_changes() {
        let recorded = Recorded::open("form-post").await;
        let first = recorded.snapshot(json!({})).await;
        assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (1, 1));

        // At once: nothing is asked of the browser, and the refs are the same.
        let second = recorded.snapshot(json!({"mode": "interactive"})).await;
        assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (1, 1));
        assert!(
            first.contains("textbox \"이름\" [ref=e5]")
                && second.contains("textbox \"이름\" [ref=e5]")
        );

        // Later: the layout is read again, it shows the same DOM, the outline stays.
        tokio::time::advance(TRUST * 2).await;
        recorded.snapshot(json!({})).await;
        assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (1, 2));

        // The observer says the DOM changed: everything is read again.
        recorded.browser.emit(
            Some("page"),
            "Runtime.bindingCalled",
            json!({"name": crate::model::BINDING, "payload": "1", "executionContextId": 3}),
        );
        settle().await;
        let third = recorded.snapshot(json!({})).await;
        assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (2, 3));
        assert!(
            third.contains("textbox \"이름\" [ref=e5]"),
            "a node keeps its ref:\n{third}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_no_event_reported_is_seen_in_the_layout_snapshot() {
        let recorded = Recorded::open("form-post").await;
        recorded.snapshot(json!({})).await;
        // A script set a field's value: no mutation, no event, but the snapshot has the value.
        let mut changed = recorded.page["sessions"]["page"]["snapshot"].clone();
        let strings = changed["strings"].as_array_mut().unwrap();
        strings.push(json!("set by script"));
        let index = strings.len() - 1;
        let values = &mut changed["documents"][0]["nodes"]["inputValue"];
        values["index"].as_array_mut().unwrap().push(json!(40));
        values["value"].as_array_mut().unwrap().push(json!(index));
        recorded
            .browser
            .answer(LAYOUT, nb_cdp::fake::Answer::Result(changed));

        tokio::time::advance(TRUST * 2).await;
        recorded.snapshot(json!({})).await;
        // One layout read that did not match, then a whole new capture.
        assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (2, 3));
    }

    /// A menu that a style rule shows on hover with `visibility` changes no node, no
    /// attribute and no box, and the page reports nothing. The capture is still not taken
    /// for the page that is there: the styles it reads tell the two apart.
    #[tokio::test(start_paused = true)]
    async fn a_menu_shown_with_visibility_alone_is_read_again() {
        let recorded = Recorded::open("hover-visibility").await;
        recorded.snapshot(json!({})).await;
        assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (1, 1));
        tokio::time::advance(TRUST * 2).await;
        recorded.snapshot(json!({})).await;
        assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (1, 2));

        recorded.restyle("hidden", "visible");
        tokio::time::advance(TRUST * 2).await;
        recorded.snapshot(json!({})).await;
        assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (2, 4));
    }

    /// What the browser says when the recorded page's first frame inside the top frame gets a
    /// new document.
    fn frame_reloads(recorded: &Recorded, n: usize) -> serde_json::Value {
        let tree = &recorded.page["sessions"]["page"]["frameTree"];
        let child = &tree["childFrames"][0]["frame"];
        json!({
            "frame": {
                "id": child["id"],
                "parentId": tree["frame"]["id"],
                "loaderId": format!("L-{n}"),
                "url": child["url"],
            },
            "type": "Navigation",
        })
    }

    /// A frame that is not read (a refused address, a frame still loading in another
    /// process) says why on its line, and nothing of it or of the frames inside it is shown.
    #[tokio::test(start_paused = true)]
    async fn a_frame_that_is_not_read_says_why_on_its_line() {
        let recorded = Recorded::open("frame-nested").await;
        let tree = &recorded.page["sessions"]["page"]["frameTree"];
        // The first frame, in the page's own process, goes to an address inside.
        let first = &tree["childFrames"][0]["frame"];
        let inside = json!({
            "id": first["id"],
            "parentId": tree["frame"]["id"],
            "loaderId": "L-inside",
            "url": "http://10.0.0.5/admin",
        });
        recorded.browser.emit(
            Some("page"),
            "Page.frameNavigated",
            json!({"frame": inside, "type": "Navigation"}),
        );
        // The second, in a process of its own, is on its way to a new document.
        let second = &recorded.page["sessions"]["frame1"]["frameTree"]["frame"];
        recorded.browser.emit(
            Some("frame1"),
            "Page.frameStartedNavigating",
            json!({"frameId": second["id"], "url": "http://localhost:18081/slow", "loaderId": "L-slow", "navigationType": "differentDocument"}),
        );
        settle().await;

        let text = recorded.snapshot(json!({"mode": "full"})).await;
        let refused = "\n  - iframe \"중첩 1 바깥 프레임\" [ref=e5] [not shown: this browser does not open its address]\n";
        let loading = "\n  - iframe \"중첩 2 바깥 프레임\" [ref=e6] [still loading]\n";
        assert!(text.contains(refused) && text.contains(loading), "{text}");
        for inside in ["중간 프레임 1", "프레임 N1", "중간 프레임 2", "프레임 N2"] {
            assert!(!text.contains(inside), "{inside} in {text}");
        }
        // The frames are not asked for anything either.
        let asked: Vec<String> = recorded
            .browser
            .requests()
            .iter()
            .filter(|request| request.method == AX)
            .map(|request| request.params["frameId"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(asked, [tree["frame"]["id"].as_str().unwrap()]);
        let found = recorded.find(json!({"text": "프레임"})).await;
        assert_eq!(found.data.unwrap().total, 2, "{}", found.text);
    }

    /// A frame that was just put into the page and whose server has not answered holds the
    /// empty document every frame begins with, in its parent's process. Its line says that it
    /// is still loading, and it is read once it arrived.
    #[tokio::test(start_paused = true)]
    async fn a_new_frame_whose_server_has_not_answered_says_still_loading() {
        let options = crate::Options {
            allow_loopback: true,
            ..crate::Options::default()
        };
        let recorded = Recorded::open_with("frame-nested", options).await;
        let tree = &recorded.page["sessions"]["page"]["frameTree"];
        let first = &tree["childFrames"][0]["frame"];
        let document = |url: &str, loader: &str| {
            json!({"frame": {
                "id": first["id"], "parentId": tree["frame"]["id"], "loaderId": loader, "url": url,
            }, "type": "Navigation"})
        };
        // The frame as the page made it, then asked to go to a server that takes its time.
        let page = Some("page");
        recorded.browser.emit(
            page,
            "Page.frameNavigated",
            document("about:blank", "L-empty"),
        );
        recorded.browser.emit(
            page,
            "Page.frameStartedNavigating",
            json!({"frameId": first["id"], "url": "http://localhost:18081/slow", "loaderId": "L-slow", "navigationType": "differentDocument"}),
        );
        settle().await;
        let text = recorded.snapshot(json!({"mode": "full"})).await;
        let loading = "\n  - iframe \"중첩 1 바깥 프레임\" [ref=e5] [still loading]\n";
        assert!(
            text.contains(loading) && !text.contains("중간 프레임 1"),
            "{text}"
        );
        // An empty frame that is going nowhere is read as it is, with no note.
        recorded.browser.emit(
            page,
            "Page.frameStoppedLoading",
            json!({"frameId": first["id"]}),
        );
        settle().await;
        let text = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(!text.contains("[still loading]"), "{text}");
        // The answer came: the frame is read.
        let url = first["url"].as_str().unwrap();
        recorded
            .browser
            .emit(page, "Page.frameNavigated", document(url, "L-there"));
        settle().await;
        let text = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(
            text.contains("중간 프레임 1 버튼") && !text.contains("[still loading]"),
            "{text}"
        );
    }

    /// A page that was read a moment ago is not checked through a frame that is on its way
    /// elsewhere since: that frame's session answers nothing until its document arrives.
    #[tokio::test(start_paused = true)]
    async fn a_page_read_before_a_frame_left_does_not_wait_for_that_frame() {
        let recorded = Recorded::open("frame-nested").await;
        let before = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(
            before.contains("프레임 N2") && !before.contains("[still loading]"),
            "{before}"
        );
        let second = &recorded.page["sessions"]["frame1"]["frameTree"]["frame"];
        recorded.browser.emit(
            Some("frame1"),
            "Page.frameStartedNavigating",
            json!({"frameId": second["id"], "url": "http://localhost:18081/slow", "loaderId": "L-slow", "navigationType": "differentDocument"}),
        );
        settle().await;
        let layouts = |recorded: &Recorded| {
            let requests = recorded.browser.requests();
            let of_the_frame = |request: &&Request| {
                request.method == LAYOUT && request.session_id.as_deref() == Some("frame1")
            };
            requests.iter().filter(of_the_frame).count()
        };
        let asked_before = layouts(&recorded);

        let text = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(
            text.contains(" [still loading]\n") && !text.contains("프레임 N2"),
            "{text}"
        );
        assert_eq!(layouts(&recorded), asked_before);

        // The navigation is given up: the frame is back as it was, and is read again.
        recorded.browser.emit(
            Some("frame1"),
            "Page.frameStoppedLoading",
            json!({"frameId": second["id"]}),
        );
        settle().await;
        let text = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(
            text.contains("프레임 N2") && !text.contains("[still loading]"),
            "{text}"
        );
    }

    /// How often the driver began to read the page: once per layout snapshot of the tab.
    fn attempts(recorded: &Recorded) -> usize {
        let requests = recorded.browser.requests();
        let of_the_tab = |request: &&Request| {
            request.method == LAYOUT && request.session_id.as_deref() == Some("page")
        };
        requests.iter().filter(of_the_tab).count()
    }

    /// A capture is taken at most three times. A frame that gets a new document while the
    /// page is read means the page is read again at once (the answers the driver waits for
    /// are about a page that is gone); the third attempt is read through, and what it gives
    /// says that it may mix two states.
    #[tokio::test(start_paused = true)]
    async fn a_page_whose_frames_never_rest_is_read_at_the_third_attempt_and_says_so() {
        let recorded = Recorded::open("frame-nested").await;
        // The browser says nothing about the page during the first two attempts, and during
        // the third the frame reloads once more.
        let recording = Arc::clone(&recorded.page);
        let reload = FakeEvent::new(
            Some("page"),
            "Page.frameNavigated",
            frame_reloads(&recorded, 3),
        );
        let mut reload = Some(reload);
        let mut began = 0;
        recorded.browser.respond(AX, move |request: &Request| {
            let session = request.session_id.as_deref().unwrap();
            let frame = request.params["frameId"].as_str().unwrap();
            // Every attempt asks for the top frame first.
            if session == "page" && frame == recording["page"]["targetId"] {
                began += 1;
            }
            if began < 3 {
                return (Vec::new(), Answer::Silent);
            }
            let tree = recording["sessions"][session]["ax"][frame].clone();
            (reload.take().into_iter().collect(), Answer::Result(tree))
        });
        let script = async {
            for attempt in 1..=2 {
                settle().await;
                assert_eq!(attempts(&recorded), attempt);
                let reload = frame_reloads(&recorded, attempt);
                recorded
                    .browser
                    .emit(Some("page"), "Page.frameNavigated", reload);
            }
        };
        let (text, ()) = tokio::join!(recorded.snapshot(json!({"mode": "full"})), script);
        assert_eq!(attempts(&recorded), 3);
        assert!(
            text.contains(
                "\n[note] the page kept loading new documents while it was read; this may mix \
                 two states\n"
            ),
            "{text}"
        );
    }

    /// And when the third attempt gets no answer either, the call ends after ten seconds
    /// instead of waiting for as long as the browser answers nothing.
    #[tokio::test(start_paused = true)]
    async fn a_page_that_cannot_be_read_in_three_attempts_is_given_up() {
        let recorded = Recorded::open("frame-nested").await;
        recorded.browser.answer(AX, Answer::Silent);
        let script = async {
            for attempt in 1..=3 {
                settle().await;
                assert_eq!(attempts(&recorded), attempt);
                let reload = frame_reloads(&recorded, attempt);
                recorded
                    .browser
                    .emit(Some("page"), "Page.frameNavigated", reload);
            }
        };
        let arguments = serde_json::from_value(json!({})).unwrap();
        let cancel = Cancel::new();
        let began = tokio::time::Instant::now();
        let (response, ()) = tokio::join!(recorded.driver.snapshot(&arguments, &cancel), script);
        let took = began.elapsed();
        assert!(
            took >= super::LAST_ATTEMPT && took < super::LAST_ATTEMPT + Duration::from_secs(1),
            "{took:?}"
        );
        assert_eq!(attempts(&recorded), 3);
        let error = response.error.unwrap();
        assert_eq!(error.code, nb_api::ErrorCode::Timeout);
        assert_eq!(
            error.message,
            "tab t1 kept loading new documents and could not be read in 3 attempts"
        );
    }

    /// A look at the page that is cut off gives the capture it was checking back to the tab,
    /// so the next look is again the cheap one.
    #[tokio::test(start_paused = true)]
    async fn a_read_that_is_cut_off_does_not_cost_the_tab_its_capture() {
        let recorded = Recorded::open("form-post").await;
        recorded.snapshot(json!({})).await;
        assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (1, 1));

        let silent = Arc::new(AtomicBool::new(true));
        let (recording, quiet) = (Arc::clone(&recorded.page), Arc::clone(&silent));
        recorded.browser.respond(LAYOUT, move |_: &Request| {
            if quiet.load(Ordering::Relaxed) {
                return (Vec::new(), Answer::Silent);
            }
            let snapshot = recording["sessions"]["page"]["snapshot"].clone();
            (Vec::new(), Answer::Result(snapshot))
        });
        tokio::time::advance(TRUST * 2).await;
        let arguments = serde_json::from_value(json!({})).unwrap();
        let cancel = Cancel::new();
        let stop = async {
            settle().await;
            assert_eq!(recorded.sent(LAYOUT), 2);
            assert!(cancel.cancel());
        };
        let (response, ()) = tokio::join!(recorded.driver.snapshot(&arguments, &cancel), stop);
        assert_eq!(response.error.unwrap().code, nb_api::ErrorCode::Cancelled);

        // The next look checks the capture that was there, and does not read the page anew.
        silent.store(false, Ordering::Relaxed);
        let text = recorded.snapshot(json!({})).await;
        assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (1, 3));
        assert!(text.contains("textbox \"이름\" [ref=e5]"), "{text}");
    }

    #[tokio::test]
    async fn a_cut_outline_is_read_on_by_snapshot_id_and_offset() {
        let recorded = Recorded::open("unnamed").await;
        let arguments: nb_api::tools::SnapshotArgs =
            serde_json::from_value(json!({"mode": "full", "max_chars": 1000})).unwrap();
        let first = recorded.driver.snapshot(&arguments, &Cancel::new()).await;
        let data = first.data.unwrap();
        let cut = data.cut.unwrap();
        assert!(cut.shown <= 1000 && cut.total > cut.shown && cut.next_offset == cut.shown);
        assert!(
            first.text.ends_with(&format!(
                " chars; continue with snapshot_id {} offset {}\n",
                data.view.snapshot_id, cut.next_offset
            )),
            "{}",
            first.text
        );

        // Reading on from the offset gives the rest, line by line, without a new capture.
        let outline_of = |text: &str| lines_of(text, |line| line.starts_with([' ', '-']));
        let mut whole = outline_of(&first.text);
        let mut offset = Some(cut.next_offset);
        while let Some(at) = offset {
            let arguments = serde_json::from_value(json!({
                "snapshot_id": data.view.snapshot_id, "offset": at, "max_chars": 1000
            }))
            .unwrap();
            let next = recorded.driver.snapshot(&arguments, &Cancel::new()).await;
            assert!(next.ok, "{}", next.text);
            whole.push_str(&outline_of(&next.text));
            offset = next.data.unwrap().cut.map(|cut| cut.next_offset);
        }
        assert_eq!(recorded.sent(AX), 1);
        let full = recorded
            .snapshot(json!({"mode": "full", "max_chars": 60000}))
            .await;
        assert_eq!(whole, outline_of(&full));

        // An id that was never cut says so.
        let arguments =
            serde_json::from_value(json!({"snapshot_id": "s999", "offset": 0})).unwrap();
        let gone = recorded.driver.snapshot(&arguments, &Cancel::new()).await;
        assert_eq!(gone.error.unwrap().code, nb_api::ErrorCode::NotFound);
    }
    #[tokio::test(start_paused = true)]
    async fn a_pending_read_needs_the_new_document_not_just_its_address() {
        let recorded = Recorded::open("form-post").await;
        let frame = recorded.frame().to_owned();
        let url = "https://example.com/result";
        let emit = |name: &'static str, message| recorded.browser.emit(Some("page"), name, message);
        emit(
            "Page.frameStartedNavigating",
            json!({"frameId":frame,"url":url,"loaderId":"N","navigationType":"differentDocument"}),
        );
        emit(
            "Network.requestWillBeSent",
            json!({"frameId":frame,"requestId":"N","loaderId":"N","type":"Document"}),
        );
        settle().await;
        let browser = async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            emit(
                "Page.frameNavigated",
                json!({"frame":{"id":frame,"loaderId":"N","url":url},"type":"Navigation"}),
            );
            for (id, loader) in [("child", "N"), (frame.as_str(), "old")] {
                emit(
                    "Page.lifecycleEvent",
                    json!({"frameId":id,"loaderId":loader,"name":"DOMContentLoaded","timestamp":0.0}),
                );
            }
            tokio::time::sleep(Duration::from_millis(320)).await;
            assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (0, 0));
            emit(
                "Page.lifecycleEvent",
                json!({"frameId":frame,"loaderId":"N","name":"DOMContentLoaded","timestamp":0.0}),
            );
        };
        let began = tokio::time::Instant::now();
        let (result, ()) = tokio::join!(recorded.snapshot(json!({})), browser);
        assert_eq!(began.elapsed(), Duration::from_millis(350));
        assert!(
            result.contains(url) && result.contains("textbox"),
            "{result}"
        );
        assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (1, 1));
        assert_eq!(recorded.sent("Page.stopLoading"), 0);
    }

    /// Chromium holds a page's commands while its top frame waits for a navigation's answer
    /// (measured on 156), so the driver does not ask: it waits for the answer as long as a
    /// step may take, and then says what the tab waits for.
    #[tokio::test(start_paused = true)]
    async fn a_tab_that_waits_for_an_address_to_answer_is_not_asked_and_says_so() {
        let recorded = Recorded::open("form-post").await;
        let before = recorded.snapshot(json!({})).await;
        let frame = recorded.frame().to_owned();
        let slow = "https://example.com/slow";
        let started = json!({"frameId": frame, "url": slow, "loaderId": "L2", "navigationType": "differentDocument"});
        recorded
            .browser
            .emit(Some("page"), "Page.frameStartedNavigating", started.clone());
        settle().await;

        let began = tokio::time::Instant::now();
        let text = recorded.snapshot(json!({})).await;
        assert_eq!(began.elapsed(), std::time::Duration::from_secs(10));
        assert_eq!(
            text,
            "[browser] tab t1 of 1 · http://127.0.0.1:18080/forms/form-post.html · \"문의 양식 (POST)\"\n\
             [view] 0-713 of 926 px · snapshot s2 · control: agent\n\
             [note] the tab is waiting for https://example.com/slow to answer. Call snapshot with {\"tab\":\"t1\"} now. \
             It waits up to 10 s. Check the new page before acting. \
             Do not resubmit or wait a fixed time.\n"
        );
        assert!(
            super::loading_note(nb_api::TabId(1), slow, Duration::from_millis(700), 0)
                .contains("0.7 s")
        );
        let found = recorded.find(json!({"text": "이름"})).await;
        let error = found.error.unwrap();
        assert_eq!(error.code, nb_api::ErrorCode::Timeout);
        assert_eq!(
            error.message,
            "tab t1 is waiting for https://example.com/slow to answer and cannot be read until it does"
        );
        let follow_up = recorded.snapshot(json!({"tab":"t1"})).await;
        assert!(follow_up.contains("Call snapshot with {\"tab\":\"t1\"} one last time now"));
        for _ in 0..2 {
            let last = recorded.snapshot(json!({})).await;
            assert!(last.contains("Report the outcome as unconfirmed"));
            assert!(!last.contains("Call snapshot"));
            assert!(last.contains("Do not resubmit"));
        }
        // Another top-level navigation, even to the same URL, gets its own advice.
        recorded
            .browser
            .emit(Some("page"), "Page.frameStartedNavigating", started);
        settle().await;
        let next = recorded.snapshot(json!({})).await;
        assert!(next.contains("It waits up to 10 s"));
        // Nothing was asked of the page meanwhile.
        assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (1, 1));

        // The answer comes while a call waits: the call goes on with the new document.
        let browser = async {
            tokio::time::sleep(std::time::Duration::from_secs(4)).await;
            let navigated = json!({"frame": {"id": frame, "loaderId": "L2", "url": slow}, "type": "Navigation"});
            recorded
                .browser
                .emit(Some("page"), "Page.frameNavigated", navigated);
            recorded.browser.emit(
                Some("page"),
                "Page.lifecycleEvent",
                json!({
                    "frameId":frame, "loaderId":"L2", "name":"DOMContentLoaded", "timestamp":0.0
                }),
            );
        };
        let began = tokio::time::Instant::now();
        let (after, ()) = tokio::join!(recorded.snapshot(json!({})), browser);
        assert_eq!(began.elapsed(), std::time::Duration::from_secs(4));
        assert!(
            after.starts_with("[browser] tab t1 of 1 · https://example.com/slow · "),
            "{after}"
        );
        assert_eq!(after.lines().count(), before.lines().count());
        assert_eq!((recorded.sent(AX), recorded.sent(LAYOUT)), (2, 2));
    }
}
