//! The tool calls that run now, and for `act` and `request_help` what the journal says about
//! the ones that ran.
//!
//! Every call is listed here from the moment its request is accepted until its response is
//! made, so that `POST /v1/cancel` can stop it, waiting for its turn or running.
//!
//! `act` changes things and `request_help` calls a person, so they are the ones that are
//! journaled (§4.8): the start is on the disk before the first step, the response after the
//! last. A call that comes again under the `call_id` of one of them gets that call's response:
//! at once when it is done, when it is done if it still runs. It is refused with
//! `call_conflict` if its arguments differ (the tool is part of them), and with
//! `browser_restarted` if the journal knows only that the call began. The tools that only read
//! are run again instead: their answer is the page as it is now.
//!
//! A running journaled call is cancelled when the last request that waits for its response
//! goes away (the client hung up): the request that began it and any that came again under its
//! id count alike, so a retry that waits keeps the call running when the first client's
//! connection breaks. A call that is given a grace (`request_help`) runs on for that long
//! with nobody waiting, so that the retry of a client whose connection broke joins the wait
//! instead of finding the person called off.
//!
//! A new call that the control state refuses (a person has the browser, the agent is paused)
//! is answered without being journaled: it did nothing, and the same id is a new call once
//! the agent may act again.
//!
//! [`Calls::close`] asks all calls to stop. [`Calls::drain`] joins their workers before
//! the workspace can reopen the journal and counter files.

pub(crate) mod workers;

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use nb_api::{ApiError, CallId};
use nb_driver::{Cancel, Counters};
use tokio::sync::watch;

use crate::journal::Journal;
use crate::marks::Marks;
use workers::Workers;

/// Where a request waits for the response of an `act`; see [`outcome`]. Dropped before the
/// response is there, it lets the call go, and the call is cancelled if no other request waits
/// for it.
pub struct Outcome {
    calls: Calls,
    id: CallId,
    response: watch::Receiver<Option<Bytes>>,
}

impl Drop for Outcome {
    fn drop(&mut self) {
        let mut state = self.calls.lock();
        // Gone from the map once the call is done; then there is nothing to cancel.
        let Some(act) = state.acts.get_mut(&self.id) else {
            return;
        };
        act.waiting = act.waiting.saturating_sub(1);
        if act.waiting > 0 {
            return;
        }
        act.left += 1;
        let left = act.left;
        match (act.grace, tokio::runtime::Handle::try_current()) {
            (Some(grace), Ok(_)) => {
                let (calls, id) = (self.calls.clone(), self.id.clone());
                let mut done = act.response.clone();
                let cancel = act.cancel.clone();
                self.calls.spawn(async move {
                    tokio::select! {
                        _ = done.changed() => {}
                        () = cancel.cancelled() => {}
                        () = tokio::time::sleep(grace) => calls.cancel_if_still_left(&id, left),
                    }
                });
            }
            // Too late for a call whose steps all ran: it goes on to its result.
            _ => {
                let _ = act.cancel.cancel();
            }
        }
    }
}

#[derive(Clone)]
pub struct Calls {
    state: Arc<Mutex<State>>,
    workers: Workers,
}

struct State {
    journal: Journal,
    marks: Marks,
    /// Every call that runs or waits for its turn, oldest first.
    running: Vec<Running>,
    next_serial: u64,
    /// The `act` calls among them.
    acts: HashMap<CallId, Act>,
    /// The daemon is stopping: calls are cancelled as they are listed.
    closed: bool,
}

struct Running {
    serial: u64,
    id: CallId,
    cancel: Cancel,
}

struct Act {
    args: u64,
    response: watch::Receiver<Option<Bytes>>,
    cancel: Cancel,
    /// The requests that wait for the response.
    waiting: usize,
    /// For how long the call runs on once nobody waits for it; `None`: it is cancelled then.
    grace: Option<Duration>,
    /// How often the last request that waited has gone.
    left: u64,
}

/// A call's place in the list of running calls. Dropping it takes the call off the list.
pub struct Listed {
    calls: Calls,
    serial: u64,
    pub cancel: Cancel,
}

impl Drop for Listed {
    fn drop(&mut self) {
        let mut state = self.calls.lock();
        state
            .running
            .retain(|running| running.serial != self.serial);
    }
}

/// An `act` that is to run now. [`Calls::finish`] takes it with the call's response; dropped
/// without one, the journal keeps the call as begun and those who wait for it are let go.
pub struct Ticket {
    id: CallId,
    args: u64,
    done: watch::Sender<Option<Bytes>>,
    pub listed: Listed,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.listed.calls.lock().acts.remove(&self.id);
    }
}

/// What to do with an `act` request.
pub enum Begin {
    /// Not seen before, and its start is in the journal: run it. The second part is where the
    /// request that began it waits for the response.
    Run(Ticket, Outcome),
    /// The same call runs now: wait for its response.
    Wait(Outcome),
    /// The same call ran: this is its response.
    Replay(Vec<u8>),
    /// The id belongs to a call with other arguments.
    Conflict,
    /// The call began before the daemon restarted, and how it ended is not known.
    Unfinished,
    /// The daemon is stopping: the call is not begun, and not journaled, so that it runs when
    /// it comes again to the next daemon.
    Stopping,
    /// The agent may not use the tool now: the call is not begun, and not journaled, so that
    /// it runs when it comes again and the agent may.
    Refused(ApiError),
    /// The journal cannot be written or read; nothing was done.
    Failed(io::Error),
}

impl Calls {
    /// Opens the journal in `dir`, which exists, and returns with it the numbers the driver
    /// counts on from.
    pub fn open(dir: &Path) -> io::Result<(Self, Counters)> {
        let journal = Journal::open(dir, now())?;
        let marks = Marks::open(dir)?;
        let start = marks.start();
        let state = State {
            journal,
            marks,
            running: Vec::new(),
            next_serial: 0,
            acts: HashMap::new(),
            closed: false,
        };
        Ok((
            Self {
                state: Arc::new(Mutex::new(state)),
                workers: Workers::new(),
            },
            start,
        ))
    }

    /// Never held across an await.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lists a call as running. Once the daemon is stopping, the call is cancelled before it
    /// begins.
    pub fn list(&self, id: &CallId) -> Listed {
        self.list_in(&mut self.lock(), id)
    }

    fn list_in(&self, state: &mut State, id: &CallId) -> Listed {
        let cancel = Cancel::new();
        if state.closed {
            cancel.cancel_for_shutdown();
        }
        let serial = state.next_serial;
        state.next_serial += 1;
        state.running.push(Running {
            serial,
            id: id.clone(),
            cancel: cancel.clone(),
        });
        Listed {
            calls: self.clone(),
            serial,
            cancel,
        }
    }

    /// The daemon is stopping: ends every call that runs or waits for its turn, and every
    /// call listed from now on. Says how many it ended.
    pub fn close(&self) -> usize {
        let mut state = self.lock();
        state.closed = true;
        for running in &state.running {
            running.cancel.cancel_for_shutdown();
        }
        state.running.len()
    }

    /// Own the worker even when the last client hangs up. Reads also reserve
    /// counters on disk, so they share the journaled calls' shutdown barrier.
    pub fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        self.workers.spawn(work);
    }

    /// After [`Self::close`], finish any in-flight writes before the next
    /// generation opens these files. A dropped ticket remains unfinished.
    pub async fn drain(&self, deadline: tokio::time::Instant) {
        self.workers.drain(deadline).await;
    }

    /// Cancels the running calls with this id, or all of them, and says which. A call whose
    /// steps have all run is not among them: it is past stopping, and its result says what it
    /// did.
    pub fn cancel(&self, id: Option<&CallId>) -> Vec<CallId> {
        let state = self.lock();
        let mut cancelled: Vec<CallId> = Vec::new();
        for running in &state.running {
            if id.is_none_or(|id| *id == running.id)
                && running.cancel.cancel()
                && !cancelled.contains(&running.id)
            {
                cancelled.push(running.id.clone());
            }
        }
        cancelled
    }

    /// Nobody has waited for the call `id` since the last request left for the `left`th time,
    /// and its grace has passed: it is cancelled.
    fn cancel_if_still_left(&self, id: &CallId, left: u64) {
        let state = self.lock();
        if let Some(act) = state.acts.get(id)
            && act.waiting == 0
            && act.left == left
        {
            let _ = act.cancel.cancel();
        }
    }

    /// Decides what an `act` request under `id`, whose arguments have the fingerprint `args`,
    /// is: a new call, or one that is known. A new call is begun only if `admit` lets it:
    /// what it says otherwise is the answer, and nothing is written. `grace` is for how long
    /// the call runs on when nobody waits for its response any more; without one it is
    /// cancelled at once.
    pub fn begin(
        &self,
        id: &CallId,
        args: u64,
        grace: Option<Duration>,
        admit: impl FnOnce() -> Result<(), ApiError>,
    ) -> Begin {
        let mut state = self.lock();
        if let Some(act) = state.acts.get_mut(id) {
            return if act.args == args {
                act.waiting += 1;
                let response = act.response.clone();
                Begin::Wait(self.outcome_of(id, response))
            } else {
                Begin::Conflict
            };
        }
        if let Some(entry) = state.journal.get(id) {
            if entry.args != args {
                return Begin::Conflict;
            }
            return match state.journal.result(&entry) {
                Ok(Some(body)) => Begin::Replay(body),
                Ok(None) => Begin::Unfinished,
                Err(error) => Begin::Failed(error),
            };
        }
        if state.closed {
            return Begin::Stopping;
        }
        if let Err(refused) = admit() {
            return Begin::Refused(refused);
        }
        // The one write a call waits for before it may act; its cost is worth seeing.
        let began = Instant::now();
        if let Err(error) = state.journal.start(id, args, now()) {
            return Begin::Failed(error);
        }
        tracing::debug!(
            us = began.elapsed().as_micros(),
            "the call's start is in the journal"
        );
        let (done, response) = watch::channel(None);
        let listed = self.list_in(&mut state, id);
        state.acts.insert(
            id.clone(),
            Act {
                args,
                response: response.clone(),
                cancel: listed.cancel.clone(),
                waiting: 1,
                grace,
                left: 0,
            },
        );
        drop(state);
        let ticket = Ticket {
            id: id.clone(),
            args,
            done,
            listed,
        };
        Begin::Run(ticket, self.outcome_of(id, response))
    }

    fn outcome_of(&self, id: &CallId, response: watch::Receiver<Option<Bytes>>) -> Outcome {
        Outcome {
            calls: self.clone(),
            id: id.clone(),
            response,
        }
    }

    /// Records an `act`'s response and hands it to everyone who waits for it.
    pub fn finish(&self, ticket: Ticket, body: Vec<u8>) {
        let journaled = self
            .lock()
            .journal
            .finish(&ticket.id, ticket.args, &body, now());
        if let Err(error) = journaled {
            // The call stays begun in the journal: asked again, it is not run again.
            tracing::error!(%error, call_id = ticket.id.as_str(), "cannot write a call's result to the journal");
        }
        ticket.done.send_replace(Some(Bytes::from(body)));
        // Off the lists only now, so that nobody finds the call neither running nor done.
        drop(ticket);
    }

    /// Makes sure a restarted daemon counts on from above the numbers the driver has given
    /// out. Before a response is sent.
    pub fn cover(&self, next: Counters) -> io::Result<()> {
        self.lock().marks.cover(next)
    }
}

/// The response of an `act`, once it is there. `None` if the call ended without one.
pub async fn outcome(mut outcome: Outcome) -> Option<Bytes> {
    match outcome.response.wait_for(Option::is_some).await {
        Ok(body) => body.clone(),
        Err(_) => None,
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::tests::Scratch;

    fn id(text: &str) -> CallId {
        CallId::try_from(text.to_owned()).unwrap()
    }

    fn open(scratch: &Scratch) -> Calls {
        Calls::open(&scratch.0).unwrap().0
    }

    /// The agent may act.
    const ADMIT: fn() -> Result<(), ApiError> = || Ok(());

    #[tokio::test]
    async fn a_call_runs_once_and_answers_the_same_bytes_from_then_on() {
        let scratch = Scratch::new();
        let calls = open(&scratch);
        let Begin::Run(ticket, first) = calls.begin(&id("c1"), 1, None, ADMIT) else {
            panic!("a new call runs");
        };
        // The same call while it runs waits; with other arguments it is refused.
        let Begin::Wait(second) = calls.begin(&id("c1"), 1, None, ADMIT) else {
            panic!("a repeated call waits for the first");
        };
        assert!(matches!(
            calls.begin(&id("c1"), 2, None, ADMIT),
            Begin::Conflict
        ));
        assert!(second.response.borrow().is_none());

        calls.finish(ticket, br#"{"ok":true,"text":"done"}"#.to_vec());
        let body = Bytes::from_static(br#"{"ok":true,"text":"done"}"#);
        assert_eq!(outcome(first).await, Some(body.clone()));
        assert_eq!(outcome(second).await, Some(body.clone()));

        // And afterwards, from the journal, also in the next daemon.
        for calls in [calls, open(&scratch)] {
            let Begin::Replay(again) = calls.begin(&id("c1"), 1, None, ADMIT) else {
                panic!("a finished call is answered from the journal");
            };
            assert_eq!(again, body);
            assert!(matches!(
                calls.begin(&id("c1"), 2, None, ADMIT),
                Begin::Conflict
            ));
            assert_eq!(calls.cancel(None), Vec::new());
        }
    }

    #[tokio::test]
    async fn a_call_that_began_before_a_restart_is_not_run_again() {
        let scratch = Scratch::new();
        let calls = open(&scratch);
        let Begin::Run(ticket, _) = calls.begin(&id("killed"), 1, None, ADMIT) else {
            panic!("a new call runs");
        };
        // The daemon is killed here: the ticket never gets its response.
        std::mem::forget(ticket);
        let calls = open(&scratch);
        assert!(matches!(
            calls.begin(&id("killed"), 1, None, ADMIT),
            Begin::Unfinished
        ));
        assert!(matches!(
            calls.begin(&id("killed"), 1, None, ADMIT),
            Begin::Unfinished
        ));
        assert!(matches!(
            calls.begin(&id("killed"), 2, None, ADMIT),
            Begin::Conflict
        ));
    }

    #[tokio::test]
    async fn a_call_that_broke_lets_its_waiters_go_and_is_not_run_again() {
        let scratch = Scratch::new();
        let calls = open(&scratch);
        let Begin::Run(ticket, first) = calls.begin(&id("broke"), 1, None, ADMIT) else {
            panic!("a new call runs");
        };
        drop(ticket);
        assert_eq!(outcome(first).await, None);
        assert!(matches!(
            calls.begin(&id("broke"), 1, None, ADMIT),
            Begin::Unfinished
        ));
        assert_eq!(calls.cancel(None), Vec::new());
    }

    #[tokio::test]
    async fn cancel_reaches_the_calls_it_names_and_lists_them_once() {
        let scratch = Scratch::new();
        let calls = open(&scratch);
        let reading = calls.list(&id("read"));
        let again = calls.list(&id("read"));
        let Begin::Run(acting, _waits) = calls.begin(&id("act"), 1, None, ADMIT) else {
            panic!("a new call runs");
        };

        assert_eq!(calls.cancel(Some(&id("nobody"))), Vec::<CallId>::new());
        assert_eq!(calls.cancel(Some(&id("read"))), vec![id("read")]);
        assert!(reading.cancel.is_cancelled() && again.cancel.is_cancelled());
        assert!(!acting.listed.cancel.is_cancelled());

        drop(reading);
        drop(again);
        assert_eq!(calls.cancel(None), vec![id("act")]);
        assert!(acting.listed.cancel.is_cancelled());
        calls.finish(acting, b"{}".to_vec());
        assert_eq!(calls.cancel(None), Vec::new());
    }

    #[tokio::test]
    async fn a_call_is_cancelled_only_when_the_last_request_that_waits_for_it_goes() {
        let scratch = Scratch::new();
        let calls = open(&scratch);
        let Begin::Run(ticket, first) = calls.begin(&id("c1"), 1, None, ADMIT) else {
            panic!("a new call runs");
        };
        let Begin::Wait(retry) = calls.begin(&id("c1"), 1, None, ADMIT) else {
            panic!("the same call waits for the first");
        };
        // The first client hangs up while the retry waits: the retry adopts the call.
        drop(first);
        assert!(!ticket.listed.cancel.is_cancelled());
        let again = calls.begin(&id("c1"), 1, None, ADMIT);
        let Begin::Wait(third) = again else {
            panic!("the call still runs");
        };
        drop(third);
        assert!(!ticket.listed.cancel.is_cancelled());
        calls.finish(ticket, b"{}".to_vec());
        assert_eq!(outcome(retry).await, Some(Bytes::from_static(b"{}")));

        // Everyone hangs up: nobody wants the call any more.
        let Begin::Run(ticket, first) = calls.begin(&id("c2"), 1, None, ADMIT) else {
            panic!("a new call runs");
        };
        let Begin::Wait(retry) = calls.begin(&id("c2"), 1, None, ADMIT) else {
            panic!("the same call waits for the first");
        };
        drop(retry);
        assert!(!ticket.listed.cancel.is_cancelled());
        drop(first);
        assert!(ticket.listed.cancel.is_cancelled());
    }

    #[tokio::test]
    async fn closing_cancels_every_call_and_every_later_one_and_journals_no_new_act() {
        let scratch = Scratch::new();
        let calls = open(&scratch);
        let reading = calls.list(&id("read"));
        let Begin::Run(acting, _waits) = calls.begin(&id("act"), 1, None, ADMIT) else {
            panic!("a new call runs");
        };
        assert_eq!(calls.close(), 2);
        assert!(reading.cancel.is_cancelled() && acting.listed.cancel.is_cancelled());
        assert!(calls.list(&id("late")).cancel.is_cancelled());
        assert!(
            matches!(calls.begin(&id("new"), 1, None, ADMIT), Begin::Stopping),
            "no new act while stopping"
        );
        // What ended them says why.
        let said = reading.cancel.stopped().unwrap().to_string();
        assert!(
            said.starts_with("cancelled: the browser service is stopping"),
            "{said}"
        );
        // The act that was refused runs in the next daemon; the one that ran does not.
        let next = open(&scratch);
        assert!(matches!(
            next.begin(&id("new"), 1, None, ADMIT),
            Begin::Run(..)
        ));
        assert!(matches!(
            next.begin(&id("act"), 1, None, ADMIT),
            Begin::Unfinished
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn reopening_waits_for_the_last_disconnected_writer_and_skips_its_retry_grace() {
        let scratch = Scratch::new();
        let calls = open(&scratch);
        let grace = Some(Duration::from_secs(30));
        let Begin::Run(ticket, client) = calls.begin(&id("old"), 1, grace, ADMIT) else {
            panic!("a new call runs");
        };
        let (finish, paused) = tokio::sync::oneshot::channel();
        let done = calls.clone();
        let old = br#"{"answer":"old"}"#;
        calls.spawn(async move {
            paused.await.unwrap();
            done.finish(ticket, old.to_vec());
        });
        drop(client);
        assert_eq!(calls.close(), 1);
        let began = tokio::time::Instant::now();
        let closing = tokio::spawn({
            let calls = calls.clone();
            async move { calls.drain(began + crate::DRAIN_GRACE).await }
        });
        tokio::task::yield_now().await;
        assert!(!closing.is_finished(), "the ticket still owns the journal");
        finish.send(()).unwrap();
        closing.await.unwrap();
        assert_eq!(began.elapsed(), Duration::ZERO);
        assert!(calls.lock().running.is_empty());
        let previous = Arc::downgrade(&calls.state);
        drop(calls);
        assert!(previous.upgrade().is_none(), "no leftover grace timer");

        let reopened = open(&scratch);
        let Begin::Run(ticket, _client) = reopened.begin(&id("new"), 1, None, ADMIT) else {
            panic!("a new call runs");
        };
        let new = br#"{"answer":"new"}"#;
        reopened.finish(ticket, new.to_vec());
        for (call, expected) in [("old", old), ("new", new)] {
            let Begin::Replay(body) = reopened.begin(&id(call), 1, None, ADMIT) else {
                panic!("both generations must replay");
            };
            assert_eq!(body, expected);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_writer_is_dropped_by_the_deadline_and_never_replayed_as_new() {
        let scratch = Scratch::new();
        let calls = open(&scratch);
        let Begin::Run(ticket, client) = calls.begin(&id("stuck"), 1, None, ADMIT) else {
            panic!("a new call runs");
        };
        calls.spawn(async move {
            std::future::pending::<()>().await;
            drop(ticket);
        });
        calls.close();
        let began = tokio::time::Instant::now();
        calls.drain(began + crate::DRAIN_GRACE).await;
        assert_eq!(began.elapsed(), crate::DRAIN_GRACE);
        assert!(outcome(client).await.is_none());
        assert!(calls.lock().running.is_empty());

        let (ran, late) = tokio::sync::oneshot::channel();
        calls.spawn(async move { ran.send(()).unwrap() });
        assert!(late.await.is_err(), "a drained workspace accepts no worker");
        assert!(matches!(
            open(&scratch).begin(&id("stuck"), 1, None, ADMIT),
            Begin::Unfinished
        ));
    }

    /// A call refused because a person has the browser did nothing, so nothing of it is
    /// kept: the same id is a new call when the agent may act again. What a call that ran
    /// answered stays its answer, whoever has the browser.
    #[tokio::test]
    async fn a_call_the_agent_may_not_make_is_not_journaled() {
        let scratch = Scratch::new();
        let calls = open(&scratch);
        let paused = || {
            Err(ApiError::new(
                nb_api::ErrorCode::Paused,
                "a person paused the agent",
            ))
        };
        let Begin::Refused(said) = calls.begin(&id("c1"), 1, None, paused) else {
            panic!("the call is refused");
        };
        assert_eq!(said.code, nb_api::ErrorCode::Paused);
        assert!(calls.cancel(None).is_empty(), "nothing runs");
        // Also for the next daemon: the journal has nothing of it.
        assert!(matches!(
            open(&scratch).begin(&id("c1"), 2, None, ADMIT),
            Begin::Run(..)
        ));

        let scratch = Scratch::new();
        let calls = open(&scratch);
        let Begin::Run(ticket, _first) = calls.begin(&id("c1"), 1, None, ADMIT) else {
            panic!("the agent may act: the call runs");
        };
        assert!(matches!(
            calls.begin(&id("c1"), 1, None, paused),
            Begin::Wait(_)
        ));
        calls.finish(ticket, b"done".to_vec());
        let Begin::Replay(again) = calls.begin(&id("c1"), 1, None, paused) else {
            panic!("a call that ran answers what it answered");
        };
        assert_eq!(again, b"done");
    }

    /// A call with a grace (`request_help`) is not cancelled the moment its client hangs
    /// up. A retry within the grace joins it; after the grace without one it is cancelled;
    /// `POST /v1/cancel` does not wait.
    #[tokio::test(start_paused = true)]
    async fn a_call_with_a_grace_waits_that_long_for_its_client_to_come_again() {
        let scratch = Scratch::new();
        let calls = open(&scratch);
        let grace = Some(Duration::from_secs(30));
        let second = Duration::from_secs(1);
        let Begin::Run(ticket, first) = calls.begin(&id("h1"), 1, grace, ADMIT) else {
            panic!("a new call runs");
        };
        drop(first);
        tokio::time::sleep(29 * second).await;
        assert!(!ticket.listed.cancel.is_cancelled());
        // The retry joins, and hangs up too: the grace begins again.
        let Begin::Wait(retry) = calls.begin(&id("h1"), 1, grace, ADMIT) else {
            panic!("the same call waits for the first");
        };
        tokio::time::sleep(5 * second).await;
        assert!(!ticket.listed.cancel.is_cancelled(), "somebody waits");
        drop(retry);
        tokio::time::sleep(29 * second).await;
        assert!(!ticket.listed.cancel.is_cancelled());
        tokio::time::sleep(2 * second).await;
        assert!(ticket.listed.cancel.is_cancelled());

        let Begin::Run(ticket, first) = calls.begin(&id("h2"), 1, grace, ADMIT) else {
            panic!("a new call runs");
        };
        drop(first);
        assert_eq!(calls.cancel(Some(&id("h2"))), [id("h2")]);
        assert!(ticket.listed.cancel.is_cancelled());
    }
}
