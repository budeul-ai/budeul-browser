//! Overlap the cost of a large accessibility tree with the normal navigation
//! wait. This is a private candidate for one call, never a ready observation.

use nb_api::TabId;
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::Captured;
use crate::capture::{self, Capture, Plan};
use crate::model::{REPORT_HOLD, Stamp, State};
use crate::settle::{Begun, End, Settled};
use crate::wait::Check;
use crate::{Cancel, Inner};

pub(crate) struct Prepared {
    tab: TabId,
    begun: Begun,
    stamp: Stamp,
    // Dropping the call cancels any unfinished work.
    work: JoinSet<Option<Capture>>,
}

fn candidate(state: &State, id: TabId, begun: Begun) -> Option<Instant> {
    let tab = state.tabs.get(&id)?;
    let observer = tab.main_frame()?.observer?;
    let loaded = observer.large_at?;
    if loaded < begun.at
        || state.noted != begun.noted
        || tab.frames.len() != 1
        || !tab.loaded()
        || tab.dialog.is_some()
        || tab.answer.check().is_some()
        || tab.blocked_note().is_some()
        || observer.checking
        || observer.loading
        || observer.region_message.is_some()
        || tab.last_data_request.is_some_and(|at| at >= begun.at)
    {
        return None;
    }
    let nav = tab.nav_since(begun.mark);
    if nav.pending || nav.failed.is_some() || nav.refused.is_some() || nav.commit?.within {
        return None;
    }
    // Let any pending observer batch arrive before paying for a tree.
    // This never advances the deadline for returning the observation.
    Some(tab.activity.max(loaded) + REPORT_HOLD)
}

impl Inner {
    pub(crate) async fn prepare_during_wait(
        &self,
        tab: TabId,
        begun: Begun,
        cancel: &Cancel,
        mut settle: std::pin::Pin<&mut impl Future<Output = Settled>>,
    ) -> (Settled, Option<Prepared>) {
        tokio::select! {
            biased;
            settled = &mut settle => (settled, None),
            prepared = self.prepare_navigation(tab, begun, cancel) => {
                let settled = settle.await;
                let keep = matches!(settled.end, End::Quiet | End::Observable);
                (settled, prepared.filter(|_| keep))
            }
        }
    }

    async fn prepare_navigation(
        &self,
        id: TabId,
        begun: Begun,
        cancel: &Cancel,
    ) -> Option<Prepared> {
        // The caller races this with the ordinary settle future. A small or
        // changing document never starts a second capture.
        let plan = self
            .until(None, cancel, |state| {
                let Some(ready) = candidate(state, id, begun) else {
                    return Check::Later;
                };
                if let Some(at) = state.tabs[&id].requests_until(Instant::now(), ready) {
                    return Check::At(at);
                }
                match Plan::of(state, id) {
                    Some(plan) => Check::Done(plan),
                    None => Check::Later,
                }
            })
            .await
            .ok()
            .flatten()?;
        let stamp = plan.stamp;
        if plan.frames.len() != 1 || cancel.is_cancelled() {
            return None;
        }
        let mut work = JoinSet::new();
        work.spawn(async move { capture::take(plan).await.ok() });
        Some(Prepared {
            tab: id,
            begun,
            stamp,
            work,
        })
    }
}

impl Prepared {
    pub(crate) async fn revalidate(
        mut self,
        inner: &Inner,
        tab: TabId,
        cancel: &Cancel,
        patience: Instant,
    ) -> Option<Captured> {
        let current = |state: &State| {
            tab == self.tab
                && state.tabs.get(&tab).is_some_and(|t| t.stamp == self.stamp)
                && candidate(state, tab, self.begun).is_some()
        };
        let changed = inner.until(Some(patience), cancel, |state| {
            if current(state) {
                Check::Later
            } else {
                Check::Done(())
            }
        });
        let read = async {
            let mut capture = self.work.join_next().await?.ok()??;
            if capture.tree.nodes.is_empty() || capture.tree.check().is_some() {
                return None;
            }
            let plan = Plan::of(&inner.lock(), tab)?;
            // Always refresh, even inside the usual trust period. Properties
            // such as input.value / checked can change without a DOM event.
            if plan.stamp == self.stamp
                && plan.reads_the_frames_of(&capture)
                && capture::refresh(&plan, &mut capture).await.ok()?
                && current(&inner.lock())
                && !cancel.is_cancelled()
            {
                Some(Captured::Page(Box::new(capture)))
            } else {
                None
            }
        };
        tokio::select! {
            biased;
            _ = changed => None,
            page = read => page,
        }
    }
}
