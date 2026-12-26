//! The first read of a navigation's response. A commit replaces the old
//! document, but the new document can still consist of just the address.

use std::time::Duration;

use nb_cdp::protocol::page::LifecycleEvent;
use tokio::time::Instant;

use super::{Request, STREAM_AFTER, Tab};

#[cfg(test)]
mod tests;

/// With no more document bytes expected, give the renderer a brief chance
/// to finish parsing. A blocking script must not hold up the read indefinitely.
const PARSE_GRACE: Duration = Duration::from_millis(100);

pub(super) enum ResponseRead {
    Idle,
    Waiting,
    Parsing(Instant),
}

impl ResponseRead {
    /// A late event from the previous document cannot end a wait for a new one.
    fn parsed(&mut self) -> bool {
        if matches!(self, Self::Parsing(_)) {
            *self = Self::Idle;
            true
        } else {
            false
        }
    }
}

impl Tab {
    pub(super) fn stopped(&mut self, session: &str, id: &str) -> bool {
        if id == self.main.as_ref() {
            if self.session.as_str() != session {
                return false;
            }
            self.response_read = ResponseRead::Idle;
        }
        let Some(frame) = self.frames.get_mut(id) else {
            return false;
        };
        // Also the end of a navigation that brought no document: a 204, a stop.
        frame.loaded = true;
        frame.pending = false;
        true
    }

    pub(super) fn lifecycle(&mut self, session: &str, lifecycle: &LifecycleEvent<'_>) -> bool {
        let Some(frame) = self.frames.get_mut(lifecycle.frame_id) else {
            return false;
        };
        let main = lifecycle.frame_id == self.main.as_ref();
        let matches = &*frame.loader == lifecycle.loader_id;
        if main && self.session.as_str() != session {
            return false;
        }
        if lifecycle.name == "DOMContentLoaded" {
            return main
                && matches
                && !lifecycle.loader_id.is_empty()
                && self.response_read.parsed();
        }
        if main
            && self.landed.is_none()
            && !lifecycle.loader_id.is_empty()
            && (matches || frame.loader.is_empty())
        {
            self.initial_load = Some(lifecycle.loader_id.into());
        }
        if !matches {
            return false;
        }
        frame.loaded = true;
        if main {
            self.response_read.parsed();
            self.read_activity = Instant::now();
        }
        true
    }

    /// Arm only when a capture actually meets a pending navigation. Ordinary
    /// reads, including reads of a page still fetching images, incur no delay.
    pub(crate) fn wait_to_read(&mut self, patience: Instant) -> Option<Instant> {
        if self.waiting_for().is_some() {
            self.response_read = ResponseRead::Waiting;
            return Some(patience);
        }
        if let ResponseRead::Parsing(until) = self.response_read {
            let until = until.min(patience);
            if Instant::now() < until {
                return Some(until);
            }
        }
        None
    }

    pub(super) fn response_committed(&mut self, session: &str, failed: bool) {
        let prior = std::mem::replace(&mut self.response_read, ResponseRead::Idle);
        if !matches!(prior, ResponseRead::Waiting)
            || failed
            || self.blocked.is_some()
            || self.session.as_str() != session
        {
            return;
        }
        let Some(frame) = self.main_frame().filter(|f| !f.loaded) else {
            return;
        };
        let receiving = self
            .requests
            .get(&*frame.loader)
            .is_some_and(|request| request.document && request.frame.as_ref() == Some(&self.main));
        // Count from commit, not from the request. Its headers alone may
        // already have taken much longer than the stream limit to arrive.
        let limit = if receiving { STREAM_AFTER } else { PARSE_GRACE };
        self.response_read = ResponseRead::Parsing(Instant::now() + limit);
    }

    pub(super) fn response_ended(&mut self, session: &str, request: &Request, failed: bool) {
        if self.session.as_str() == session
            && request.frame.as_ref() == Some(&self.main)
            && self
                .main_frame()
                .is_some_and(|f| f.loader == request.loader)
            && let ResponseRead::Parsing(until) = &mut self.response_read
        {
            if failed {
                self.response_read = ResponseRead::Idle;
            } else {
                *until = (*until).min(Instant::now() + PARSE_GRACE);
            }
        }
    }
}
