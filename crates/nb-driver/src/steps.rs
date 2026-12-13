//! The steps of `act`, one function each.

use std::time::Duration;

use nb_api::tools::{
    ActArgs, DialogOp, ElementTarget, Receipt, ScrollTo, SnapshotMode, Step, TabOp, Until,
};
use nb_api::{ApiError, Elapsed, ErrorCode, PageText, Quoted, Ref, TabId};
use nb_cdp::CdpError;
use nb_cdp::protocol::page::{
    BringToFront, GetNavigationHistory, HandleJavaScriptDialog, Navigate, NavigateToHistoryEntry,
    Reload, StopLoading,
};
use nb_cdp::protocol::target::{CloseTarget, CreateTarget};
use serde_json::json;
use tokio::time::Instant;

use crate::act::{
    Expect, Halt, Run, Stepped, Stop, dialog_open, millis, observation_mode, refused, seconds,
};
use crate::element::{Chosen, Element, Focus, Named, Reached, Scrolled, Shape, Site};
use crate::model::{BotCheck, NavSince, State};
use crate::settle::{End, Pace};
use crate::snapshot::{Captured, Observation, still_loading, tab_gone};
use crate::tree::{Needle, Tree};
use crate::wait::{Check, Waited};
use crate::{address, keys};

/// A wait for a text or for an element to go looks at the page again after this long even
/// when no event said it changed: some changes send none (see `crate::capture`).
const LOOK_AGAIN: Duration = Duration::from_millis(500);
/// And not sooner than this after the last look, however often the page says it changed: a
/// look reads the whole page.
const LOOK_APART: Duration = Duration::from_millis(100);
/// How long a `goto` that ran out of time waits for the browser to say the load has stopped.
const STOP_WAIT: Duration = Duration::from_secs(1);

/// Whether `step` puts something into the page: input a bot check or a block page refuses
/// (`hover` and `scroll` send nothing the page acts on).
pub(crate) fn puts_into_page(step: &Step) -> bool {
    matches!(
        step,
        Step::Pointer { .. }
            | Step::Upload { .. }
            | Step::Click { .. }
            | Step::Fill { .. }
            | Step::Type { .. }
            | Step::Press { .. }
            | Step::Select { .. }
            | Step::Check { .. }
    )
}

/// Where a press goes, the element it works when that is another than the step's own, and
/// what was scrolled to bring the element into view, to be put back if the step stops
/// before its press.
struct Aimed {
    reached: Reached,
    worked: Option<Element>,
    moved: Vec<Site>,
}

fn error(code: ErrorCode, message: String) -> Stop {
    ApiError::new(code, message).into()
}

/// A condition a `wait` step or an `until` waits for.
enum Condition<'c> {
    /// The text as written, and what to look for.
    Text(&'c str, Needle),
    Url(&'c str),
    Gone(Ref),
}

/// Which page may supply the final result. Clicks and keys need a trustworthy negative
/// baseline. A goto needs a different top document, committed and loaded after dispatch.
enum ResultDocument {
    Unchanged(u64),
    Destination(Option<String>),
}

pub(crate) struct TextWatch {
    text: String,
    document: ResultDocument,
    since: u64,
    noted: u64,
    mode: Option<SnapshotMode>,
    max_chars: u32,
}

/// The final observation built in the same synchronous operation that confirmed the text.
pub(crate) struct ConfirmedText {
    pub tab: TabId,
    pub observation: Option<Observation>,
    pub check: Option<&'static str>,
    pub navigation: Option<Receipt>,
    pub waited_ms: u64,
}

impl TextWatch {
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

/// Why a field cannot be filled, as the page script names the reason.
fn unfillable(element: &Element, shape: &Shape, reason: &str) -> Stop {
    let what = element.what();
    match reason {
        "secret" => error(ErrorCode::SecretField, format!("{what} takes a secret")),
        "disabled" => error(ErrorCode::Disabled, format!("{what} is disabled")),
        "readonly" => error(ErrorCode::NotEditable, format!("{what} is read-only")),
        "invalid_value" => error(
            ErrorCode::NotEditable,
            format!("{what} cannot take the requested {} value", shape.kind),
        ),
        "reverted" => error(
            ErrorCode::NotEditable,
            format!("{what} did not keep the requested value"),
        ),
        "hidden" => error(
            ErrorCode::NotVisible,
            format!("{what} is not shown on the page"),
        ),
        _ => {
            let hint = if shape.select {
                "; use a select step"
            } else {
                ""
            };
            error(
                ErrorCode::NotEditable,
                format!("{what} does not take text{hint}"),
            )
        }
    }
}

/// Input that the page script kept out of a secret field the focus had moved to.
fn kept_out(field: &Named) -> Stop {
    error(
        ErrorCode::SecretField,
        format!(
            "the page moved the focus to {}, which takes a secret, and the text was kept out of it",
            field.what()
        ),
    )
}

/// Whether a `type` step may type into what has the focus.
fn takes_typing(focus: &Focus) -> Result<(), Stop> {
    let what = focus.what();
    if focus.secret {
        return Err(error(
            ErrorCode::SecretField,
            format!("the focus is in {what}, which takes a secret"),
        ));
    }
    if !focus.takes_text() {
        return Err(error(
            ErrorCode::NotEditable,
            format!("the focus is on {what}, which does not take text"),
        ));
    }
    if focus.readonly {
        return Err(error(
            ErrorCode::NotEditable,
            format!("the focus is in {what}, which is read-only"),
        ));
    }
    Ok(())
}

impl Run<'_> {
    pub(crate) async fn goto(
        &mut self,
        tab: TabId,
        number: usize,
        step: &Step,
        written: &str,
    ) -> Stepped {
        let url = address::check(written, self.options().allow_loopback)?;
        self.guard(Some(tab), number, step, None)?;
        self.front(tab).await;
        self.load(tab, &url).await
    }

    /// Sends the tab to `url` and waits for the page.
    async fn load(&mut self, tab: TabId, url: &str) -> Stepped {
        // Before the first command, so that a load is given up only when it was asked for.
        self.still_ours()?;
        let session = self.top_session(tab)?;
        let begun = self.inner.begin(tab);
        // The answer comes when the document commits or the load fails.
        let answer = self
            .raced(
                Some(tab),
                true,
                self.cdp.call(Some(&session), &Navigate { url }),
            )
            .await;
        let failed = match answer {
            Ok(navigated) => {
                // Only the loader this Page.navigate actually requested can satisfy a
                // destination-text watch. A fragment-only navigation has no new loader.
                if let Some(TextWatch {
                    document: ResultDocument::Destination(loader),
                    ..
                }) = &mut self.text_watch
                {
                    *loader = navigated.loader_id;
                }
                navigated
                    .error_text
                    .filter(|reason| reason != "net::ERR_ABORTED")
            }
            // A `beforeunload` dialog: the step ends here, and the answer to the dialog decides.
            Err(Halt::Dialog) => None,
            Err(Halt::Timeout) => {
                self.give_up_load(tab).await;
                let limit = seconds(self.options().step_timeout);
                return Err(error(
                    ErrorCode::Timeout,
                    format!("{url} did not answer within {limit} s, and the load was stopped"),
                ));
            }
            Err(Halt::Cdp(CdpError::Protocol { message, .. })) => {
                return Err(error(
                    ErrorCode::NavigationFailed,
                    format!("{url}: {message}"),
                ));
            }
            // The caller gave up: so does the tab, or whoever comes next could not read it.
            Err(Halt::Cancelled) => {
                self.give_up_load(tab).await;
                return Err(self.cancel.error().into());
            }
            Err(halt) => return Err(self.halted(tab, halt).into()),
        };
        let receipts = self
            .finish(tab, begun, None, Vec::new(), Expect::Navigation(url))
            .await?;
        match failed {
            // The browser said the load failed and showed no error page that says so.
            Some(reason) => Err(Stop {
                error: ApiError::new(
                    ErrorCode::NavigationFailed,
                    format!("{url} could not be loaded ({reason})"),
                ),
                receipts,
                approval: None,
            }),
            None => Ok(receipts),
        }
    }

    /// Stops the navigation a step asked for and ran out of time waiting for. The tab would
    /// answer nothing until the address does; stopped, it stays the page it was.
    pub(crate) async fn give_up_load(&self, tab: TabId) {
        let Ok(session) = self.top_session(tab) else {
            return;
        };
        if let Err(error) = self.cdp.call(Some(&session), &StopLoading {}).await {
            tracing::debug!(%error, %tab, "Page.stopLoading");
        }
        let free = |state: &mut State| match state.tabs.get(&tab) {
            Some(tab) if tab.waiting_for().is_some() => Check::Later,
            _ => Check::Done(()),
        };
        let _ = self
            .inner
            .wait(Some(Instant::now() + STOP_WAIT), &self.never, free)
            .await;
    }

    pub(crate) async fn reload(&mut self, tab: TabId, number: usize, step: &Step) -> Stepped {
        // The browser reloads such a page by sending the form again, and from here without
        // the question a person is asked first: an order placed twice, a payment made twice.
        let posted = {
            let state = self.inner.lock();
            let tab = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?;
            tab.posted.then(|| tab.url().to_owned())
        };
        if let Some(url) = posted {
            return Err(error(
                ErrorCode::DeniedByPolicy,
                format!(
                    "this page came from a form that was sent, and a reload would send that \
                     form again; to load the address again without sending anything, use goto \
                     with {}",
                    PageText(&url)
                ),
            ));
        }
        self.guard(Some(tab), number, step, None)?;
        self.front(tab).await;
        let session = self.top_session(tab)?;
        let begun = self.inner.begin(tab);
        match self
            .page_call(tab, self.cdp.call(Some(&session), &Reload {}))
            .await
        {
            Ok(_) | Err(Halt::Dialog) => {}
            Err(halt) => return Err(self.halted(tab, halt).into()),
        }
        self.finish(tab, begun, None, Vec::new(), Expect::Navigation("the page"))
            .await
    }

    pub(crate) async fn history(
        &mut self,
        tab: TabId,
        number: usize,
        step: &Step,
        forward: bool,
    ) -> Stepped {
        self.guard(Some(tab), number, step, None)?;
        self.front(tab).await;
        let session = self.top_session(tab)?;
        let history = self
            .page_call(tab, self.cdp.call(Some(&session), &GetNavigationHistory {}))
            .await
            .map_err(|halt| self.halted(tab, halt))?;
        let entry = if forward {
            history.entries.get(history.current_index + 1)
        } else {
            history
                .current_index
                .checked_sub(1)
                .and_then(|at| history.entries.get(at))
        };
        let Some(entry) = entry else {
            let way = if forward { "later" } else { "earlier" };
            return Err(error(
                ErrorCode::NotFound,
                format!("tab {tab} has no {way} page in its history"),
            ));
        };
        let begun = self.inner.begin(tab);
        let go = NavigateToHistoryEntry { entry_id: entry.id };
        match self
            .page_call(tab, self.cdp.call(Some(&session), &go))
            .await
        {
            Ok(_) | Err(Halt::Dialog) => {}
            Err(halt) => return Err(self.halted(tab, halt).into()),
        }
        self.finish(tab, begun, None, Vec::new(), Expect::Navigation("the page"))
            .await
    }

    pub(crate) async fn upload(
        &mut self,
        tab: TabId,
        number: usize,
        step: &Step,
        target: Ref,
    ) -> Stepped {
        let Step::Upload {
            filename,
            content_base64,
            ..
        } = step
        else {
            unreachable!()
        };
        let (element, shape, rebound) = self.shaped(tab, target, true, None).await?;
        Self::usable(&element, &shape)?;
        if shape.tag != "input" || !shape.kind.eq_ignore_ascii_case("file") {
            return Err(
                ApiError::new(ErrorCode::NotEditable, "upload requires a file input").into(),
            );
        }
        self.guard(Some(tab), number, step, Some(element.aim(&shape)))?;
        let begun = self.inner.begin(tab);
        let attached: bool = self
            .on(
                tab,
                &element,
                "upload",
                &[json!(filename), json!(content_base64)],
            )
            .await?;
        if !attached {
            return Err(ApiError::new(ErrorCode::PageChanged, "the file input changed").into());
        }
        self.finish(
            tab,
            begun,
            Some(&element.site),
            rebound.into_iter().collect(),
            Expect::Anything,
        )
        .await
    }

    /// `click` and `hover`: finds a point of the element that a click reaches, and puts the
    /// mouse there.
    pub(crate) async fn point_at(
        &mut self,
        tab: TabId,
        number: usize,
        step: &Step,
        target: Ref,
        click: bool,
    ) -> Stepped {
        self.front(tab).await;
        let (element, shape, rebound) = self.shaped(tab, target, click, None).await?;
        Self::usable(&element, &shape)?;
        let aimed = self
            .aimed(tab, number, step, &element, &shape, click)
            .await?;
        let begun = self.inner.begin(tab);
        self.pressed(tab, &element, &aimed, click).await?;
        // A click on a field puts the focus there and a select opens its list: nothing the
        // page has to answer.
        let expect = match click {
            true if shape.takes.is_empty() && !shape.select => Expect::Answer,
            true => Expect::Anything,
            false => Expect::Little,
        };
        let receipts = rebound.into_iter().collect();
        self.finish(tab, begun, Some(&element.site), receipts, expect)
            .await
    }

    /// The point a press on the element reaches, and for a press that the guard judges, its
    /// verdict there. A step that stops here has sent no input, and what was scrolled to
    /// bring the element into view is put back.
    async fn aimed(
        &self,
        tab: TabId,
        number: usize,
        step: &Step,
        element: &Element,
        shape: &Shape,
        judged: bool,
    ) -> Result<Aimed, Stop> {
        let mut moved = Vec::new();
        let aimed = async {
            let reached = self.point(tab, element, shape, &mut moved).await?;
            let worked = if judged {
                self.judged_at(tab, number, step, element, shape, &reached)
                    .await?
            } else {
                None
            };
            Ok((reached, worked))
        }
        .await;
        match aimed {
            Ok((reached, worked)) => Ok(Aimed {
                reached,
                worked,
                moved,
            }),
            Err(stopped) => {
                self.unreveal(tab, &moved).await;
                Err(stopped)
            }
        }
    }

    /// The mouse goes to the point, and a click is looked at once more when it is there,
    /// right before the press: a page can put something else under the mouse when it comes,
    /// and that would take a click the guard never judged. A click that stops there has
    /// pressed nothing. A cover the mouse brought is `obscured`, and the page stays as the
    /// pointer left it, so that the result shows the cover with its own ref; a target that
    /// is gone leaves no scroll behind.
    async fn pressed(
        &self,
        tab: TabId,
        element: &Element,
        aimed: &Aimed,
        click: bool,
    ) -> Result<(), Stop> {
        let point = aimed.reached.point;
        if !self.mouse_to(tab, point).await? || !click {
            return Ok(());
        }
        let looked = self
            .still_under(tab, element, aimed.worked.as_ref(), &aimed.reached)
            .await;
        if let Err(stop) = looked {
            if stop.error.code != ErrorCode::Obscured {
                self.unreveal(tab, &aimed.moved).await;
            }
            return Err(stop);
        }
        self.click_at(tab, point).await
    }

    /// Asks the guard about a press at `reached` and looks once more that the press still
    /// goes there. The guard is told of the element the press works: the step's own, or the
    /// button or link around or inside it that the point is on, which is given back when it
    /// is another one.
    async fn judged_at(
        &self,
        tab: TabId,
        number: usize,
        step: &Step,
        element: &Element,
        shape: &Shape,
        reached: &Reached,
    ) -> Result<Option<Element>, Stop> {
        let worked = self.worked(tab, element, reached).await?;
        let aim = match &worked {
            Some((worked, shape)) => worked.aim(shape),
            None => element.aim(shape),
        };
        self.guard(Some(tab), number, step, Some(aim))?;
        let worked = worked.map(|(worked, _)| worked);
        self.still_under(tab, element, worked.as_ref(), reached)
            .await?;
        Ok(worked)
    }

    pub(crate) async fn check(
        &mut self,
        tab: TabId,
        number: usize,
        step: &Step,
        target: Ref,
        checked: bool,
    ) -> Stepped {
        self.front(tab).await;
        let (element, shape, rebound) = self.shaped(tab, target, true, None).await?;
        let Some(now) = shape.checked else {
            return Err(error(
                ErrorCode::NotEditable,
                format!(
                    "{} has no checked state to set; click it instead",
                    element.what()
                ),
            ));
        };
        Self::usable(&element, &shape)?;
        if now == checked {
            return Ok(rebound.into_iter().collect());
        }
        let what = element.what();
        let radio = matches!(&*element.binding.role, "radio" | "menuitemradio")
            || (shape.tag == "input" && shape.kind == "radio");
        if radio && !checked {
            return Err(error(
                ErrorCode::NotEditable,
                format!(
                    "{what} is one option of a group and cannot be cleared by itself; choose \
                     another option of the group by clicking it"
                ),
            ));
        }
        let aimed = self
            .aimed(tab, number, step, &element, &shape, true)
            .await?;
        let begun = self.inner.begin(tab);
        self.pressed(tab, &element, &aimed, true).await?;
        let receipts = self
            .finish(
                tab,
                begun,
                Some(&element.site),
                rebound.into_iter().collect(),
                Expect::Anything,
            )
            .await?;
        // The click is not the state: a control that ignored it, or took it twice, is not
        // what was asked for. A control that went with its page cannot be asked and is left.
        let after: Result<Shape, Stop> = self.on(tab, &element, "state", &[]).await;
        match after.ok().and_then(|after| after.checked) {
            Some(after) if after != checked => {
                let (asked, is) = if checked {
                    ("checked", "not checked")
                } else {
                    ("unchecked", "checked")
                };
                Err(Stop::after(
                    ApiError::new(
                        ErrorCode::NotEditable,
                        format!(
                            "{what} was clicked and is still {is}; it does not become {asked} \
                             by a click"
                        ),
                    ),
                    receipts,
                ))
            }
            _ => Ok(receipts),
        }
    }

    pub(crate) async fn fill(
        &mut self,
        tab: TabId,
        number: usize,
        step: &Step,
        target: Ref,
        text: &str,
    ) -> Stepped {
        self.front(tab).await;
        let (element, shape, rebound) = self.shaped(tab, target, false, None).await?;
        let what = element.what();
        let refuse = if shape.secret {
            Some("secret")
        } else if shape.disabled {
            Some("disabled")
        } else if shape.takes.is_empty() {
            Some("not_editable")
        } else if shape.readonly {
            Some("readonly")
        } else if !shape.shown {
            Some("hidden")
        } else {
            None
        };
        if let Some(reason) = refuse {
            return Err(unfillable(&element, &shape, reason));
        }
        self.guard(Some(tab), number, step, Some(element.aim(&shape)))?;
        self.show(tab, &element).await;
        let begun = self.inner.begin(tab);
        // Check the field again with the focus and either set its value or watch the text
        // typed next, keeping it out of any secret field the page may pass the focus to.
        let filled = self.focus_to_fill(tab, &element, &shape, text).await?;
        if filled.gone {
            return Err(error(
                ErrorCode::NotFound,
                format!("{what} left the page as it was filled"),
            ));
        }
        if let Some(reason) = &filled.refuse {
            return Err(unfillable(&element, &shape, reason));
        }
        if filled.how != "value" {
            if !filled.focused {
                return Err(error(
                    ErrorCode::NotEditable,
                    format!("{what} did not take the focus"),
                ));
            }
            let took = if text.is_empty() {
                filled.empty || self.key(tab, 0, &keys::DELETE).await?
            } else {
                self.insert(tab, text).await?
            };
            // A page that opened a dialog over the input cannot be asked; its watch runs out.
            if took && let Some(typed) = self.watched(tab, &element.site).await {
                if let Some(field) = &typed.stopped {
                    return Err(kept_out(field));
                }
                if typed.secret && !typed.moved {
                    return Err(error(
                        ErrorCode::SecretField,
                        format!("{what} became a field for a secret as it was filled"),
                    ));
                }
            }
        }
        let receipts = rebound.into_iter().collect();
        self.finish(tab, begun, Some(&element.site), receipts, Expect::Little)
            .await
    }

    /// Ends the watch on typing and says what it saw; `None` when the page cannot be asked.
    async fn watched(&self, tab: TabId, site: &Site) -> Option<crate::element::Typed> {
        match self.typed(tab, site, false).await {
            Ok(typed) => Some(typed),
            Err(stop) => {
                tracing::trace!(error = %stop.error, "the watch on typing was left to run out");
                None
            }
        }
    }

    pub(crate) async fn type_text(
        &mut self,
        tab: TabId,
        number: usize,
        step: &Step,
        text: &str,
    ) -> Stepped {
        self.front(tab).await;
        let nothing = || {
            error(
                ErrorCode::NotEditable,
                "nothing that takes text has the focus; click or fill a field first".to_owned(),
            )
        };
        // Read with the watch: from here on the page script keeps what is typed out of any
        // secret field, wherever the page moves the focus between two looks of the driver.
        let pieces = keys::pieces(text);
        let enters = pieces
            .iter()
            .any(|piece| matches!(piece, keys::Piece::Key(_, key) if key.key == "Enter"));
        // What the guard reads of the field is gathered only when an Enter is typed into it.
        let Some(mut focus) = self.focused(tab, true, enters).await? else {
            return Err(nothing());
        };
        if let Err(stop) = takes_typing(&focus) {
            self.unwatch(tab, &focus.site).await;
            return Err(stop);
        }
        let begun = self.inner.begin(tab);
        let mut sent = 0;
        let typed = async {
            self.guard(Some(tab), number, step, Some(focus.aim()))?;
            for piece in &pieces {
                let enter = matches!(piece, keys::Piece::Key(_, key) if key.key == "Enter");
                // Where this unit goes: asked before every unit but the first, which the
                // look above answered. Enter is asked about like a `press Enter`, with what
                // has the focus at that moment.
                let mut look = enter && sent > 0;
                if sent > 0 && !enter {
                    let seen = self.typed(tab, &focus.site, true).await?;
                    if let Some(field) = &seen.stopped {
                        return Err(kept_out(field));
                    }
                    look = seen.moved || seen.secret;
                }
                if look {
                    let now = self.focused(tab, true, enters).await?.ok_or_else(nothing)?;
                    takes_typing(&now)?;
                    focus = now;
                }
                let took = match piece {
                    keys::Piece::Key(modifiers, key) => {
                        if enter {
                            let press = Step::Press {
                                key: "Enter".to_owned(),
                            };
                            self.guard(Some(tab), number, &press, Some(focus.aim()))?;
                            self.still_focused(tab, Some(&focus)).await?;
                        }
                        self.key(tab, *modifiers, key).await?
                    }
                    keys::Piece::Text(text) => self.insert(tab, text).await?,
                };
                sent += 1;
                if !took {
                    // A dialog holds the page, or the tab closed: the rest is not typed.
                    return Ok(false);
                }
            }
            Ok(true)
        };
        let took: Result<bool, Stop> = typed.await;
        let took = match took {
            Ok(took) => took,
            Err(ended) => {
                self.unwatch(tab, &focus.site).await;
                return Err(ended);
            }
        };
        if took
            && let Some(seen) = self.watched(tab, &focus.site).await
            && let Some(field) = &seen.stopped
        {
            return Err(kept_out(field));
        }
        if !took && sent < pieces.len() {
            let stopped = match self.page() {
                Err(dialog) => ApiError::new(
                    dialog.code,
                    format!("{} before all of the text was typed", dialog.message),
                ),
                Ok(_) => ApiError::new(
                    ErrorCode::DialogOpen,
                    format!("a dialog opened in tab {tab} before all of the text was typed"),
                ),
            };
            return Err(stopped.into());
        }
        let expect = if enters {
            Expect::Anything
        } else {
            Expect::Little
        };
        self.finish(tab, begun, Some(&focus.site), Vec::new(), expect)
            .await
    }

    pub(crate) async fn press(
        &mut self,
        tab: TabId,
        number: usize,
        step: &Step,
        written: &str,
    ) -> Stepped {
        self.front(tab).await;
        let (modifiers, key) = keys::chord(written)?;
        // Where the key goes: the guard is told, and a key that writes is typing, which the
        // page script watches like the text of a `type`.
        let writes = keys::writes(modifiers, &key);
        let focus = self.focused(tab, writes, true).await?;
        let watch = match &focus {
            Some(focus) if writes => Some(focus.site.clone()),
            None if writes => Some(self.watch_page(tab).await?),
            _ => None,
        };
        let refused = match &focus {
            Some(focus) if focus.secret && writes => Err(error(
                ErrorCode::SecretField,
                format!("the focus is in {}, which takes a secret", focus.what()),
            )),
            _ => self.guard(Some(tab), number, step, focus.as_ref().map(Focus::aim)),
        };
        // The key goes to what has the focus when it is sent: that must still be what the
        // guard was told of.
        let refused = match refused {
            Ok(()) => self.still_focused(tab, focus.as_ref()).await,
            refused => refused,
        };
        if let Err(stop) = refused {
            if let Some(site) = &watch {
                self.unwatch(tab, site).await;
            }
            return Err(stop);
        }
        let begun = self.inner.begin(tab);
        let took = self.key(tab, modifiers, &key).await?;
        if took
            && let Some(site) = &watch
            && let Some(seen) = self.watched(tab, site).await
            && let Some(field) = &seen.stopped
        {
            return Err(kept_out(field));
        }
        let at = focus.as_ref().map(|focus| &focus.site);
        let expect = if key.key == "Enter" {
            Expect::Answer
        } else {
            Expect::Anything
        };
        self.finish(tab, begun, at, Vec::new(), expect).await
    }

    pub(crate) async fn select(
        &mut self,
        tab: TabId,
        number: usize,
        step: &Step,
        target: Ref,
        option: &str,
    ) -> Stepped {
        self.front(tab).await;
        // Asked first without choosing, so the guard hears of the step before the page does.
        let (element, shape, rebound) = self.shaped(tab, target, true, Some(option)).await?;
        let what = element.what();
        if !shape.select {
            return Err(error(
                ErrorCode::NotEditable,
                format!(
                    "{what} is not a native select; click it, then click the option {}",
                    Quoted(option)
                ),
            ));
        }
        self.guard(Some(tab), number, step, Some(element.aim(&shape)))?;
        self.show(tab, &element).await;
        let begun = self.inner.begin(tab);
        let chosen: Chosen = self.on(tab, &element, "choose", &[json!(option)]).await?;
        if chosen.gone {
            return Err(error(
                ErrorCode::NotFound,
                format!("{what} left the page as it was set"),
            ));
        }
        match chosen.refuse.as_deref() {
            None => {}
            Some("disabled") => {
                return Err(error(ErrorCode::Disabled, format!("{what} is disabled")));
            }
            Some("option_disabled") => {
                return Err(error(
                    ErrorCode::Disabled,
                    format!("the option {} of {what} is disabled", Quoted(option)),
                ));
            }
            Some("option_gone") => {
                return Err(error(
                    ErrorCode::NotFound,
                    format!(
                        "the option {} of {what} disappeared or changed",
                        Quoted(option)
                    ),
                ));
            }
            Some("reverted") => {
                return Err(error(
                    ErrorCode::NotEditable,
                    format!("{what} did not keep the option {} selected", Quoted(option)),
                ));
            }
            Some("no_option") => {
                let mut listed: Vec<String> = chosen
                    .options
                    .iter()
                    .map(|option| Quoted(option).to_string())
                    .collect();
                if chosen.total > listed.len() {
                    listed.push(format!("{} more", chosen.total - listed.len()));
                }
                return Err(error(
                    ErrorCode::NotFound,
                    format!(
                        "{what} has no option {}; it has {}",
                        Quoted(option),
                        listed.join(", ")
                    ),
                ));
            }
            Some(_) => {
                return Err(error(
                    ErrorCode::NotEditable,
                    format!("{what} is not a native select"),
                ));
            }
        }
        if !chosen.changed {
            return Ok(rebound.into_iter().collect());
        }
        let receipts = rebound.into_iter().collect();
        self.finish(tab, begun, Some(&element.site), receipts, Expect::Anything)
            .await
    }

    pub(crate) async fn scroll(
        &mut self,
        tab: TabId,
        to: Option<ScrollTo>,
        by: Option<i32>,
        within: Option<Ref>,
    ) -> Stepped {
        self.front(tab).await;
        let mut receipts = Vec::new();
        let begun;
        // The frame that scrolled, when the step named an element.
        let mut at = None;
        if let Some(ScrollTo::Element(target)) = to {
            let (element, _, rebound) = self.shaped(tab, target, false, None).await?;
            receipts.extend(rebound);
            begun = self.inner.begin(tab);
            self.center(tab, &element).await?;
            at = Some(element.site);
        } else {
            let to = match to {
                Some(ScrollTo::Top) => json!("top"),
                Some(ScrollTo::Bottom) => json!("bottom"),
                _ => json!(null),
            };
            let arguments = [to, json!(by.unwrap_or(0))];
            let scrolled: Scrolled = if let Some(target) = within {
                let (element, _, rebound) = self.shaped(tab, target, false, None).await?;
                receipts.extend(rebound);
                begun = self.inner.begin(tab);
                let scrolled: Scrolled = self.on(tab, &element, "scroll", &arguments).await?;
                if scrolled.refuse.is_some() {
                    return Err(error(
                        ErrorCode::NotFound,
                        format!(
                            "{} is a frame of another site; give the ref of an element inside it",
                            element.what()
                        ),
                    ));
                }
                at = Some(element.site);
                scrolled
            } else {
                begun = self.inner.begin(tab);
                self.on_page(tab, "scroll", &arguments).await?
            };
            tracing::trace!(moved = scrolled.moved, top = scrolled.top, "scroll");
        }
        self.finish(tab, begun, at.as_ref(), receipts, Expect::Little)
            .await
    }

    pub(crate) async fn wait_step(
        &mut self,
        tab: TabId,
        text: Option<&str>,
        gone: Option<Ref>,
        ms: Option<u32>,
    ) -> Stepped {
        let condition = match (text, gone, ms) {
            (Some(text), _, _) => Condition::Text(text, Needle::new(text)),
            (None, Some(gone), _) => Condition::Gone(gone),
            (None, None, ms) => {
                // Counted from the step's start, like its limit: a wait as long as a step
                // may take is over just in time.
                let until = self.began + Duration::from_millis(u64::from(ms.unwrap_or(0)));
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
        };
        let began = Instant::now();
        self.wait_for(tab, &condition).await?;
        Ok(vec![Receipt::Settled {
            after_ms: millis(began.elapsed()),
        }])
    }

    /// The newest tab a page opened during the call that is still open: where a person
    /// would look for what a click caused that opened it (a payment window, a place's page).
    fn popup(&self) -> Option<TabId> {
        let state = self.inner.lock();
        state.noted_popups().map(|tab| tab.id).last()
    }

    /// A speculative read may use at most 50 ms of the step, before target and approval
    /// checks. An inconclusive or pre-existing match always takes the usual wait.
    pub(crate) async fn text_to_watch(
        &self,
        tab: TabId,
        step: &Step,
        text: &str,
        args: &ActArgs,
    ) -> Option<TextWatch> {
        let baseline = {
            let state = self.inner.lock();
            let current = state.tabs.get(&tab)?;
            if current.waiting_for().is_some()
                || current.dialog.is_some()
                || state.noted_popups().next().is_some()
            {
                return None;
            }
            let document = match step {
                Step::Click { .. } | Step::Press { .. } => {
                    ResultDocument::Unchanged(current.stamp.doc)
                }
                Step::Goto { .. } => ResultDocument::Destination(None),
                _ => return None,
            };
            TextWatch {
                text: text.to_owned(),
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
            && !Needle::new(text).shown_by(&capture.tree)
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

    /// Only a match from the expected document can finish the step ahead of quiet.
    /// The watcher shares the normal wait's deadline, cancellation and text semantics.
    pub(crate) async fn new_text(
        &self,
        tab: TabId,
        before: &TextWatch,
        mark: u64,
    ) -> Option<ConfirmedText> {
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
        let condition = Condition::Text(&before.text, Needle::new(&before.text));
        self.wait_for(tab, &condition).await.ok()?;
        // From final validation through rendering there is no suspension point. Never
        // carry a capture across a popup wait, or look it up under a replacement tab.
        let capture = {
            let mut state = self.inner.lock();
            if !before.same_document(&state, tab, mark, doc) || self.cancel.is_cancelled() {
                return None;
            }
            let current = state.tabs.get_mut(&tab)?;
            let capture = current.capture.as_ref()?;
            if capture.unstable
                || capture.stamp != current.stamp
                || !Needle::new(&before.text).shown_by(&capture.tree)
            {
                return None;
            }
            current.capture.take()?
        };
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
        Some(ConfirmedText {
            tab,
            observation,
            check,
            navigation,
            waited_ms: millis(started.elapsed()),
        })
    }

    /// The call's `until`: waits for the condition, then for the page it holds on. A text or
    /// an address is also looked for in a tab the call's page opened; `Some` says it held
    /// there and not in the call's own tab.
    pub(crate) async fn until(&mut self, condition: &Until) -> Result<Option<TabId>, ApiError> {
        self.deadline = (Instant::now() + self.options().step_timeout).min(self.deadline_of_call());
        let tab = self.current()?;
        let condition = match (&condition.text, &condition.url, condition.gone) {
            (Some(text), _, _) => Condition::Text(text, Needle::new(text)),
            (None, Some(url), _) => Condition::Url(url),
            (None, None, Some(gone)) => Condition::Gone(gone),
            (None, None, None) => return Ok(None),
        };
        let begun = self.inner.begin_watching(tab);
        // A ref is of the call's own tab.
        let popup = self
            .popup()
            .filter(|popup| *popup != tab && !matches!(condition, Condition::Gone(_)));
        if let Some(popup) = popup {
            let here = self.wait_for(tab, &condition);
            let there = self.wait_for(popup, &condition);
            tokio::pin!(here, there);
            // What the popup's wait ends with says nothing of the call's tab: it may close,
            // or show a dialog of its own.
            let mut there_ended = false;
            loop {
                tokio::select! {
                    held = &mut here => match held {
                        Ok(()) => break,
                        Err(mut error) => {
                            if error.code == ErrorCode::Timeout {
                                let also = format_args!(
                                    "; tab {popup}, which opened during the call, was looked \
                                     at too"
                                );
                                error.message = format!("{}{also}", error.message);
                            }
                            return Err(error);
                        }
                    },
                    held = &mut there, if !there_ended => match held {
                        Ok(()) => return Ok(Some(popup)),
                        Err(_) => there_ended = true,
                    },
                }
            }
        } else {
            self.wait_for(tab, &condition).await?;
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

    /// Waits until `condition` holds, looking when the page changes. Errors: `timeout` at the
    /// step's deadline, `dialog_open` when a dialog takes the page, `cancelled`.
    async fn wait_for(&self, tab: TabId, condition: &Condition<'_>) -> Result<(), ApiError> {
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
                        return Ok(());
                    }
                    format!("the address did not match {}", Quoted(glob))
                }
                Condition::Text(written, needle) => {
                    if self.reads(tab, |tree| needle.shown_by(tree)).await? {
                        return Ok(());
                    }
                    format!("{} did not appear", Quoted(written))
                }
                Condition::Gone(target) => {
                    let bound = self.inner.lock().refs.resolve(*target, tab).cloned();
                    let binding = match bound {
                        Ok(binding) => binding,
                        // Its document is gone, and the element with it.
                        Err(stale) if stale.code == ErrorCode::StaleRef => return Ok(()),
                        Err(unknown) => return Err(unknown),
                    };
                    let there = |tree: &Tree| tree.index_of(binding.node, binding.doc).is_some();
                    if !self.reads(tab, there).await? {
                        return Ok(());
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

    /// Refuses a step that would put something into a bot check or a block page, or into a
    /// page that shows a check: that is for a person. The steps it is asked for are those of
    /// [`puts_into_page`], in `act` and in a preflight alike. Reading such a page and leaving it
    /// stay possible. The page is read for it only when the model does not know (see
    /// [`crate::model::Tab::check_known`]): once for a document no call has read, and on a
    /// page that holds the frame of a check and moved since it was read.
    pub(crate) async fn no_bot_check(&self, tab: TabId) -> Result<(), ApiError> {
        let known = {
            let state = self.inner.lock();
            let tab_state = state.tabs.get(&tab).ok_or_else(|| tab_gone(tab))?;
            tab_state.check_known()
        };
        let whose = match known {
            BotCheck::Shown(whose) => Some(whose),
            BotCheck::None => None,
            BotCheck::Unread => self.reads(tab, Tree::check).await?,
        };
        match whose {
            Some(whose) => Err(ApiError::new(
                ErrorCode::BotCheck,
                format!(
                    "tab {tab} shows a bot check or a block page ({whose}), and nothing was \
                     sent to it"
                ),
            )),
            None => Ok(()),
        }
    }

    /// Resolve exactly once, inside the current act/preflight turn. The rest of
    /// the operation uses the usual document-bound ref, even if the DOM changes.
    pub(crate) async fn action_ref(
        &self,
        tab: TabId,
        target: &ElementTarget,
    ) -> Result<Ref, ApiError> {
        match target {
            ElementTarget::Reference { reference } => Ok(*reference),
            ElementTarget::Named { role, name } => {
                let capture =
                    self.inner
                        .capture_with_trust(tab, self.cancel, self.deadline, Duration::ZERO);
                let capture = tokio::time::timeout_at(self.deadline, capture)
                    .await
                    .map_err(|_| ApiError::new(ErrorCode::Timeout, "element lookup timed out"))??;
                if matches!(&capture, Captured::Page(page) if page.unstable) {
                    return Err(ApiError::new(
                        ErrorCode::PageChanged,
                        "the document changed during lookup, read the page again",
                    ));
                }
                self.read_capture(tab, capture, |tree| {
                    self.inner.exact_target(tab, tree, role, name)
                })?
            }
        }
    }

    /// Asks a question of the tab's current outline.
    async fn reads<T>(&self, tab: TabId, question: impl FnOnce(&Tree) -> T) -> Result<T, ApiError> {
        let capture = self.inner.capture(tab, self.cancel, self.deadline).await?;
        self.read_capture(tab, capture, question)
    }

    fn read_capture<T>(
        &self,
        tab: TabId,
        capture: Captured,
        question: impl FnOnce(&Tree) -> T,
    ) -> Result<T, ApiError> {
        match capture {
            Captured::Page(capture) => {
                let answer = question(&capture.tree);
                self.inner.keep_capture(tab, *capture);
                Ok(answer)
            }
            Captured::Loading(url) => Err(still_loading(tab, &url)),
            Captured::Dialog => {
                let state = self.inner.lock();
                match state.tabs.get(&tab).and_then(|tab| tab.dialog.as_ref()) {
                    Some(dialog) => Err(dialog_open(tab, &dialog.open)),
                    None => Err(tab_gone(tab)),
                }
            }
        }
    }

    /// Answers the dialog that is open in the call's tab.
    pub(crate) async fn answer(
        &mut self,
        number: usize,
        step: &Step,
        op: DialogOp,
        text: Option<&str>,
    ) -> Stepped {
        let tab = self.current()?;
        let open = self
            .inner
            .lock()
            .tabs
            .get(&tab)
            .and_then(|tab| tab.dialog.clone());
        let Some(open) = open else {
            return Err(error(
                ErrorCode::NotFound,
                format!("tab {tab} shows no dialog to answer"),
            ));
        };
        // The guard is told which dialog: its kind and message are in the step's site.
        self.guard(Some(tab), number, step, None)?;
        let begun = self.inner.begin(tab);
        let handle = HandleJavaScriptDialog {
            accept: op == DialogOp::Accept,
            prompt_text: text,
        };
        self.raced(None, false, self.cdp.call(Some(&open.session), &handle))
            .await
            .map_err(|halt| self.halted(tab, halt))?;
        // The closing reaches the model as an event; a dialog that opens right after is another.
        let closed = |state: &mut State| match state.tabs.get(&tab).map(|tab| &tab.dialog) {
            Some(Some(dialog)) if dialog.opened == open.opened => Check::Later,
            _ => Check::Done(()),
        };
        let _ = self
            .inner
            .wait(Some(self.deadline), &self.never, closed)
            .await;
        self.finish(tab, begun, None, Vec::new(), Expect::Anything)
            .await
    }

    pub(crate) async fn tab_step(
        &mut self,
        number: usize,
        step: &Step,
        op: TabOp,
        id: Option<TabId>,
        url: Option<&str>,
    ) -> Stepped {
        match op {
            TabOp::New => {
                let url = url
                    .map(|url| address::check(url, self.options().allow_loopback))
                    .transpose()?;
                let limit = self.options().tab_limit;
                if self.inner.lock().tabs.len() >= limit {
                    return Err(error(
                        ErrorCode::TabLimit,
                        format!("{limit} tabs are open, which is the most this browser keeps"),
                    ));
                }
                // Also with no tab open: the guard hears of every step that changes something.
                self.guard(self.current().ok(), number, step, None)?;
                let tab = self.open_tab().await?;
                self.tab = Some(tab);
                match url {
                    Some(url) if url != address::BLANK => self.load(tab, &url).await,
                    _ => Ok(Vec::new()),
                }
            }
            TabOp::Focus => {
                // A tab that only just opened is waited for until it is set up, like the
                // tab a call names.
                let tab = self.inner.ready_tab(id, self.cancel).await?;
                let session = self.top_session(tab)?;
                self.raced(None, false, self.cdp.call(Some(&session), &BringToFront {}))
                    .await
                    .map_err(|halt| self.halted(tab, halt))?;
                let mut state = self.inner.lock();
                state.active = Some(tab);
                state.front = Some(tab);
                self.tab = Some(tab);
                Ok(Vec::new())
            }
            TabOp::Close => {
                let tab = match id {
                    Some(_) => self.inner.lock().pick_tab(id)?,
                    None => self.current()?,
                };
                let target = self
                    .inner
                    .lock()
                    .tabs
                    .get(&tab)
                    .map(|tab| tab.target.clone())
                    .ok_or_else(|| tab_gone(tab))?;
                self.raced(
                    None,
                    false,
                    self.cdp.call(None, &CloseTarget { target_id: &target }),
                )
                .await
                .map_err(|halt| self.halted(tab, halt))?;
                let closed = |state: &mut State| {
                    if state.tabs.contains_key(&tab) {
                        Check::Later
                    } else {
                        Check::Done(())
                    }
                };
                if let Waited::TimedOut = self
                    .inner
                    .wait(Some(self.deadline), self.cancel, closed)
                    .await?
                {
                    let limit = seconds(self.options().step_timeout);
                    return Err(error(
                        ErrorCode::Timeout,
                        format!("tab {tab} did not close within {limit} s"),
                    ));
                }
                if self.tab == Some(tab) || self.tab.is_none() {
                    self.tab = self.inner.lock().pick_tab(None).ok();
                }
                Ok(Vec::new())
            }
        }
    }

    /// Opens a blank tab, in front, and waits until it is set up. It becomes the active tab.
    async fn open_tab(&mut self) -> Result<TabId, Stop> {
        self.inner.lock().opening();
        let created = self
            .raced(
                None,
                false,
                self.cdp.call(
                    None,
                    &CreateTarget {
                        url: address::BLANK,
                    },
                ),
            )
            .await;
        let target = created
            .as_ref()
            .ok()
            .map(|created| created.target_id.as_str());
        self.inner.lock().opened(target);
        let created = match created {
            Ok(created) => created,
            Err(Halt::Timeout) => {
                let limit = seconds(self.options().step_timeout);
                return Err(error(
                    ErrorCode::Timeout,
                    format!("no tab opened within {limit} s"),
                ));
            }
            Err(Halt::Cdp(error)) => return Err(crate::cdp_error(error).into()),
            Err(Halt::Dialog | Halt::Closed | Halt::Detached | Halt::Cancelled) => {
                return Err(self.cancel.error().into());
            }
        };
        let ready = |state: &mut State| match state.tab_of_target(&created.target_id) {
            Some(tab) if state.tabs.get(&tab).is_some_and(|tab| tab.ready) => Check::Done(tab),
            _ => Check::Later,
        };
        match self
            .inner
            .wait(Some(self.deadline), self.cancel, ready)
            .await?
        {
            Waited::Done(tab) => {
                let mut state = self.inner.lock();
                state.active = Some(tab);
                state.front = Some(tab);
                Ok(tab)
            }
            Waited::TimedOut => {
                let limit = seconds(self.options().step_timeout);
                Err(error(
                    ErrorCode::Timeout,
                    format!("the new tab was not ready within {limit} s"),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use nb_api::control::{ControlReason, ControlState, HumanSpan, PictureSkipped};
    use nb_api::tools::{Receipt, Step, StepStatus};
    use nb_api::{ApiError, ErrorCode, ToolName};
    use nb_cdp::fake::{Answer, FakeEvent, Request};
    use serde_json::{Value, json};
    use tokio::time::{Duration, Instant, sleep};

    use crate::testkit::{Recorded, settle};
    use crate::{Action, Cancel, Judged, Options, People, Policy, Refused, StepSite};

    /// What `state()` says of a text field that can be filled.
    fn field() -> Value {
        json!({
            "tag": "input", "type": "text", "shown": true, "disabled": false, "readonly": false,
            "secret": false, "takes": "text", "checked": null, "select": false,
            "text": "", "form": {"name": "문의"},
        })
    }

    /// What `facts()` says of the same field when it has the focus.
    fn facts(name: &str, secret: bool) -> Value {
        json!({
            "role": "textbox", "name": name, "text": "", "form": {"name": "문의"}, "secret": secret,
            "takes": "text", "readonly": false,
        })
    }

    fn nothing_seen() -> Value {
        json!({"stopped": null, "moved": false, "secret": false})
    }

    /// The form page with its outline read, and the page script of a page where the field
    /// `이름` has the focus and nothing unusual happens.
    async fn form() -> (Recorded, String) {
        let recorded = Recorded::open("form-post").await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (_, name) = recorded.ref_in(&outline, "textbox \"이름\"");
        recorded.play(move |helper, _, _| match helper {
            "state" => field(),
            "focusToFill" => json!({"how": "text", "focused": true, "empty": true}),
            "focus" => json!(name),
            "facts" => facts("이름", false),
            "typed" => nothing_seen(),
            _ => json!(true),
        });
        (recorded, outline)
    }

    fn sent(recorded: &Recorded, method: &str, kind: &str) -> usize {
        let requests = recorded.browser.requests();
        let of_kind = requests
            .iter()
            .filter(|request| request.method == method && request.params["type"] == kind);
        of_kind.count()
    }

    /// Where the text goes is asked again before every unit of input, and the typing stops
    /// when the page has moved the focus into a secret field. The text of a step that did not
    /// run to its end is written back nowhere.
    #[tokio::test(start_paused = true)]
    async fn typing_stops_before_the_unit_that_would_go_into_a_secret_field() {
        let (recorded, outline) = form().await;
        let (_, name) = recorded.ref_in(&outline, "textbox \"이름\"");
        let (_, phone) = recorded.ref_in(&outline, "textbox \"휴대폰 번호\"");
        let mut asked = 0;
        recorded.play(move |helper, node, _| match helper {
            // The page passes the focus on after the third character.
            "focus" if asked >= 3 => json!(phone),
            "focus" => json!(name),
            "facts" => facts("휴대폰 번호", node == phone),
            "typed" => {
                asked += 1;
                json!({"stopped": null, "moved": asked >= 3, "secret": asked >= 3})
            }
            _ => json!(true),
        });
        let arguments = json!({"steps": [{"do": "type", "text": "ab1234567"}], "observe": "none"});
        let response = recorded.act(arguments, &Cancel::new()).await;
        assert_eq!(recorded.typed(), ["key a", "key b", "key 1"]);
        let error = response.error.as_ref().unwrap();
        assert_eq!(error.code, ErrorCode::SecretField);
        assert_eq!(
            error.message,
            "the focus is in textbox \"휴대폰 번호\", which takes a secret"
        );
        assert!(
            response
                .text
                .contains("1 type <hidden> failed: secret_field"),
            "{}",
            response.text
        );
        let written = serde_json::to_string(&response).unwrap();
        assert!(!written.contains("1234567"), "{written}");
        assert!(written.contains(r#""text":"<hidden>""#), "{written}");
    }

    /// The other half of keeping text out of secret fields: input the page script kept out of
    /// a secret field (the focus moved between two looks of the driver) fails the step,
    /// whichever step sent it.
    #[tokio::test(start_paused = true)]
    async fn input_the_page_kept_out_of_a_secret_field_fails_the_step() {
        let kept_out = "the page moved the focus to textbox \"비밀번호\", which takes a secret, \
                        and the text was kept out of it";
        for step in [
            json!({"do": "type", "text": "hunter2"}),
            json!({"do": "press", "key": "5"}),
            json!({"do": "fill", "ref": "e0", "text": "hunter2"}),
        ] {
            let (recorded, outline) = form().await;
            let (target, name) = recorded.ref_in(&outline, "textbox \"이름\"");
            recorded.play(move |helper, _, _| match helper {
                "state" => field(),
                "focusToFill" => json!({"how": "text", "focused": true, "empty": true}),
                "focus" => json!(name),
                "facts" => facts("이름", false),
                "typed" => json!({
                    "stopped": {"role": "textbox", "name": "비밀번호"},
                    "moved": true, "secret": true,
                }),
                _ => json!(true),
            });
            let mut step = step;
            if step.get("ref").is_some() {
                step["ref"] = json!(target.to_string());
            }
            let arguments = json!({"steps": [step], "observe": "none"});
            let response = recorded.act(arguments, &Cancel::new()).await;
            let error = response.error.as_ref().unwrap();
            assert_eq!(error.code, ErrorCode::SecretField, "{}", response.text);
            assert_eq!(error.message, kept_out);
            let written = serde_json::to_string(&response).unwrap();
            assert!(!written.contains("hunter2"), "{written}");
            // One unit went out; the page script stopped it, and nothing followed.
            assert_eq!(recorded.typed().len(), 1, "{:?}", recorded.typed());
        }
    }

    /// A field that becomes a secret field when it takes the focus is refused by the page
    /// script's second look (`focusToFill`), and nothing is typed.
    #[tokio::test(start_paused = true)]
    async fn a_field_that_turns_secret_with_the_focus_is_not_filled() {
        let (recorded, outline) = form().await;
        let (target, _) = recorded.ref_in(&outline, "textbox \"이름\"");
        recorded.play(|helper, _, _| match helper {
            "state" => field(),
            "focusToFill" => json!({"refuse": "secret"}),
            _ => json!(true),
        });
        let steps = json!([{"do": "fill", "ref": target.to_string(), "text": "Agent-Secret-1"}]);
        let arguments = json!({"steps": steps, "observe": "none"});
        let response = recorded.act(arguments, &Cancel::new()).await;
        assert_eq!(response.error.unwrap().code, ErrorCode::SecretField);
        assert_eq!(recorded.typed(), Vec::<String>::new());
        let data = response.data.unwrap();
        assert_eq!(
            data.steps[0].step,
            Step::Fill {
                target: target.into(),
                text: "<hidden>".to_owned()
            }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_value_field_is_set_in_the_focus_call_and_its_refusal_stops_the_batch() {
        let (recorded, outline) = form().await;
        let (target, _) = recorded.ref_in(&outline, "textbox \"이름\"");
        recorded.play(|helper, _, request| match helper {
            "state" => json!({"tag": "input", "type": "date", "shown": true, "takes": "value"}),
            "focusToFill" => {
                let args = &request.params["arguments"];
                assert_eq!(args[1]["value"], "date");
                assert_eq!(args[2]["value"], "2026-02-30");
                json!({"refuse": "invalid_value"})
            }
            _ => json!(true),
        });
        let steps = json!([
            {"do": "fill", "ref": target.to_string(), "text": "2026-02-30"},
            {"do": "press", "key": "Enter"},
        ]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        let error = response.error.unwrap();
        assert_eq!(error.code, ErrorCode::NotEditable);
        assert!(error.message.contains("date value"));
        assert_eq!(response.data.unwrap().steps[1].status, StepStatus::NotRun);
        assert_eq!(recorded.typed(), Vec::<String>::new());
    }

    /// A policy that remembers what it was asked, with a person who comes and goes when the
    /// test says so.
    #[derive(Default)]
    struct Watching {
        sites: Mutex<Vec<StepSite>>,
        /// A person has the browser now.
        held: AtomicBool,
        takes: AtomicU32,
        /// A time a person had the browser that no call has been told of yet.
        back: Mutex<Option<HumanSpan>>,
        released_at: Mutex<Option<Instant>>,
        /// What the driver gave to be told of a change with.
        wake: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
        /// The driver is not told of a change: it finds out at its next look.
        quiet: bool,
        /// A person takes the browser the moment the guard has been asked about a step.
        takes_at_the_guard: bool,
        /// A person takes the browser while the page is written for a result.
        takes_at_the_view: bool,
        /// What the next step it is asked about is to say of itself.
        says: Mutex<Option<Receipt>>,
        /// A host whose pages are kept out of the trace's pictures.
        strict: Mutex<Option<String>>,
    }

    impl Watching {
        fn quiet() -> Self {
            Self {
                quiet: true,
                ..Self::default()
            }
        }

        fn changed(&self) {
            if !self.quiet
                && let Some(wake) = &*self.wake.lock().unwrap()
            {
                wake();
            }
        }

        fn take(&self) {
            self.takes.fetch_add(1, Ordering::Relaxed);
            self.held.store(true, Ordering::Relaxed);
            self.changed();
        }

        /// The person gives the browser back after two and a half minutes.
        fn release(&self) {
            self.held.store(false, Ordering::Relaxed);
            *self.released_at.lock().unwrap() = Some(Instant::now());
            *self.back.lock().unwrap() = Some(HumanSpan {
                from_ms: 1_796_360_590_000,
                to_ms: 1_796_360_742_000,
                by: Some("김철수".to_owned()),
                held: true,
                ended: ControlReason::Release,
            });
            self.changed();
        }

        /// A person had the browser and gave it back.
        fn person_was_here(&self) {
            self.take();
            self.release();
        }
    }

    impl Policy for Watching {
        fn control(&self) -> ControlState {
            if self.takes_at_the_view {
                self.take();
            }
            ControlState::Agent
        }

        fn admit(&self, _tool: ToolName) -> Result<(), ApiError> {
            if self.held.load(Ordering::Relaxed) {
                return Err(ApiError::new(
                    ErrorCode::HumanInControl,
                    "a person took the browser",
                ));
            }
            Ok(())
        }

        fn before_step(&self, site: &StepSite) -> Result<Option<Receipt>, Refused> {
            self.sites.lock().unwrap().push(site.clone());
            if self.takes_at_the_guard {
                self.take();
            }
            Ok(self.says.lock().unwrap().take())
        }

        fn handed_back(&self) -> Option<HumanSpan> {
            self.back.lock().unwrap().take()
        }

        fn take_release_time(&self) -> Option<Instant> {
            self.released_at.lock().unwrap().take()
        }

        fn people(&self) -> People {
            People {
                takes: self.takes.load(Ordering::Relaxed),
                pauses: 0,
            }
        }

        fn on_change(&self, wake: Box<dyn Fn() + Send + Sync>) {
            *self.wake.lock().unwrap() = Some(wake);
        }

        fn no_pictures_of(&self, url: &str) -> bool {
            let strict = self.strict.lock().unwrap();
            strict.as_deref().is_some_and(|host| url.contains(host))
        }
    }

    async fn form_under(policy: &Arc<Watching>) -> Recorded {
        let policy: Arc<dyn Policy> = Arc::clone(policy) as Arc<dyn Policy>;
        Recorded::open_under("form-post", Options::default(), policy).await
    }

    /// What a person sent just before the hand-back may still be on its way to the page. The
    /// first call after they held the browser waits out the rest of a fifth of a second from
    /// the hand-back; a call after a pause, or after a hand-back that is longer ago, does not
    /// wait.
    #[tokio::test(start_paused = true)]
    async fn the_first_call_after_a_hand_back_lets_the_last_input_land() {
        let mut took = Vec::new();
        for (held, ago) in [(true, 0), (false, 0), (true, 5_000), (true, 75)] {
            let policy = Arc::new(Watching::default());
            let recorded = form_under(&policy).await;
            *policy.released_at.lock().unwrap() = held.then(Instant::now);
            *policy.back.lock().unwrap() = Some(HumanSpan {
                from_ms: 1_796_360_590_000,
                to_ms: 1_796_360_742_000,
                by: None,
                held,
                ended: if held {
                    ControlReason::Release
                } else {
                    ControlReason::Resume
                },
            });
            tokio::time::advance(Duration::from_millis(ago)).await;
            let began = Instant::now();
            let outline = recorded.snapshot(json!({})).await;
            assert!(outline.starts_with("[control] a person"), "{outline}");
            took.push(began.elapsed());
        }
        assert_eq!(took[0], took[1] + Duration::from_millis(200));
        assert_eq!(took[1], took[2], "{took:?}");
        assert_eq!(took[3], took[1] + Duration::from_millis(125));
    }

    /// The guard hears of the Enter inside a typed text as a press of its own, and what it is
    /// told of a target is what the page said in the step's own round trip, not what an
    /// earlier capture held.
    #[tokio::test(start_paused = true)]
    #[expect(
        clippy::too_many_lines,
        reason = "one page, three steps, and each fact the guard heard of them"
    )]
    async fn the_guard_gets_live_facts_and_every_enter() {
        let policy = Arc::new(Watching::default());
        let recorded = form_under(&policy).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (target, name) = recorded.ref_in(&outline, "button \"제출\"");
        recorded.play(move |helper, _, _| match helper {
            "state" => json!({
                "tag": "button", "type": "submit", "shown": true, "takes": "",
                "text": "결제하기 ₩99,000", "href": null, "download": null,
                "context": "주문 상품 1개",
                "question": "50,000원을 결제하시겠습니까?",
                "form": {
                    "name": "주문", "action": "https://pay.example/charge", "method": "post",
                    "fields": [
                        {"tag": "input", "type": "text", "autocomplete": "cc-number"},
                        {"tag": "select"},
                    ],
                    "values": [
                        {"name": "받는 분", "value": "홍길동"},
                        {"name": "카드 비밀번호", "value": "", "secret": true, "filled": true},
                    ],
                    "submit": "결제하기", "implied": false,
                },
            }),
            "focus" => json!(name),
            "facts" => json!({
                "tag": "input", "type": "search", "role": "textbox", "name": "검색어", "text": "",
                "form": {"name": "검색", "method": "get", "submit": "찾기"}, "takes": "text",
            }),
            "typed" => nothing_seen(),
            _ => json!(true),
        });
        let steps = json!([
            {"do": "click", "ref": target.to_string()},
            {"do": "type", "text": "한강\n"},
        ]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        let sites = policy.sites.lock().unwrap();
        let said: Vec<&str> = sites.iter().map(|site| &*site.step).collect();
        assert_eq!(
            said,
            [
                format!("click {target}").as_str(),
                "type 3 chars",
                "press Enter"
            ]
        );
        // The click: the name the ref was issued with, which the step compared with the live
        // element, and the text and the form as the page has them now.
        let click = sites[0].facts.target.as_ref().unwrap();
        assert_eq!((&*click.role, &*click.name), ("button", "제출"));
        assert_eq!(click.text.as_deref(), Some("결제하기 ₩99,000"));
        // What the guard needs beyond that: what kind of step, in which document, on what
        // kind of element, and what the form it belongs to would send where.
        assert_eq!(sites[0].action, Action::Click);
        assert_eq!(sites[0].call, crate::testkit::call_id());
        assert_ne!(sites[0].document, 0);
        let button = sites[0].target.as_ref().unwrap();
        assert_eq!((&*button.tag, &*button.input_type), ("button", "submit"));
        assert_eq!((&button.href, &button.download), (&None, &None));
        let form = sites[0].form.as_ref().unwrap();
        assert_eq!(
            (
                &*form.name,
                &*form.action,
                &*form.method,
                &*form.submit,
                form.implied
            ),
            (
                "주문",
                "https://pay.example/charge",
                "post",
                "결제하기",
                false
            )
        );
        let kinds: Vec<(&str, &str, &str)> = form
            .fields
            .iter()
            .map(|field| (&*field.tag, &*field.input_type, &*field.autocomplete))
            .collect();
        assert_eq!(kinds, [("input", "text", "cc-number"), ("select", "", "")]);
        assert_eq!(button.context.as_deref(), Some("주문 상품 1개"));
        // What the form sends, a secret only as filled or not, and the question of the modal
        // the button is in.
        assert_eq!(
            button.question.as_deref(),
            Some("50,000원을 결제하시겠습니까?")
        );
        let sends: Vec<(&str, &str, bool, bool)> = form
            .values
            .iter()
            .map(|field| (&*field.name, &*field.value, field.secret, field.filled))
            .collect();
        assert_eq!(
            sends,
            [
                ("받는 분", "홍길동", false, false),
                ("카드 비밀번호", "", true, true)
            ]
        );
        assert_eq!(button.frames, Vec::<String>::new());
        assert_eq!(sites[0].opener_origin, None);
        assert_eq!(
            (button.frame_origin.as_deref(), button.document),
            (None, sites[0].document)
        );
        assert_ne!(button.node, 0);
        assert_eq!(sites[1].action, Action::Type);
        assert_eq!(
            sites[0].facts.url,
            "http://127.0.0.1:18080/forms/form-post.html"
        );
        // The Enter: asked with what has the focus when it is pressed. It is named as refs
        // are named, by the browser's accessibility tree (here the button the scripted focus
        // is on), not by the page script's own reading ("검색어"): a button named by its
        // `value` or its image's `alt` gets a click's verdict from the keyboard too.
        let enter = sites[2].facts.target.as_ref().unwrap();
        assert_eq!((&*enter.role, &*enter.name), ("button", "제출"));
        assert_eq!(sites[2].action, Action::PressEnter);
        assert_eq!(sites[2].key, "Enter");
        assert_eq!(sites[2].target.as_ref().unwrap().input_type, "search");
        assert_eq!(sites[2].form.as_ref().unwrap().name, "검색");
        assert_eq!(sites[2].document, sites[0].document);
        assert_eq!(recorded.typed(), ["text 한강", "key Enter"]);
    }

    /// The guard hears which key a `press` sends and what is held with it. An Enter with a
    /// modifier is not the plain Enter that adds a line in a field of several lines:
    /// `Control+Enter` sends there.
    #[tokio::test(start_paused = true)]
    async fn the_guard_hears_the_key_and_what_is_held_with_it() {
        let policy = Arc::new(Watching::default());
        let recorded = form_under(&policy).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (_, name) = recorded.ref_in(&outline, "textbox \"이름\"");
        recorded.play(move |helper, _, _| match helper {
            "focus" => json!(name),
            "facts" => {
                json!({"tag": "textarea", "role": "textbox", "name": "이름", "takes": "text"})
            }
            "typed" => nothing_seen(),
            _ => json!(true),
        });
        let steps = json!([
            {"do": "press", "key": "Control+Enter"},
            {"do": "press", "key": "Enter"},
            {"do": "press", "key": "Space"},
            {"do": "press", "key": "Meta+Shift+Enter"},
            {"do": "press", "key": "Delete"},
        ]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        let sites = policy.sites.lock().unwrap();
        let said: Vec<(Action, &str)> =
            sites.iter().map(|site| (site.action, &*site.key)).collect();
        let held = |ctrl, meta, shift| {
            Action::PressKey(crate::Held {
                ctrl,
                meta,
                alt: false,
                shift,
            })
        };
        assert_eq!(
            said,
            [
                (held(true, false, false), "Enter"),
                (Action::PressEnter, "Enter"),
                (Action::PressSpace, "Space"),
                (held(false, true, true), "Enter"),
                (held(false, false, false), "Delete"),
            ]
        );
        // The field takes several lines: the guard is told, and decides what a plain Enter
        // in it is.
        assert!(sites[1].target.as_ref().unwrap().multiline);
    }

    /// The answer to a dialog is judged for the element whose step opened the dialog, so
    /// that an approval of "구매하시겠습니까?" for one item does not open the same question of the
    /// next one. A dialog no step opened has a target that names nothing.
    #[tokio::test(start_paused = true)]
    async fn a_dialog_is_answered_for_the_element_whose_step_opened_it() {
        let policy = Arc::new(Watching::default());
        let recorded = form_under(&policy).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (target, node) = recorded.ref_in(&outline, "button \"제출\"");
        recorded.play(move |helper, _, _| match helper {
            "state" => json!({
                "tag": "button", "type": "button", "shown": true, "takes": "",
                "text": "12화 구매", "context": "12화 · 300코인",
            }),
            _ => json!(true),
        });
        let frame = recorded.frame().to_owned();
        let opens = json!({"message": "구매하시겠습니까?", "type": "confirm", "frameId": frame});
        let opened = opens.clone();
        recorded
            .browser
            .respond("Input.dispatchMouseEvent", move |request: &Request| {
                if request.params["type"] == "mousePressed" {
                    let opened = FakeEvent::new(
                        Some("page"),
                        "Page.javascriptDialogOpening",
                        opened.clone(),
                    );
                    (vec![opened], Answer::Silent)
                } else {
                    (Vec::new(), Answer::Result(json!({})))
                }
            });
        let steps = json!([
            {"do": "click", "ref": target.to_string()},
            {"do": "dialog", "op": "accept"},
        ]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        {
            let sites = policy.sites.lock().unwrap();
            let answered = &sites[1];
            assert_eq!(answered.action, Action::Dialog { accept: true });
            assert_eq!(
                answered.dialog.as_ref().unwrap().message,
                "구매하시겠습니까?"
            );
            let by_step = answered.facts.target.as_ref().unwrap();
            assert_eq!((&*by_step.role, &*by_step.name), ("button", "제출"));
            assert_eq!(by_step.text.as_deref(), Some("12화 구매"));
            let more = answered.target.as_ref().unwrap();
            assert_eq!(more.context.as_deref(), Some("12화 · 300코인"));
            assert_eq!(u64::try_from(more.node).unwrap(), node);
            assert_eq!(more.document, answered.document);
            assert!(more.frames.is_empty(), "the top document raised it");
        }
        // A dialog that opens while no step runs is nobody's doing.
        recorded.browser.emit(
            Some("page"),
            "Page.javascriptDialogClosed",
            json!({"result": true, "userInput": ""}),
        );
        recorded
            .browser
            .emit(Some("page"), "Page.javascriptDialogOpening", opens);
        crate::testkit::settle().await;
        policy.sites.lock().unwrap().clear();
        let steps = json!([{"do": "dialog", "op": "dismiss"}]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        let sites = policy.sites.lock().unwrap();
        let nobody = sites[0].facts.target.as_ref().unwrap();
        assert_eq!(
            (&*nobody.role, &*nobody.name, &nobody.text),
            ("", "", &None)
        );
        assert_eq!(sites[0].target.as_ref().unwrap().node, 0);
    }

    /// The guard judges the element whose activation runs. A ref can name an image inside a
    /// button or a card around one; the press works the button, and the button is what the
    /// guard is told of, named as refs are named.
    #[tokio::test(start_paused = true)]
    async fn the_guard_judges_the_element_a_press_works() {
        let policy = Arc::new(Watching::default());
        let recorded = form_under(&policy).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (image, image_node) = recorded.ref_in(&outline, "textbox \"이름\"");
        let (_, button) = recorded.ref_in(&outline, "button \"제출\"");
        recorded.play(move |helper, node, _| match helper {
            // The element the ref names says that a press on it works something around it.
            "state" if node == image_node => json!({
                "tag": "img", "shown": true, "takes": "", "text": "", "other": true,
            }),
            "state" => json!({
                "tag": "button", "type": "submit", "shown": true, "takes": "",
                "role": "button", "name": "구매하기", "text": "구매하기",
                "form": {"name": "주문", "action": "https://shop.example/order", "method": "post"},
            }),
            "acts" => json!(button),
            _ => json!(true),
        });
        let steps = json!([{"do": "click", "ref": image.to_string()}]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        let sites = policy.sites.lock().unwrap();
        let judged = sites[0].facts.target.as_ref().unwrap();
        // The button, by the name the accessibility tree gives it.
        assert_eq!((&*judged.role, &*judged.name), ("button", "제출"));
        let more = sites[0].target.as_ref().unwrap();
        assert_eq!(u64::try_from(more.node).unwrap(), button);
        assert_eq!(&*more.tag, "button");
        assert_eq!(
            sites[0].form.as_ref().unwrap().action,
            "https://shop.example/order"
        );
        // The step is still the one the model wrote.
        assert_eq!(sites[0].step, format!("click {image}"));
    }

    /// The guard is told every frame around the target, its own first, so that a payment
    /// provider's frame between the target's frame and the page is seen.
    #[tokio::test(start_paused = true)]
    async fn the_guard_is_told_every_frame_around_the_target() {
        let policy = Arc::new(Watching::default());
        let dyn_policy: Arc<dyn Policy> = Arc::clone(&policy) as Arc<dyn Policy>;
        let recorded = Recorded::open_under("frame-nested", Options::default(), dyn_policy).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (inner, _) = recorded.ref_in(&outline, "textbox \"프레임 N1 입력\"");
        let (top, _) = recorded.ref_in(&outline, "button \"부모 버튼\"");
        recorded.play(|helper, _, _| match helper {
            "state" => field(),
            "focusToFill" => json!({"how": "text", "focused": true, "empty": true}),
            "typed" => nothing_seen(),
            _ => json!(true),
        });
        let steps = json!([
            {"do": "fill", "ref": inner.to_string(), "text": "가"},
            {"do": "fill", "ref": top.to_string(), "text": "나"},
        ]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        let sites = policy.sites.lock().unwrap();
        let framed = sites[0].target.as_ref().unwrap();
        assert_eq!(
            framed.frames,
            ["http://localhost:18081", "http://127.0.0.1:18080"]
        );
        assert_eq!(
            framed.frame_origin.as_deref(),
            Some("http://localhost:18081")
        );
        let around = &sites[1].target.as_ref().unwrap().frames;
        assert_eq!(around, &Vec::<String>::new());
    }

    /// A dialog is judged with the frames of the document that raised it, also when a frame
    /// of another process raised it (announced on that frame's session, with or without the
    /// frame's id).
    #[tokio::test(start_paused = true)]
    async fn a_dialog_raised_in_a_frame_is_judged_with_the_frames_around_it() {
        for with_frame in [true, false] {
            let policy = Arc::new(Watching::default());
            let dyn_policy: Arc<dyn Policy> = Arc::clone(&policy) as Arc<dyn Policy>;
            let recorded =
                Recorded::open_under("frame-nested", Options::default(), dyn_policy).await;
            // The frame `child.html?label=N1` of localhost:18081, in its own process, held by
            // a frame of 127.0.0.1:18080 in the top page's process.
            let inner = recorded.page["iframes"][1].clone();
            assert_eq!(inner["session"], "frame2");
            let mut opens = json!({"message": "삭제할까요?", "type": "confirm"});
            if with_frame {
                opens["frameId"] = inner["target"]["targetId"].clone();
            }
            recorded
                .browser
                .emit(Some("frame2"), "Page.javascriptDialogOpening", opens);
            crate::testkit::settle().await;
            let steps = json!([{"do": "dialog", "op": "dismiss"}]);
            let response = recorded
                .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
                .await;
            assert!(response.ok, "{}", response.text);
            assert_eq!(recorded.sent("Page.handleJavaScriptDialog"), 1);
            let sites = policy.sites.lock().unwrap();
            assert_eq!(sites[0].action, Action::Dialog { accept: false });
            let target = sites[0].target.as_ref().unwrap();
            assert_eq!(
                target.frames,
                ["http://localhost:18081", "http://127.0.0.1:18080"],
                "frame id given: {with_frame}"
            );
            assert_eq!(
                target.frame_origin.as_deref(),
                Some("http://localhost:18081")
            );
        }
    }

    /// A tab without an origin of its own acts under its opener's, and a `blob:` page under
    /// the origin its address names; a page with an address of its own has none.
    #[tokio::test(start_paused = true)]
    async fn a_page_without_an_origin_is_judged_under_its_opener_s() {
        for (url, expected) in [
            ("about:blank", Some("http://127.0.0.1:18080")),
            (
                "blob:http://localhost:18081/0f6e1c1e-5d1b-4e4e-9a4e-0d2b1c3a4f5e",
                Some("http://localhost:18081"),
            ),
            ("https://place.example/8830150", None),
        ] {
            let (recorded, _) = form().await;
            let mut popup = recorded.page["page"].clone();
            popup["openerId"] = popup["targetId"].clone();
            popup["targetId"] = json!("POPUP");
            popup["url"] = json!(url);
            recorded.browser.emit(
                None,
                "Target.attachedToTarget",
                json!({"sessionId": "popup", "targetInfo": popup, "waitingForDebugger": true}),
            );
            crate::testkit::settle().await;
            let steps =
                json!({"tab": "t2", "steps": [{"do": "goto", "url": "https://example.com/"}]});
            let arguments = serde_json::from_value(steps).unwrap();
            let call = crate::testkit::call_id();
            let planned = recorded
                .driver
                .preflight(&call, &arguments, &Cancel::new())
                .await
                .unwrap();
            let site = &planned[0].site;
            assert_eq!(site.facts.url, url);
            assert_eq!(site.opener_origin.as_deref(), expected, "{url}");
        }
    }

    /// A page that came from a sent form is not reloaded, because the browser would send the
    /// form again without asking anybody.
    #[tokio::test(start_paused = true)]
    async fn a_page_that_came_from_a_sent_form_is_not_reloaded() {
        for (method, refused) in [("POST", true), ("GET", false)] {
            let (recorded, _) = form().await;
            let frame = recorded.frame().to_owned();
            recorded.browser.emit(
                Some("page"),
                "Network.requestWillBeSent",
                json!({
                    "requestId": "ORDER", "loaderId": "ORDER", "frameId": frame, "type": "Document",
                    "request": {"url": "http://127.0.0.1:18080/order", "method": method},
                }),
            );
            recorded.browser.emit(
                Some("page"),
                "Page.frameNavigated",
                json!({"frame": {
                    "id": frame, "loaderId": "ORDER", "url": "http://127.0.0.1:18080/order",
                    "securityOrigin": "http://127.0.0.1:18080", "mimeType": "text/html",
                }, "type": "Navigation"}),
            );
            crate::testkit::settle().await;
            let steps = json!([{"do": "reload"}]);
            let response = recorded
                .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
                .await;
            if refused {
                let error = response.error.as_ref().unwrap();
                assert_eq!(error.code, ErrorCode::DeniedByPolicy, "{}", response.text);
                assert!(
                    error
                        .message
                        .contains("a reload would send that form again")
                        && error
                            .message
                            .contains("use goto with http://127.0.0.1:18080/order"),
                    "{}",
                    error.message
                );
                assert_eq!(recorded.sent("Page.reload"), 0);
            } else {
                assert_eq!(recorded.sent("Page.reload"), 1, "{}", response.text);
            }
        }
    }

    /// The guard was told of one element; when the page has put another under the point by
    /// the time the mouse would go there, nothing is clicked. A cover is `obscured` and named,
    /// as one found before; a target that is gone is `page_changed`.
    #[tokio::test(start_paused = true)]
    async fn a_click_does_not_go_to_what_the_page_put_under_the_point_since() {
        for (cover, code, said) in [
            ("div", ErrorCode::Obscured, "is covered by div"),
            ("nothing", ErrorCode::PageChanged, "nothing was clicked"),
        ] {
            let (recorded, outline) = form().await;
            let (target, node) = recorded.ref_in(&outline, "button \"제출\"");
            let (_, other) = recorded.ref_in(&outline, "textbox \"이름\"");
            recorded.play(move |helper, _, _| match helper {
                "state" => json!({"tag": "button", "type": "button", "shown": true, "takes": "", "text": "제출"}),
                // What is there now is not part of the button, or the button is gone.
                "reaches" => json!({"ok": false, "cover": {"tag": cover, "role": "", "name": "", "beside": false}}),
                _ => json!(true),
            });
            let frame = recorded.frame().to_owned();
            let mut looks = 0;
            recorded
                .browser
                .respond("DOM.getNodeForLocation", move |_: &Request| {
                    looks += 1;
                    // The first look finds the button; by the second a banner has slid in.
                    let hit = if looks == 1 { node } else { other };
                    let found = json!({"backendNodeId": hit, "frameId": frame, "nodeId": 0});
                    (Vec::new(), Answer::Result(found))
                });
            let steps = json!([{"do": "click", "ref": target.to_string()}]);
            let response = recorded
                .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
                .await;
            let error = response.error.as_ref().unwrap();
            assert_eq!(error.code, code, "{}", response.text);
            assert!(error.message.contains(said), "{}", error.message);
            assert_eq!(recorded.sent("Input.dispatchMouseEvent"), 0);
        }
    }

    /// The same once the mouse is there: a page that puts something else under the point
    /// when the mouse comes (on `mousemove`, a hover style) gets the move and no press. A
    /// cover is `obscured` and named, and the page is left as the pointer left it, so the
    /// result shows the cover; a target that is gone is `page_changed`, and what was scrolled
    /// for the click is put back.
    #[tokio::test(start_paused = true)]
    async fn a_click_is_looked_at_again_once_the_mouse_is_there() {
        for (cover, code, said, put_back) in [
            ("div", ErrorCode::Obscured, "is covered by div", 0),
            ("nothing", ErrorCode::PageChanged, "nothing was clicked", 1),
        ] {
            let (recorded, outline) = form().await;
            let (target, node) = recorded.ref_in(&outline, "button \"제출\"");
            let (_, other) = recorded.ref_in(&outline, "textbox \"이름\"");
            recorded.play(move |helper, _, _| match helper {
                "state" => json!({"tag": "button", "type": "button", "shown": true, "takes": "", "text": "제출"}),
                "reveal" => json!({"moved": true, "at": {"x": 100, "y": 100, "width": 200, "height": 30}}),
                // What came under the mouse is not part of the button, or the button is gone.
                "reaches" => json!({"ok": false, "cover": {"tag": cover, "role": "", "name": "", "beside": false}}),
                _ => json!(true),
            });
            let hovered = Arc::new(AtomicBool::new(false));
            let moved = Arc::clone(&hovered);
            recorded
                .browser
                .respond("Input.dispatchMouseEvent", move |request: &Request| {
                    if request.params["type"] == "mouseMoved" {
                        moved.store(true, Ordering::SeqCst);
                    }
                    (Vec::new(), Answer::Result(json!({})))
                });
            let frame = recorded.frame().to_owned();
            recorded
                .browser
                .respond("DOM.getNodeForLocation", move |_: &Request| {
                    // The button until the mouse is over it; then something else.
                    let hit = if hovered.load(Ordering::SeqCst) {
                        other
                    } else {
                        node
                    };
                    let found = json!({"backendNodeId": hit, "frameId": frame, "nodeId": 0});
                    (Vec::new(), Answer::Result(found))
                });
            let steps = json!([{"do": "click", "ref": target.to_string()}]);
            let response = recorded
                .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
                .await;
            let error = response.error.as_ref().unwrap();
            assert_eq!(error.code, code, "{}", response.text);
            assert!(error.message.contains(said), "{}", error.message);
            let mouse: Vec<_> = recorded
                .browser
                .requests()
                .into_iter()
                .filter(|request| request.method == "Input.dispatchMouseEvent")
                .map(|request| request.params["type"].as_str().unwrap().to_owned())
                .collect();
            assert_eq!(mouse, ["mouseMoved"]);
            let unrevealed = recorded
                .browser
                .requests()
                .iter()
                .filter(|request| {
                    request.method == "Runtime.callFunctionOn"
                        && request.params["functionDeclaration"]
                            .as_str()
                            .is_some_and(|declared| declared.contains("__budeulBrowser.unreveal."))
                })
                .count();
            assert_eq!(unrevealed, put_back, "{cover}");
        }
    }

    /// A target that had no area once the page was scrolled for it says so: the scroll can
    /// close a menu that the pointer held open since an earlier `hover`.
    #[tokio::test(start_paused = true)]
    async fn a_target_gone_after_a_scroll_for_it_says_the_scroll_may_have_closed_it() {
        for moved in [true, false] {
            let (recorded, outline) = form().await;
            let (target, _) = recorded.ref_in(&outline, "button \"제출\"");
            recorded.play(move |helper, _, _| match helper {
                "state" => {
                    json!({"tag": "a", "type": "", "shown": true, "takes": "", "text": "가전"})
                }
                "reveal" => {
                    json!({"moved": moved, "at": {"x": 100, "y": 700, "width": 40, "height": 30}})
                }
                "part" => Value::Null,
                _ => json!(true),
            });
            recorded
                .browser
                .respond("DOM.getContentQuads", |_: &Request| {
                    (Vec::new(), Answer::Result(json!({"quads": []})))
                });
            let steps = json!([{"do": "click", "ref": target.to_string()}]);
            let response = recorded
                .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
                .await;
            let error = response.error.as_ref().unwrap();
            assert_eq!(error.code, ErrorCode::NotVisible, "{}", response.text);
            assert!(
                error.message.contains("has no area to click"),
                "{}",
                error.message
            );
            assert_eq!(
                error
                    .message
                    .contains("once the page was scrolled to show it"),
                moved,
                "{}",
                error.message
            );
        }
    }

    /// Bringing a target into view is the page script's `reveal`, which moves only what a
    /// person can scroll, never the browser's own scroll into view, which moves
    /// `overflow: hidden` boxes too. A click that fails before its input puts back what was
    /// moved for it; one that worked, or one for which nothing moved, does not.
    #[tokio::test(start_paused = true)]
    async fn a_click_that_fails_leaves_no_scroll_behind() {
        for (reaches, moved, put_back) in [(false, true, 1), (true, true, 0), (false, false, 0)] {
            let (recorded, outline) = form().await;
            let (target, _) = recorded.ref_in(&outline, "button \"제출\"");
            recorded.play(move |helper, _, _| match helper {
                "state" => json!({"tag": "button", "type": "button", "shown": true, "takes": "", "text": "제출"}),
                "reveal" => json!({"moved": moved, "at": {"x": 100, "y": 100, "width": 200, "height": 30}}),
                "reaches" if !reaches => json!({"ok": false, "cover": {"tag": "img", "role": "", "name": "", "beside": false}}),
                "reaches" => json!({"ok": true}),
                _ => json!(true),
            });
            if !reaches {
                // Something else of the page is under every point of the button.
                let (_, other) = recorded.ref_in(&outline, "textbox \"이름\"");
                let frame = recorded.frame().to_owned();
                recorded
                    .browser
                    .respond("DOM.getNodeForLocation", move |_: &Request| {
                        let hit = json!({"backendNodeId": other, "frameId": frame, "nodeId": 0});
                        (Vec::new(), Answer::Result(hit))
                    });
            }
            let steps = json!([{"do": "click", "ref": target.to_string()}]);
            let response = recorded
                .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
                .await;
            let helper = |name: &str| {
                let called = format!("__budeulBrowser.{name}.");
                let requests = recorded.browser.requests();
                requests
                    .iter()
                    .filter(|request| {
                        request.method == "Runtime.callFunctionOn"
                            && request.params["functionDeclaration"]
                                .as_str()
                                .is_some_and(|declared| declared.contains(&called))
                    })
                    .count()
            };
            if reaches {
                assert!(response.ok, "{}", response.text);
                assert_eq!(helper("reveal"), 1);
            } else {
                let error = response.error.as_ref().unwrap();
                assert_eq!(error.code, ErrorCode::Obscured, "{}", response.text);
                assert_eq!(recorded.sent("Input.dispatchMouseEvent"), 0);
                // Once as it is, once to the middle of what scrolls.
                assert_eq!(helper("reveal"), 2);
            }
            assert_eq!(
                helper("unreveal"),
                put_back,
                "reaches {reaches}, moved {moved}"
            );
            assert_eq!(recorded.sent("DOM.scrollIntoViewIfNeeded"), 0);
        }
    }

    /// The same for a key: it goes to what has the focus when it is sent, and that must
    /// still be what the guard was told of.
    #[tokio::test(start_paused = true)]
    async fn a_key_does_not_go_to_what_took_the_focus_since() {
        let (recorded, outline) = form().await;
        let (_, name) = recorded.ref_in(&outline, "textbox \"이름\"");
        recorded.play(move |helper, _, _| match helper {
            "focus" => json!(name),
            "facts" => facts("이름", false),
            "focusIs" => json!(false),
            "typed" => nothing_seen(),
            _ => json!(true),
        });
        let steps = json!([{"do": "press", "key": "Enter"}]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        let error = response.error.as_ref().unwrap();
        assert_eq!(error.code, ErrorCode::PageChanged, "{}", response.text);
        assert!(
            error.message.contains("no key was sent"),
            "{}",
            error.message
        );
        assert_eq!(recorded.sent("Input.dispatchKeyEvent"), 0);
    }

    /// The focus inside a frame the browser has not let the driver into is not taken for the
    /// frame element. A key would go to something nobody judged.
    #[tokio::test(start_paused = true)]
    async fn no_key_goes_into_a_frame_the_driver_cannot_see_into() {
        let (recorded, outline) = form().await;
        let (_, name) = recorded.ref_in(&outline, "textbox \"이름\"");
        recorded.play(move |helper, _, _| match helper {
            "focus" => json!(name),
            _ => json!(true),
        });
        recorded
            .browser
            .respond("DOM.describeNode", move |_: &Request| {
                let node = json!({"nodeId": 0, "backendNodeId": name, "frameId": "NOT-ATTACHED"});
                (Vec::new(), Answer::Result(json!({"node": node})))
            });
        let steps = json!([{"do": "press", "key": "Enter"}]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        let error = response.error.as_ref().unwrap();
        assert_eq!(error.code, ErrorCode::Timeout, "{}", response.text);
        assert!(
            error.message.contains("has not shown the driver yet"),
            "{}",
            error.message
        );
        assert_eq!(recorded.sent("Input.dispatchKeyEvent"), 0);
    }

    /// What the guard reads of an element (its form, what stands around it) is gathered for a
    /// step the guard judges by words, and not for typing into a field.
    #[tokio::test(start_paused = true)]
    async fn the_page_gathers_the_guard_s_facts_only_for_steps_judged_by_words() {
        let (recorded, outline) = form().await;
        let (field, _) = recorded.ref_in(&outline, "textbox \"이름\"");
        let (button, _) = recorded.ref_in(&outline, "button \"제출\"");
        let steps = json!([
            {"do": "fill", "ref": field.to_string(), "text": "가"},
            {"do": "hover", "ref": button.to_string()},
            {"do": "click", "ref": button.to_string()},
        ]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        let judged: Vec<Value> = recorded
            .browser
            .requests()
            .into_iter()
            .filter(|request| {
                request.method == "Runtime.callFunctionOn"
                    && request.params["functionDeclaration"]
                        .as_str()
                        .is_some_and(|declared| declared.contains("__budeulBrowser.state."))
            })
            .map(|request| request.params["arguments"][0]["value"].clone())
            .collect();
        assert_eq!(judged, [json!(false), json!(false), json!(true)]);
    }

    /// Text goes in under a key, as it does from a person who types: the page gets a
    /// `keydown` before it and a `keyup` after it. A search box that drops its
    /// advertisement on the first key (Yes24's), or a field checked on `keyup`, never sees
    /// the text of a `fill` that comes without one. Both the `fill` and the text of a
    /// `type` that no key of the keyboard writes go this way. A page that opens a dialog on
    /// the key gets no text, and the release when the dialog has closed.
    #[tokio::test(start_paused = true)]
    async fn text_goes_in_between_the_press_and_the_release_of_a_key() {
        let keys_and_text = |recorded: &Recorded| -> Vec<String> {
            let requests = recorded.browser.requests();
            let sent = requests.iter().filter_map(|request| {
                let params = &request.params;
                match request.method.as_str() {
                    "Input.insertText" => Some(format!("text {}", params["text"].as_str()?)),
                    "Input.imeSetComposition" => Some("compose".to_owned()),
                    "Input.dispatchKeyEvent" => Some(format!(
                        "{} {} {}",
                        params["type"].as_str()?,
                        params["key"].as_str()?,
                        params["windowsVirtualKeyCode"]
                    )),
                    _ => None,
                }
            });
            sent.collect()
        };
        let around = |text: &str, composed: bool| {
            let mut sent = vec!["rawKeyDown Process 229".to_owned()];
            if composed {
                sent.push("compose".to_owned());
            }
            sent.push(format!("text {text}"));
            sent.push("keyUp Process 229".to_owned());
            sent
        };
        for (step, text, composed) in [
            (
                json!({"do": "fill", "text": "소년이 온다"}),
                "소년이 온다",
                true,
            ),
            (
                json!({"do": "fill", "text": "hello world"}),
                "hello world",
                false,
            ),
            (json!({"do": "type", "text": "한강"}), "한강", true),
        ] {
            let (recorded, outline) = form().await;
            let (target, _) = recorded.ref_in(&outline, "textbox \"이름\"");
            let mut step = step;
            if step["do"] == "fill" {
                step["ref"] = json!(target.to_string());
            }
            let response = recorded
                .act(json!({"steps": [step], "observe": "none"}), &Cancel::new())
                .await;
            assert!(response.ok, "{}", response.text);
            assert_eq!(keys_and_text(&recorded), around(text, composed));
        }

        // The page opens a dialog on the key: no text goes in, and the key is released when
        // the dialog has closed.
        let (recorded, outline) = form().await;
        let (target, _) = recorded.ref_in(&outline, "textbox \"이름\"");
        recorded
            .browser
            .respond("Input.dispatchKeyEvent", |request: &Request| {
                if request.params["type"] == "rawKeyDown" {
                    let dialog = FakeEvent::new(
                        Some("page"),
                        "Page.javascriptDialogOpening",
                        json!({"message": "검색어를 입력하세요.", "type": "alert"}),
                    );
                    (vec![dialog], Answer::Silent)
                } else {
                    (Vec::new(), Answer::Result(json!({})))
                }
            });
        let fill = json!({"do": "fill", "ref": target.to_string(), "text": "한강"});
        let response = recorded
            .act(json!({"steps": [fill], "observe": "none"}), &Cancel::new())
            .await;
        assert!(
            response.text.contains("[events] dialog: alert"),
            "{}",
            response.text
        );
        crate::testkit::settle().await;
        assert_eq!(keys_and_text(&recorded), ["rawKeyDown Process 229"]);
        recorded.browser.emit(
            Some("page"),
            "Page.javascriptDialogClosed",
            json!({"result": true, "userInput": ""}),
        );
        crate::testkit::settle().await;
        assert_eq!(
            keys_and_text(&recorded),
            ["rawKeyDown Process 229", "keyUp Process 229"]
        );
    }

    /// A search box (Naver Map's) is named by its placeholder until a click gives it the
    /// focus, and by something else after. The `fill` that follows the click in the same
    /// call acts on the same field; a ref whose text field has another name without this
    /// call having touched it is still not that field.
    #[tokio::test(start_paused = true)]
    async fn a_field_a_step_of_the_call_renamed_is_still_the_field() {
        for clicks_first in [true, false] {
            let (recorded, outline) = form().await;
            let (target, node) = recorded.ref_in(&outline, "textbox \"이름\"");
            let renamed = Arc::new(AtomicBool::new(!clicks_first));
            let by_click = Arc::clone(&renamed);
            recorded
                .browser
                .respond("Input.dispatchMouseEvent", move |request: &Request| {
                    if request.params["type"] == "mouseReleased" {
                        by_click.store(true, Ordering::Relaxed);
                    }
                    (Vec::new(), Answer::Result(json!({})))
                });
            recorded.browser.respond(
                "Accessibility.getPartialAXTree",
                move |request: &Request| {
                    let name = if renamed.load(Ordering::Relaxed) {
                        "장소, 버스, 지하철, 주소 검색"
                    } else {
                        "이름"
                    };
                    let seen = json!({
                        "nodeId": "1", "ignored": false, "backendDOMNodeId": request.params["backendNodeId"],
                        "role": {"type": "role", "value": "textbox"},
                        "name": {"type": "computedString", "value": name},
                    });
                    (Vec::new(), Answer::Result(json!({"nodes": [seen]})))
                },
            );
            let click = json!({"do": "click", "ref": target.to_string()});
            let fill = json!({"do": "fill", "ref": target.to_string(), "text": "한강"});
            let steps = if clicks_first {
                json!([click, fill])
            } else {
                json!([fill])
            };
            let response = recorded
                .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
                .await;
            if clicks_first {
                assert!(response.ok, "{}", response.text);
                assert!(!response.text.contains("rebound"), "{}", response.text);
                assert_eq!(recorded.typed(), ["text 한강"]);
            } else {
                assert!(!response.ok, "{}", response.text);
                assert_eq!(recorded.typed(), Vec::<String>::new());
            }
            let _ = node;
        }
    }

    /// A step a person approved says who did, before what the step itself has to say; the
    /// steps after it do not repeat it.
    #[tokio::test(start_paused = true)]
    async fn what_the_guard_says_of_a_step_stands_first_in_its_result() {
        let approved = Receipt::Approved {
            approval_id: "a7".parse().unwrap(),
            by: "김철수".to_owned(),
        };
        let policy = Arc::new(Watching {
            says: Mutex::new(Some(approved.clone())),
            ..Watching::default()
        });
        let recorded = form_under(&policy).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (target, _) = recorded.ref_in(&outline, "button \"제출\"");
        recorded.play(move |helper, _, _| match helper {
            "state" => json!({"tag": "button", "type": "button", "shown": true, "takes": "", "text": "제출"}),
            _ => json!(true),
        });
        let steps = json!([
            {"do": "click", "ref": target.to_string()},
            {"do": "click", "ref": target.to_string()},
        ]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        let data = response.data.unwrap();
        assert_eq!(data.steps[0].receipts.first(), Some(&approved));
        assert!(data.steps[0].receipts.len() > 1, "{:?}", data.steps[0]);
        assert!(!data.steps[1].receipts.contains(&approved));
        let first = response.text.lines().nth(1).unwrap();
        assert!(
            first.starts_with(&format!(
                "1 click {target} ok -> approved by \"김철수\" (approval a7); "
            )),
            "{first}"
        );
    }

    const CONTROL_LINE: &str = "[control] 김철수 had the browser from 2026-12-04 05:03:10 to \
        05:05:42 UTC (2 min 32 s); every ref from before is gone and the page may have changed\n";

    /// Design 6.1: when a person gives the browser back, every ref from before is dead, and
    /// the first result after it begins with a line that says from when to when.
    #[tokio::test(start_paused = true)]
    async fn after_a_person_had_the_browser_refs_are_dead_and_the_first_result_says_so() {
        let policy = Arc::new(Watching::default());
        let recorded = form_under(&policy).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (target, _) = recorded.ref_in(&outline, "button \"제출\"");
        recorded.play(|_, _, _| json!(true));
        policy.person_was_here();
        let click =
            json!({"steps": [{"do": "click", "ref": target.to_string()}], "observe": "none"});
        let response = recorded.act(click.clone(), &Cancel::new()).await;
        assert_eq!(response.error.as_ref().unwrap().code, ErrorCode::StaleRef);
        assert!(response.text.starts_with(CONTROL_LINE), "{}", response.text);
        assert_eq!(recorded.sent("Input.dispatchMouseEvent"), 0);
        // Said once: the next result is an ordinary one, and the ref stays dead.
        let response = recorded.act(click, &Cancel::new()).await;
        assert_eq!(response.error.as_ref().unwrap().code, ErrorCode::StaleRef);
        assert!(response.text.starts_with("[act] "), "{}", response.text);
        // A read is told the same way, and writes refs that work.
        policy.person_was_here();
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(outline.starts_with(CONTROL_LINE), "{outline}");
        assert!(
            outline[CONTROL_LINE.len()..].starts_with("[browser] "),
            "{outline}"
        );
        let (again, _) = recorded.ref_in(&outline, "button \"제출\"");
        assert_ne!(again, target);
    }

    /// A person who took the browser and gave it back while a batch ran: the batch ends as
    /// if they still had it, for its refs are from before, and its result has the line. The
    /// step that ran meanwhile ends at once and says why.
    #[tokio::test(start_paused = true)]
    async fn a_batch_a_person_came_and_went_under_ends_and_says_when() {
        const HANDED_BACK: &str = "human_in_control: a person had the browser while this call \
            ran, and has handed it back. A person is controlling the browser; wait until they \
            hand it back, then take a new snapshot.\n";
        let steps = json!([{"do": "wait", "ms": 10}, {"do": "wait", "ms": 10}]);
        let came_and_went = |policy: Arc<Watching>| async move {
            sleep(Duration::from_millis(5)).await;
            policy.person_was_here();
        };

        let policy = Arc::new(Watching::default());
        let recorded = form_under(&policy).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (target, _) = recorded.ref_in(&outline, "button \"제출\"");
        let cancel = Cancel::new();
        let act = recorded.act(json!({"steps": steps}), &cancel);
        let (response, ()) = tokio::join!(act, came_and_went(Arc::clone(&policy)));
        // The step ended when the person came, and says what was so then.
        let expected = format!(
            "{CONTROL_LINE}[act] stopped at step 1 of 2 · step 2 not run · 5 ms\n\
             1 wait 10 ms failed: human_in_control: a person took the browser. A person is \
             controlling the browser; wait until they hand it back, then take a new snapshot.\n"
        );
        assert_eq!(response.text, expected);
        assert!(response.data.unwrap().observation.is_none());

        // Reporting the hand-back on the interrupted batch does not let the next
        // call skip the input wait or reuse an old ref.
        let released = Instant::now();
        let click =
            json!({"steps": [{"do": "click", "ref": target.to_string()}], "observe": "none"});
        let next = recorded.act(click, &Cancel::new()).await;
        assert_eq!(released.elapsed(), Duration::from_millis(200));
        assert_eq!(next.error.unwrap().code, ErrorCode::StaleRef);
        assert!(!next.text.contains("[control]"));
        assert_eq!(recorded.sent("Input.dispatchMouseEvent"), 0);

        // A driver that is not told finds out when the step has ended, and says the same.
        let policy = Arc::new(Watching::quiet());
        let recorded = form_under(&policy).await;
        let cancel = Cancel::new();
        let act = recorded.act(json!({"steps": steps}), &cancel);
        let (response, ()) = tokio::join!(act, came_and_went(Arc::clone(&policy)));
        let expected = format!(
            "{CONTROL_LINE}[act] 1 of 2 steps ok · step 2 not run · 10 ms\n\
             1 wait 10 ms ok\n\
             [stopped] {HANDED_BACK}"
        );
        assert_eq!(response.text, expected);
        assert!(response.data.unwrap().observation.is_none());
    }

    /// What a read tool read is not returned when a person has the browser by the time it
    /// is done: `snapshot` is refused under a person's control like every other tool.
    #[tokio::test(start_paused = true)]
    async fn what_was_read_while_a_person_took_the_browser_is_not_returned() {
        for quiet in [false, true] {
            let policy = Arc::new(Watching {
                quiet,
                ..Watching::default()
            });
            let recorded = form_under(&policy).await;
            let arguments = serde_json::from_value(json!({"mode": "full"})).unwrap();
            let cancel = Cancel::new();
            // The read has begun when the person comes.
            let read = recorded.driver.snapshot(&arguments, &cancel);
            let (response, ()) = tokio::join!(read, async { policy.take() });
            assert_eq!(
                response.error.as_ref().unwrap().code,
                ErrorCode::HumanInControl
            );
            assert!(response.data.is_none());
            assert_eq!(
                response.text,
                "human_in_control: a person took the browser. A person is controlling the \
                 browser; wait until they hand it back, then take a new snapshot.\n"
            );
            // Refused at once while the person has it.
            let response = recorded.find(json!({"text": "제출"})).await;
            assert_eq!(
                response.error.as_ref().unwrap().code,
                ErrorCode::HumanInControl
            );
            assert!(response.data.is_none());
        }
    }

    /// A read that a person came and went under is not returned either, also when another
    /// call was told of that time first (the `request_help` that waited for the person is).
    #[tokio::test(start_paused = true)]
    async fn what_was_read_across_a_person_s_time_is_not_returned_whoever_was_told() {
        let policy = Arc::new(Watching::quiet());
        let recorded = form_under(&policy).await;
        let arguments = serde_json::from_value(json!({"mode": "full"})).unwrap();
        let cancel = Cancel::new();
        let read = recorded.driver.snapshot(&arguments, &cancel);
        let (response, ()) = tokio::join!(read, async {
            policy.person_was_here();
            // The call that asked for help is told, and the driver with it.
            assert!(policy.handed_back().is_some());
            recorded.driver.person_had_browser(true);
        });
        let error = response.error.as_ref().unwrap();
        assert_eq!(error.code, ErrorCode::HumanInControl);
        assert_eq!(
            error.message,
            "a person had the browser while this call ran, and has handed it back"
        );
        assert!(response.data.is_none());
        assert!(!response.text.contains("제출"), "{}", response.text);
        // The next read is the agent's again, with refs of its own.
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(outline.starts_with("[browser] "), "{outline}");
        recorded.ref_in(&outline, "button \"제출\"");
    }

    /// Preflight: the steps of a planned `act` as the guard would be asked about them, read
    /// from the page as it is and without any input.
    #[tokio::test(start_paused = true)]
    async fn a_planned_act_is_read_for_the_guard_without_touching_the_page() {
        let policy = Arc::new(Watching::default());
        let recorded = form_under(&policy).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (button, _) = recorded.ref_in(&outline, "button \"제출\"");
        recorded.play(move |helper, _, _| match helper {
            "state" => json!({
                "tag": "button", "type": "submit", "shown": true, "takes": "", "text": "제출",
                "form": {"name": "문의", "action": "http://127.0.0.1:18080/echo", "method": "post"},
            }),
            _ => json!(true),
        });
        let steps = json!([
            {"do": "scroll", "to": "bottom"},
            {"do": "click", "ref": button.to_string()},
            {"do": "click", "ref": button.to_string()},
            {"do": "wait", "ms": 10},
            {"do": "goto", "url": "https://example.com/"},
        ]);
        let arguments = serde_json::from_value(json!({"steps": steps})).unwrap();
        let call = crate::testkit::call_id();
        let planned = recorded
            .driver
            .preflight(&call, &arguments, &Cancel::new())
            .await
            .unwrap();
        let judged: Vec<&Judged> = planned.iter().map(|planned| &planned.judged).collect();
        let later = Judged::Unknown("step 2 comes first and may change the page".to_owned());
        assert_eq!(
            judged,
            [&Judged::Free, &Judged::Ask, &later, &Judged::Free, &later]
        );
        let click = &planned[1].site;
        assert_eq!((click.action, click.facts.step), (Action::Click, 2));
        assert_eq!(click.facts.target.as_ref().unwrap().name, "제출");
        assert_eq!(click.form.as_ref().unwrap().method, "post");
        assert_eq!(click.approval, None);
        // The page was read and nothing was done to it; the guard itself was not asked.
        assert_eq!(recorded.sent("Input.dispatchMouseEvent"), 0);
        assert_eq!(recorded.sent("DOM.scrollIntoViewIfNeeded"), 0);
        assert!(policy.sites.lock().unwrap().is_empty());

        // A press is judged with what has the focus now, and only as the first step that
        // could move it.
        let steps = json!([{"do": "fill", "ref": button.to_string(), "text": "x"}, {"do": "press", "key": "Enter"}]);
        let arguments = serde_json::from_value(json!({"steps": steps})).unwrap();
        let planned = recorded
            .driver
            .preflight(&call, &arguments, &Cancel::new())
            .await
            .unwrap();
        assert_eq!(planned[0].judged, Judged::Ask);
        assert_eq!(
            planned[1].judged,
            Judged::Unknown("step 1 comes first and may move the focus".to_owned())
        );
        assert_eq!(planned[1].site.action, Action::PressEnter);

        // An approval covers what is sent, and that is not on the page before the steps
        // that put it there have run. A step the guard judges by words that comes after a
        // fill is not judged beforehand; another fill is.
        let steps = json!([
            {"do": "fill", "ref": button.to_string(), "text": "1000000"},
            {"do": "fill", "ref": button.to_string(), "text": "홍길동"},
            {"do": "click", "ref": button.to_string()},
        ]);
        let arguments = serde_json::from_value(json!({"steps": steps})).unwrap();
        let planned = recorded
            .driver
            .preflight(&call, &arguments, &Cancel::new())
            .await
            .unwrap();
        let judged: Vec<&Judged> = planned.iter().map(|planned| &planned.judged).collect();
        let later = Judged::Unknown(
            "step 1 comes first and changes what the page holds; if this step needs approval, \
             it is asked when the act reaches it"
                .to_owned(),
        );
        assert_eq!(judged, [&Judged::Ask, &Judged::Ask, &later]);
        assert_eq!(planned[2].site.target, None);
    }

    /// A preflight is not the agent's call. When it is the first call after a person had the
    /// browser, the refs from before are dead for it too, and the line that says so waits
    /// for the agent's next result.
    #[tokio::test(start_paused = true)]
    async fn a_preflight_after_a_person_leaves_the_line_for_the_agent() {
        let policy = Arc::new(Watching::default());
        let recorded = form_under(&policy).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (button, _) = recorded.ref_in(&outline, "button \"제출\"");
        recorded.play(|_, _, _| json!(true));
        policy.person_was_here();
        let steps = json!([{"do": "click", "ref": button.to_string()}]);
        let arguments = serde_json::from_value(json!({"steps": steps})).unwrap();
        let call = crate::testkit::call_id();
        let planned = recorded
            .driver
            .preflight(&call, &arguments, &Cancel::new())
            .await
            .unwrap();
        let Judged::Unknown(why) = &planned[0].judged else {
            panic!("a dead ref cannot be judged: {:?}", planned[0].judged);
        };
        assert!(why.contains("no longer kept"), "{why}");
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(outline.starts_with(CONTROL_LINE), "{outline}");
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(outline.starts_with("[browser] "), "{outline}");
    }

    /// Who has the browser is asked again before every step and before the page is read. A
    /// person who took it ends the batch after the step that ran; the rest is listed as not
    /// run, and what the person does is not shown.
    #[tokio::test(start_paused = true)]
    async fn a_person_who_takes_the_browser_ends_the_batch_and_is_not_shown() {
        let takes = |policy: Arc<Watching>| async move {
            sleep(Duration::from_millis(5)).await;
            policy.take();
        };
        // A driver that is not told: the step that runs has its time.
        let policy = Arc::new(Watching::quiet());
        let recorded = form_under(&policy).await;
        let steps =
            json!([{"do": "wait", "ms": 10}, {"do": "wait", "ms": 10}, {"do": "wait", "ms": 10}]);
        let cancel = Cancel::new();
        let act = recorded.act(json!({"steps": steps}), &cancel);
        let (response, ()) = tokio::join!(act, takes(Arc::clone(&policy)));
        assert_eq!(
            response.text,
            "[act] 1 of 3 steps ok · steps 2-3 not run · 10 ms\n\
             1 wait 10 ms ok\n\
             [stopped] human_in_control: a person took the browser. A person is controlling \
             the browser; wait until they hand it back, then take a new snapshot.\n"
        );
        let data = response.data.unwrap();
        assert!(data.observation.is_none());
        let statuses: Vec<StepStatus> = data.steps.iter().map(|step| step.status).collect();
        assert_eq!(
            statuses,
            [StepStatus::Ok, StepStatus::NotRun, StepStatus::NotRun]
        );

        // Taken while the last step ran: every step is done, and the page is still not read.
        let policy = Arc::new(Watching::quiet());
        let recorded = form_under(&policy).await;
        let cancel = Cancel::new();
        let act = recorded.act(json!({"steps": [{"do": "wait", "ms": 10}]}), &cancel);
        let (response, ()) = tokio::join!(act, takes(Arc::clone(&policy)));
        assert_eq!(response.error.unwrap().code, ErrorCode::HumanInControl);
        assert!(
            response
                .text
                .starts_with("[act] 1 of 1 steps ok · 10 ms\n1 wait 10 ms ok\n[stopped] "),
            "{}",
            response.text
        );
        assert!(response.data.unwrap().observation.is_none());
        assert_eq!(recorded.sent("DOMSnapshot.captureSnapshot"), 0);

        // A driver that is told ends the wait the moment the person takes the browser.
        let policy = Arc::new(Watching::default());
        let recorded = form_under(&policy).await;
        let cancel = Cancel::new();
        let waits =
            json!({"steps": [{"do": "wait", "text": "로그인 완료"}, {"do": "wait", "ms": 10}]});
        let act = recorded.act(waits, &cancel);
        let began = Instant::now();
        let (response, ()) = tokio::join!(act, async {
            sleep(Duration::from_secs(2)).await;
            policy.take();
        });
        assert_eq!(began.elapsed(), Duration::from_secs(2));
        assert_eq!(
            response.text.lines().nth(1).unwrap(),
            "1 wait for \"로그인 완료\" failed: human_in_control: a person took the browser. A \
             person is controlling the browser; wait until they hand it back, then take a new \
             snapshot."
        );
        assert!(
            response
                .text
                .starts_with("[act] stopped at step 1 of 2 · step 2 not run · ")
        );
        assert!(response.data.unwrap().observation.is_none());
    }

    /// Nothing of the time a person has the browser reaches a result. A wait that ends in
    /// that time says nothing of the page (the dialog's text, the page's title and
    /// address), what happened in the browser is not reported, and the page is not read.
    #[tokio::test(start_paused = true)]
    async fn nothing_of_a_person_s_time_reaches_the_result_of_the_act_that_ran() {
        for end in ["dialog", "timeout"] {
            // The driver is not told, so the wait reads on while the person is there.
            let policy = Arc::new(Watching::quiet());
            let recorded = form_under(&policy).await;
            let cancel = Cancel::new();
            let arguments = json!({"steps": [{"do": "wait", "text": "로그인 완료"}]});
            let act = recorded.act(arguments, &cancel);
            let (response, ()) = tokio::join!(act, async {
                sleep(Duration::from_secs(1)).await;
                policy.take();
                let download = json!({"frameId": recorded.frame(), "guid": "g1", "url": "https://example.com/statement.pdf", "suggestedFilename": "거래내역.pdf"});
                recorded
                    .browser
                    .emit(None, "Browser.downloadWillBegin", download);
                if end == "dialog" {
                    sleep(Duration::from_secs(1)).await;
                    let opened = json!({"url": "https://example.com/", "message": "계좌 비밀번호를 저장할까요?", "type": "confirm", "hasBrowserHandler": false, "defaultPrompt": ""});
                    recorded
                        .browser
                        .emit(Some("page"), "Page.javascriptDialogOpening", opened);
                }
            });
            let error = response.error.as_ref().unwrap();
            assert_eq!(error.code, ErrorCode::HumanInControl, "{end}");
            let data = response.data.as_ref().unwrap();
            assert!(data.events.is_empty(), "{end}: {:?}", data.events);
            assert!(data.observation.is_none(), "{end}");
            assert_eq!(data.steps[0].error.as_ref(), Some(error), "{end}");
            let written = serde_json::to_string(&response).unwrap();
            for of_the_page in ["비밀번호", "거래내역", "문의 양식", "forms/form-post.html"]
            {
                assert!(!written.contains(of_the_page), "{end}: {written}");
            }
            assert_eq!(
                response.text.lines().nth(1).unwrap(),
                "1 wait for \"로그인 완료\" failed: human_in_control: a person took the \
                 browser. A person is controlling the browser; wait until they hand it back, \
                 then take a new snapshot.",
                "{end}"
            );
            // What the person saw is not kept for the agent's next call either.
            if end == "dialog" {
                let closed = json!({"result": true, "userInput": ""});
                recorded
                    .browser
                    .emit(Some("page"), "Page.javascriptDialogClosed", closed);
            }
            settle().await;
            policy.release();
            let next = json!({"steps": [{"do": "wait", "ms": 1}], "observe": "none"});
            let response = recorded.act(next, &Cancel::new()).await;
            assert!(response.ok, "{end}: {}", response.text);
            assert!(response.data.unwrap().events.is_empty(), "{end}");
            assert!(
                !response.text.contains("[events]"),
                "{end}: {}",
                response.text
            );
        }
    }

    /// A person who takes the browser after a step failed by itself, while the page is read
    /// for the result, is said in a line of its own. The step's own line stays, for it is
    /// of the agent's time, and the page is not shown.
    #[tokio::test(start_paused = true)]
    async fn a_person_who_comes_after_a_failed_step_is_said_in_the_result() {
        let policy = Arc::new(Watching {
            takes_at_the_view: true,
            ..Watching::default()
        });
        let recorded = form_under(&policy).await;
        let click = json!({"steps": [{"do": "click", "ref": "e999"}]});
        let response = recorded.act(click, &Cancel::new()).await;
        assert_eq!(
            response.error.as_ref().unwrap().code,
            ErrorCode::HumanInControl
        );
        let data = response.data.as_ref().unwrap();
        assert_eq!(
            data.steps[0].error.as_ref().unwrap().code,
            ErrorCode::UnknownRef
        );
        assert!(data.observation.is_none());
        let lines: Vec<&str> = response.text.lines().collect();
        assert_eq!(lines.len(), 3, "{}", response.text);
        assert!(
            lines[1].starts_with("1 click e999 failed: unknown_ref: "),
            "{}",
            lines[1]
        );
        assert_eq!(
            lines[2],
            "[stopped] human_in_control: a person took the browser. A person is controlling \
             the browser; wait until they hand it back, then take a new snapshot."
        );
    }

    /// Nothing is typed or clicked once a person has the browser, also in the middle of a
    /// step.
    #[tokio::test(start_paused = true)]
    async fn input_stops_the_moment_a_person_takes_the_browser() {
        for quiet in [false, true] {
            let policy = Arc::new(Watching {
                quiet,
                ..Watching::default()
            });
            let recorded = form_under(&policy).await;
            let outline = recorded.snapshot(json!({"mode": "full"})).await;
            let (_, name) = recorded.ref_in(&outline, "textbox \"이름\"");
            recorded.play(move |helper, _, _| match helper {
                "focus" => json!(name),
                "facts" => facts("이름", false),
                "typed" => nothing_seen(),
                _ => json!(true),
            });
            // The person takes the browser as the second character goes in.
            let taker = Arc::clone(&policy);
            let mut keys = 0;
            recorded
                .browser
                .respond("Input.dispatchKeyEvent", move |request: &Request| {
                    if request.params["type"] == "keyDown" {
                        keys += 1;
                        if keys == 2 {
                            taker.take();
                        }
                    }
                    (Vec::new(), Answer::Result(json!({})))
                });
            let arguments =
                json!({"steps": [{"do": "type", "text": "abcdefgh"}], "observe": "none"});
            let response = recorded.act(arguments, &Cancel::new()).await;
            // The key that was down when the person came is let go; nothing follows it.
            assert_eq!(recorded.typed(), ["key a", "key b"], "quiet: {quiet}");
            assert_eq!(sent(&recorded, "Input.dispatchKeyEvent", "keyUp"), 2);
            let error = response.error.as_ref().unwrap();
            assert_eq!(error.code, ErrorCode::HumanInControl);
            assert!(
                response
                    .text
                    .contains("1 type <hidden> failed: human_in_control: "),
                "{}",
                response.text
            );
        }

        // A click whose target was found and judged before the person came is not sent.
        let policy = Arc::new(Watching {
            takes_at_the_guard: true,
            ..Watching::default()
        });
        let recorded = form_under(&policy).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (target, _) = recorded.ref_in(&outline, "button \"제출\"");
        recorded.play(move |helper, _, _| match helper {
            "state" => json!({"tag": "button", "type": "button", "shown": true, "takes": "", "text": "제출"}),
            _ => json!(true),
        });
        let click =
            json!({"steps": [{"do": "click", "ref": target.to_string()}], "observe": "none"});
        let response = recorded.act(click, &Cancel::new()).await;
        assert_eq!(response.error.unwrap().code, ErrorCode::HumanInControl);
        assert_eq!(recorded.sent("Input.dispatchMouseEvent"), 0);
        assert_eq!(policy.sites.lock().unwrap().len(), 1);

        // And the guard is not asked at all about a step a person has come before.
        let policy = Arc::new(Watching::quiet());
        let recorded = form_under(&policy).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (target, _) = recorded.ref_in(&outline, "button \"제출\"");
        let taker = Arc::clone(&policy);
        recorded.play(move |helper, _, _| {
            if helper == "state" {
                taker.take();
                return json!({"tag": "button", "type": "button", "shown": true, "takes": "", "text": "제출"});
            }
            json!(true)
        });
        let click =
            json!({"steps": [{"do": "click", "ref": target.to_string()}], "observe": "none"});
        let response = recorded.act(click, &Cancel::new()).await;
        assert_eq!(response.error.unwrap().code, ErrorCode::HumanInControl);
        assert_eq!(recorded.sent("Input.dispatchMouseEvent"), 0);
        assert!(policy.sites.lock().unwrap().is_empty());
    }

    /// A call that may not run is refused at once, not when the call that runs has ended.
    #[tokio::test(start_paused = true)]
    async fn a_refusal_does_not_wait_for_the_call_that_runs() {
        let policy = Arc::new(Watching::quiet());
        let recorded = form_under(&policy).await;
        let running = Cancel::new();
        let long = recorded.act(json!({"steps": [{"do": "wait", "ms": 5000}]}), &running);
        let began = Instant::now();
        let (_, refused) = tokio::join!(long, async {
            sleep(Duration::from_millis(100)).await;
            policy.take();
            let arguments = serde_json::from_value(json!({})).unwrap();
            let refused = recorded.driver.snapshot(&arguments, &Cancel::new()).await;
            (refused, began.elapsed())
        });
        let (refused, after) = refused;
        assert_eq!(refused.error.unwrap().code, ErrorCode::HumanInControl);
        assert_eq!(after, Duration::from_millis(100));
    }

    /// The guard hears of a tab that is opened while none is open, and of a dialog step with
    /// the dialog it answers.
    #[tokio::test(start_paused = true)]
    async fn the_guard_hears_of_a_new_tab_without_a_page_and_of_the_dialog_answered() {
        let policy = Arc::new(Watching::default());
        let recorded = form_under(&policy).await;
        recorded.snapshot(json!({})).await;
        recorded.browser.emit(
            Some("page"),
            "Page.javascriptDialogOpening",
            json!({"message": "99,000원을 결제할까요?", "type": "confirm"}),
        );
        let closed = FakeEvent::new(
            Some("page"),
            "Page.javascriptDialogClosed",
            json!({"result": true, "userInput": ""}),
        );
        recorded.browser.answer_after(
            "Page.handleJavaScriptDialog",
            vec![closed],
            Answer::Result(json!({})),
        );
        crate::testkit::settle().await;
        let steps = json!([{"do": "dialog", "op": "accept"}]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        {
            let sites = policy.sites.lock().unwrap();
            assert_eq!(sites[0].step, "dialog accept");
            let dialog = sites[0].dialog.as_ref().unwrap();
            assert_eq!(dialog.kind, nb_api::tools::DialogKind::Confirm);
            assert_eq!(dialog.message, "99,000원을 결제할까요?");
        }

        // The page closes its tab: none is open. The scripted browser cannot open one, but
        // the guard was asked before the browser was.
        recorded.browser.emit(
            None,
            "Target.detachedFromTarget",
            json!({"sessionId": "page"}),
        );
        crate::testkit::settle().await;
        let steps = json!([{"do": "tab", "op": "new", "url": "https://shop.example/checkout"}]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(!response.ok);
        let sites = policy.sites.lock().unwrap();
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[1].step, "tab new https://shop.example/checkout");
        assert_eq!(sites[1].facts.url, "");
        assert_eq!(sites[1].facts.origin, "");
        assert!(sites[1].facts.target.is_none());
    }

    /// A ref is used only for the element the model saw. A node the page has put something
    /// else into is not clicked.
    #[tokio::test(start_paused = true)]
    async fn a_ref_whose_node_shows_something_else_is_not_acted_on() {
        let (recorded, outline) = form().await;
        let (target, node) = recorded.ref_in(&outline, "button \"제출\"");
        recorded.shows(node, "button", "삭제");
        // Later than the driver takes the page it captured for the one that is there.
        tokio::time::advance(Duration::from_secs(1)).await;
        let steps = json!([{"do": "click", "ref": target.to_string()}]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        let error = response.error.unwrap();
        assert_eq!(error.code, ErrorCode::StaleRef);
        assert_eq!(
            error.message,
            format!(
                "{target} (button \"제출\") is now button \"삭제\": the page put something else in \
                 its place"
            )
        );
        assert_eq!(recorded.sent("Input.dispatchMouseEvent"), 0);

        // The same node under the same name and a role a site swaps for the old one is the
        // element the model saw.
        let (recorded, outline) = form().await;
        let (target, node) = recorded.ref_in(&outline, "button \"제출\"");
        recorded.shows(node, "link", "제출");
        let steps = json!([{"do": "click", "ref": target.to_string()}]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        assert_eq!(
            sent(&recorded, "Input.dispatchMouseEvent", "mousePressed"),
            1
        );
    }

    /// The outline writes a gap where a page draws the parts of a name apart (Naver Map
    /// does), and the browser's own name of the node has none. The ref is still that
    /// node's: the click goes out, and the guard reads the element's name.
    #[tokio::test(start_paused = true)]
    async fn a_ref_whose_name_the_outline_drew_apart_is_acted_on() {
        let policy = Arc::new(Watching::default());
        let policy_seen: Arc<dyn Policy> = Arc::clone(&policy) as Arc<dyn Policy>;
        let recorded =
            Recorded::open_under("real-joined-names", Options::default(), policy_seen).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        recorded.play(|helper, _, _| match helper {
            "state" => json!({"tag": "button", "type": "button", "shown": true, "takes": ""}),
            _ => json!(true),
        });
        for line in [
            "button \"노들섬 · 복합문화공간\"",
            "button \"운영 중 · 21:00에 운영 종료\"",
        ] {
            let (target, _) = recorded.ref_in(&outline, line);
            let before = sent(&recorded, "Input.dispatchMouseEvent", "mousePressed");
            let steps = json!([{"do": "click", "ref": target.to_string()}]);
            let response = recorded
                .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
                .await;
            assert!(response.ok, "{}", response.text);
            assert_eq!(
                sent(&recorded, "Input.dispatchMouseEvent", "mousePressed"),
                before + 1
            );
        }
        let sites = policy.sites.lock().unwrap();
        let names: Vec<&str> = sites
            .iter()
            .map(|site| site.facts.target.as_ref().unwrap().name.as_str())
            .collect();
        assert_eq!(names, ["노들섬복합문화공간", "운영 중21:00에 운영 종료"]);
    }

    /// A step that asks the page for something and sees nothing of an answer before the
    /// wait is over says so on its line, so the model knows that the page it reads next may
    /// be the one from before. A click that puts the focus in a field asks for nothing; a
    /// page that was seen to change has answered.
    #[tokio::test(start_paused = true)]
    async fn a_step_the_page_showed_no_answer_to_says_so_on_its_line() {
        let (recorded, outline) = form().await;
        let (button, _) = recorded.ref_in(&outline, "button \"제출\"");
        let (field, _) = recorded.ref_in(&outline, "textbox \"이름\"");
        let pressed = |kind: &'static str| {
            move |helper: &str, _: u64, _: &Request| match helper {
                "state" => {
                    json!({"tag": kind, "shown": true, "takes": if kind == "input" { "text" } else { "" }})
                }
                "focus" => Value::Null,
                _ => json!(true),
            }
        };
        let act = async |steps: Value| {
            let response = recorded
                .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
                .await;
            assert!(response.ok, "{}", response.text);
            response.text
        };

        recorded.play(pressed("button"));
        let text = act(json!([{"do": "click", "ref": button.to_string()}])).await;
        let line = format!("\n1 click {button} ok -> settled after 300 ms; no change seen yet\n");
        assert!(text.contains(&line), "{text}");
        let text = act(json!([{"do": "press", "key": "Enter"}])).await;
        let line = "\n1 press Enter ok -> settled after 300 ms; no change seen yet\n";
        assert!(text.contains(line), "{text}");
        // In the middle of a batch the next step runs at once: the line says what it ran on.
        let text = act(json!([
            {"do": "click", "ref": button.to_string()},
            {"do": "press", "key": "Tab"},
        ]))
        .await;
        let lines = format!(
            "\n1 click {button} ok -> settled after 50 ms; no change seen yet\n2 press Tab ok -> \
             settled after 300 ms\n"
        );
        assert!(text.contains(&lines), "{text}");

        // A field takes the focus and the page has nothing to answer.
        recorded.play(pressed("input"));
        let text = act(json!([{"do": "click", "ref": field.to_string()}])).await;
        let line = format!("\n1 click {field} ok -> settled after 300 ms\n");
        assert!(text.contains(&line), "{text}");

        // The page changed what it shows when the button went up: that is an answer.
        recorded.play(pressed("button"));
        recorded
            .browser
            .respond("Input.dispatchMouseEvent", |request: &Request| {
                let events = if request.params["type"] == "mouseReleased" {
                    let report = json!({"name": crate::model::BINDING, "payload": "1,0", "executionContextId": 1});
                    vec![FakeEvent::new(Some("page"), "Runtime.bindingCalled", report)]
                } else {
                    Vec::new()
                };
                (events, Answer::Result(json!({})))
            });
        let text = act(json!([{"do": "click", "ref": button.to_string()}])).await;
        let line = format!("\n1 click {button} ok -> settled after 300 ms\n");
        assert!(text.contains(&line), "{text}");
    }

    fn input_sent(recorded: &Recorded) -> usize {
        let requests = recorded.browser.requests();
        let input = requests
            .iter()
            .filter(|request| request.method.starts_with("Input."));
        input.count()
    }

    async fn refused_as_a_bot_check(recorded: &Recorded, steps: Value, whose: &str) {
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        let error = response
            .error
            .unwrap_or_else(|| panic!("{}", response.text));
        assert_eq!(error.code, ErrorCode::BotCheck, "{steps}");
        assert_eq!(
            error.message,
            format!(
                "tab t1 shows a bot check or a block page ({whose}), and nothing was sent to it"
            )
        );
        assert_eq!(input_sent(recorded), 0, "{steps}");
    }

    /// A bot check or a block page is for a person (design §4.2). The steps that put
    /// something into a page are refused there, the ones without a ref too, whether or not
    /// a call has read the page; reading it, waiting and leaving it still work.
    #[tokio::test(start_paused = true)]
    async fn nothing_is_put_into_a_bot_check() {
        // Known by its title: no call has read the page, so the step reads it.
        let recorded = Recorded::open("real-bot-check-title").await;
        refused_as_a_bot_check(
            &recorded,
            json!([{"do": "press", "key": "Tab"}]),
            "Cloudflare",
        )
        .await;
        refused_as_a_bot_check(
            &recorded,
            json!([{"do": "type", "text": "x"}]),
            "Cloudflare",
        )
        .await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(
            outline.contains("[note] this looks like a bot check"),
            "{outline}"
        );
        let steps = json!([{"do": "wait", "ms": 10}]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);

        // A check in a frame that is in view: a field beside it is not filled either, and
        // a page that moved since it was read is read again before the step is refused.
        let recorded = Recorded::open("real-recaptcha-checkbox").await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (name, _) = recorded.ref_in(&outline, "textbox \"이름\"");
        for step in [
            json!({"do": "fill", "ref": name.to_string(), "text": "홍길동"}),
            json!({"do": "click", "ref": name.to_string()}),
            json!({"do": "check", "ref": name.to_string()}),
            json!({"do": "select", "ref": name.to_string(), "option": "a"}),
            json!({"do": "press", "key": "Space"}),
        ] {
            refused_as_a_bot_check(&recorded, json!([step]), "reCAPTCHA").await;
        }
        let read = recorded.sent("DOMSnapshot.captureSnapshot");
        let report =
            json!({"name": crate::model::BINDING, "payload": "1,0", "executionContextId": 1});
        recorded
            .browser
            .emit(Some("page"), "Runtime.bindingCalled", report);
        crate::testkit::settle().await;
        refused_as_a_bot_check(
            &recorded,
            json!([{"do": "press", "key": "Space"}]),
            "reCAPTCHA",
        )
        .await;
        assert!(recorded.sent("DOMSnapshot.captureSnapshot") > read);

        // The badge of a check nobody sees is none.
        let recorded = Recorded::open("real-recaptcha-badge").await;
        recorded.play(|_, _, _| json!(true));
        let steps = json!([{"do": "press", "key": "Tab"}]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
    }

    /// A preflight answers a step that puts something into a bot check with the refusal
    /// `act` gives, and nothing is sent; one that reads or leaves the page is judged as
    /// usual.
    #[tokio::test(start_paused = true)]
    async fn a_preflight_refuses_what_a_bot_check_refuses() {
        async fn preflight(
            recorded: &Recorded,
            steps: Value,
        ) -> Result<Vec<crate::Planned>, ApiError> {
            let arguments = serde_json::from_value(json!({"steps": steps})).unwrap();
            let call = crate::testkit::call_id();
            recorded
                .driver
                .preflight(&call, &arguments, &Cancel::new())
                .await
        }
        let recorded = Recorded::open("real-bot-check-title").await;
        for steps in [
            json!([{"do": "press", "key": "Tab"}]),
            json!([{"do": "scroll", "to": "bottom"}, {"do": "type", "text": "x"}]),
        ] {
            let error = preflight(&recorded, steps.clone()).await.unwrap_err();
            assert_eq!(error.code, ErrorCode::BotCheck, "{steps}");
            assert_eq!(
                error.message,
                "tab t1 shows a bot check or a block page (Cloudflare), and nothing was sent to it"
            );
        }
        assert_eq!(input_sent(&recorded), 0);
        let steps = json!([{"do": "reload"}, {"do": "press", "key": "Tab"}]);
        let planned = preflight(&recorded, steps).await.unwrap();
        assert_eq!(planned[0].judged, Judged::Ask);
        assert!(matches!(planned[1].judged, Judged::Unknown(_)));

        // A field beside a check in a frame is not judged either.
        let recorded = Recorded::open("real-recaptcha-checkbox").await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (name, _) = recorded.ref_in(&outline, "textbox \"이름\"");
        let steps = json!([{"do": "fill", "ref": name.to_string(), "text": "홍길동"}]);
        let error = preflight(&recorded, steps).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::BotCheck);
    }

    /// The answer to the top document tells a challenge in whatever language its page is
    /// written. A refusal alone, or the header on a page that was served, is none. An
    /// ordinary page that changed since it was read is not read again for the question.
    #[tokio::test(start_paused = true)]
    async fn a_challenge_is_known_by_how_the_server_answered() {
        let options = Options {
            allow_loopback: true,
            ..Options::default()
        };
        let recorded = Recorded::open_with("form-post", options).await;
        recorded.play(|_, _, _| json!(true));
        let frame = recorded.frame().to_owned();
        let arrives = |loader: &str, status: u16, headers: Value| {
            let emit = |method: &str, params: Value| {
                recorded.browser.emit(Some("page"), method, params);
            };
            let url = "http://127.0.0.1:18080/forms/form-post.html";
            emit(
                "Network.responseReceived",
                json!({
                    "requestId": loader, "loaderId": loader, "frameId": frame, "type": "Document",
                    "response": {"url": url, "status": status, "headers": headers},
                }),
            );
            emit(
                "Page.frameNavigated",
                json!({"frame": {"id": frame, "loaderId": loader, "url": url}, "type": "Navigation"}),
            );
            emit(
                "Page.lifecycleEvent",
                json!({"frameId": frame, "loaderId": loader, "name": "load"}),
            );
        };
        let key = json!([{"do": "press", "key": "Tab"}]);

        arrives(
            "L2",
            403,
            json!({"CF-Mitigated": "challenge", "server": "cloudflare"}),
        );
        crate::testkit::settle().await;
        let read = recorded.sent("DOMSnapshot.captureSnapshot");
        refused_as_a_bot_check(&recorded, key.clone(), "Cloudflare").await;
        assert_eq!(recorded.sent("DOMSnapshot.captureSnapshot"), read);
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(
            outline.contains("[note] this looks like a bot check or a block page (Cloudflare)"),
            "{outline}"
        );
        assert!(!outline.contains("[ref="), "{outline}");

        for (loader, status, headers) in [
            ("L3", 403, json!({"server": "nginx"})),
            ("L4", 200, json!({"cf-mitigated": "challenge"})),
        ] {
            arrives(loader, status, headers);
            crate::testkit::settle().await;
            let response = recorded
                .act(json!({"steps": key, "observe": "none"}), &Cancel::new())
                .await;
            assert!(response.ok, "{loader}: {}", response.text);
            let outline = recorded.snapshot(json!({"mode": "full"})).await;
            assert!(!outline.contains("bot check"), "{loader}: {outline}");
        }

        // The page was read and has changed since: it holds no frame of a check, so it is
        // not read again to know that it shows none.
        let report =
            json!({"name": crate::model::BINDING, "payload": "1,0", "executionContextId": 1});
        recorded
            .browser
            .emit(Some("page"), "Runtime.bindingCalled", report);
        crate::testkit::settle().await;
        let read = recorded.sent("DOMSnapshot.captureSnapshot");
        let response = recorded
            .act(json!({"steps": key, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        assert_eq!(recorded.sent("DOMSnapshot.captureSnapshot"), read);
    }

    /// A radio button is not cleared by a click, and a control that is not in the asked
    /// state after its click has not been set.
    #[tokio::test(start_paused = true)]
    async fn check_does_not_report_a_state_the_control_does_not_have() {
        let radio = |checked: bool| json!({"tag": "input", "type": "radio", "shown": true, "takes": "", "checked": checked});
        let (recorded, outline) = form().await;
        let (target, _) = recorded.ref_in(&outline, "radio \"개인\"");
        recorded.play(move |helper, _, _| match helper {
            "state" => radio(true),
            _ => json!(true),
        });
        let steps = json!([{"do": "check", "ref": target.to_string(), "checked": false}]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        let error = response.error.unwrap();
        assert_eq!(error.code, ErrorCode::NotEditable);
        assert!(
            error.message.ends_with(
                "is one option of a group and cannot be cleared by itself; choose another \
                 option of the group by clicking it"
            ),
            "{}",
            error.message
        );
        assert_eq!(recorded.sent("Input.dispatchMouseEvent"), 0);

        // A custom checkbox that ignores the click.
        let (recorded, outline) = form().await;
        let (target, _) = recorded.ref_in(&outline, "checkbox \"여행\"");
        recorded.play(|helper, _, _| match helper {
            "state" => json!({"tag": "div", "shown": true, "takes": "", "checked": false}),
            _ => json!(true),
        });
        let steps = json!([{"do": "check", "ref": target.to_string(), "checked": true}]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        let error = response.error.unwrap();
        assert_eq!(error.code, ErrorCode::NotEditable);
        assert!(
            error.message.ends_with(
                "was clicked and is still not checked; it does not become checked by a click"
            ),
            "{}",
            error.message
        );
        assert_eq!(
            sent(&recorded, "Input.dispatchMouseEvent", "mousePressed"),
            1
        );
    }

    /// A press whose answer a dialog holds is still followed by its release, so the page
    /// does not see a button or a key held down after the dialog is answered. The release
    /// goes out when the dialog has closed, because Chromium drops what is sent to a page
    /// while its dialog is open.
    #[tokio::test(start_paused = true)]
    async fn a_press_a_dialog_opens_on_is_released_when_the_dialog_has_closed() {
        let dialog = || {
            FakeEvent::new(
                Some("page"),
                "Page.javascriptDialogOpening",
                json!({"message": "주문하시겠습니까?", "type": "confirm"}),
            )
        };
        for (method, press, release, step) in [
            (
                "Input.dispatchMouseEvent",
                "mousePressed",
                "mouseReleased",
                json!({"do": "click", "ref": "e0"}),
            ),
            (
                "Input.dispatchKeyEvent",
                "rawKeyDown",
                "keyUp",
                json!({"do": "press", "key": "Enter"}),
            ),
        ] {
            let (recorded, outline) = form().await;
            let (target, _) = recorded.ref_in(&outline, "button \"제출\"");
            recorded.browser.respond(method, move |request: &Request| {
                if request.params["type"] == press || request.params["type"] == "keyDown" {
                    (vec![dialog()], Answer::Silent)
                } else {
                    (Vec::new(), Answer::Result(json!({})))
                }
            });
            let mut step = step;
            if step.get("ref").is_some() {
                step["ref"] = json!(target.to_string());
            }
            let response = recorded
                .act(json!({"steps": [step], "observe": "none"}), &Cancel::new())
                .await;
            assert!(response.ok, "{}", response.text);
            assert!(
                response.text.contains("[events] dialog: confirm"),
                "{}",
                response.text
            );
            crate::testkit::settle().await;
            assert_eq!(sent(&recorded, method, release), 0, "{method}");
            // The dialog closes, whoever answered it: the release goes out once.
            for _ in 0..2 {
                recorded.browser.emit(
                    Some("page"),
                    "Page.javascriptDialogClosed",
                    json!({"result": true, "userInput": ""}),
                );
                crate::testkit::settle().await;
            }
            assert_eq!(sent(&recorded, method, release), 1, "{method}");
            let requests = recorded.browser.requests();
            let released = requests
                .iter()
                .find(|request| request.method == method && request.params["type"] == release)
                .unwrap();
            if release == "mouseReleased" {
                // Not a release of the left button, which the page would take for a click
                // after the dialog was answered.
                assert_eq!(released.params["button"], "right");
                assert_eq!(released.params["buttons"], 0);
            } else {
                assert_eq!(released.params["key"], "Enter");
            }
        }
    }

    /// A marker of a map (`qa/fixtures/site/real/map.html`): the element that takes the click has no
    /// size, and what it shows is placed outside it. The click goes to the first thing inside
    /// it that has a box; a marker that shows nothing still has no area to click.
    #[tokio::test]
    async fn an_element_of_no_size_is_clicked_at_what_it_shows() {
        let recorded = Recorded::open("real-map").await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (marker, wrapper) = recorded.ref_in(&outline, "hint=\"플레이스\"");
        let (empty, _) = recorded.ref_in(&outline, "hint=\"노들섬 라이브하우스\"");
        let shown = wrapper + 1;
        recorded.play(move |helper, on, _| match helper {
            "state" => json!({
                "tag": "div", "type": "", "shown": true, "disabled": false, "readonly": false,
                "secret": false, "takes": "", "checked": null, "select": false, "text": "",
                "form": null,
            }),
            "part" if on == wrapper => json!(shown),
            "part" => Value::Null,
            "reaches" => json!({"ok": true}),
            _ => json!(true),
        });
        let browser = &recorded.browser;
        browser.respond("DOM.getContentQuads", move |request: &Request| {
            let quads = if request.params["backendNodeId"] == shown {
                json!([[400, 200, 428, 200, 428, 228, 400, 228]])
            } else {
                json!([])
            };
            (Vec::new(), Answer::Result(json!({"quads": quads})))
        });
        let frame = recorded.frame().to_owned();
        browser.respond("DOM.getNodeForLocation", move |_: &Request| {
            let hit = json!({"backendNodeId": shown, "frameId": frame, "nodeId": 0});
            (Vec::new(), Answer::Result(hit))
        });

        let click = |target: nb_api::Ref| json!({"steps": [{"do": "click", "ref": target.to_string()}], "observe": "none"});
        let response = recorded.act(click(marker), &Cancel::new()).await;
        assert!(response.ok, "{}", response.text);
        let requests = recorded.browser.requests();
        let pressed = requests
            .iter()
            .find(|request| {
                request.method == "Input.dispatchMouseEvent"
                    && request.params["type"] == "mousePressed"
            })
            .unwrap();
        assert_eq!(pressed.params["x"], 414.0);
        assert_eq!(pressed.params["y"], 214.0);
        // The wrapper is brought into view, then what it shows.
        let revealed: Vec<&Value> = requests
            .iter()
            .filter(|request| {
                request.method == "Runtime.callFunctionOn"
                    && request.params["functionDeclaration"]
                        .as_str()
                        .is_some_and(|declared| declared.contains("__budeulBrowser.reveal."))
            })
            .map(|request| &request.params["objectId"])
            .collect();
        let (wrapper, shown) = (format!("node:{wrapper}"), format!("node:{shown}"));
        assert_eq!(revealed, [&json!(wrapper), &json!(shown)]);
        assert_eq!(recorded.sent("DOM.scrollIntoViewIfNeeded"), 0);

        let response = recorded.act(click(empty), &Cancel::new()).await;
        let error = response.error.unwrap();
        assert_eq!(error.code, ErrorCode::NotVisible, "{}", response.text);
        assert!(
            error.message.contains("has no area to click"),
            "{}",
            error.message
        );
    }

    /// The picture of the screen as an `act` begins is of the page before the first step: the
    /// step waits until the browser has made it. A browser that gives none does not hold the
    /// call for long, and the call then has no picture from before.
    #[tokio::test(start_paused = true)]
    async fn the_picture_before_an_act_is_there_before_its_first_step() {
        let pictured = || Options {
            pictures: Some(crate::Pictures { quality: 50 }),
            ..Options::default()
        };
        let play = |recorded: &Recorded| {
            recorded.play(|helper, _, _| match helper {
                "state" => field(),
                "focusToFill" => json!({"how": "text", "focused": true, "empty": true}),
                _ => json!(true),
            });
        };
        let fill = |outline: &str, recorded: &Recorded| {
            let (target, _) = recorded.ref_in(outline, "textbox \"이름\"");
            serde_json::from_value::<nb_api::tools::ActArgs>(json!({
                "steps": [{"do": "fill", "ref": target.to_string(), "text": "홍길동"}],
                "observe": "none",
            }))
            .unwrap()
        };

        let recorded = Recorded::open_with("form-post", pictured()).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        play(&recorded);
        recorded
            .browser
            .respond("Page.captureScreenshot", |request: &Request| {
                assert_eq!(request.params["format"], "jpeg");
                (Vec::new(), Answer::Result(json!({"data": "/9j/"})))
            });
        let began = tokio::time::Instant::now();
        let (response, traced) = recorded
            .driver
            .act(
                &crate::testkit::call_id(),
                &fill(&outline, &recorded),
                &Cancel::new(),
            )
            .await;
        assert!(response.ok, "{}", response.text);
        let with_a_picture = began.elapsed();
        // The picture afterwards is asked for as the call ends and holds nothing up.
        crate::testkit::settle().await;
        let requests = recorded.browser.requests();
        let at = |method: &str| requests.iter().position(|request| request.method == method);
        let shots = requests
            .iter()
            .filter(|request| request.method == "Page.captureScreenshot");
        assert_eq!(shots.count(), 2);
        assert!(at("Page.captureScreenshot") < at("Input.insertText"));
        assert_eq!(
            traced.before.unwrap().jpeg_base64().await.as_deref(),
            Some("/9j/")
        );
        assert_eq!(
            traced.after.unwrap().jpeg_base64().await.as_deref(),
            Some("/9j/")
        );

        // A browser that gives no picture: the first step waits for it, not for long, and
        // the call has no picture from before.
        let recorded = Recorded::open_with("form-post", pictured()).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        play(&recorded);
        recorded
            .browser
            .respond("Page.captureScreenshot", |_: &Request| {
                (Vec::new(), Answer::Silent)
            });
        let began = tokio::time::Instant::now();
        let (response, traced) = recorded
            .driver
            .act(
                &crate::testkit::call_id(),
                &fill(&outline, &recorded),
                &Cancel::new(),
            )
            .await;
        assert!(response.ok, "{}", response.text);
        assert!(traced.before.is_none());
        assert_eq!(traced.before_skipped, Some(PictureSkipped::NotTaken));
        assert_eq!(
            began.elapsed(),
            with_a_picture + crate::picture::BEFORE_WAIT
        );
    }

    fn with_pictures() -> Options {
        Options {
            pictures: Some(crate::Pictures { quality: 50 }),
            ..Options::default()
        }
    }

    /// A browser that numbers its pictures, so a test can tell one from the next.
    fn numbers_its_pictures(recorded: &Recorded) {
        let mut taken = 0;
        recorded
            .browser
            .respond("Page.captureScreenshot", move |_: &Request| {
                taken += 1;
                (
                    Vec::new(),
                    Answer::Result(json!({"data": format!("shot{taken}")})),
                )
            });
    }

    async fn waits_a_moment(recorded: &Recorded) -> crate::Traced {
        let arguments = serde_json::from_value::<nb_api::tools::ActArgs>(
            json!({"steps": [{"do": "wait", "ms": 1}], "observe": "none"}),
        )
        .unwrap();
        let (response, traced) = recorded
            .driver
            .act(&crate::testkit::call_id(), &arguments, &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        // Its one step is all the time it took: no picture was waited for.
        assert_eq!(response.data.unwrap().elapsed_ms, 1);
        settle().await;
        traced
    }

    async fn base64(picture: Option<crate::Picture>) -> Option<String> {
        let picture = picture?.jpeg_base64().await?;
        Some(picture.to_string())
    }

    /// An `act` that finds the screen as the `act` before left it takes no picture of its
    /// own and waits for none: that call's picture afterwards is this call's picture
    /// before. A page that changed in between is pictured again.
    #[tokio::test(start_paused = true)]
    async fn the_picture_an_act_left_is_the_next_act_s_picture_before() {
        let recorded = Recorded::open_with("form-post", with_pictures()).await;
        numbers_its_pictures(&recorded);
        let first = waits_a_moment(&recorded).await;
        assert_eq!(base64(first.before).await.as_deref(), Some("shot1"));
        assert_eq!(base64(first.after).await.as_deref(), Some("shot2"));
        let second = waits_a_moment(&recorded).await;
        assert_eq!(base64(second.before).await.as_deref(), Some("shot2"));
        assert_eq!(base64(second.after).await.as_deref(), Some("shot3"));
        assert_eq!(recorded.sent("Page.captureScreenshot"), 3);
        // The page changed by itself since: the screen is not what the call before left.
        let report =
            json!({"name": crate::model::BINDING, "payload": "1", "executionContextId": 1});
        recorded
            .browser
            .emit(Some("page"), "Runtime.bindingCalled", report);
        settle().await;
        let third = waits_a_moment(&recorded).await;
        assert_eq!(base64(third.before).await.as_deref(), Some("shot4"));
        assert_eq!(base64(third.after).await.as_deref(), Some("shot5"));
    }

    /// After a person typed into the browser no picture of a tab is kept until the tab has
    /// loaded a new page, and the trace says why. A page the browser shows again (a reload)
    /// comes with what its fields held, and does not count. A page on the daemon's strict
    /// list is never pictured.
    #[tokio::test(start_paused = true)]
    async fn no_picture_is_kept_of_what_a_person_may_have_typed() {
        let policy = Arc::new(Watching::default());
        let dyn_policy: Arc<dyn Policy> = Arc::clone(&policy) as Arc<dyn Policy>;
        let recorded = Recorded::open_under("form-post", with_pictures(), dyn_policy).await;
        numbers_its_pictures(&recorded);
        let traced = waits_a_moment(&recorded).await;
        assert!(traced.before.is_some() && traced.after.is_some());
        let taken = recorded.sent("Page.captureScreenshot");

        policy.person_was_here();
        for _ in 0..2 {
            let traced = waits_a_moment(&recorded).await;
            assert!(traced.before.is_none() && traced.after.is_none());
            assert_eq!(traced.before_skipped, Some(PictureSkipped::AfterPerson));
            assert_eq!(traced.after_skipped, Some(PictureSkipped::AfterPerson));
        }
        assert_eq!(recorded.sent("Page.captureScreenshot"), taken);

        let frame = recorded.frame().to_owned();
        let arrives = |kind: &str, loader: &str, url: &str| {
            let started =
                json!({"frameId": frame, "url": url, "loaderId": loader, "navigationType": kind});
            recorded
                .browser
                .emit(Some("page"), "Page.frameStartedNavigating", started);
            let navigated = json!({"frame": {"id": frame, "loaderId": loader, "url": url}, "type": "Navigation"});
            recorded
                .browser
                .emit(Some("page"), "Page.frameNavigated", navigated);
            let loaded = json!({"frameId": frame, "loaderId": loader, "name": "load"});
            recorded
                .browser
                .emit(Some("page"), "Page.lifecycleEvent", loaded);
        };
        // The same page again: its fields hold what they held.
        arrives(
            "reload",
            "L2",
            "http://127.0.0.1:18080/forms/form-post.html",
        );
        settle().await;
        let traced = waits_a_moment(&recorded).await;
        assert_eq!(traced.before_skipped, Some(PictureSkipped::AfterPerson));
        assert_eq!(recorded.sent("Page.captureScreenshot"), taken);
        // A new page.
        arrives(
            "differentDocument",
            "L3",
            "http://127.0.0.1:18080/index.html",
        );
        settle().await;
        let traced = waits_a_moment(&recorded).await;
        assert!(traced.before.is_some() && traced.after.is_some());
        assert_eq!(traced.before_skipped, None);

        // A page of the strict list.
        *policy.strict.lock().unwrap() = Some("pay.example".to_owned());
        arrives("differentDocument", "L4", "https://pay.example/window");
        settle().await;
        let taken = recorded.sent("Page.captureScreenshot");
        let traced = waits_a_moment(&recorded).await;
        assert!(traced.before.is_none() && traced.after.is_none());
        assert_eq!(traced.before_skipped, Some(PictureSkipped::StrictOrigin));
        assert_eq!(traced.after_skipped, Some(PictureSkipped::StrictOrigin));
        assert_eq!(recorded.sent("Page.captureScreenshot"), taken);
    }

    /// A person who has the browser as an `act` ends is not pictured, and the trace says so.
    #[tokio::test(start_paused = true)]
    async fn no_picture_is_taken_while_a_person_has_the_browser() {
        let policy = Arc::new(Watching::default());
        let dyn_policy: Arc<dyn Policy> = Arc::clone(&policy) as Arc<dyn Policy>;
        let recorded = Recorded::open_under("form-post", with_pictures(), dyn_policy).await;
        numbers_its_pictures(&recorded);
        let arguments = serde_json::from_value::<nb_api::tools::ActArgs>(
            json!({"steps": [{"do": "wait", "ms": 10}], "observe": "none"}),
        )
        .unwrap();
        let cancel = Cancel::new();
        let call = crate::testkit::call_id();
        let act = recorded.driver.act(&call, &arguments, &cancel);
        let ((response, traced), ()) = tokio::join!(act, async {
            sleep(Duration::from_millis(5)).await;
            policy.take();
        });
        assert_eq!(response.error.unwrap().code, ErrorCode::HumanInControl);
        assert!(traced.before.is_some());
        assert!(traced.after.is_none());
        assert_eq!(traced.after_skipped, Some(PictureSkipped::PersonHasBrowser));
        assert_eq!(recorded.sent("Page.captureScreenshot"), 1);
    }

    /// What `until` waits for is looked for in a tab the call's page opened too, and the
    /// result says where it was found: on a map site (Kakao Map) a click opens a tab, and
    /// the text `until` waits for stands in the new one.
    #[tokio::test(start_paused = true)]
    async fn until_also_looks_in_the_tab_the_call_opened() {
        for (wanted, found) in [
            ("https://place.example/*", true),
            ("https://no.example/*", false),
        ] {
            let (recorded, outline) = form().await;
            let (target, _) = recorded.ref_in(&outline, "button \"제출\"");
            recorded.play(move |helper, _, _| match helper {
                "state" => json!({"tag": "button", "type": "button", "shown": true, "takes": "", "text": "제출"}),
                _ => json!(true),
            });
            let mut popup = recorded.page["page"].clone();
            popup["openerId"] = popup["targetId"].clone();
            popup["targetId"] = json!("POPUP");
            popup["url"] = json!("https://place.example/8830150");
            recorded
                .browser
                .respond("Input.dispatchMouseEvent", move |request: &Request| {
                    let opened = FakeEvent::new(
                        None,
                        "Target.attachedToTarget",
                        json!({"sessionId": "popup", "targetInfo": popup, "waitingForDebugger": true}),
                    );
                    let events = if request.params["type"] == "mouseReleased" {
                        vec![opened]
                    } else {
                        Vec::new()
                    };
                    (events, Answer::Result(json!({})))
                });
            let arguments = json!({
                "steps": [{"do": "click", "ref": target.to_string()}],
                "until": {"url": wanted},
                "observe": "none",
            });
            let response = recorded.act(arguments, &Cancel::new()).await;
            let until = response.data.as_ref().unwrap().until.clone().unwrap();
            if found {
                assert!(response.ok, "{}", response.text);
                assert_eq!(until.tab.map(|tab| tab.to_string()).as_deref(), Some("t2"));
                assert_eq!(until.waited_ms, 0);
                assert!(
                    response
                        .text
                        .contains("\n[until] ok after 0 ms in tab t2, which opened "),
                    "{}",
                    response.text
                );
            } else {
                let error = until.error.unwrap();
                assert_eq!(error.code, ErrorCode::Timeout);
                assert!(
                    error
                        .message
                        .ends_with("; tab t2, which opened during the call, was looked at too"),
                    "{}",
                    error.message
                );
            }
        }
    }

    /// When the page closes the batch's tab, the steps left are not run, and never on
    /// another tab.
    #[tokio::test(start_paused = true)]
    async fn the_steps_left_are_not_run_when_the_page_closes_their_tab() {
        let (recorded, outline) = form().await;
        let (target, _) = recorded.ref_in(&outline, "button \"제출\"");
        recorded
            .browser
            .respond("Input.dispatchMouseEvent", |request: &Request| {
                let closed = FakeEvent::new(
                    None,
                    "Target.detachedFromTarget",
                    json!({"sessionId": "page"}),
                );
                let events = if request.params["type"] == "mouseReleased" {
                    vec![closed]
                } else {
                    Vec::new()
                };
                (events, Answer::Result(json!({})))
            });
        let steps = json!([
            {"do": "click", "ref": target.to_string()},
            {"do": "press", "key": "Enter"},
            {"do": "type", "text": "주문 확인"},
        ]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        let error = response.error.as_ref().unwrap();
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(
            error.message,
            "tab t1 closed during the call, and the steps left were for its page"
        );
        assert!(
            response
                .text
                .starts_with("[act] 1 of 3 steps ok · steps 2-3 not run · "),
            "{}",
            response.text
        );
        assert!(response.text.contains("[stopped] not_found: tab t1 closed"));
        assert!(response.text.contains("[events] tab t1 closed"));
        assert_eq!(recorded.typed(), Vec::<String>::new());
    }

    /// A `tab focus` step waits for a tab that only just opened until it is set up, like
    /// the tab a call names, and brings nothing to the front before that.
    #[tokio::test(start_paused = true)]
    async fn a_tab_is_not_brought_to_the_front_before_it_is_set_up() {
        let options = Options {
            step_timeout: Duration::from_secs(20),
            ..Options::default()
        };
        let recorded = Recorded::open_with("form-post", options).await;
        // The browser never answers the frame tree of the second tab: its set-up is over
        // only when that command gives up, 30 s later.
        let recording = Arc::clone(&recorded.page);
        recorded
            .browser
            .respond("Page.getFrameTree", move |request: &Request| {
                let answer = if request.session_id.as_deref() == Some("second") {
                    Answer::Silent
                } else {
                    let tree = &recording["sessions"]["page"]["frameTree"];
                    Answer::Result(json!({"frameTree": tree}))
                };
                (Vec::new(), answer)
            });
        let mut target = recorded.page["page"].clone();
        target["targetId"] = json!("SECOND");
        target["url"] = json!("about:blank");
        recorded.browser.emit(
            None,
            "Target.attachedToTarget",
            json!({"sessionId": "second", "targetInfo": target, "waitingForDebugger": false}),
        );
        crate::testkit::settle().await;
        let brought = |recorded: &Recorded| {
            let requests = recorded.browser.requests();
            let to_front = requests.iter().filter(|request| {
                request.method == "Page.bringToFront"
                    && request.session_id.as_deref() == Some("second")
            });
            to_front.count()
        };

        let focus = json!({"steps": [{"do": "tab", "op": "focus", "id": "t2"}], "observe": "none"});
        let began = Instant::now();
        let response = recorded.act(focus.clone(), &Cancel::new()).await;
        let error = response.error.as_ref().unwrap();
        assert_eq!(error.code, ErrorCode::Timeout, "{}", response.text);
        assert_eq!(error.message, "tab t2 did not become ready within 10 s");
        assert_eq!(began.elapsed(), Duration::from_secs(10));
        assert_eq!(brought(&recorded), 0);

        // Set up at last: the same step goes through.
        sleep(Duration::from_secs(21)).await;
        let response = recorded.act(focus, &Cancel::new()).await;
        assert!(response.ok, "{}", response.text);
        assert_eq!(brought(&recorded), 1);
    }

    /// A `wait` as long as a step may take is over in time, and a wait the call's limit
    /// cuts says that limit.
    #[tokio::test(start_paused = true)]
    async fn a_wait_as_long_as_a_step_may_take_passes() {
        let options = Options {
            step_timeout: Duration::from_millis(300),
            batch_timeout: Duration::from_millis(500),
            ..Options::default()
        };
        let recorded = Recorded::open_with("form-post", options).await;
        let waits = json!({"steps": [{"do": "wait", "ms": 300}, {"do": "wait", "ms": 300}], "observe": "none"});
        let arguments: nb_api::tools::ActArgs = serde_json::from_value(waits).unwrap();
        assert!(recorded.driver.validate(&arguments).is_ok());
        let call = crate::testkit::call_id();
        let (response, _) = recorded.driver.act(&call, &arguments, &Cancel::new()).await;
        assert_eq!(
            response.text,
            "[act] stopped at step 2 of 2 · 500 ms\n\
             1 wait 300 ms ok\n\
             2 wait 300 ms failed: timeout: the call reached its limit of 0 s during this wait. \
             It did not happen in time; decide the next step from the page in this result, or \
             take a snapshot if it has none.\n"
        );
    }

    /// A condition is not looked at while the tab is on its way to the page the step asked
    /// for, and an `until` that holds on a page that never arrived has not held.
    #[tokio::test(start_paused = true)]
    async fn until_waits_for_the_page_the_step_asked_for() {
        let (recorded, _) = form().await;
        let frame = recorded.frame().to_owned();
        let asked = "http://127.0.0.1:18080/echo?q=1";
        let mut first = true;
        recorded
            .browser
            .respond("Input.dispatchKeyEvent", move |_: &Request| {
                let started = json!({"frameId": frame, "url": asked, "loaderId": "L2", "navigationType": "differentDocument"});
                let events = if std::mem::take(&mut first) {
                    vec![FakeEvent::new(
                        Some("page"),
                        "Page.frameStartedNavigating",
                        started,
                    )]
                } else {
                    Vec::new()
                };
                (events, Answer::Result(json!({})))
            });
        // The address the tab is still on matches, and the text is on that page.
        for until in [
            json!({"url": "*forms/form-post.html"}),
            json!({"text": "문의"}),
        ] {
            let arguments = json!({
                "steps": [{"do": "press", "key": "Enter"}],
                "until": until,
                "observe": "none",
            });
            let response = recorded.act(arguments, &Cancel::new()).await;
            let error = response.error.unwrap();
            assert_eq!(error.code, ErrorCode::Timeout, "{}", response.text);
            assert!(
                error
                    .message
                    .starts_with(&format!("tab t1 got no answer from {asked} within 10 s")),
                "{}",
                error.message
            );
            assert!(
                response.text.contains("[until] failed: timeout"),
                "{}",
                response.text
            );
            // Not read while it could not be: no capture was asked for.
            assert_eq!(recorded.sent("DOMSnapshot.captureSnapshot"), 1);
        }
    }

    /// A wait for a text reads a page that keeps changing at most ten times a second.
    #[tokio::test(start_paused = true)]
    async fn a_text_wait_reads_a_busy_page_at_most_every_tenth_of_a_second() {
        let options = Options {
            step_timeout: Duration::from_secs(1),
            ..Options::default()
        };
        let recorded = Recorded::open_with("form-post", options).await;
        let arguments =
            json!({"steps": [{"do": "wait", "text": "주문이 완료되었습니다"}], "observe": "none"});
        let page = async {
            for _ in 0..100 {
                sleep(Duration::from_millis(10)).await;
                recorded.browser.emit(
                    Some("page"),
                    "Runtime.bindingCalled",
                    json!({"name": crate::model::BINDING, "payload": "1,0", "executionContextId": 1}),
                );
            }
        };
        let began = Instant::now();
        let cancel = Cancel::new();
        let (response, ()) = tokio::join!(recorded.act(arguments, &cancel), page);
        assert_eq!(response.error.unwrap().code, ErrorCode::Timeout);
        assert_eq!(began.elapsed(), Duration::from_secs(1));
        let reads = recorded.sent("DOMSnapshot.captureSnapshot");
        assert!((9..=11).contains(&reads), "{reads} reads");
    }

    /// What was entered into a field is not text the page shows; what the page put into a
    /// field nobody can change is.
    #[tokio::test(start_paused = true)]
    async fn a_text_wait_is_not_over_because_of_what_a_field_holds() {
        let options = Options {
            step_timeout: Duration::from_millis(400),
            ..Options::default()
        };
        let recorded = Recorded::open_with("secrets", options.clone()).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(outline.contains("textbox \"아이디\" [ref=e6] value=\"budeul_user\""));
        let arguments =
            json!({"steps": [{"do": "wait", "text": "budeul_user"}], "observe": "none"});
        let response = recorded.act(arguments, &Cancel::new()).await;
        assert_eq!(response.error.unwrap().code, ErrorCode::Timeout);

        let recorded = Recorded::open_with("states", options).await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        assert!(outline.contains("readonly value=\"M-2026-0042\""));
        let arguments =
            json!({"steps": [{"do": "wait", "text": "M-2026-0042"}], "observe": "none"});
        let response = recorded.act(arguments, &Cancel::new()).await;
        assert!(response.ok, "{}", response.text);
    }

    /// The barrier asks the tab's session, and the session of the frame that got the input
    /// when that is another; a frame elsewhere in the page that does not answer holds
    /// nothing.
    #[tokio::test(start_paused = true)]
    async fn the_barrier_does_not_ask_frames_the_step_did_not_touch() {
        let recorded = Recorded::open("frame-nested").await;
        recorded.snapshot(json!({})).await;
        recorded.play(|helper, _, _| match helper {
            "focus" => Value::Null,
            _ => json!(true),
        });
        recorded
            .browser
            .respond("Runtime.releaseObjectGroup", |request: &Request| {
                if request.session_id.as_deref() == Some("page") {
                    (Vec::new(), Answer::Result(json!({})))
                } else {
                    (Vec::new(), Answer::Silent)
                }
            });
        let began = Instant::now();
        let steps = json!([{"do": "press", "key": "Escape"}, {"do": "press", "key": "Escape"}]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        // 50 ms for the second look after the first press, 300 ms of quiet after the last.
        assert_eq!(began.elapsed(), Duration::from_millis(350));
        let asked: Vec<Option<String>> = recorded
            .browser
            .requests()
            .into_iter()
            .filter(|request| request.method == "Runtime.releaseObjectGroup")
            .map(|request| request.session_id)
            .collect();
        assert_eq!(asked, vec![Some("page".to_owned()); 3]);
    }

    /// A step that never began is listed as not run, and a cancelled call does not sit out
    /// a barrier that gets no answer.
    #[tokio::test(start_paused = true)]
    async fn a_step_that_never_began_is_not_run() {
        let (recorded, _) = form().await;
        recorded
            .browser
            .answer("Runtime.releaseObjectGroup", Answer::Silent);
        let cancel = Cancel::new();
        let caller = async {
            sleep(Duration::from_secs(1)).await;
            assert!(cancel.cancel());
        };
        let steps = json!([{"do": "press", "key": "Escape"}, {"do": "press", "key": "Escape"}]);
        let arguments = json!({"steps": steps, "observe": "none"});
        let (response, ()) = tokio::join!(recorded.act(arguments, &cancel), caller);
        assert_eq!(
            response.text,
            "[act] 1 of 2 steps ok · step 2 not run · 1,000 ms\n\
             1 press Escape ok\n\
             [stopped] cancelled: stopped on request. The call was cancelled; do not run its \
             steps again unless you are asked to.\n"
        );
        assert_eq!(sent(&recorded, "Input.dispatchKeyEvent", "rawKeyDown"), 1);
    }

    /// Once every step ran, a cancel stops nothing and the call does not say it was
    /// cancelled. And a call the stopping service ends says so.
    #[tokio::test(start_paused = true)]
    async fn a_cancel_is_too_late_once_every_step_ran_and_a_shutdown_says_what_it_is() {
        let (recorded, _) = form().await;
        let arguments = json!({"steps": [{"do": "wait", "ms": 10}], "observe": "none"});
        let cancel = Cancel::new();
        let response = recorded.act(arguments.clone(), &cancel).await;
        assert!(response.ok, "{}", response.text);
        assert!(
            !cancel.cancel(),
            "the caller is told that nothing was stopped"
        );
        assert!(!cancel.is_cancelled());

        let cancel = Cancel::new();
        let caller = async {
            sleep(Duration::from_millis(5)).await;
            cancel.cancel_for_shutdown();
        };
        let (response, ()) = tokio::join!(recorded.act(arguments, &cancel), caller);
        let error = response.error.unwrap();
        assert_eq!(error.code, ErrorCode::Cancelled);
        assert_eq!(error.message, "the browser service is stopping");
    }

    /// The pace between steps (design §5.6) on the steps themselves: in the middle of a
    /// batch a step that writes goes on after the barrier, and a step that can start
    /// anything looks once more 50 ms later; only the last step waits for the full quiet.
    #[tokio::test(start_paused = true)]
    async fn steps_in_the_middle_of_a_batch_do_not_wait_for_quiet() {
        let (recorded, outline) = form().await;
        let (name, _) = recorded.ref_in(&outline, "textbox \"이름\"");
        let fill = json!({"do": "fill", "ref": name.to_string(), "text": "홍길동"});
        let began = Instant::now();
        let steps = json!([fill, fill, fill, fill, fill, fill, fill, fill]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        assert_eq!(began.elapsed(), Duration::from_millis(300));
        let first = format!("\n1 fill {name} ok -> settled after 0 ms\n");
        let last = format!("\n8 fill {name} ok -> settled after 300 ms\n");
        assert!(response.text.contains(&first), "{}", response.text);
        assert!(response.text.contains(&last), "{}", response.text);

        let began = Instant::now();
        let steps = json!([{"do": "press", "key": "Tab"}, {"do": "type", "text": "a\n"}, fill]);
        let response = recorded
            .act(json!({"steps": steps, "observe": "none"}), &Cancel::new())
            .await;
        assert!(response.ok, "{}", response.text);
        // 50 ms after the key, 50 ms after the text with its Enter, 300 ms at the end.
        assert_eq!(began.elapsed(), Duration::from_millis(400));
    }
}
