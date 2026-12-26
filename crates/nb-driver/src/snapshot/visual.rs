//! Match the visible image and outline before publishing either. A change of
//! the same document can interrupt one read. Pointer verification never retries.
use std::time::Duration;

use nb_api::{ApiError, ErrorCode, SnapshotId, ToolName};
use tokio::time::Instant;

use super::{Captured, Observation, Outline};
use crate::capture::Capture;
use crate::model::{NavSince, Stamp, State};
use crate::picture::changed;
use crate::tree::flag;
use crate::{Cancel, Inner};

struct Read {
    outline: Outline,
    id: SnapshotId,
    generation: u64,
    since: u64,
    noted: u64,
    initial: Stamp,
}

impl Read {
    fn current(&self, inner: &Inner, state: &State) -> Result<Stamp, ApiError> {
        let tab = self.outline.tab;
        let screen = inner.visual_state_locked(state, tab, self.id)?;
        let page = state.tabs.get(&tab).ok_or_else(changed)?;
        if state.generation != self.generation
            || state.noted != self.noted
            || state.next_snapshot != self.id.0
            || page.stamp.doc != self.initial.doc
            || page.stamp.input != self.initial.input
            || page.nav_since(self.since) != NavSince::default()
            || page.held_frames() != 0
        {
            return Err(changed());
        }
        Ok(screen.stamp)
    }
}

impl Inner {
    pub(super) async fn visual_snapshot(
        &self,
        outline: Outline,
        cancel: &Cancel,
        patience: Instant,
    ) -> Result<(Observation, String), ApiError> {
        let first = self.visual_page(outline, cancel, patience).await?;
        let read = {
            let state = self.lock();
            // Snapshot holds the tool turn. Recheck the number at publication.
            Read {
                outline,
                id: SnapshotId(state.next_snapshot),
                generation: state.generation,
                since: state.seq,
                noted: state.noted,
                initial: first.stamp,
            }
        };
        if let Some(result) = self.try_visual(&read, first, cancel).await? {
            return Ok(result);
        }
        // Nothing from the interrupted read was published or put back in the cache.
        // An extra read cannot extend the original deadline.
        if Instant::now() >= patience {
            return Err(changed());
        }
        tokio::time::timeout_at(patience, async {
            let second = self.visual_page(outline, cancel, patience).await?;
            self.try_visual(&read, second, cancel)
                .await?
                .ok_or_else(changed)
        })
        .await
        .map_err(|_| changed())?
    }

    async fn visual_page(
        &self,
        outline: Outline,
        cancel: &Cancel,
        patience: Instant,
    ) -> Result<Box<Capture>, ApiError> {
        let Captured::Page(page) = self
            .capture_with_trust(outline.tab, cancel, patience, Duration::ZERO)
            .await?
        else {
            return Err(changed());
        };
        if page.unstable
            || page.tree.truncated
            || page
                .tree
                .nodes
                .iter()
                .any(|node| node.has(flag::SECRET) && node.has(flag::FILLED))
        {
            return Err(ApiError::new(
                ErrorCode::DeniedByPolicy,
                "cannot capture an incomplete page or a filled secret field",
            ));
        }
        if page.tree.check().is_some() {
            return Err(ApiError::new(
                ErrorCode::BotCheck,
                "visual snapshot unavailable during a human check",
            ));
        }
        if let Some(reference) = outline.scope {
            let state = self.lock();
            let bound = state.refs.resolve(reference, outline.tab)?;
            if page.tree.index_of(bound.node, bound.doc).is_none() {
                return Err(ApiError::new(
                    ErrorCode::NotFound,
                    format!("{reference} is no longer in this page's outline"),
                ));
            }
        }
        Ok(page)
    }

    /// None means a new layout or DOM, with the original document and input intact.
    async fn try_visual(
        &self,
        read: &Read,
        page: Box<Capture>,
        cancel: &Cancel,
    ) -> Result<Option<(Observation, String)>, ApiError> {
        if let Some(error) = self.person_since(ToolName::Snapshot, cancel) {
            return Err(error);
        }
        if read.current(self, &self.lock())? != page.stamp {
            return Ok(None);
        }
        let picture = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(cancel.error()),
            picture = self.visual(read.outline.tab, read.id) => picture,
        };
        if let Some(error) = self.person_since(ToolName::Snapshot, cancel) {
            return Err(error);
        }
        let control = self.policy.control();
        let mut state = self.lock();
        if cancel.is_cancelled() {
            return Err(cancel.error());
        }
        let current = read.current(self, &state)?;
        // Never turn a refusal, timeout or capture error into a second attempt.
        let (screen, bytes, info) = match picture {
            Err(error) if error.code == ErrorCode::PageChanged && current != page.stamp => {
                return Ok(None);
            }
            other => other?,
        };
        if current != page.stamp || screen.stamp != page.stamp {
            return Ok(None);
        }
        let mut observation =
            self.render_locked(&mut state, control, read.outline, Captured::Page(page))?;
        state.visual = Some(screen);
        observation.body.insert_str(0, &format!("{info}\n"));
        Ok(Some((observation, bytes)))
    }
}
