//! Who has the browser: the state machine of design §6.1.
//!
//! ```text
//! AGENT --request_help--> HELP_REQUESTED --take--> HUMAN --release, or no input--> AGENT
//! AGENT --take--> HUMAN        AGENT --pause--> PAUSED --resume--> AGENT
//! HELP_REQUESTED --withdrawn, or nobody came--> AGENT        PAUSED --take--> HUMAN
//! ```
//!
//! Every other transition is refused. What the agent's tools and the live view ask on every
//! call and every input message ([`Control::admit`], [`Control::people`],
//! [`Control::may_send`]) is one atomic read; everything else is behind a lock that is never
//! held across an await.
//!
//! HUMAN also ends without a release: when the person sent nothing for the idle limit, when
//! their live token was revoked, and when their live token has expired and no connection of
//! it is open, since nobody can type or hand back with that link any more.
//!
//! A request that a person has opened in the conversation has the browser in a person's place
//! ([`Control::begin_input`]): HUMAN then ends only when the daemon has cleared what it typed
//! ([`Control::end_input`]), and none of the ways above ends it.
//!
//! The state is in this process's memory: a daemon that restarted begins in AGENT.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nb_api::control::{
    ControlReason, ControlState, DaemonEvent, HelpRequest, HumanSpan, LiveTokenId,
};
use nb_api::tools::{HelpData, HelpReason};
use nb_api::{ApiError, ErrorCode, PageText, ToolName};
use nb_driver::{Cancel, People};
use tokio::sync::{Notify, oneshot};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::events::Events;
use crate::trace::Trace;

const AGENT: u8 = 0;
const HELP_REQUESTED: u8 = 1;
const HUMAN: u8 = 2;
const PAUSED: u8 = 3;

fn state_of(code: u8) -> ControlState {
    match code {
        HELP_REQUESTED => ControlState::HelpRequested,
        HUMAN => ControlState::Human,
        PAUSED => ControlState::Paused,
        _ => ControlState::Agent,
    }
}

/// The control state of one daemon. Clones share it.
#[derive(Clone)]
pub struct Control {
    shared: Arc<Shared>,
    /// Ends the watch for a person who went away with the last clone.
    _watch: Option<Arc<Watch>>,
}

struct Watch(AbortHandle);

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Shared {
    state: AtomicU8,
    /// The live token whose connections may type: set only while the state is HUMAN, and 0
    /// when control was taken without a token.
    holder: AtomicU64,
    /// When the person who has the browser last sent input (or took it), in milliseconds
    /// since `born`.
    input_at: AtomicU64,
    /// A person had the browser and no call of the agent has been told yet.
    untold: AtomicBool,
    /// How often a person took the browser (the high half) and how often one paused the
    /// agent (the low half) since the daemon began.
    people: AtomicU64,
    /// What to call at every change of state, besides `changed`: the driver's, so that a
    /// call that waits looks again at once. Called under the lock; they do not come back
    /// here.
    wakes: Mutex<Vec<Wake>>,
    born: Instant,
    /// The wall clock at `born`, in milliseconds since the Unix epoch.
    born_ms: u64,
    /// For how long a person may send nothing before the browser goes back to the agent.
    idle: Duration,
    detail: Mutex<Detail>,
    /// Told at every change of state.
    changed: Notify,
    events: Events,
    trace: Option<Trace>,
}

type Wake = Box<dyn Fn() + Send + Sync>;

/// One take in the count of [`Shared::people`].
const ONE_TAKE: u64 = 1 << 32;

#[derive(Default)]
struct Detail {
    since_ms: u64,
    /// The person who has the browser or paused the agent, as the server labelled them.
    by: Option<String>,
    /// When the live token of the person who has the browser stops opening connections,
    /// on the wall clock; `None` when they took it without one.
    link_ends_ms: Option<u64>,
    /// The live tokens that have a connection open now.
    connected: Vec<u64>,
    /// When the time without the agent began that still lasts, and whether a person held
    /// input in it.
    open: Option<(u64, bool)>,
    help: Option<Help>,
    helps: u64,
    /// A request opened in the conversation has the browser, and no relay of a live view: only
    /// [`Control::end_input`] ends it.
    input: bool,
    /// Only the next browser turn may claim this time. A help answer or an
    /// interrupted call can report the hand-back before that turn begins.
    released_at: Option<Instant>,
    last_human: Option<HumanSpan>,
    /// The time without the agent that no call has been told of.
    back: Option<HumanSpan>,
}

struct Help {
    number: u64,
    request: HelpRequest,
    asked: Instant,
    answer: oneshot::Sender<Answer>,
}

/// A completed answer belongs to this call even if another hand-off has already ended.
pub struct PendingHelp {
    number: u64,
    asked: Instant,
    answer: oneshot::Receiver<Answer>,
}

impl PendingHelp {
    pub fn number(&self) -> u64 {
        self.number
    }
}

pub struct Answer {
    pub data: HelpData,
    pub span: Option<HumanSpan>,
}

/// The state for `GET /v1/state` and the viewer page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub control: ControlState,
    pub since_ms: u64,
    pub holder: Option<String>,
    pub holder_live_token: Option<LiveTokenId>,
    pub help: Option<HelpRequest>,
    pub last_human: Option<HumanSpan>,
}

/// The live token a person takes the browser with: its connections may type while they have
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    pub token: LiveTokenId,
    /// When the token stops opening connections, in milliseconds since the Unix epoch.
    pub expires_at_ms: u64,
}

/// Who asks for the browser to be handed back.
#[derive(Debug, Clone, Copy)]
pub enum Releaser<'a> {
    /// The control scope, with the person's label if it gave one.
    Scope(Option<&'a str>),
    /// A `controller` live token: it may hand back only what it holds.
    Token(LiveTokenId),
}

/// What the agent's tools are told in each state (design §6.1).
fn admitted(state: u8, tool: ToolName) -> Result<(), ApiError> {
    match state {
        AGENT => Ok(()),
        HELP_REQUESTED if tool == ToolName::Snapshot => Ok(()),
        HELP_REQUESTED => Err(ApiError::new(
            ErrorCode::HumanInControl,
            "the browser waits for the person who was asked for help; only snapshot works \
             until then",
        )),
        PAUSED => Err(ApiError::new(
            ErrorCode::Paused,
            "a person paused the agent",
        )),
        _ => Err(ApiError::new(
            ErrorCode::HumanInControl,
            "a person has the browser",
        )),
    }
}

fn wrong_state(message: String) -> ApiError {
    ApiError::new(ErrorCode::WrongState, message)
}

fn person(by: Option<&str>) -> String {
    by.map_or_else(|| "a person".to_owned(), |by| PageText(by).to_string())
}

impl Control {
    /// Begins in AGENT. Needs a Tokio runtime for the watch on a person who went away.
    /// `trace` gets a line for every time a person had the browser.
    pub fn new(idle: Option<Duration>, events: Events, trace: Option<Trace>) -> Self {
        let born_ms = wall_ms();
        let shared = Arc::new(Shared {
            state: AtomicU8::new(AGENT),
            holder: AtomicU64::new(0),
            input_at: AtomicU64::new(0),
            untold: AtomicBool::new(false),
            people: AtomicU64::new(0),
            wakes: Mutex::new(Vec::new()),
            born: Instant::now(),
            born_ms,
            idle: idle.unwrap_or_default(),
            detail: Mutex::new(Detail {
                since_ms: born_ms,
                ..Detail::default()
            }),
            changed: Notify::new(),
            events,
            trace,
        });
        // Native keyboard/mouse events do not pass through the RFB relay. Only
        // explicit release can return a desktop session to the agent.
        let watch = idle.map(|_| {
            let task = tokio::spawn(watch_for_idle(Arc::clone(&shared)));
            Arc::new(Watch(task.abort_handle()))
        });
        Self {
            shared,
            _watch: watch,
        }
    }

    /// One atomic read.
    pub fn state(&self) -> ControlState {
        state_of(self.shared.state.load(Ordering::Acquire))
    }

    /// May the agent use `tool` now? One atomic read while it may.
    pub fn admit(&self, tool: ToolName) -> Result<(), ApiError> {
        admitted(self.shared.state.load(Ordering::Acquire), tool)
    }

    /// How often people have come between the agent and the browser. A call of the agent
    /// notes it when it begins and compares at every later look, so a person who came and
    /// went in between is seen. One atomic read.
    pub fn people(&self) -> People {
        let packed = self.shared.people.load(Ordering::Acquire);
        People {
            takes: u32::try_from(packed >> 32).unwrap_or(u32::MAX),
            pauses: u32::try_from(packed & u64::from(u32::MAX)).unwrap_or(u32::MAX),
        }
    }

    /// `wake` is called at every change of state from now on, right after the change. It
    /// must be cheap and must not ask this control state for anything behind its lock.
    pub fn on_change(&self, wake: Box<dyn Fn() + Send + Sync>) {
        let wakes = self.shared.wakes.lock();
        wakes.unwrap_or_else(PoisonError::into_inner).push(wake);
    }

    /// May input from the connections of this live token reach the display now? One atomic
    /// read: the holder is set only while a person has the browser.
    pub fn may_send(&self, token: LiveTokenId) -> bool {
        token.0 != 0 && self.shared.holder.load(Ordering::Acquire) == token.0
    }

    /// Input from this live token reached the display.
    pub fn input_seen(&self, token: LiveTokenId) {
        if self.may_send(token) {
            let now = millis(self.shared.born.elapsed());
            self.shared.input_at.store(now, Ordering::Release);
        }
    }

    pub fn view(&self) -> View {
        let detail = self.shared.lock();
        let holder = self.shared.holder.load(Ordering::Acquire);
        View {
            control: self.state(),
            since_ms: detail.since_ms,
            holder: detail.by.clone(),
            holder_live_token: (holder != 0).then_some(LiveTokenId(holder)),
            help: detail.help.as_ref().map(|help| help.request.clone()),
            last_human: detail.last_human.clone(),
        }
    }

    /// A person takes the browser: from AGENT, `HELP_REQUESTED` or PAUSED. With `link`, the
    /// connections of that live token may type; without one nobody can.
    pub fn take(&self, by: Option<&str>, link: Option<Link>) -> Result<(), ApiError> {
        self.take_checked(by, link, None)
    }

    /// A previous take may already have been released before a native request
    /// arrived. Check the observed turn under the same lock as the transition.
    pub fn take_checked(
        &self,
        by: Option<&str>,
        link: Option<Link>,
        expected: Option<u32>,
    ) -> Result<(), ApiError> {
        let shared = &*self.shared;
        let mut detail = shared.lock();
        if expected.is_some_and(|turn| turn != self.people().takes) {
            return Err(wrong_state("the control turn changed".to_owned()));
        }
        let from = shared.state.load(Ordering::Acquire);
        if from == HUMAN {
            return Err(wrong_state(format!(
                "{} has the browser already; it is handed back first",
                person(detail.by.as_deref())
            )));
        }
        shared.taken(&mut detail, by, link);
        Ok(())
    }

    /// The person opened help request `number` in the conversation: from `HELP_REQUESTED` by
    /// that request only. What they do reaches the browser through the daemon, and
    /// [`Control::end_input`] is the only way back.
    pub fn begin_input(&self, number: u64, by: &str) -> Result<(), ApiError> {
        let shared = &*self.shared;
        let mut detail = shared.lock();
        let asked = detail
            .help
            .as_ref()
            .is_some_and(|help| help.number == number);
        if !asked || shared.state.load(Ordering::Acquire) != HELP_REQUESTED {
            return Err(wrong_state(format!(
                "the request cannot be opened now (the state is {})",
                self.state()
            )));
        }
        detail.input = true;
        shared.taken(&mut detail, Some(by), None);
        Ok(())
    }

    /// The request ended and nothing the daemon typed is left: the browser goes back to the
    /// agent. The next browser call is told of the time, whatever reads the request's result.
    pub fn end_input(&self, reason: ControlReason) {
        let shared = &*self.shared;
        let mut detail = shared.lock();
        if !std::mem::take(&mut detail.input) {
            return;
        }
        detail.help = None;
        let by = detail.by.clone();
        let now = Instant::now();
        detail.released_at = Some(now);
        shared.close_span(&mut detail, reason, now);
        shared.become_state(&mut detail, AGENT, by.as_deref(), reason, now);
    }

    /// The live token `token` was revoked. If its person has the browser, it goes back to
    /// the agent now: nobody can type or hand back with that link any more. Whether it did.
    pub fn revoked(&self, token: LiveTokenId) -> bool {
        let shared = &*self.shared;
        let mut detail = shared.lock();
        if shared.state.load(Ordering::Acquire) != HUMAN || !self.may_send(token) {
            return false;
        }
        shared.hand_back(&mut detail, None, None, ControlReason::Revoked);
        true
    }

    /// The first live connection of `token` opened.
    pub fn connection_opened(&self, token: LiveTokenId) {
        let mut detail = self.shared.lock();
        if !detail.connected.contains(&token.0) {
            detail.connected.push(token.0);
        }
    }

    /// The last live connection of `token` closed. Nothing changes while the token still
    /// opens connections: a person whose connection broke comes back, or sends nothing for
    /// the idle limit. The watch looks again, for a holder whose token has expired.
    pub fn connection_closed(&self, token: LiveTokenId) {
        let mut detail = self.shared.lock();
        detail.connected.retain(|open| *open != token.0);
        drop(detail);
        self.shared.changed.notify_waiters();
    }

    /// Capture ownership and the take count together before waiting for the app.
    pub fn human_turn(&self, expected: Option<u32>) -> Result<u32, ApiError> {
        let detail = self.shared.lock();
        let turn = self.human_turn_locked(&detail)?;
        if expected.is_some_and(|observed| observed != turn) {
            return Err(wrong_state("the control turn changed".to_owned()));
        }
        Ok(turn)
    }

    fn human_turn_locked(&self, _detail: &Detail) -> Result<u32, ApiError> {
        if self.state() != ControlState::Human {
            return Err(wrong_state(format!(
                "nobody has the browser to hand it back (the state is {})",
                self.state()
            )));
        }
        Ok(self.people().takes)
    }

    /// The person hands the browser back: from HUMAN only.
    pub fn release(&self, who: Releaser<'_>, note: Option<&str>) -> Result<(), ApiError> {
        self.release_checked(who, note, None)
    }

    /// An acknowledgement for a previous take cannot release a new holder.
    /// Keep the comparison and the transition under the same lock.
    pub fn release_checked(
        &self,
        who: Releaser<'_>,
        note: Option<&str>,
        confirmed: Option<u32>,
    ) -> Result<(), ApiError> {
        let shared = &*self.shared;
        let mut detail = shared.lock();
        let turn = self.human_turn_locked(&detail)?;
        if detail.input {
            return Err(wrong_state(
                "a person uses the browser from the conversation; cancel the request to end it"
                    .to_owned(),
            ));
        }
        if confirmed.is_some_and(|expected| turn != expected) {
            return Err(wrong_state("a new person has taken the browser".to_owned()));
        }
        let by = match who {
            Releaser::Scope(by) => by.map(str::to_owned),
            Releaser::Token(token) if self.may_send(token) => None,
            Releaser::Token(_) => {
                return Err(ApiError::new(
                    ErrorCode::Forbidden,
                    "only the live token that holds the browser, or the control scope, hands \
                     it back",
                ));
            }
        };
        let by = by.or_else(|| detail.by.clone());
        shared.hand_back(&mut detail, by.as_deref(), note, ControlReason::Release);
        Ok(())
    }

    /// A person stops the agent without taking the browser: from AGENT only.
    pub fn pause(&self, by: Option<&str>) -> Result<(), ApiError> {
        let shared = &*self.shared;
        let mut detail = shared.lock();
        let from = shared.state.load(Ordering::Acquire);
        if from != AGENT {
            return Err(wrong_state(format!(
                "the agent can be paused only while it has the browser (the state is {})",
                state_of(from)
            )));
        }
        let now = Instant::now();
        detail.open = Some((shared.timestamp(now), false));
        detail.by = by.map(str::to_owned);
        shared.become_state(&mut detail, PAUSED, by, ControlReason::Pause, now);
        Ok(())
    }

    /// The agent goes on: from PAUSED only.
    pub fn resume(&self, by: Option<&str>) -> Result<(), ApiError> {
        let shared = &*self.shared;
        let mut detail = shared.lock();
        let from = shared.state.load(Ordering::Acquire);
        if from != PAUSED {
            return Err(wrong_state(format!(
                "the agent is not paused (the state is {})",
                state_of(from)
            )));
        }
        let by = by.map(str::to_owned).or_else(|| detail.by.clone());
        let now = Instant::now();
        shared.close_span(&mut detail, ControlReason::Resume, now);
        shared.become_state(
            &mut detail,
            AGENT,
            by.as_deref(),
            ControlReason::Resume,
            now,
        );
        Ok(())
    }

    /// The agent asks for a person: from AGENT only. [`Control::helped`] waits for the answer.
    pub fn ask_for_help(&self, reason: HelpReason, message: &str) -> Result<PendingHelp, ApiError> {
        let shared = &*self.shared;
        let mut detail = shared.lock();
        admitted(shared.state.load(Ordering::Acquire), ToolName::RequestHelp)?;
        let asked = Instant::now();
        let request = HelpRequest {
            reason,
            message: message.to_owned(),
            requested_at_ms: shared.timestamp(asked),
        };
        detail.helps += 1;
        let number = detail.helps;
        let (answer, receive) = oneshot::channel();
        detail.help = Some(Help {
            number,
            request: request.clone(),
            asked,
            answer,
        });
        shared.events.publish(DaemonEvent::HelpRequested {
            reason,
            message: request.message,
            at_ms: request.requested_at_ms,
        });
        shared.become_state(
            &mut detail,
            HELP_REQUESTED,
            None,
            ControlReason::HelpRequested,
            asked,
        );
        Ok(PendingHelp {
            number,
            asked,
            answer: receive,
        })
    }

    /// Waits for the end of a help request: a person took the browser and it came
    /// back, or nobody took it within `limit`. `None` when `cancel` stopped the wait: the
    /// request is then withdrawn, and a person who has the browser by then keeps it.
    pub async fn helped(
        &self,
        mut pending: PendingHelp,
        limit: Duration,
        cancel: &Cancel,
    ) -> Option<Answer> {
        let mut wait_for_arrival = true;
        loop {
            tokio::select! {
                answer = &mut pending.answer => return answer.ok(),
                () = tokio::time::sleep_until(pending.asked + limit), if wait_for_arrival => {
                    // The limit is only for somebody to come. Who came has their own.
                    wait_for_arrival = false;
                    self.shared.nobody_came(pending.number);
                }
                () = cancel.cancelled() => {
                    // Withdrawal drops the sender. If release acquired the lock first,
                    // the answer already belongs to this request and is still there.
                    self.shared.withdraw(pending.number);
                    return pending.answer.await.ok();
                }
            }
        }
    }

    /// Claimed once by the driver when a call has the browser's turn.
    pub fn take_release_time(&self) -> Option<Instant> {
        self.shared.lock().released_at.take()
    }

    /// The time a person had the browser, or had paused the agent, that no call of the agent
    /// has been told of. `Some` once per such time; one atomic read otherwise.
    pub fn handed_back(&self) -> Option<HumanSpan> {
        if !self.shared.untold.swap(false, Ordering::AcqRel) {
            return None;
        }
        self.shared.lock().back.take()
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Detail> {
        self.detail.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Convert the instant sampled once under the control lock. A second
    /// clock read could put the state and its history on different milliseconds.
    fn timestamp(&self, at: Instant) -> u64 {
        self.born_ms + millis(at.saturating_duration_since(self.born))
    }

    /// HUMAN begins.
    fn taken(&self, detail: &mut Detail, by: Option<&str>, link: Option<Link>) {
        let now = Instant::now();
        // A pause that becomes a take is one time without the agent.
        let began = detail
            .open
            .map_or_else(|| self.timestamp(now), |(began, _)| began);
        detail.open = Some((began, true));
        detail.by = by.map(str::to_owned);
        self.input_at.store(
            millis(now.saturating_duration_since(self.born)),
            Ordering::Release,
        );
        self.holder
            .store(link.map_or(0, |link| link.token.0), Ordering::Release);
        detail.link_ends_ms = link.map(|link| link.expires_at_ms);
        self.become_state(detail, HUMAN, by, ControlReason::Take, now);
    }

    /// Sets the state under the lock and tells everyone.
    fn become_state(
        &self,
        detail: &mut Detail,
        to: u8,
        by: Option<&str>,
        reason: ControlReason,
        at: Instant,
    ) {
        let from = self.state.swap(to, Ordering::AcqRel);
        // Counted after the state is set: a call that reads the count and then the state
        // either is refused by the state or sees the count move later. The other order
        // would let a call note a take it was never refused for.
        match to {
            HUMAN => {
                self.people.fetch_add(ONE_TAKE, Ordering::AcqRel);
            }
            PAUSED => {
                self.people.fetch_add(1, Ordering::AcqRel);
            }
            _ => {}
        }
        if to != HUMAN {
            self.holder.store(0, Ordering::Release);
            detail.link_ends_ms = None;
        }
        detail.since_ms = self.timestamp(at);
        if to == AGENT {
            detail.by = None;
        }
        let (from, to) = (state_of(from), state_of(to));
        tracing::info!(%from, %to, ?reason, "control");
        self.events.publish(DaemonEvent::ControlChanged {
            from,
            to,
            by: by.map(str::to_owned),
            reason,
            at_ms: detail.since_ms,
        });
        self.changed.notify_waiters();
        let wakes = self.wakes.lock().unwrap_or_else(PoisonError::into_inner);
        for wake in wakes.iter() {
            wake();
        }
    }

    /// Ends the time without the agent that lasts now, for the next call of the agent to be
    /// told of. A time no call was told of before this one began is told with it.
    fn close_span(
        &self,
        detail: &mut Detail,
        ended: ControlReason,
        at: Instant,
    ) -> Option<HumanSpan> {
        let (from_ms, held) = detail.open.take()?;
        let span = HumanSpan {
            from_ms,
            to_ms: self.timestamp(at),
            by: detail.by.clone(),
            held,
            ended,
        };
        detail.last_human = Some(span.clone());
        let told = match detail.back.take() {
            Some(earlier) => HumanSpan {
                from_ms: earlier.from_ms,
                held: earlier.held || held,
                ..span.clone()
            },
            None => span.clone(),
        };
        detail.back = Some(told);
        self.untold.store(true, Ordering::Release);
        if let Some(trace) = &self.trace {
            trace.human(span.clone());
        }
        Some(span)
    }

    /// HUMAN ends: the person handed the browser back, or sent nothing for too long.
    fn hand_back(
        &self,
        detail: &mut Detail,
        by: Option<&str>,
        note: Option<&str>,
        why: ControlReason,
    ) {
        let holder = detail.by.clone();
        let now = Instant::now();
        detail.released_at = Some(now);
        self.close_span(detail, why, now);
        let answered = detail.help.take().map(|help| {
            let by = by.or(holder.as_deref()).unwrap_or("a person").to_owned();
            let waited_ms = millis(now.saturating_duration_since(help.asked));
            // The person did not hand it back: the limit without input passed, or their
            // link stopped working; either way it is since their last input that counts.
            let data = if why == ControlReason::Idle {
                HelpData::LeftIdle {
                    by,
                    waited_ms,
                    idle_ms: millis(self.idle),
                }
            } else if matches!(why, ControlReason::Left | ControlReason::Revoked) {
                let last = Duration::from_millis(self.input_at.load(Ordering::Acquire));
                HelpData::LeftIdle {
                    by,
                    waited_ms,
                    idle_ms: millis(
                        now.saturating_duration_since(self.born)
                            .saturating_sub(last),
                    ),
                }
            } else {
                HelpData::HandedBack {
                    by,
                    waited_ms,
                    note: note.map(str::to_owned),
                    site: None,
                }
            };
            let span = detail.back.take();
            self.untold.store(false, Ordering::Release);
            (help.answer, Answer { data, span })
        });
        self.become_state(detail, AGENT, by, why, now);
        if let Some((sender, answer)) = answered {
            let _ = sender.send(answer);
        }
    }

    /// The limit of help request `number` passed. Nothing happens if somebody took the
    /// browser in the meantime.
    fn nobody_came(&self, number: u64) {
        let mut detail = self.lock();
        if self.state.load(Ordering::Acquire) != HELP_REQUESTED {
            return;
        }
        let Some(help) = detail.help.take_if(|help| help.number == number) else {
            return;
        };
        let now = Instant::now();
        let waited_ms = millis(now.saturating_duration_since(help.asked));
        self.become_state(&mut detail, AGENT, None, ControlReason::HelpTimeout, now);
        let _ = help.answer.send(Answer {
            data: HelpData::NobodyCame { waited_ms },
            span: None,
        });
    }

    /// The call that asked for help `number` was cancelled. Before anybody came, the state
    /// goes back to AGENT. A person who took the browser by then keeps it, and whoever
    /// follows the events is told that the request is gone, with an event in which the
    /// state stays what it is: a view would otherwise go on showing what the agent asked
    /// for, and the note of the hand-back would be written to nobody.
    fn withdraw(&self, number: u64) {
        let mut detail = self.lock();
        if detail.help.take_if(|help| help.number == number).is_none() {
            return;
        }
        let state = self.state.load(Ordering::Acquire);
        let now = Instant::now();
        if state == HELP_REQUESTED {
            self.become_state(&mut detail, AGENT, None, ControlReason::HelpWithdrawn, now);
        } else {
            let state = state_of(state);
            tracing::info!(%state, "a help request was withdrawn while a person has the browser");
            self.events.publish(DaemonEvent::ControlChanged {
                from: state,
                to: state,
                by: detail.by.clone(),
                reason: ControlReason::HelpWithdrawn,
                at_ms: self.timestamp(now),
            });
        }
    }

    /// If a person has the browser and has sent nothing for the limit, takes it back; and
    /// if their live token has expired and none of its connections is open, takes it back
    /// too, since nobody can type or hand back with that link any more. Returns when to
    /// look again while a person has it.
    fn idle_check(&self) -> Option<Instant> {
        let mut detail = self.lock();
        // Such a request keeps its own time: its end clears the tab first.
        if self.state.load(Ordering::Acquire) != HUMAN || detail.input {
            return None;
        }
        let last = Duration::from_millis(self.input_at.load(Ordering::Acquire));
        let due = self.born + last + self.idle;
        let now = Instant::now();
        if now >= due {
            self.hand_back(&mut detail, None, None, ControlReason::Idle);
            return None;
        }
        let holder = self.holder.load(Ordering::Acquire);
        let Some(ends_ms) = detail
            .link_ends_ms
            .filter(|_| !detail.connected.contains(&holder))
        else {
            return Some(due);
        };
        let ends = self.born + Duration::from_millis(ends_ms.saturating_sub(self.born_ms));
        if now >= ends {
            self.hand_back(&mut detail, None, None, ControlReason::Left);
            return None;
        }
        Some(due.min(ends))
    }
}

/// While a person has the browser: one timer, set for when the limit without input would
/// pass, and set again when it fires and input came in the meantime. A closed connection
/// sends no input, so it is waited out like a person who went away.
async fn watch_for_idle(shared: Arc<Shared>) {
    loop {
        let changed = shared.changed.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        match shared.idle_check() {
            Some(due) => {
                tokio::select! {
                    () = tokio::time::sleep_until(due) => {}
                    () = &mut changed => {}
                }
            }
            None => changed.await,
        }
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// The wall clock, in milliseconds since the Unix epoch.
pub fn wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, millis)
}

#[cfg(test)]
mod tests {
    use tokio::sync::broadcast::Receiver;

    use super::*;

    const IDLE: Duration = Duration::from_secs(60);
    const HOLDER: LiveTokenId = LiveTokenId(7);

    /// The holder's live token, which never expires.
    fn link() -> Link {
        Link {
            token: HOLDER,
            expires_at_ms: u64::MAX,
        }
    }

    fn control() -> (Control, Receiver<Arc<DaemonEvent>>) {
        let events = Events::default();
        let heard = events.listen();
        (Control::new(Some(IDLE), events, None), heard)
    }

    #[tokio::test(start_paused = true)]
    async fn a_native_take_requires_explicit_release_even_without_input() {
        let control = Control::new(None, Events::default(), None);
        control.take(Some("desktop"), None).unwrap();
        tokio::time::advance(Duration::from_hours(24)).await;
        assert_eq!(control.state(), ControlState::Human);
        assert_eq!(
            control.admit(ToolName::Snapshot).unwrap_err().code,
            ErrorCode::HumanInControl
        );
        control
            .release(Releaser::Scope(Some("desktop")), None)
            .unwrap();
        assert_eq!(control.state(), ControlState::Agent);
    }

    #[tokio::test]
    async fn a_handoff_uses_the_same_instant_for_state_events_and_history() {
        let (control, mut heard) = control();
        let mut transition = || {
            let state = control.view();
            let event = heard.try_recv().unwrap();
            let DaemonEvent::ControlChanged { at_ms, .. } = &*event else {
                panic!("expected a control change");
            };
            assert_eq!(*at_ms, state.since_ms);
            state
        };
        // Exercise real millisecond boundaries without assuming how fast the
        // clock advances. Compare recorded values, never elapsed test time.
        for _ in 0..4096 {
            control.take(Some("operator"), None).unwrap();
            let take = transition();
            control.release(Releaser::Scope(None), None).unwrap();
            let release = transition();
            let span = release.last_human.unwrap();
            assert_eq!(span.from_ms, take.since_ms);
            assert_eq!(span.to_ms, release.since_ms);
        }
    }

    #[tokio::test]
    async fn the_same_visible_state_after_a_handoff_is_a_different_turn() {
        let control = Control::new(None, Events::default(), None);
        control.take_checked(None, None, Some(0)).unwrap();
        control
            .release_checked(Releaser::Scope(None), None, Some(1))
            .unwrap();
        let old_take = control.take_checked(None, None, Some(0)).unwrap_err();
        assert_eq!(old_take.code, ErrorCode::WrongState);
        assert_eq!(control.state(), ControlState::Agent);
        control.take_checked(None, None, Some(1)).unwrap();
        assert_eq!(
            control.human_turn(Some(1)).unwrap_err().code,
            ErrorCode::WrongState
        );
        assert_eq!(control.human_turn(Some(2)).unwrap(), 2);
        assert_eq!(control.state(), ControlState::Human);
    }

    /// The changes of state published so far, as (from, to, reason).
    fn changes(
        heard: &mut Receiver<Arc<DaemonEvent>>,
    ) -> Vec<(ControlState, ControlState, ControlReason)> {
        let mut changes = Vec::new();
        while let Ok(event) = heard.try_recv() {
            if let DaemonEvent::ControlChanged {
                from, to, reason, ..
            } = &*event
            {
                changes.push((*from, *to, *reason));
            }
        }
        changes
    }

    /// Lets the tasks that can run do so, without letting time pass.
    async fn settle() {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    }

    async fn pass(time: Duration) {
        tokio::time::advance(time).await;
        settle().await;
    }

    fn ask(control: &Control) -> Result<PendingHelp, ApiError> {
        control.ask_for_help(HelpReason::SignIn, "로그인해 주세요")
    }

    /// A control in `state`, reached the shortest way.
    fn in_state(state: ControlState) -> Control {
        let (control, _) = control();
        match state {
            ControlState::Agent => {}
            ControlState::HelpRequested => {
                ask(&control).unwrap();
            }
            ControlState::Human => control.take(Some("김철수"), Some(link())).unwrap(),
            ControlState::Paused => control.pause(Some("김철수")).unwrap(),
        }
        assert_eq!(control.state(), state);
        control
    }

    /// The diagram of §6.1 with PAUSED -> HUMAN: these transitions, and no other.
    #[tokio::test(start_paused = true)]
    async fn the_transitions_of_the_diagram_are_made_and_every_other_is_refused() {
        use ControlState::{Agent, HelpRequested, Human, Paused};
        type Attempt = fn(&Control) -> Result<(), ApiError>;
        let attempts: [(&str, Attempt); 5] = [
            ("take", |control| control.take(Some("이영희"), None)),
            ("release", |control| {
                control.release(Releaser::Scope(None), None)
            }),
            ("pause", |control| control.pause(None)),
            ("resume", |control| control.resume(None)),
            ("request_help", |control| ask(control).map(drop)),
        ];
        let allowed = [
            (Agent, "take", Human),
            (Agent, "pause", Paused),
            (Agent, "request_help", HelpRequested),
            (HelpRequested, "take", Human),
            (Human, "release", Agent),
            (Paused, "take", Human),
            (Paused, "resume", Agent),
        ];
        for from in [Agent, HelpRequested, Human, Paused] {
            for (name, attempt) in attempts {
                let control = in_state(from);
                let to = allowed
                    .iter()
                    .find(|(state, action, _)| *state == from && *action == name)
                    .map(|(_, _, to)| *to);
                match (attempt(&control), to) {
                    (Ok(()), Some(to)) => assert_eq!(control.state(), to, "{from} {name}"),
                    (Err(refused), None) => {
                        let code = match (name, from) {
                            ("request_help", Paused) => ErrorCode::Paused,
                            ("request_help", _) => ErrorCode::HumanInControl,
                            _ => ErrorCode::WrongState,
                        };
                        assert_eq!(refused.code, code, "{from} {name}: {refused}");
                        assert_eq!(control.state(), from, "{from} {name} changed the state");
                    }
                    (made, to) => panic!("{from} {name}: {made:?}, expected {to:?}"),
                }
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_agent_is_told_what_it_may_do_in_each_state() {
        use ToolName::{Act, Extract, Find, RequestHelp, Snapshot};
        for tool in [Snapshot, Act, Find, Extract, RequestHelp] {
            assert_eq!(in_state(ControlState::Agent).admit(tool), Ok(()));
            let human = in_state(ControlState::Human).admit(tool).unwrap_err();
            assert_eq!(human.code, ErrorCode::HumanInControl, "{tool:?}");
            let paused = in_state(ControlState::Paused).admit(tool).unwrap_err();
            assert_eq!(paused.code, ErrorCode::Paused, "{tool:?}");
            let waiting = in_state(ControlState::HelpRequested).admit(tool);
            if tool == Snapshot {
                assert_eq!(waiting, Ok(()));
            } else {
                assert_eq!(waiting.unwrap_err().code, ErrorCode::HumanInControl);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn input_passes_only_from_the_holder_and_only_while_it_holds() {
        let (control, _) = control();
        let other = LiveTokenId(8);
        assert!(!control.may_send(HOLDER));
        control.take(Some("김철수"), Some(link())).unwrap();
        assert!(control.may_send(HOLDER) && !control.may_send(other));
        assert!(!control.may_send(LiveTokenId(0)));
        assert_eq!(control.view().holder_live_token, Some(HOLDER));
        // Another token does not hand back what it does not hold; the control scope does.
        let refused = control.release(Releaser::Token(other), None).unwrap_err();
        assert_eq!(refused.code, ErrorCode::Forbidden);
        control.release(Releaser::Token(HOLDER), None).unwrap();
        assert!(!control.may_send(HOLDER));
        // Taken without a token: a person has the browser and nobody types through the view.
        control.take(Some("김철수"), None).unwrap();
        assert!(!control.may_send(HOLDER) && !control.may_send(LiveTokenId(0)));
        assert_eq!(control.view().holder_live_token, None);
        control
            .release(Releaser::Scope(Some("서버")), None)
            .unwrap();
        // A pause gives nobody input.
        control.pause(None).unwrap();
        assert!(!control.may_send(HOLDER));
    }

    #[tokio::test(start_paused = true)]
    async fn a_person_who_sends_nothing_loses_the_browser_and_input_keeps_it() {
        use ControlState::{Agent, Human};
        let (control, mut heard) = control();
        control.take(Some("김철수"), Some(link())).unwrap();
        pass(Duration::from_secs(59)).await;
        control.input_seen(HOLDER);
        // Input of somebody else does not count.
        pass(Duration::from_secs(30)).await;
        control.input_seen(LiveTokenId(8));
        pass(Duration::from_secs(29)).await;
        assert_eq!(control.state(), ControlState::Human);
        pass(Duration::from_secs(1)).await;
        assert_eq!(control.state(), ControlState::Agent);
        assert_eq!(
            changes(&mut heard),
            [
                (Agent, Human, ControlReason::Take),
                (Human, Agent, ControlReason::Idle)
            ]
        );
        let span = control.handed_back().unwrap();
        assert_eq!(span.ended, ControlReason::Idle);
        assert_eq!(span.by.as_deref(), Some("김철수"));
        assert_eq!(span.to_ms - span.from_ms, 2 * 60_000 - 1_000);
        assert_eq!(control.view().last_human, Some(span));
        // The watch goes on for whoever takes the browser next.
        control.take(None, None).unwrap();
        pass(IDLE).await;
        assert_eq!(control.state(), ControlState::Agent);
    }

    /// The call that asked, as the daemon runs it.
    fn waiting(
        control: &Control,
        limit: Duration,
    ) -> (tokio::task::JoinHandle<Option<Answer>>, Cancel) {
        let pending = ask(control).unwrap();
        let cancel = Cancel::new();
        let (control, stop) = (control.clone(), cancel.clone());
        let call = tokio::spawn(async move { control.helped(pending, limit, &stop).await });
        (call, cancel)
    }

    #[tokio::test(start_paused = true)]
    async fn consecutive_handoffs_keep_their_own_answers_until_each_call_wakes() {
        let (control, _) = control();
        let first = ask(&control).unwrap();
        control.take(Some("Ada"), None).unwrap();
        control
            .release(Releaser::Scope(None), Some("first"))
            .unwrap();
        let second = ask(&control).unwrap();
        control.take(Some("Bea"), None).unwrap();
        control
            .release(Releaser::Scope(None), Some("second"))
            .unwrap();

        // Neither waiting task has run between the two hand-offs.
        for (request, by, note) in [(second, "Bea", "second"), (first, "Ada", "first")] {
            let answer = control.helped(request, IDLE, &Cancel::new()).await.unwrap();
            assert_eq!(answer.span.unwrap().by.as_deref(), Some(by));
            assert_eq!(
                answer.data,
                HelpData::HandedBack {
                    by: by.to_owned(),
                    waited_ms: 0,
                    note: Some(note.to_owned()),
                    site: None,
                }
            );
        }
        assert!(control.handed_back().is_none());
        assert_eq!(control.take_release_time(), Some(Instant::now()));
        assert!(control.take_release_time().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn cancelling_after_release_keeps_the_completed_answer() {
        let (control, _) = control();
        let (call, cancel) = waiting(&control, IDLE);
        settle().await;
        control.take(Some("Ada"), None).unwrap();
        control
            .release(Releaser::Scope(None), Some("done"))
            .unwrap();
        // The waiting task has not run yet. Its caller cancels while the answer is ready.
        assert!(cancel.cancel());
        let answer = call.await.unwrap().unwrap();
        assert_eq!(answer.span.unwrap().by.as_deref(), Some("Ada"));
        assert!(matches!(
            answer.data,
            HelpData::HandedBack { note: Some(note), .. } if note == "done"
        ));
        assert!(control.handed_back().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn help_ends_when_the_person_hands_the_browser_back() {
        use ControlState::{Agent, HelpRequested, Human};
        let (control, mut heard) = control();
        let (call, _cancel) = waiting(&control, Duration::from_secs(10));
        settle().await;
        assert_eq!(control.view().help.unwrap().message, "로그인해 주세요");
        pass(Duration::from_secs(5)).await;
        control.take(Some("김철수"), Some(link())).unwrap();
        // Who came has the idle limit, not the limit for somebody to come.
        pass(Duration::from_secs(30)).await;
        assert!(!call.is_finished());
        control
            .release(Releaser::Token(HOLDER), Some("로그인했어요"))
            .unwrap();
        let Answer { data, span } = call.await.unwrap().unwrap();
        assert_eq!(
            data,
            HelpData::HandedBack {
                by: "김철수".to_owned(),
                waited_ms: 35_000,
                note: Some("로그인했어요".to_owned()),
                site: None,
            }
        );
        assert_eq!(
            changes(&mut heard),
            [
                (Agent, HelpRequested, ControlReason::HelpRequested),
                (HelpRequested, Human, ControlReason::Take),
                (Human, Agent, ControlReason::Release)
            ]
        );
        assert_eq!(control.view().help, None);
        // The time is told once.
        let span = span.unwrap();
        assert_eq!((span.held, span.to_ms - span.from_ms), (true, 30_000));
        assert_eq!(control.handed_back(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn help_ends_when_nobody_comes_or_the_person_goes_away() {
        let (control, mut heard) = control();
        let (call, _cancel) = waiting(&control, Duration::from_secs(10));
        // Nothing else can run: the clock goes on to the limit.
        let Answer { data, span } = call.await.unwrap().unwrap();
        assert!(span.is_none());
        assert_eq!(data, HelpData::NobodyCame { waited_ms: 10_000 });
        assert_eq!(control.state(), ControlState::Agent);
        assert_eq!(
            changes(&mut heard).last().unwrap().2,
            ControlReason::HelpTimeout
        );
        assert_eq!(control.handed_back(), None, "nobody had the browser");

        let (call, _cancel) = waiting(&control, Duration::from_secs(10));
        pass(Duration::from_secs(9)).await;
        control.take(Some("김철수"), Some(link())).unwrap();
        let Answer { data, span } = call.await.unwrap().unwrap();
        assert_eq!(
            data,
            HelpData::LeftIdle {
                by: "김철수".to_owned(),
                waited_ms: 69_000,
                idle_ms: 60_000,
            }
        );
        assert_eq!(span.unwrap().ended, ControlReason::Idle);
        assert_eq!(control.handed_back(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_help_request_is_withdrawn_and_a_person_keeps_what_they_took() {
        let (control, mut heard) = control();
        let (call, cancel) = waiting(&control, Duration::from_secs(10));
        settle().await;
        assert!(cancel.cancel());
        assert!(call.await.unwrap().is_none());
        assert_eq!(control.state(), ControlState::Agent);
        assert_eq!(
            changes(&mut heard).last().unwrap().2,
            ControlReason::HelpWithdrawn
        );
        assert_eq!(control.view().help, None);

        let (call, cancel) = waiting(&control, Duration::from_secs(10));
        settle().await;
        control.take(Some("김철수"), Some(link())).unwrap();
        changes(&mut heard);
        assert!(cancel.cancel());
        assert!(call.await.unwrap().is_none());
        assert_eq!(control.state(), ControlState::Human);
        assert!(control.may_send(HOLDER));
        // The state stays, and whoever follows the events is told that the request is gone.
        assert_eq!(
            changes(&mut heard),
            [(
                ControlState::Human,
                ControlState::Human,
                ControlReason::HelpWithdrawn
            )]
        );
        assert_eq!(control.view().help, None);
        // This hand-back goes to the next browser call, not to the cancelled help request.
        control.release(Releaser::Token(HOLDER), None).unwrap();
        assert_eq!(control.take_release_time(), Some(Instant::now()));
        assert_eq!(control.handed_back().unwrap().ended, ControlReason::Release);
        assert!(control.handed_back().is_none());
        let (call, _cancel) = waiting(&control, Duration::from_secs(10));
        assert_eq!(
            call.await.unwrap().map(|answer| answer.data),
            Some(HelpData::NobodyCame { waited_ms: 10_000 })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn only_the_last_return_of_input_sets_the_wait_for_the_next_turn() {
        let (control, _) = control();
        for _ in 0..2 {
            control.take(None, None).unwrap();
            pass(Duration::from_millis(25)).await;
            control.release(Releaser::Scope(None), None).unwrap();
        }
        let released = Instant::now();
        control.pause(None).unwrap();
        pass(Duration::from_millis(75)).await;
        control.resume(None).unwrap();

        // The reported span extends to the resume. The input wait still starts
        // at the last release, even when the span has already been reported.
        assert_eq!(control.handed_back().unwrap().ended, ControlReason::Resume);
        assert_eq!(control.take_release_time(), Some(released));
        assert_eq!(control.take_release_time(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn the_time_without_the_agent_is_told_once_and_as_one() {
        let (control, _) = control();
        assert_eq!(control.handed_back(), None);
        control.pause(Some("김철수")).unwrap();
        let first_pause = control.view().since_ms;
        pass(Duration::from_secs(5)).await;
        control.resume(None).unwrap();
        let resumed = control.view();
        let first = resumed.last_human.unwrap();
        assert_eq!(
            (first.from_ms, first.to_ms),
            (first_pause, resumed.since_ms)
        );
        // Before the agent made a call, the same person takes the browser from a new pause.
        pass(Duration::from_secs(1)).await;
        control.pause(Some("김철수")).unwrap();
        let second_pause = control.view().since_ms;
        pass(Duration::from_secs(2)).await;
        control.take(Some("김철수"), Some(link())).unwrap();
        pass(Duration::from_secs(3)).await;
        control.release(Releaser::Token(HOLDER), None).unwrap();
        let span = control.handed_back().unwrap();
        assert_eq!(span.to_ms - span.from_ms, 11_000, "from the first pause on");
        assert!(span.held);
        assert_eq!(span.ended, ControlReason::Release);
        assert_eq!(control.handed_back(), None);
        // What `GET /v1/state` shows is the last time by itself.
        let last = control.view().last_human.unwrap();
        assert_eq!(last.from_ms, second_pause);
        assert_eq!(last.to_ms - last.from_ms, 5_000);
    }

    /// A call of the agent sees that a person came between it and the browser, also when
    /// they have gone again, by a count that only goes up; and whoever waits is woken at
    /// every change, not at its next look.
    #[tokio::test(start_paused = true)]
    async fn people_are_counted_and_every_change_wakes_who_listens() {
        let (control, _) = control();
        let woken = Arc::new(AtomicU64::new(0));
        let wake = Arc::clone(&woken);
        control.on_change(Box::new(move || {
            wake.fetch_add(1, Ordering::Relaxed);
        }));
        let count = |control: &Control| {
            let people = control.people();
            (people.takes, people.pauses, woken.load(Ordering::Relaxed))
        };
        assert_eq!(count(&control), (0, 0, 0));
        control.take(None, None).unwrap();
        assert_eq!(count(&control), (1, 0, 1));
        control.release(Releaser::Scope(None), None).unwrap();
        assert_eq!(
            count(&control),
            (1, 0, 2),
            "a hand-back is not a person coming"
        );
        control.pause(None).unwrap();
        assert_eq!(count(&control), (1, 1, 3));
        control.take(None, Some(link())).unwrap();
        assert_eq!(count(&control), (2, 1, 4), "a take from a pause is a take");
        control.release(Releaser::Token(HOLDER), None).unwrap();
        ask(&control).unwrap();
        assert_eq!(
            count(&control),
            (2, 1, 6),
            "a request for help is no person yet"
        );
    }

    /// A person whose live token has expired and who has no connection open cannot type
    /// and cannot hand back with their link: the browser goes back to the agent at once,
    /// not after the idle limit. While a connection of the expired token is open, they keep
    /// it; a person who took the browser without a live token is only ever idle.
    #[tokio::test(start_paused = true)]
    async fn a_holder_whose_link_has_expired_and_who_is_gone_loses_the_browser() {
        let expiring = |control: &Control| {
            Some(Link {
                token: HOLDER,
                expires_at_ms: control.view().since_ms + 10_000,
            })
        };
        // Connected past the expiry: theirs until the connection closes.
        {
            let (control, mut heard) = control();
            control.connection_opened(HOLDER);
            control.connection_opened(LiveTokenId(8));
            control.take(Some("김철수"), expiring(&control)).unwrap();
            pass(Duration::from_secs(15)).await;
            assert_eq!(control.state(), ControlState::Human);
            control.connection_closed(LiveTokenId(8));
            settle().await;
            assert_eq!(control.state(), ControlState::Human, "another's connection");
            control.connection_closed(HOLDER);
            settle().await;
            assert_eq!(control.state(), ControlState::Agent);
            assert_eq!(
                changes(&mut heard).last().unwrap(),
                &(
                    ControlState::Human,
                    ControlState::Agent,
                    ControlReason::Left
                )
            );
            let span = control.handed_back().unwrap();
            assert_eq!(
                (span.ended, span.by.as_deref()),
                (ControlReason::Left, Some("김철수"))
            );
        }
        // Gone before the expiry: theirs until the link expires, since they may come back.
        {
            let (control, _) = control();
            control.connection_opened(HOLDER);
            control.take(Some("김철수"), expiring(&control)).unwrap();
            pass(Duration::from_secs(3)).await;
            control.connection_closed(HOLDER);
            pass(Duration::from_secs(6)).await;
            assert_eq!(control.state(), ControlState::Human);
            pass(Duration::from_secs(1)).await;
            assert_eq!(control.state(), ControlState::Agent);
            assert_eq!(
                control.view().last_human.unwrap().ended,
                ControlReason::Left
            );
        }
        // Never connected, and no link at all.
        let (control, _) = control();
        control.take(Some("김철수"), expiring(&control)).unwrap();
        pass(Duration::from_secs(9)).await;
        assert_eq!(control.state(), ControlState::Human);
        pass(Duration::from_secs(1)).await;
        assert_eq!(control.state(), ControlState::Agent);
        control.take(Some("김철수"), None).unwrap();
        pass(Duration::from_secs(59)).await;
        assert_eq!(control.state(), ControlState::Human);
        pass(Duration::from_secs(1)).await;
        assert_eq!(
            control.view().last_human.unwrap().ended,
            ControlReason::Idle
        );
    }

    /// `DELETE /v1/live-tokens/{id}` of the token that holds the browser: the browser goes
    /// back to the agent, and a help request that waited says the person left.
    #[tokio::test(start_paused = true)]
    async fn a_holder_whose_link_is_revoked_loses_the_browser() {
        let (control, mut heard) = control();
        let (call, _cancel) = waiting(&control, Duration::from_secs(10));
        settle().await;
        control.take(Some("김철수"), Some(link())).unwrap();
        pass(Duration::from_secs(4)).await;
        assert!(!control.revoked(LiveTokenId(8)), "not the holder's");
        assert_eq!(control.state(), ControlState::Human);
        assert!(control.revoked(HOLDER));
        assert_eq!(control.state(), ControlState::Agent);
        assert!(!control.may_send(HOLDER));
        assert_eq!(
            changes(&mut heard).last().unwrap().2,
            ControlReason::Revoked
        );
        assert_eq!(
            call.await.unwrap().map(|answer| answer.data),
            Some(HelpData::LeftIdle {
                by: "김철수".to_owned(),
                waited_ms: 4_000,
                idle_ms: 4_000,
            })
        );
        assert!(!control.revoked(HOLDER), "nobody has the browser");
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_for_help_is_published_with_what_it_asks() {
        let (control, mut heard) = control();
        ask(&control).unwrap();
        let Ok(event) = heard.try_recv() else {
            panic!("nothing was published");
        };
        let DaemonEvent::HelpRequested {
            reason,
            message,
            at_ms,
        } = &*event
        else {
            panic!("{event:?}");
        };
        assert_eq!(
            (*reason, message.as_str()),
            (HelpReason::SignIn, "로그인해 주세요")
        );
        let waiting = control.view();
        assert_eq!(waiting.since_ms, *at_ms);
        assert_eq!(waiting.help.unwrap().requested_at_ms, *at_ms);
        // Who took the browser is in the event; the log has no names.
        control.take(Some("김철수"), None).unwrap();
        let by = std::iter::from_fn(|| heard.try_recv().ok()).find_map(|event| match &*event {
            DaemonEvent::ControlChanged {
                to: ControlState::Human,
                by,
                ..
            } => by.clone(),
            _ => None,
        });
        assert_eq!(by.as_deref(), Some("김철수"));
    }
}
