//! What the daemon tells whoever listens on `GET /v1/events`: one bus, to which the control
//! state, the guard and the browser's supervisor publish.
//!
//! The bus keeps the last [`KEPT`] events for everyone, so a subscriber costs no memory of its
//! own. One that reads too slowly loses the oldest and is told how many
//! ([`DaemonEvent::Lagged`]); `GET /v1/state` says where things stand.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use nb_api::control::DaemonEvent;
use tokio::sync::{Notify, broadcast, watch};

use crate::browser::BrowserState;
use crate::control::wall_ms;

/// How many events a subscriber may be behind before it loses the oldest.
const KEPT: usize = 256;
/// Event streams open at once. Each holds a connection of its listener for as long as it
/// lasts, so they have a limit of their own; one more closes the oldest, whose client is
/// expected to come again, as clients of server-sent events do.
pub const MAX_STREAMS: usize = 8;

#[derive(Clone)]
pub struct Events {
    bus: broadcast::Sender<Arc<DaemonEvent>>,
    streams: Arc<Mutex<Streams>>,
}

#[derive(Default)]
struct Streams {
    /// Oldest first: the number of each open stream and what tells it to end.
    open: VecDeque<(u64, Arc<Notify>)>,
    next: u64,
    /// The daemon is stopping: every stream ends, also one that begins now.
    closed: bool,
}

/// One subscriber's place among the streams. Dropping it gives the place up.
pub struct Stream {
    pub events: broadcast::Receiver<Arc<DaemonEvent>>,
    /// Told when this stream is closed to make room for a newer one.
    pub closed: Arc<Notify>,
    number: u64,
    streams: Arc<Mutex<Streams>>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        let mut streams = self.streams.lock().unwrap_or_else(PoisonError::into_inner);
        streams.open.retain(|(number, _)| *number != self.number);
    }
}

impl Default for Events {
    fn default() -> Self {
        Self {
            bus: broadcast::Sender::new(KEPT),
            streams: Arc::default(),
        }
    }
}

impl Events {
    /// Tells every subscriber. With none, the event is gone: it is not kept for whoever
    /// subscribes later.
    pub fn publish(&self, event: DaemonEvent) {
        tracing::debug!(event = event.name(), "event");
        // An error only says that nobody listens.
        let _ = self.bus.send(Arc::new(event));
    }

    /// What is published from now on, without a place among the streams.
    #[cfg(test)]
    pub fn listen(&self) -> broadcast::Receiver<Arc<DaemonEvent>> {
        self.bus.subscribe()
    }

    /// A stream for `GET /v1/events`. At [`MAX_STREAMS`] the oldest stream is closed.
    pub fn stream(&self) -> Stream {
        let mut streams = self.streams.lock().unwrap_or_else(PoisonError::into_inner);
        let closed = Arc::new(Notify::new());
        let number = streams.next;
        streams.next += 1;
        streams.open.push_back((number, Arc::clone(&closed)));
        if streams.closed {
            closed.notify_one();
        }
        while streams.open.len() > MAX_STREAMS {
            if let Some((_, oldest)) = streams.open.pop_front() {
                // Kept for a stream that is not waiting at this moment.
                oldest.notify_one();
            }
        }
        Stream {
            events: self.bus.subscribe(),
            closed,
            number,
            streams: Arc::clone(&self.streams),
        }
    }

    /// The daemon is stopping: ends every stream, so that their connections can close.
    pub fn close(&self) {
        let mut streams = self.streams.lock().unwrap_or_else(PoisonError::into_inner);
        streams.closed = true;
        for (_, stream) in &streams.open {
            stream.notify_one();
        }
    }
}

/// Tells the bus of every restart of the browser, until the browser's supervisor is gone.
pub async fn watch_browser(events: Events, mut browser: watch::Receiver<BrowserState>) {
    let mut told = browser.borrow().restarts;
    while browser.changed().await.is_ok() {
        let restarts = browser.borrow().restarts;
        if restarts != told {
            told = restarts;
            events.publish(DaemonEvent::BrowserRestarted {
                restarts,
                at_ms: wall_ms(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use nb_api::control::DaemonEvent;
    use tokio::sync::broadcast::error::RecvError;

    use super::*;

    fn restarted(restarts: u32) -> DaemonEvent {
        DaemonEvent::BrowserRestarted { restarts, at_ms: 0 }
    }

    #[tokio::test]
    async fn a_slow_subscriber_loses_the_oldest_events_and_is_told_how_many() {
        let events = Events::default();
        let mut slow = events.listen();
        let extra = 10;
        for number in 0..u32::try_from(KEPT).unwrap() + extra {
            events.publish(restarted(number));
        }
        assert_eq!(slow.recv().await, Err(RecvError::Lagged(u64::from(extra))));
        assert_eq!(*slow.recv().await.unwrap(), restarted(extra));
        // Published before anyone listened: gone.
        let mut late = events.listen();
        events.publish(restarted(7));
        assert_eq!(*late.recv().await.unwrap(), restarted(7));
    }

    #[tokio::test]
    async fn one_stream_too_many_closes_the_oldest() {
        let events = Events::default();
        let mut streams: Vec<Stream> = (0..MAX_STREAMS).map(|_| events.stream()).collect();
        let oldest = streams.remove(0);
        let closed = Arc::clone(&oldest.closed);
        // A place given up is free again: nobody is closed for the next one.
        drop(streams.pop());
        let _ninth = events.stream();
        assert!(futures_now(closed.notified()).is_none());
        let _tenth = events.stream();
        assert!(futures_now(oldest.closed.notified()).is_some());
        for stream in &streams {
            assert!(futures_now(stream.closed.notified()).is_none());
        }
    }

    #[tokio::test]
    async fn closing_ends_every_stream_and_every_later_one() {
        let events = Events::default();
        let open = events.stream();
        events.close();
        assert!(futures_now(open.closed.notified()).is_some());
        assert!(futures_now(events.stream().closed.notified()).is_some());
    }

    /// The value of a future that is ready now.
    fn futures_now<F: Future>(future: F) -> Option<F::Output> {
        let mut future = std::pin::pin!(future);
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(value) => Some(value),
            std::task::Poll::Pending => None,
        }
    }
}
