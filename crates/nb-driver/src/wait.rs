//! Waiting for the model to reach a state, without polling: every event that changes the model
//! wakes the waiters, and a waiter that needs time to pass says until when.

use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nb_api::control::HumanSpan;
use nb_api::{ApiError, ErrorCode};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::Inner;
use crate::model::State;

/// What a condition says when it is looked at.
pub(crate) enum Check<T> {
    Done(T),
    /// Not yet: look again when the model changes.
    Later,
    /// Not yet: look again when the model changes or at this time, whichever comes first.
    At(Instant),
}

/// One call's handle: stops the call, so that steps not yet begun are not run and a wait ends
/// at once, and carries what the call was told when it got its turn.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<CancelState>);

#[derive(Debug, Default)]
struct CancelState {
    /// Where the call stands: one of the constants below. The first reason to stop stays.
    why: AtomicU8,
    changed: Notify,
    /// A person had the browser before this call and gave it back: the call's result begins
    /// with a line that says so. Set when the call gets its turn, taken when its result is
    /// made; no other call reads it.
    back: Mutex<Option<HumanSpan>>,
    /// What [`crate::Policy::people`] said when the call was admitted: a later answer that
    /// differs says a person came while the call ran.
    people: AtomicU64,
    /// What the call says when a person ended it.
    person: Mutex<Option<ApiError>>,
}

const RUNNING: u8 = 0;
const CANCELLED: u8 = 1;
const BROWSER_GONE: u8 = 2;
/// The daemon is stopping: cancelled, and the call says why.
const STOPPING: u8 = 3;
/// Every step of an `act` ran and its `until` held: a cancel changes nothing it did.
const PAST_STEPS: u8 = 4;
/// A person took the browser or paused the agent while the call ran.
const PERSON: u8 = 5;

/// How often people have come between the agent and the browser, as
/// [`crate::Policy::people`] counts it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct People {
    /// How often a person took the browser.
    pub takes: u32,
    /// How often a person paused the agent.
    pub pauses: u32,
}

impl People {
    fn packed(self) -> u64 {
        (u64::from(self.takes) << 32) | u64::from(self.pauses)
    }

    fn unpacked(packed: u64) -> Self {
        Self {
            takes: u32::try_from(packed >> 32).unwrap_or(u32::MAX),
            pauses: u32::try_from(packed & u64::from(u32::MAX)).unwrap_or(u32::MAX),
        }
    }
}

/// For how long after a person handed the browser back their last input may still reach the
/// page: it went through the live view and the display, which the daemon does not wait for.
pub(crate) const INPUT_TAIL: Duration = Duration::from_millis(200);

/// What is left of [`INPUT_TAIL`] after the time `span`, if a person held the browser in
/// it and it ended this moment by the wall clock. A time that ended longer ago, or whose
/// end is not near this clock's now at all, is waited for no further.
pub(crate) fn input_tail(span: &HumanSpan) -> Option<Duration> {
    if !span.held {
        return None;
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let ended = Duration::from_millis(span.to_ms);
    // The daemon counts its wall clock on from its start; a few milliseconds ahead is the
    // same moment.
    let since = now.saturating_sub(ended);
    if ended > now + Duration::from_millis(50) {
        return None;
    }
    INPUT_TAIL.checked_sub(since).filter(|left| !left.is_zero())
}

/// What a call says when a person came between it and the browser while it ran and has gone
/// again: the call ends as if the person were still there. `held` when the person had the
/// browser, not only paused the agent.
pub(crate) fn person_came(held: bool) -> ApiError {
    if held {
        ApiError::new(
            ErrorCode::HumanInControl,
            "a person had the browser while this call ran, and has handed it back",
        )
    } else {
        ApiError::new(
            ErrorCode::Paused,
            "a person paused the agent while this call ran, and has resumed it",
        )
    }
}

impl Cancel {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The caller does not want the call any more. `false` when that comes too late to
    /// change what the call does: every step of an `act` has run, and only the page is left
    /// to read. Such a call is not cancelled and does not say it was.
    #[must_use = "a cancel that came too late is not to be reported as one"]
    pub fn cancel(&self) -> bool {
        self.stop(CANCELLED)
    }

    /// The service is stopping: cancels the call like [`Cancel::cancel`], and the call says
    /// that this is why.
    pub fn cancel_for_shutdown(&self) {
        self.stop(STOPPING);
    }

    /// The browser the call ran in is gone. This also ends a call that is past its steps: it
    /// has no page to read any more.
    pub(crate) fn browser_gone(&self) {
        let past = self.0.why.compare_exchange(
            PAST_STEPS,
            BROWSER_GONE,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        if past.is_ok() {
            self.0.changed.notify_waiters();
        } else {
            self.stop(BROWSER_GONE);
        }
    }

    /// The call is admitted: `people` is what the policy counts now.
    pub(crate) fn admitted(&self, people: People) {
        self.0.people.store(people.packed(), Ordering::Release);
    }

    /// Whether a person came since the call was admitted, when the policy counts `now`:
    /// `Some(true)` when one took the browser, `Some(false)` when one only paused the agent.
    pub(crate) fn person_since(&self, now: People) -> Option<bool> {
        let then = People::unpacked(self.0.people.load(Ordering::Acquire));
        (then != now).then_some(then.takes != now.takes)
    }

    /// A person has the browser or has paused the agent, or did so while the call ran: the
    /// call's waits end at once and it says `error`. Also a call that is past its steps: the
    /// page is not read for it any more. An earlier reason to stop stays what the call's
    /// waits end with. Returns what the call says of the person: `error`, or what it was
    /// given the first time.
    pub(crate) fn person(&self, error: ApiError) -> ApiError {
        let said = self
            .0
            .person
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert(error)
            .clone();
        let past =
            self.0
                .why
                .compare_exchange(PAST_STEPS, PERSON, Ordering::AcqRel, Ordering::Acquire);
        if past.is_ok() {
            self.0.changed.notify_waiters();
        } else {
            self.stop(PERSON);
        }
        said
    }

    /// Whether the call is stopped now, for `why` or for an earlier reason.
    fn stop(&self, why: u8) -> bool {
        match self
            .0
            .why
            .compare_exchange(RUNNING, why, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => {
                self.0.changed.notify_waiters();
                true
            }
            Err(earlier) => earlier != PAST_STEPS,
        }
    }

    /// An `act` has run its last step and its `until`: from here a cancel is too late.
    /// `false` when the call was stopped before this was said.
    pub(crate) fn past_steps(&self) -> bool {
        let said =
            self.0
                .why
                .compare_exchange(RUNNING, PAST_STEPS, Ordering::AcqRel, Ordering::Acquire);
        matches!(said, Ok(_) | Err(PAST_STEPS))
    }

    /// Whether the call is to stop, for any reason.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        !matches!(self.0.why.load(Ordering::Acquire), RUNNING | PAST_STEPS)
    }

    /// Why the call is to stop, as its result says it; `None` while it is not.
    #[must_use]
    pub fn stopped(&self) -> Option<ApiError> {
        self.is_cancelled().then(|| self.error())
    }

    /// The call got its turn after a person had the browser: its result says so first.
    pub(crate) fn handed_back(&self, span: HumanSpan) {
        *self.0.back.lock().unwrap_or_else(PoisonError::into_inner) = Some(span);
    }

    /// What [`Cancel::handed_back`] left for the call's result, once.
    pub(crate) fn take_hand_back(&self) -> Option<HumanSpan> {
        self.0
            .back
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Resolves once the call is to stop.
    pub async fn cancelled(&self) {
        loop {
            let changed = self.0.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            changed.await;
        }
    }

    /// What a call that stopped for this says.
    pub(crate) fn error(&self) -> ApiError {
        match self.0.why.load(Ordering::Acquire) {
            BROWSER_GONE => browser_gone(),
            STOPPING => ApiError::new(ErrorCode::Cancelled, "the browser service is stopping"),
            PERSON => {
                let said = self.0.person.lock().unwrap_or_else(PoisonError::into_inner);
                said.clone().unwrap_or_else(|| person_came(true))
            }
            // Short: the sentence every `cancelled` ends with says the rest.
            _ => ApiError::new(ErrorCode::Cancelled, "stopped on request"),
        }
    }

    /// What ended the call: when its browser went away, that, whatever else a step made of
    /// the tabs and answers that went with it; otherwise `error`.
    pub(crate) fn explain(&self, error: ApiError) -> ApiError {
        if self.0.why.load(Ordering::Acquire) == BROWSER_GONE {
            browser_gone()
        } else {
            error
        }
    }
}

pub(crate) fn browser_gone() -> ApiError {
    ApiError::new(
        ErrorCode::BrowserRestarted,
        "the browser stopped while the call was running",
    )
}

/// How a wait with a time limit ended.
pub(crate) enum Waited<T> {
    Done(T),
    TimedOut,
}

impl Inner {
    /// Waits until `check` is done, looking again whenever the model changes. `Ok(None)` when
    /// `deadline` passes first; an error when the call is cancelled.
    pub(crate) async fn wait<T>(
        &self,
        deadline: Option<Instant>,
        cancel: &Cancel,
        mut check: impl FnMut(&mut State) -> Check<T>,
    ) -> Result<Waited<T>, ApiError> {
        loop {
            // Listen before looking, so a change between the look and the wait is not missed.
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let look_at = match check(&mut self.lock()) {
                Check::Done(value) => return Ok(Waited::Done(value)),
                Check::Later => None,
                Check::At(at) => Some(at),
            };
            let wake = match (deadline, look_at) {
                (Some(deadline), Some(at)) => Some(deadline.min(at)),
                (deadline, at) => deadline.or(at),
            };
            let sleep = async {
                match wake {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = &mut changed => {}
                () = sleep => {
                    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                        // One last look: the state may have been reached with the last event.
                        return Ok(match check(&mut self.lock()) {
                            Check::Done(value) => Waited::Done(value),
                            _ => Waited::TimedOut,
                        });
                    }
                }
                () = cancel.cancelled() => return Err(cancel.error()),
            }
        }
    }

    /// [`Inner::wait`] without a result for running out of time: with no deadline it waits as
    /// long as it takes.
    pub(crate) async fn until<T>(
        &self,
        deadline: Option<Instant>,
        cancel: &Cancel,
        check: impl FnMut(&mut State) -> Check<T>,
    ) -> Result<Option<T>, ApiError> {
        Ok(match self.wait(deadline, cancel, check).await? {
            Waited::Done(value) => Some(value),
            Waited::TimedOut => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn cancel_wakes_whoever_waits_for_it() {
        let cancel = Cancel::new();
        assert!(!cancel.is_cancelled());
        let waiter = tokio::spawn({
            let cancel = cancel.clone();
            async move { cancel.cancelled().await }
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(!waiter.is_finished());
        assert!(cancel.cancel());
        waiter.await.unwrap();
        // Later waiters return at once.
        cancel.cancelled().await;
    }

    /// A cancel that comes when every step has run stops nothing, and says so.
    #[tokio::test(start_paused = true)]
    async fn a_cancel_after_the_last_step_is_too_late_and_says_so() {
        let cancel = Cancel::new();
        assert!(cancel.past_steps());
        assert!(!cancel.cancel());
        cancel.cancel_for_shutdown();
        assert!(!cancel.is_cancelled());
        let waits = tokio::time::timeout(Duration::from_secs(1), cancel.cancelled());
        assert!(waits.await.is_err(), "the page is still read");
        // The browser going away still ends it: there is no page to read.
        cancel.browser_gone();
        assert!(cancel.is_cancelled());
        assert_eq!(cancel.error().code, ErrorCode::BrowserRestarted);

        // In time, a cancel stays the reason, and the steps are not said to be past.
        let cancel = Cancel::new();
        assert!(cancel.cancel());
        assert!(!cancel.past_steps());
        assert!(cancel.cancel(), "cancelled is cancelled, however often");
        assert_eq!(cancel.error().message, "stopped on request");

        let cancel = Cancel::new();
        cancel.cancel_for_shutdown();
        assert_eq!(cancel.error().code, ErrorCode::Cancelled);
        assert_eq!(cancel.error().message, "the browser service is stopping");
    }
}
