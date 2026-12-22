//! The client: sends commands, matches answers to their callers, hands events to subscribers.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use std::borrow::Cow;

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

use crate::CdpError;
use crate::frame::{Frame, FrameReader};
use crate::message::{Envelope, Event, ProtocolError, Reply};
use crate::pipe::Transport;
use crate::protocol::{Command, SessionId};

/// The event that says a session is gone.
const DETACHED: &str = "Target.detachedFromTarget";

#[derive(Debug, Clone)]
pub struct CdpOptions {
    /// How long a command may wait for its answer.
    pub command_timeout: Duration,
    /// The largest message accepted from the browser. A larger one is read past and dropped:
    /// the command it answers fails with [`CdpError::TooLarge`], an event is lost with a
    /// warning. Chromium applies 100 MB in the other direction.
    pub max_message_bytes: usize,
}

impl Default for CdpOptions {
    fn default() -> Self {
        Self {
            command_timeout: Duration::from_secs(30),
            max_message_bytes: 128 * 1024 * 1024,
        }
    }
}

/// A connection to one browser. Clones share it; when the last clone is dropped the client's
/// end of the pipe is closed, and Chromium exits when that happens.
#[derive(Clone)]
pub struct Cdp {
    inner: Arc<Handle>,
}

struct Handle {
    shared: Arc<Shared>,
    outgoing: mpsc::UnboundedSender<Vec<u8>>,
    transport: [AbortHandle; 2],
    next_id: AtomicU64,
    command_timeout: Duration,
    max_message_bytes: usize,
}

impl Handle {
    fn disconnect(&self) {
        self.shared.close();
        for task in &self.transport {
            task.abort();
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // Closing the outgoing queue alone cannot wake a blocked read or write.
        self.disconnect();
    }
}

/// What the reader task and the callers both touch.
#[derive(Default)]
struct Shared {
    pending: Mutex<Pending>,
    subscribers: Mutex<Subscribers>,
}

/// What became of a command.
enum Answer {
    Reply(Reply),
    Error(ProtocolError),
    /// Its session detached; no answer will come.
    Detached,
    /// The answer was over the limit and was dropped.
    TooLarge,
}

#[derive(Default)]
struct Pending {
    closed: bool,
    waiting: HashMap<u64, Waiter>,
}

/// A caller that waits for the answer to one command.
struct Waiter {
    answer: oneshot::Sender<Answer>,
    /// The answer's arrival is also told to the subscribers of every session.
    marked: bool,
    /// The session the command went to.
    session: Option<SessionId>,
}

#[derive(Default)]
struct Subscribers {
    closed: bool,
    /// Events of the browser target itself, which carry no `sessionId`.
    browser: Vec<mpsc::UnboundedSender<Event>>,
    sessions: HashMap<Box<str>, Vec<mpsc::UnboundedSender<Event>>>,
    /// Subscribers to every event of every session.
    all: Vec<mpsc::UnboundedSender<Event>>,
}

/// Events in the order the browser sent them: those of one session, or with
/// [`Cdp::subscribe_all`] those of every session. Ends when the connection closes.
///
/// The queue has no bound, because the reader must never wait for a subscriber: a full queue
/// would also hold back the answers to commands. A subscriber keeps it short by doing only
/// quick work per event.
pub struct Events(mpsc::UnboundedReceiver<Event>);

impl Events {
    pub async fn next(&mut self) -> Option<Event> {
        self.0.recv().await
    }

    /// The next event that has already arrived, without waiting.
    pub fn try_next(&mut self) -> Option<Event> {
        self.0.try_recv().ok()
    }
}

impl Cdp {
    /// Starts the reader and writer tasks on the current Tokio runtime.
    pub fn start<T: Transport>(transport: T, options: &CdpOptions) -> io::Result<Self> {
        let (read, write) = transport.into_halves()?;
        Ok(Self::from_halves(read, write, options))
    }

    pub(crate) fn from_halves<R, W>(read: R, write: W, options: &CdpOptions) -> Self
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let shared = Arc::new(Shared::default());
        let (outgoing, queue) = mpsc::unbounded_channel();
        let reader = tokio::spawn(read_loop(
            FrameReader::new(read, options.max_message_bytes),
            Arc::clone(&shared),
        ));
        let writer = tokio::spawn(write_loop(write, queue, Arc::clone(&shared)));
        Self {
            inner: Arc::new(Handle {
                shared,
                outgoing,
                transport: [reader.abort_handle(), writer.abort_handle()],
                next_id: AtomicU64::new(1),
                command_timeout: options.command_timeout,
                max_message_bytes: options.max_message_bytes,
            }),
        }
    }

    /// Stop both halves of this connection, including any unresponsive peer,
    /// and fail outstanding calls on all clones. Send Browser.close first if
    /// graceful shutdown is desired. Unsent messages are discarded.
    pub fn disconnect(&self) {
        self.inner.disconnect();
    }

    /// Sends a typed command, to the browser target when `session` is `None`.
    pub async fn call<C: Command>(
        &self,
        session: Option<&SessionId>,
        command: &C,
    ) -> Result<C::Response, CdpError> {
        let reply = self.call_raw(session, C::METHOD, command).await?;
        reply.decode().map_err(|source| CdpError::Decode {
            method: C::METHOD.to_owned(),
            source,
        })
    }

    /// Sends any command and returns its result as JSON.
    pub async fn call_raw<P: Serialize + ?Sized>(
        &self,
        session: Option<&SessionId>,
        method: &str,
        params: &P,
    ) -> Result<Reply, CdpError> {
        let (_, answer) = self.exchange(session, method, params, false).await?;
        answer.map_err(|error| CdpError::Protocol {
            method: method.to_owned(),
            code: error.code,
            message: error.message,
        })
    }

    /// Sends a typed command and does not wait for its answer, which is dropped when it
    /// comes. For a command that must go out although the browser may not answer it for a
    /// long time, such as the release of a key while a dialog holds the page.
    pub fn send<C: Command>(
        &self,
        session: Option<&SessionId>,
        command: &C,
    ) -> Result<(), CdpError> {
        if lock(&self.inner.shared.pending).closed {
            return Err(CdpError::Closed);
        }
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let message =
            encode(id, C::METHOD, session, command).map_err(|source| CdpError::Encode {
                method: C::METHOD.to_owned(),
                source,
            })?;
        self.inner
            .outgoing
            .send(message)
            .map_err(|_| CdpError::Closed)
    }

    /// Sends a command whose answer is also marked in the event stream: when the answer
    /// arrives, every [`Cdp::subscribe_all`] subscriber gets a mark ([`Event::mark`]) with the
    /// number returned here, behind every event the browser sent before the answer. A
    /// subscriber that has seen the mark has seen all of those events.
    ///
    /// Whether the browser answered with a result or with an error does not matter; `None`
    /// when no answer came at all, or the session detached first.
    pub async fn round_trip<C: Command>(
        &self,
        session: Option<&SessionId>,
        command: &C,
    ) -> Option<u64> {
        match self.exchange(session, C::METHOD, command, true).await {
            Ok((id, _)) => Some(id),
            Err(_) => None,
        }
    }

    /// Sends a command and waits for its answer, a result or an error of the browser's.
    async fn exchange<P: Serialize + ?Sized>(
        &self,
        session: Option<&SessionId>,
        method: &str,
        params: &P,
        marked: bool,
    ) -> Result<(u64, Result<Reply, ProtocolError>), CdpError> {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let message = encode(id, method, session, params).map_err(|source| CdpError::Encode {
            method: method.to_owned(),
            source,
        })?;
        let shared = &self.inner.shared;
        let (answer, answered) = oneshot::channel();
        {
            let mut pending = lock(&shared.pending);
            if pending.closed {
                return Err(CdpError::Closed);
            }
            pending.waiting.insert(
                id,
                Waiter {
                    answer,
                    marked,
                    session: session.cloned(),
                },
            );
        }
        let _forget = Forget {
            pending: &shared.pending,
            id,
        };
        if self.inner.outgoing.send(message).is_err() {
            return Err(CdpError::Closed);
        }
        let after = self.inner.command_timeout;
        match tokio::time::timeout(after, answered).await {
            Ok(Ok(Answer::Reply(reply))) => Ok((id, Ok(reply))),
            Ok(Ok(Answer::Error(error))) => Ok((id, Err(error))),
            Ok(Ok(Answer::Detached)) => Err(CdpError::Detached {
                method: method.to_owned(),
            }),
            Ok(Ok(Answer::TooLarge)) => Err(CdpError::TooLarge {
                method: method.to_owned(),
                max: self.inner.max_message_bytes,
            }),
            Ok(Err(_)) => Err(CdpError::Closed),
            Err(_) => Err(CdpError::Timeout {
                method: method.to_owned(),
                after,
            }),
        }
    }

    /// Events of `session`, or of the browser target when `session` is `None`, from now on.
    #[must_use]
    pub fn subscribe(&self, session: Option<&SessionId>) -> Events {
        let (sender, receiver) = mpsc::unbounded_channel();
        let mut subscribers = lock(&self.inner.shared.subscribers);
        if !subscribers.closed {
            match session {
                None => subscribers.browser.push(sender),
                Some(session) => subscribers
                    .sessions
                    .entry(session.as_str().into())
                    .or_default()
                    .push(sender),
            }
        }
        Events(receiver)
    }

    /// Every event of the browser target and of every session, from now on, in the order the
    /// browser sent them; [`Event::session`] tells them apart. One subscriber of this kind sees
    /// the events of a session that was attached a moment ago, which a subscription made after
    /// `Target.attachedToTarget` arrived could miss.
    #[must_use]
    pub fn subscribe_all(&self) -> Events {
        let (sender, receiver) = mpsc::unbounded_channel();
        let mut subscribers = lock(&self.inner.shared.subscribers);
        if !subscribers.closed {
            subscribers.all.push(sender);
        }
        Events(receiver)
    }
}

/// Removes a caller's entry once it stops waiting: answered, timed out or dropped.
struct Forget<'a> {
    pending: &'a Mutex<Pending>,
    id: u64,
}

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        lock(self.pending).waiting.remove(&self.id);
    }
}

impl Shared {
    fn dispatch(&self, message: &Bytes) {
        let envelope: Envelope<'_> = match serde_json::from_slice(message) {
            Ok(envelope) => envelope,
            Err(error) => {
                tracing::warn!(bytes = message.len(), %error, "dropped a message that is not CDP JSON");
                return;
            }
        };
        if let Some(id) = envelope.id {
            let Some(waiter) = lock(&self.pending).waiting.remove(&id) else {
                tracing::debug!(id, "dropped an answer nobody waits for");
                return;
            };
            if waiter.marked {
                // Before the caller hears of it, so the mark is in the stream by then.
                let mark = Event::mark_of(id, envelope.session_id);
                deliver(&mut lock(&self.subscribers).all, &mark);
            }
            let answer = match envelope.error {
                Some(error) => Answer::Error(error),
                None => Answer::Reply(Reply::from_message(message, envelope.result)),
            };
            // The caller may have stopped waiting in the meantime.
            let _ = waiter.answer.send(answer);
        } else if let Some(method) = envelope.method {
            if method == DETACHED {
                self.detached(envelope.params);
            }
            let event = Event::from_message(message, method, envelope.session_id, envelope.params);
            self.route(&event);
        } else {
            tracing::warn!(
                bytes = message.len(),
                "dropped a message with neither id nor method"
            );
        }
    }

    /// A session is gone: the browser will not answer what was sent to it, so the callers
    /// that wait for such answers hear of it now and not at their timeouts.
    fn detached(&self, params: Option<&RawValue>) {
        #[derive(Deserialize)]
        struct Detached<'a> {
            #[serde(borrow, rename = "sessionId")]
            session_id: Cow<'a, str>,
        }
        let Some(Ok(gone)) =
            params.map(|params| serde_json::from_str::<Detached<'_>>(params.get()))
        else {
            return;
        };
        let lost: Vec<Waiter> = {
            let mut pending = lock(&self.pending);
            let ids: Vec<u64> = pending
                .waiting
                .iter()
                .filter(|(_, waiter)| {
                    waiter
                        .session
                        .as_ref()
                        .is_some_and(|session| session.as_str() == gone.session_id)
                })
                .map(|(&id, _)| id)
                .collect();
            ids.iter()
                .filter_map(|id| pending.waiting.remove(id))
                .collect()
        };
        for waiter in lost {
            let _ = waiter.answer.send(Answer::Detached);
        }
    }

    /// A message over the limit was read past. An answer is told to its caller as lost; an
    /// event is lost with a warning. The log gets the size only: the start of the message may
    /// hold page data.
    fn skipped(&self, head: &[u8], bytes: usize) {
        // Chromium writes the id of an answer first.
        let id = head
            .strip_prefix(b"{\"id\":")
            .map(|rest| {
                let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
                &rest[..digits]
            })
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| digits.parse::<u64>().ok());
        let waiter = id.and_then(|id| lock(&self.pending).waiting.remove(&id));
        if let Some(waiter) = waiter {
            tracing::warn!(bytes, "dropped an answer over the size limit");
            let _ = waiter.answer.send(Answer::TooLarge);
        } else {
            tracing::warn!(bytes, "dropped a message over the size limit");
        }
    }

    fn route(&self, event: &Event) {
        let mut subscribers = lock(&self.subscribers);
        deliver(&mut subscribers.all, event);
        match event.session() {
            None => deliver(&mut subscribers.browser, event),
            Some(session) => {
                if let Some(list) = subscribers.sessions.get_mut(session) {
                    deliver(list, event);
                    if list.is_empty() {
                        subscribers.sessions.remove(session);
                    }
                }
            }
        }
    }

    /// Fails every waiting caller with [`CdpError::Closed`] and ends every subscription.
    fn close(&self) {
        let waiting = {
            let mut pending = lock(&self.pending);
            pending.closed = true;
            std::mem::take(&mut pending.waiting)
        };
        drop(waiting);
        let mut subscribers = lock(&self.subscribers);
        subscribers.closed = true;
        subscribers.browser.clear();
        subscribers.sessions.clear();
        subscribers.all.clear();
    }
}

/// Sends `event` to every live subscriber and forgets the ones that went away.
fn deliver(list: &mut Vec<mpsc::UnboundedSender<Event>>, event: &Event) {
    list.retain(|subscriber| subscriber.send(event.clone()).is_ok());
}

async fn read_loop<R: AsyncRead + Unpin>(mut messages: FrameReader<R>, shared: Arc<Shared>) {
    loop {
        match messages.next().await {
            Ok(Some(Frame::Message(message))) => shared.dispatch(&message),
            Ok(Some(Frame::Skipped { head, bytes })) => shared.skipped(&head, bytes),
            Ok(None) => {
                tracing::debug!("the browser closed the DevTools pipe");
                break;
            }
            Err(error) => {
                tracing::warn!(%error, "stopped reading the DevTools pipe");
                break;
            }
        }
    }
    shared.close();
}

async fn write_loop<W: AsyncWrite + Unpin>(
    mut write: W,
    mut queue: mpsc::UnboundedReceiver<Vec<u8>>,
    shared: Arc<Shared>,
) {
    while let Some(message) = queue.recv().await {
        if let Err(error) = write.write_all(&message).await {
            tracing::warn!(%error, "cannot write to the DevTools pipe");
            shared.close();
            return;
        }
    }
    // Every handle is gone. Closing this end is what tells the browser to exit.
    let _ = write.shutdown().await;
}

fn encode<P: Serialize + ?Sized>(
    id: u64,
    method: &str,
    session: Option<&SessionId>,
    params: &P,
) -> serde_json::Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Outgoing<'a, P: ?Sized> {
        id: u64,
        method: &'a str,
        #[serde(rename = "sessionId", skip_serializing_if = "Option::is_none")]
        session_id: Option<&'a str>,
        params: &'a P,
    }
    let mut message = serde_json::to_vec(&Outgoing {
        id,
        method,
        session_id: session.map(SessionId::as_str),
        params,
    })?;
    message.push(0);
    Ok(message)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::fake::{Answer, FakeBrowser, FakeEvent};
    use crate::protocol::browser::{GetVersion, Version};

    fn options() -> CdpOptions {
        CdpOptions {
            command_timeout: Duration::from_millis(500),
            ..CdpOptions::default()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_peer_cannot_hold_either_half_after_shutdown() {
        for explicit in [false, true] {
            // The peer keeps both halves open but never sends a reply and
            // leaves the client blocked in write_all after a single byte.
            let (client, mut peer) = tokio::io::duplex(1);
            let cdp = Cdp::start(client, &CdpOptions::default()).unwrap();
            let workers = cdp.inner.transport.clone();
            let mut subscriber = cdp.subscribe_all();
            cdp.send(None, &GetVersion {}).unwrap();
            assert_eq!(peer.read_u8().await.unwrap(), b'{');
            if explicit {
                let clone = cdp.clone();
                let waiting = clone.call(None, &GetVersion {});
                tokio::pin!(waiting);
                let short = Duration::from_millis(10);
                assert!(tokio::time::timeout(short, &mut waiting).await.is_err());
                cdp.disconnect();
                cdp.disconnect();
                assert!(matches!(waiting.await, Err(CdpError::Closed)));
                assert!(matches!(
                    clone.send(None, &GetVersion {}),
                    Err(CdpError::Closed)
                ));
                assert!(clone.subscribe(None).next().await.is_none());
            }
            drop(cdp);
            tokio::time::timeout(Duration::from_secs(1), async {
                assert!(subscriber.next().await.is_none());
                while !workers.iter().all(AbortHandle::is_finished) {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                let mut tail = Vec::new();
                peer.read_to_end(&mut tail).await.unwrap();
                assert!(tail.len() <= 1);
                assert!(peer.write_all(b"late").await.is_err());
            })
            .await
            .expect("the peer must not be needed to release the transport");
        }
    }

    #[tokio::test]
    async fn decodes_a_typed_answer_and_ignores_unknown_fields() {
        let (cdp, browser) = FakeBrowser::connect(&options());
        browser.answer(
            "Browser.getVersion",
            Answer::Result(json!({
                "protocolVersion": "1.3",
                "product": "Chrome/156.0.8078.114",
                "revision": "@abc",
                "userAgent": "Mozilla/5.0",
                "jsVersion": "15.6",
                "someFieldFromANewerChromium": {"nested": [1, 2]},
            })),
        );
        let version: Version = cdp.call(None, &GetVersion {}).await.unwrap();
        assert_eq!(version.product, "Chrome/156.0.8078.114");
        assert_eq!(version.protocol_version, "1.3");
        let requests = browser.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, "Browser.getVersion");
        assert_eq!(requests[0].params, json!({}));
    }

    #[tokio::test]
    async fn routes_answers_by_id_under_concurrent_callers() {
        // A browser that collects every command first and then answers in reverse order.
        let (client_end, browser_end) = tokio::io::duplex(64 * 1024);
        let cdp = Cdp::start(client_end, &options()).unwrap();
        let callers = 50;
        let browser = tokio::spawn(async move {
            let (read, mut write) = tokio::io::split(browser_end);
            let mut messages = FrameReader::new(read, 1024 * 1024);
            let mut commands = Vec::new();
            while commands.len() < callers {
                let Frame::Message(message) = messages.next().await.unwrap().unwrap() else {
                    panic!("a command over the limit");
                };
                commands.push(serde_json::from_slice::<Value>(&message).unwrap());
            }
            for command in commands.iter().rev() {
                let answer = json!({"id": command["id"], "result": command["params"]});
                let mut bytes = serde_json::to_vec(&answer).unwrap();
                bytes.push(0);
                write.write_all(&bytes).await.unwrap();
            }
            (messages, write)
        });
        let calls = (0..callers).map(|n| {
            let cdp = cdp.clone();
            async move {
                let reply = cdp
                    .call_raw(None, "Test.echo", &json!({"n": n}))
                    .await
                    .unwrap();
                (n, reply.decode::<Value>().unwrap())
            }
        });
        let mut tasks = tokio::task::JoinSet::new();
        for call in calls {
            tasks.spawn(call);
        }
        let mut answered = 0;
        while let Some(result) = tasks.join_next().await {
            let (n, reply) = result.unwrap();
            assert_eq!(reply, json!({"n": n}));
            answered += 1;
        }
        assert_eq!(answered, callers);
        drop(browser.await.unwrap());
    }

    #[tokio::test]
    async fn fans_events_out_per_session() {
        let (cdp, browser) = FakeBrowser::connect(&options());
        let a = SessionId::new("A");
        let b = SessionId::new("B");
        let mut a1 = cdp.subscribe(Some(&a));
        let mut a2 = cdp.subscribe(Some(&a));
        let mut b1 = cdp.subscribe(Some(&b));
        let mut top = cdp.subscribe(None);
        browser.emit(Some("A"), "Page.loadEventFired", json!({"timestamp": 1}));
        browser.emit(Some("B"), "Page.loadEventFired", json!({"timestamp": 2}));
        browser.emit(None, "Target.targetCreated", json!({"targetInfo": {}}));
        browser.emit(Some("C"), "Page.loadEventFired", json!({"timestamp": 3}));
        // A command after the events: its answer comes behind them on the same pipe.
        browser.answer("Test.sync", Answer::Result(json!({})));
        cdp.call_raw(None, "Test.sync", &json!({})).await.unwrap();

        for events in [&mut a1, &mut a2] {
            let event = events.try_next().unwrap();
            assert_eq!(event.method(), "Page.loadEventFired");
            assert_eq!(event.params::<Value>().unwrap(), json!({"timestamp": 1}));
            assert!(events.try_next().is_none());
        }
        assert_eq!(
            b1.try_next().unwrap().params::<Value>().unwrap(),
            json!({"timestamp": 2})
        );
        assert!(b1.try_next().is_none());
        assert_eq!(top.try_next().unwrap().method(), "Target.targetCreated");
        assert!(top.try_next().is_none());
    }

    #[tokio::test]
    async fn one_subscriber_sees_every_session_in_order() {
        let (cdp, browser) = FakeBrowser::connect(&options());
        let mut all = cdp.subscribe_all();
        browser.emit(None, "Target.attachedToTarget", json!({"sessionId": "N"}));
        // No subscription of session N exists; its event still arrives here.
        browser.emit(Some("N"), "Page.frameNavigated", json!({"frame": {}}));
        browser.emit(Some("M"), "Page.loadEventFired", json!({}));
        browser.answer("Test.sync", Answer::Result(json!({})));
        cdp.call_raw(None, "Test.sync", &json!({})).await.unwrap();
        let seen: Vec<_> = std::iter::from_fn(|| all.try_next())
            .map(|event| {
                (
                    event.session().map(str::to_owned),
                    event.method().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (None, "Target.attachedToTarget".to_owned()),
                (Some("N".to_owned()), "Page.frameNavigated".to_owned()),
                (Some("M".to_owned()), "Page.loadEventFired".to_owned()),
            ]
        );
        browser.close();
        assert!(all.next().await.is_none());
    }

    #[tokio::test]
    async fn delivers_events_sent_before_an_answer_before_the_answer() {
        let (cdp, browser) = FakeBrowser::connect(&options());
        let session = SessionId::new("S");
        let mut events = cdp.subscribe(Some(&session));
        browser.answer_after(
            "Input.dispatchMouseEvent",
            vec![FakeEvent::new(
                Some("S"),
                "Page.frameRequestedNavigation",
                json!({"frameId": "F", "url": "https://example.com/"}),
            )],
            Answer::Result(json!({})),
        );
        cdp.call_raw(
            Some(&session),
            "Input.dispatchMouseEvent",
            &json!({"type": "mousePressed"}),
        )
        .await
        .unwrap();
        assert_eq!(
            events.try_next().unwrap().method(),
            "Page.frameRequestedNavigation"
        );
        assert_eq!(browser.requests()[0].session_id.as_deref(), Some("S"));
    }

    #[tokio::test]
    async fn a_round_trip_is_marked_behind_the_events_sent_before_its_answer() {
        use crate::protocol::runtime::ReleaseObjectGroup;

        let (cdp, browser) = FakeBrowser::connect(&options());
        let session = SessionId::new("S");
        let mut all = cdp.subscribe_all();
        let mut own = cdp.subscribe(Some(&session));
        browser.answer_after(
            "Runtime.releaseObjectGroup",
            vec![FakeEvent::new(
                Some("S"),
                "Page.frameRequestedNavigation",
                json!({"frameId": "F"}),
            )],
            Answer::Result(json!({})),
        );
        let group = ReleaseObjectGroup { object_group: "g" };
        let id = cdp.round_trip(Some(&session), &group).await.unwrap();
        let before = all.try_next().unwrap();
        assert_eq!(before.method(), "Page.frameRequestedNavigation");
        assert_eq!(before.mark(), None);
        let mark = all.try_next().unwrap();
        assert_eq!(
            (mark.mark(), mark.session(), mark.method()),
            (Some(id), Some("S"), "")
        );
        assert!(all.try_next().is_none());
        // A mark is for whoever follows every session; a session's own subscribers get none.
        assert_eq!(
            own.try_next().unwrap().method(),
            "Page.frameRequestedNavigation"
        );
        assert!(own.try_next().is_none());

        // An error answer is an answer; an ordinary call leaves no mark.
        browser.answer(
            "Runtime.releaseObjectGroup",
            Answer::Error {
                code: -32001,
                message: "Session with given id not found.".to_owned(),
            },
        );
        let id = cdp.round_trip(Some(&session), &group).await.unwrap();
        assert_eq!(all.try_next().unwrap().mark(), Some(id));
        browser.answer("Test.sync", Answer::Result(json!({})));
        cdp.call_raw(None, "Test.sync", &json!({})).await.unwrap();
        assert!(all.try_next().is_none());
        // No answer, no mark.
        browser.answer("Runtime.releaseObjectGroup", Answer::Silent);
        assert_eq!(cdp.round_trip(Some(&session), &group).await, None);
    }

    #[tokio::test]
    async fn stops_delivering_to_a_dropped_subscriber() {
        let (cdp, browser) = FakeBrowser::connect(&options());
        let session = SessionId::new("S");
        drop(cdp.subscribe(Some(&session)));
        let mut kept = cdp.subscribe(None);
        browser.emit(Some("S"), "Page.loadEventFired", json!({}));
        browser.emit(None, "Target.targetDestroyed", json!({}));
        assert_eq!(
            kept.next().await.unwrap().method(),
            "Target.targetDestroyed"
        );
        assert!(
            !lock(&cdp.inner.shared.subscribers)
                .sessions
                .contains_key("S")
        );
    }

    #[tokio::test]
    async fn reports_browser_errors() {
        let (cdp, browser) = FakeBrowser::connect(&options());
        browser.answer(
            "Page.navigate",
            Answer::Error {
                code: -32602,
                message: "Invalid parameters".to_owned(),
            },
        );
        let error = cdp
            .call_raw(None, "Page.navigate", &json!({}))
            .await
            .unwrap_err();
        assert!(
            matches!(&error, CdpError::Protocol { method, code: -32602, .. } if method == "Page.navigate"),
            "{error}"
        );
        // A method the fake was not told about fails the way Chromium does.
        let error = cdp
            .call_raw(None, "Nope.nothing", &json!({}))
            .await
            .unwrap_err();
        assert!(
            matches!(error, CdpError::Protocol { code: -32601, .. }),
            "{error}"
        );
    }

    #[tokio::test]
    async fn times_out_and_forgets_the_command() {
        let (cdp, browser) = FakeBrowser::connect(&options());
        browser.answer("Runtime.evaluate", Answer::Silent);
        let error = cdp
            .call_raw(None, "Runtime.evaluate", &json!({}))
            .await
            .unwrap_err();
        assert!(
            matches!(&error, CdpError::Timeout { method, after } if method == "Runtime.evaluate" && *after == Duration::from_millis(500)),
            "{error}"
        );
        assert!(lock(&cdp.inner.shared.pending).waiting.is_empty());
        // A late answer for the forgotten id is dropped and the connection keeps working.
        browser.send_raw(b"{\"id\":1,\"result\":{}}\0");
        browser.answer("Test.after", Answer::Echo);
        let reply = cdp
            .call_raw(None, "Test.after", &json!({"ok": true}))
            .await
            .unwrap();
        assert_eq!(reply.decode::<Value>().unwrap(), json!({"ok": true}));
    }

    #[tokio::test]
    async fn skips_a_malformed_message() {
        let (cdp, browser) = FakeBrowser::connect(&options());
        browser.send_raw(b"this is not json\0");
        browser.answer("Test.after", Answer::Echo);
        let reply = cdp
            .call_raw(None, "Test.after", &json!({"n": 1}))
            .await
            .unwrap();
        assert_eq!(reply.json(), br#"{"n":1}"#);
    }

    #[tokio::test]
    async fn fails_every_caller_cleanly_when_the_pipe_closes() {
        let (cdp, browser) = FakeBrowser::connect(&options());
        browser.answer("Runtime.evaluate", Answer::Silent);
        let mut events = cdp.subscribe(None);
        let waiting = tokio::spawn({
            let cdp = cdp.clone();
            async move { cdp.call_raw(None, "Runtime.evaluate", &json!({})).await }
        });
        while browser.requests().is_empty() {
            tokio::task::yield_now().await;
        }
        browser.close();
        assert!(matches!(waiting.await.unwrap(), Err(CdpError::Closed)));
        assert!(events.next().await.is_none());
        assert!(matches!(
            cdp.call_raw(None, "Browser.getVersion", &json!({})).await,
            Err(CdpError::Closed)
        ));
        assert!(cdp.subscribe(None).next().await.is_none());
    }

    /// The browser never answers a command of a session that detached (seen on Chromium 156
    /// with an out-of-process frame taken off its page). Its callers hear of it when the
    /// session goes, not at the command's timeout; callers of other sessions keep waiting.
    #[tokio::test(start_paused = true)]
    async fn fails_the_commands_of_a_session_that_detaches_at_once() {
        let (cdp, browser) = FakeBrowser::connect(&CdpOptions::default());
        browser.answer("DOMSnapshot.captureSnapshot", Answer::Silent);
        browser.answer("Runtime.releaseObjectGroup", Answer::Silent);
        browser.answer("Runtime.evaluate", Answer::Silent);
        let frame = SessionId::new("FRAME");
        let page = SessionId::new("PAGE");
        let began = tokio::time::Instant::now();
        let on_frame = tokio::spawn({
            let cdp = cdp.clone();
            let frame = frame.clone();
            async move {
                cdp.call_raw(Some(&frame), "DOMSnapshot.captureSnapshot", &json!({}))
                    .await
            }
        });
        let marked = tokio::spawn({
            let cdp = cdp.clone();
            let frame = frame.clone();
            async move {
                let group = crate::protocol::runtime::ReleaseObjectGroup { object_group: "g" };
                cdp.round_trip(Some(&frame), &group).await
            }
        });
        let on_page = tokio::spawn({
            let cdp = cdp.clone();
            async move {
                cdp.call_raw(Some(&page), "Runtime.evaluate", &json!({}))
                    .await
            }
        });
        while browser.requests().len() < 3 {
            tokio::task::yield_now().await;
        }
        browser.emit(
            Some("PAGE"),
            "Target.detachedFromTarget",
            json!({"sessionId": "FRAME", "targetId": "T"}),
        );
        let error = on_frame.await.unwrap().unwrap_err();
        assert!(
            matches!(&error, CdpError::Detached { method } if method == "DOMSnapshot.captureSnapshot"),
            "{error}"
        );
        assert_eq!(marked.await.unwrap(), None);
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "{:?}",
            began.elapsed()
        );
        // The other session's command is still waited for, to its own timeout.
        let error = on_page.await.unwrap().unwrap_err();
        assert!(matches!(error, CdpError::Timeout { .. }), "{error}");
        assert_eq!(began.elapsed(), Duration::from_secs(30));
    }

    /// One message over the limit costs its own command and nothing else: the connection
    /// stays open, and what comes after is read.
    #[tokio::test]
    async fn drops_an_answer_over_the_limit_and_carries_on() {
        let small = CdpOptions {
            max_message_bytes: 64 * 1024,
            ..options()
        };
        let (cdp, browser) = FakeBrowser::connect(&small);
        let mut events = cdp.subscribe(None);
        browser.answer(
            "DOMSnapshot.captureSnapshot",
            Answer::Result(json!({"text": "x".repeat(300_000)})),
        );
        let error = cdp
            .call_raw(None, "DOMSnapshot.captureSnapshot", &json!({}))
            .await
            .unwrap_err();
        assert!(
            matches!(&error, CdpError::TooLarge { method, max: 65_536 } if method == "DOMSnapshot.captureSnapshot"),
            "{error}"
        );
        // An event over the limit is lost; the one behind it arrives.
        browser.emit(
            None,
            "Runtime.consoleAPICalled",
            json!({"args": "a".repeat(200_000)}),
        );
        browser.emit(None, "Target.targetDestroyed", json!({}));
        assert_eq!(
            events.next().await.unwrap().method(),
            "Target.targetDestroyed"
        );
        browser.answer("Test.after", Answer::Echo);
        let reply = cdp
            .call_raw(None, "Test.after", &json!({"n": 1}))
            .await
            .unwrap();
        assert_eq!(reply.json(), br#"{"n":1}"#);
    }

    #[tokio::test]
    async fn a_dropped_message_leaves_no_page_data_in_the_log() {
        #[derive(Clone, Default)]
        struct Log(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Log {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                lock(&self.0).extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let log = Log::default();
        let writer = log.clone();
        let _guard = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_writer(move || writer.clone())
                .finish(),
        );
        let small = CdpOptions {
            max_message_bytes: 64 * 1024,
            ..options()
        };
        let (cdp, browser) = FakeBrowser::connect(&small);
        let mut events = cdp.subscribe(None);
        let secret = "s3cret".repeat(20_000);
        browser.answer("a", Answer::Result(json!(secret)));
        cdp.call_raw(None, "a", &json!({})).await.unwrap_err();
        browser.emit(None, "b", json!(secret));
        browser.emit(None, "Target.targetDestroyed", json!({}));
        events.next().await.unwrap();
        let log = String::from_utf8(lock(&log.0).clone()).unwrap();
        assert_eq!(log.matches("over the size limit").count(), 2, "{log}");
        assert!(!log.contains("s3c"), "{log}");
    }

    #[tokio::test]
    async fn sends_a_command_without_waiting_for_its_answer() {
        use crate::protocol::input::{DispatchKeyEvent, KeyEventType};

        let (cdp, browser) = FakeBrowser::connect(&options());
        browser.answer("Input.dispatchKeyEvent", Answer::Silent);
        let session = SessionId::new("S");
        let up = DispatchKeyEvent {
            kind: KeyEventType::KeyUp,
            modifiers: 0,
            key: "Enter",
            code: "Enter",
            windows_virtual_key_code: 13,
            text: None,
        };
        cdp.send(Some(&session), &up).unwrap();
        browser.answer("Test.sync", Answer::Result(json!({})));
        cdp.call_raw(None, "Test.sync", &json!({})).await.unwrap();
        let requests = browser.requests();
        assert_eq!(requests[0].method, "Input.dispatchKeyEvent");
        assert_eq!(requests[0].params["type"], "keyUp");
        assert!(lock(&cdp.inner.shared.pending).waiting.is_empty());
    }

    // Exercise framing and decoding independently of debug JSON throughput on CI.
    // The in-memory peer and client share this runtime, so no real clock is needed.
    #[tokio::test(start_paused = true)]
    async fn carries_a_multi_megabyte_answer() {
        #[derive(serde::Deserialize)]
        struct Tree<'a> {
            text: &'a str,
        }

        let (cdp, browser) = FakeBrowser::connect(&options());
        let text = "노드".repeat(1_500_000);
        browser.answer(
            "Accessibility.getFullAXTree",
            Answer::Result(json!({"text": text})),
        );
        let reply = cdp
            .call_raw(None, "Accessibility.getFullAXTree", &json!({}))
            .await
            .unwrap();
        let tree: Tree<'_> = reply.decode().unwrap();
        assert_eq!(tree.text.len(), text.len());
        assert_eq!(tree.text, text);
    }
}
