//! What the steps of an `act` that has not been made would be aimed at, for the approval
//! guard to judge beforehand. The page is only read.

use nb_api::tools::{ActArgs, Step, TabOp};
use nb_api::{ApiError, CallId, ToolName};
use tokio::time::Instant;

use crate::act::Run;
use crate::keys;
use crate::policy::StepSite;
use crate::snapshot::tab_gone;
use crate::{Cancel, Inner, cdp_error};

/// One step of a planned `act`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    /// What the guard would be told of the step if it ran now. For a step that is not
    /// [`Judged::Ask`] it holds the page as it is and no target.
    pub site: StepSite,
    pub judged: Judged,
}

/// Whether the guard can be asked about a planned step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Judged {
    /// The guard would be asked exactly this.
    Ask,
    /// The guard is never asked about a step of this kind: it changes nothing.
    Free,
    /// What the step will be aimed at cannot be said before the call runs, and why.
    Unknown(String),
}

/// Whether the page may be another one once `step` ran: what a later step is aimed at is
/// then not on the page yet. Filling a field, choosing an option and ticking a box are taken
/// to leave the page as it is; the call itself asks the guard again at each step, with the
/// page as it is then.
fn changes_page(step: &Step) -> bool {
    match step {
        Step::Fill { .. }
        | Step::Select { .. }
        | Step::Check { .. }
        | Step::Hover { .. }
        | Step::Scroll { .. }
        | Step::Wait { .. } => false,
        Step::Type { text } => has_enter(text),
        _ => true,
    }
}

/// Whether `step` changes what a form holds. What a later step sends is then not on the page
/// yet, and a person asked now would approve other values than the ones that are sent.
fn changes_values(step: &Step) -> bool {
    matches!(
        step,
        Step::Fill { .. } | Step::Select { .. } | Step::Check { .. } | Step::Type { .. }
    )
}

/// Whether the guard judges `step` by what the page says and holds (the words on a button,
/// the values a form sends) and not by where the page is alone.
fn judged_by_words(step: &Step) -> bool {
    match step {
        Step::Click { .. }
        | Step::Check { .. }
        | Step::Select { .. }
        | Step::Press { .. }
        | Step::Dialog { .. } => true,
        Step::Type { text } => has_enter(text),
        _ => false,
    }
}

/// Whether the focus may be somewhere else once `step` ran.
fn moves_focus(step: &Step) -> bool {
    !matches!(
        step,
        Step::Hover { .. } | Step::Scroll { .. } | Step::Wait { .. }
    )
}

fn has_enter(text: &str) -> bool {
    keys::pieces(text)
        .iter()
        .any(|piece| matches!(piece, keys::Piece::Key(_, key) if key.key == "Enter"))
}

impl Inner {
    pub(crate) async fn preflight(
        &self,
        call: &CallId,
        args: &ActArgs,
        cancel: &Cancel,
    ) -> Result<Vec<Planned>, ApiError> {
        let _turn = self.enter(ToolName::Act, cancel).await?;
        // Refs from before a person had the browser are dead for this call too, but saying
        // so is for the agent's next result.
        self.keep_for_the_agent(cancel);
        let (cdp, tab) = {
            let state = self.lock();
            let cdp = state.cdp.clone();
            let cdp = cdp.ok_or_else(|| cdp_error(nb_cdp::CdpError::Closed))?;
            let tab = match args.tab {
                Some(_) => Some(state.pick_tab(args.tab)?),
                None => state.pick_tab(None).ok(),
            };
            (cdp, tab)
        };
        if let Some(tab) = tab {
            self.ready_tab(Some(tab), cancel).await?;
        }
        let started = Instant::now();
        let mut run = Run::new(self, cdp, call, cancel, tab, started, None);
        run.deadline = started + self.options.step_timeout;
        let mut planned = Vec::with_capacity(args.steps.len());
        // The first step after which the page may be another, and the first after which the
        // focus may be somewhere else.
        let mut page_after: Option<usize> = None;
        let mut focus_after: Option<usize> = None;
        // The first step that changes what a form holds.
        let mut values_after: Option<usize> = None;
        for (index, step) in args.steps.iter().enumerate() {
            let number = index + 1;
            let typed = matches!(step, Step::Press { .. } | Step::Type { .. });
            let (site, judged) = if never_asked(step) {
                (run.site(tab, number, step, None), Judged::Free)
            } else if let Some(first) = page_after {
                let why = format!("step {first} comes first and may change the page");
                (run.site(tab, number, step, None), Judged::Unknown(why))
            } else if let Some(first) = focus_after.filter(|_| typed) {
                let why = format!("step {first} comes first and may move the focus");
                (run.site(tab, number, step, None), Judged::Unknown(why))
            } else if let Some(first) = values_after.filter(|_| judged_by_words(step)) {
                // An approval covers what is sent, and that is not on the page before the
                // steps that put it there have run.
                let why = format!(
                    "step {first} comes first and changes what the page holds; if this step \
                     needs approval, it is asked when the act reaches it"
                );
                (run.site(tab, number, step, None), Judged::Unknown(why))
            } else {
                // A step `act` would refuse on a bot check is refused here the same way.
                if let Some(tab) = tab.filter(|_| crate::steps::puts_into_page(step)) {
                    run.no_bot_check(tab).await?;
                }
                run.planned(tab, number, step).await
            };
            if changes_page(step) && page_after.is_none() {
                page_after = Some(number);
            }
            if moves_focus(step) && focus_after.is_none() {
                focus_after = Some(number);
            }
            if changes_values(step) && values_after.is_none() {
                values_after = Some(number);
            }
            planned.push(Planned { site, judged });
        }
        // What was read is of a time in which the agent had the browser, or it is not told.
        // Saying that a person was there is for the agent's next result.
        if let Some(came) = self.person_since(ToolName::Act, cancel) {
            self.keep_for_the_agent(cancel);
            return Err(came);
        }
        Ok(planned)
    }
}

/// The steps [`crate::Policy::before_step`] is not asked about.
fn never_asked(step: &Step) -> bool {
    match step {
        Step::Hover { target } => matches!(target, nb_api::tools::ElementTarget::Reference { .. }),
        Step::Scroll { .. } | Step::Wait { .. } => true,
        Step::Tab { op, .. } => *op != TabOp::New,
        _ => false,
    }
}

impl Run<'_> {
    /// The site of a step that would act on the page as it is now.
    async fn planned(
        &mut self,
        tab: Option<nb_api::TabId>,
        number: usize,
        step: &Step,
    ) -> (StepSite, Judged) {
        let unknown =
            |run: &Self, why: String| (run.site(tab, number, step, None), Judged::Unknown(why));
        let target = match step {
            Step::Upload { target, .. }
            | Step::Click { target }
            | Step::Fill { target, .. }
            | Step::Select { target, .. }
            | Step::Hover { target }
            | Step::Check { target, .. } => Some(target),
            _ => None,
        };
        let page = |run: &Self| match tab {
            Some(tab) if run.inner.lock().tabs.contains_key(&tab) => Ok(tab),
            Some(tab) => Err(tab_gone(tab).message),
            None => Err("no tab is open".to_owned()),
        };
        match (step, target) {
            (Step::Pointer { .. }, _) => unknown(
                self,
                "the pointer target must be verified at execution".into(),
            ),
            (_, Some(target)) => {
                let tab = match page(self) {
                    Ok(tab) => tab,
                    Err(why) => return unknown(self, why),
                };
                let target = match self.action_ref(tab, target).await {
                    Ok(reference) => reference,
                    Err(error) => return unknown(self, error.to_string()),
                };
                if matches!(step, Step::Hover { .. }) {
                    return (self.site(Some(tab), number, step, None), Judged::Free);
                }
                let option = match step {
                    Step::Select { option, .. } => Some(option.as_str()),
                    _ => None,
                };
                let judged = !matches!(step, Step::Fill { .. });
                match self.shaped(tab, target, judged, option).await {
                    // A box that is as asked already is not clicked, and nobody is asked.
                    Ok((_, shape, _)) if matches!(step, Step::Check { checked, .. } if shape.checked == Some(*checked)) => {
                        (self.site(Some(tab), number, step, None), Judged::Free)
                    }
                    Ok((element, shape, _)) => {
                        let aim = element.aim(&shape);
                        (self.site(Some(tab), number, step, Some(aim)), Judged::Ask)
                    }
                    Err(ended) => unknown(self, ended.error.message),
                }
            }
            (Step::Press { .. } | Step::Type { .. }, None) => {
                let tab = match page(self) {
                    Ok(tab) => tab,
                    Err(why) => return unknown(self, why),
                };
                // The Enter inside the text of a `type` is what the guard is asked about.
                let enter = Step::Press {
                    key: "Enter".to_owned(),
                };
                let asked = match step {
                    Step::Type { text } if has_enter(text) => &enter,
                    _ => step,
                };
                match self.focused(tab, false, true).await {
                    Ok(focus) => {
                        let aim = focus.as_ref().map(crate::element::Focus::aim);
                        (self.site(Some(tab), number, asked, aim), Judged::Ask)
                    }
                    Err(ended) => unknown(self, ended.error.message),
                }
            }
            (Step::Dialog { .. }, None) => {
                let open = tab.is_some_and(|tab| {
                    let state = self.inner.lock();
                    state.tabs.get(&tab).is_some_and(|tab| tab.dialog.is_some())
                });
                if open {
                    (self.site(tab, number, step, None), Judged::Ask)
                } else {
                    unknown(self, "no dialog is open now".to_owned())
                }
            }
            // `goto`, `back`, `forward`, `reload`, `tab new`: asked about with the page alone.
            _ => (self.site(tab, number, step, None), Judged::Ask),
        }
    }
}
