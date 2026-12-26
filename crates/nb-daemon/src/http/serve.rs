//! Serving one listener: HTTP/1.1 with limits, so that a slow, stalled or vanished client holds
//! a connection and its buffers only for a bounded time, and only so many at once.
//!
//! - A request head must arrive whole within [`Limits::head`] of the connection opening or of
//!   its previous response; the same timer closes a kept-alive connection that sits idle.
//! - A request body must arrive within [`Limits::body`] and be at most [`Limits::max_body`]
//!   ([`limit_body`]); the refusal is an error body like every other (§8.1). Before a body
//!   that is too large is refused, a little more of it is read and thrown away, so that the
//!   refusal reaches a client that is still sending instead of a reset.
//! - A listener serves at most [`Limits::connections`] at once, so the daemon's memory does not
//!   grow with them. A connection that comes at the cap closes the oldest one that is not inside
//!   a request (sending half a head, or idle), so stalled clients cannot keep a health probe or
//!   the agent out; only when every one is inside a request does it wait for one to end.
//! - On TCP, keepalive probes find a peer that vanished without closing (a node lost), and its
//!   call is cancelled as if it had hung up.
//!
//! A client that closes its connection while its call runs still cancels the call: the
//! connection's task drops the handler.
//!
//! A request lasts until its response is sent, not until the handler returns ([`Answering`]).
//! So a response that is a stream (`GET /v1/events`) is inside its request for as long as it
//! lasts: no time limit here ends it, since those are for request heads and bodies, and it is
//! not closed to make room. It holds one of its listener's connections; the event bus bounds
//! how many there are ([`crate::events::MAX_STREAMS`]).
//!
//! A connection that is upgraded (the live view's WebSocket) ends here when the upgrade is
//! answered: from then on it is not one of the listener's connections, and the live view's own
//! limits bound it (`nb_live::LiveLimits`).

mod output;

use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use http_body_util::{BodyExt, LengthLimitError, Limited};
use hyper::body::{Frame, Incoming, SizeHint};
use hyper::server::conn::http1;
use hyper::service::{Service, service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use nb_api::ErrorCode;
use socket2::{SockRef, TcpKeepalive};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream, UnixListener, UnixStream};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, watch};
use tokio::task::{self, JoinError, JoinSet};

use super::routes::refusal;

/// What one listener allows. [`LIMITS`] are the daemon's.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// How long a connection has to deliver a whole request head, from when it opens or from
    /// its previous response; also how long a kept-alive connection may sit idle.
    pub head: Duration,
    /// How long the request body has to arrive once its head is there.
    pub body: Duration,
    /// The largest request body, in bytes.
    pub max_body: usize,
    /// The most connections a listener serves at once.
    pub connections: usize,
}

/// Clients send a head and a body at once, so the times are generous; tool arguments are a few
/// KiB, so 1 MiB leaves room for long text; the daemon has one agent and a few control clients,
/// so 64 connections per listener is many.
pub const LIMITS: Limits = Limits {
    head: Duration::from_secs(10),
    body: Duration::from_secs(10),
    max_body: 1024 * 1024,
    connections: 64,
};

/// The largest request head, which is also the read buffer of a connection (hyper's least).
const MAX_HEAD: usize = 16 * 1024;
/// How much more of a body that is too large is read and thrown away before it is refused,
/// and for how long at most: the connection is closed after the refusal, and a close with
/// unread bytes resets it, which can take the refusal away from the client.
const DRAIN_BYTES: usize = 256 * 1024;
const DRAIN_TIME: Duration = Duration::from_secs(1);
/// A TCP peer is given up after this long without a packet and [`KEEPALIVE_PROBES`] probes
/// [`KEEPALIVE_INTERVAL`] apart that went unanswered: a minute in all.
const KEEPALIVE_IDLE: Duration = Duration::from_secs(30);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(10);
const KEEPALIVE_PROBES: u32 = 3;
/// The pause after an accept error that is not about the connection itself, such as running
/// out of file descriptors, so that the loop does not spin.
const ACCEPT_PAUSE: Duration = Duration::from_secs(1);

/// A listener that hands out connections.
pub trait Accept: Send + 'static {
    type Io: AsyncRead + AsyncWrite + Unpin + Send + 'static;

    fn accept(&self) -> impl Future<Output = io::Result<Self::Io>> + Send;
}

impl Accept for TcpListener {
    type Io = TcpStream;

    async fn accept(&self) -> io::Result<TcpStream> {
        let (stream, _) = TcpListener::accept(self).await?;
        let keepalive = TcpKeepalive::new()
            .with_time(KEEPALIVE_IDLE)
            .with_interval(KEEPALIVE_INTERVAL)
            .with_retries(KEEPALIVE_PROBES);
        if let Err(error) = SockRef::from(&stream).set_tcp_keepalive(&keepalive) {
            tracing::debug!(%error, "cannot set TCP keepalive on a connection");
        }
        // Answers are small and written whole, and the live view sends many small updates:
        // none of them should wait for the peer's acknowledgement of the one before.
        if let Err(error) = stream.set_nodelay(true) {
            tracing::debug!(%error, "cannot set TCP_NODELAY on a connection");
        }
        Ok(stream)
    }
}

impl Accept for UnixListener {
    type Io = UnixStream;

    async fn accept(&self) -> io::Result<UnixStream> {
        Ok(UnixListener::accept(self).await?.0)
    }
}

/// Serves `app` on `listener` until `shutdown` turns true; then accepts nothing more, lets every
/// connection finish the request it is in, and returns when all are closed. A connection that
/// never finishes its request keeps this from returning: the caller bounds the wait.
pub async fn serve<L: Accept>(
    listener: L,
    app: Router,
    limits: Limits,
    mut shutdown: watch::Receiver<bool>,
) {
    let room = Arc::new(Semaphore::new(limits.connections));
    let mut open = Open::default();
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            Some(done) = open.tasks.join_next_with_id() => {
                open.forget(&done);
                continue;
            }
            () = stopping(&mut shutdown) => break,
        };
        let io = match accepted {
            Ok(io) => io,
            Err(error) if is_about_the_connection(&error) => continue,
            Err(error) => {
                tracing::warn!(%error, "cannot accept a connection");
                tokio::time::sleep(ACCEPT_PAUSE).await;
                continue;
            }
        };
        // At the cap, the oldest connection outside a request makes room; when every one is in
        // a request, this one waits until a request ends.
        let permit = loop {
            if let Ok(permit) = Arc::clone(&room).try_acquire_owned() {
                break Some(permit);
            }
            open.retire_idle();
            tokio::select! {
                Ok(permit) = Arc::clone(&room).acquire_owned() => break Some(permit),
                () = open.left.notified() => {}
                Some(done) = open.tasks.join_next_with_id() => open.forget(&done),
                () = stopping(&mut shutdown) => break None,
            }
        };
        let Some(permit) = permit else { break };
        let activity = Arc::new(Activity::default());
        let inside = InRequest {
            activity: Arc::clone(&activity),
            left: Arc::clone(&open.left),
        };
        let served = connection(io, app.clone(), limits, shutdown.clone(), permit, inside);
        open.add(served, activity);
    }
    drop(listener);
    while open.tasks.join_next().await.is_some() {}
}

/// The connections of one listener, oldest first.
#[derive(Default)]
struct Open {
    tasks: JoinSet<()>,
    order: VecDeque<Connection>,
    /// Wake the listener when a connection becomes idle or a selected idle
    /// connection turns out to be processing an already delivered request.
    left: Arc<Notify>,
}

struct Connection {
    id: task::Id,
    activity: Arc<Activity>,
}

#[derive(Default)]
struct Activity {
    requests: AtomicUsize,
    flushing: AtomicBool,
    retire: Notify,
}

impl Open {
    fn add(&mut self, served: impl Future<Output = ()> + Send + 'static, activity: Arc<Activity>) {
        let task = self.tasks.spawn(served);
        self.order.push_back(Connection {
            id: task.id(),
            activity,
        });
    }

    fn forget(&mut self, done: &Result<(task::Id, ()), JoinError>) {
        let id = match done {
            Ok((id, ())) => *id,
            Err(error) => error.id(),
        };
        self.order.retain(|connection| connection.id != id);
    }

    /// A connection about to run its first poll can already have a complete
    /// request waiting. Ask the oldest idle task to drain itself. Repeated
    /// notifications while it is closing must not retire another idle task.
    fn retire_idle(&self) {
        if let Some(connection) = self
            .order
            .iter()
            .find(|c| c.activity.requests.load(Ordering::Acquire) == 0)
        {
            connection.activity.retire.notify_one();
        }
    }
}

/// Marks a connection as in a request while a request is handled.
#[derive(Clone)]
struct InRequest {
    activity: Arc<Activity>,
    left: Arc<Notify>,
}

impl InRequest {
    fn enter(&self) -> Inside {
        self.activity.requests.fetch_add(1, Ordering::AcqRel);
        Inside(self.clone())
    }
}

/// One request; dropped when its response is sent or the request is dropped.
struct Inside(InRequest);

impl Drop for Inside {
    fn drop(&mut self) {
        self.0.activity.requests.fetch_sub(1, Ordering::AcqRel);
        self.0.left.notify_one();
    }
}

/// A response's body, which keeps its connection inside the request until the last of it is
/// handed to the connection or it is dropped. A handler that has returned has only made the
/// head: an answer on its way out, and a stream that goes on, are not idle.
struct Answering {
    body: Body,
    _inside: Inside,
}

impl hyper::body::Body for Answering {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        Pin::new(&mut self.body).poll_frame(context)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

/// One connection, until it closes, breaks a limit, is closed to make room, is upgraded, or
/// is closed for the shutdown after the request it is in.
async fn connection<I>(
    io: I,
    app: Router,
    limits: Limits,
    mut shutdown: watch::Receiver<bool>,
    _room: OwnedSemaphorePermit,
    inside: InRequest,
) where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let app = TowerToHyperService::new(app);
    let status = inside.clone();
    let service = service_fn(move |request: hyper::Request<Incoming>| {
        let entered = inside.enter();
        let response = app.call(request);
        async move {
            let response = response.await?;
            Ok::<_, std::convert::Infallible>(response.map(|body| Answering {
                body,
                _inside: entered,
            }))
        }
    });
    let mut builder = http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(limits.head)
        .max_buf_size(MAX_HEAD);
    // With upgrades, for the live view's WebSocket: an upgraded connection ends here and
    // goes on in the live view's own task, under the live view's own limits.
    let output = output::Tracked::new(io, Arc::clone(&status.activity));
    let served = builder
        .serve_connection(TokioIo::new(output), service)
        .with_upgrades();
    tokio::pin!(served);
    let result = loop {
        tokio::select! {
            // Let Hyper process a buffered request before an idle check,
            // even if this task has not run since the connection opened.
            biased;
            result = served.as_mut() => break result,
            () = stopping(&mut shutdown) => {
                served.as_mut().graceful_shutdown();
                break served.await;
            }
            () = status.activity.retire.notified() => {
                if status.activity.requests.load(Ordering::Acquire) != 0 {
                    // The request was admitted after the listener checked.
                    // Wake it to find a different idle connection.
                    status.left.notify_one();
                    continue;
                }
                if !status.activity.flushing.load(Ordering::Relaxed) {
                    return;
                }
                // The body has reached Hyper but some bytes still need the
                // socket. Under pressure a stalled reader gets a bounded drain.
                let _writing = status.enter();
                status.left.notify_one();
                served.as_mut().graceful_shutdown();
                let Ok(done) = tokio::time::timeout(limits.body, served.as_mut()).await else {
                    return;
                };
                break done;
            }
        }
    };
    if let Err(error) = result {
        tracing::debug!(%error, "a connection ended");
    }
}

/// Reads the whole request body within the limits before the handler runs, and refuses it with
/// an error body when it is too large or too slow.
pub async fn limit_body(State(limits): State<Limits>, request: Request, next: Next) -> Response {
    let (parts, mut body) = request.into_parts();
    let read = Limited::new(&mut body, limits.max_body).collect();
    let body = match tokio::time::timeout(limits.body, read).await {
        Ok(Ok(collected)) => collected.to_bytes(),
        Ok(Err(error)) if error.is::<LengthLimitError>() => {
            drain(&mut body).await;
            return refusal(
                StatusCode::PAYLOAD_TOO_LARGE,
                ErrorCode::InvalidArgument,
                format!("the request body is larger than {} bytes", limits.max_body),
            );
        }
        Ok(Err(error)) => {
            return refusal(
                StatusCode::BAD_REQUEST,
                ErrorCode::InvalidArgument,
                format!("cannot read the request body: {error}"),
            );
        }
        Err(_) => {
            return refusal(
                StatusCode::REQUEST_TIMEOUT,
                ErrorCode::InvalidArgument,
                format!(
                    "the request body did not arrive within {} s",
                    limits.body.as_secs()
                ),
            );
        }
    };
    next.run(Request::from_parts(parts, Body::from(body))).await
}

/// Reads and throws away what is left of a body, up to [`DRAIN_BYTES`] and [`DRAIN_TIME`].
async fn drain(body: &mut Body) {
    let rest = async {
        let mut left = DRAIN_BYTES;
        while let Some(Ok(frame)) = body.frame().await {
            let read = frame.data_ref().map_or(0, Bytes::len);
            if read > left {
                break;
            }
            left -= read;
        }
    };
    let _ = tokio::time::timeout(DRAIN_TIME, rest).await;
}

/// Errors that end one connection attempt and say nothing about the listener.
fn is_about_the_connection(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
    )
}

/// Resolves once `shutdown` turns true or its sender is gone.
async fn stopping(shutdown: &mut watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|stop| *stop).await;
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    use axum::body::Bytes;
    use axum::middleware::from_fn_with_state;
    use axum::routing::{get, post};
    use serde_json::Value;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::http::Servers;

    /// Short enough for tests in real time.
    const SHORT: Limits = Limits {
        head: Duration::from_millis(300),
        body: Duration::from_millis(300),
        max_body: 64,
        connections: 2,
    };

    struct Server {
        addr: SocketAddr,
        stop: watch::Sender<bool>,
        servers: Servers,
    }

    async fn start(app: Router, limits: Limits) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, shutdown) = watch::channel(false);
        let app = app.layer(from_fn_with_state(limits, limit_body));
        let mut servers = JoinSet::new();
        servers.spawn(serve(listener, app, limits, shutdown));
        Server {
            addr,
            stop,
            servers: Servers(servers),
        }
    }

    fn app() -> Router {
        Router::new()
            .route("/healthz", get(|| async { "ok" }))
            .route("/echo", post(|body: Bytes| async move { body }))
    }

    async fn send(server: &Server, request: &[u8]) -> TcpStream {
        let mut stream = TcpStream::connect(server.addr).await.unwrap();
        stream.write_all(request).await.unwrap();
        stream
    }

    /// What arrives within `within`, and whether the server closed the connection by then.
    async fn read(stream: &mut TcpStream, within: Duration) -> (Vec<u8>, bool) {
        let mut got = Vec::new();
        let mut buffer = [0; 4096];
        let deadline = tokio::time::Instant::now() + within;
        loop {
            match tokio::time::timeout_at(deadline, stream.read(&mut buffer)).await {
                Ok(Ok(0) | Err(_)) => return (got, true),
                Ok(Ok(read)) => got.extend_from_slice(&buffer[..read]),
                Err(_) => return (got, false),
            }
        }
    }

    /// The status and the JSON body of an answer.
    fn answer(got: &[u8]) -> (u16, Value) {
        let text = String::from_utf8_lossy(got);
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        let status = head[9..12].parse().unwrap();
        (status, serde_json::from_str(body).unwrap_or(Value::Null))
    }

    const GET: &[u8] = b"GET /healthz HTTP/1.1\r\nHost: x\r\n\r\n";
    const HALF_HEAD: &[u8] = b"GET /healthz HTTP/1.1\r\nHost: x\r\n";

    /// Accept a whole backlog in the same poll, before spawned connection
    /// tasks get their first chance to read. No packets or wall clock race.
    struct Queued(std::sync::Mutex<VecDeque<tokio::io::DuplexStream>>);

    impl Accept for Queued {
        type Io = tokio::io::DuplexStream;

        async fn accept(&self) -> io::Result<Self::Io> {
            let next = self.0.lock().unwrap().pop_front();
            match next {
                Some(io) => Ok(io),
                None => std::future::pending().await,
            }
        }
    }

    const COMPLETE: &[u8] = b"GET /healthz HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";

    async fn buffered(request: &[u8]) -> (tokio::io::DuplexStream, tokio::io::DuplexStream) {
        let (mut client, server) = tokio::io::duplex(128);
        client.write_all(request).await.unwrap();
        (client, server)
    }

    async fn complete_response(mut client: tokio::io::DuplexStream) -> Vec<u8> {
        let mut received = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), client.read_to_end(&mut received))
            .await
            .expect("the buffered request was stalled")
            .unwrap();
        assert!(
            received.starts_with(b"HTTP/1.1 200"),
            "{}",
            String::from_utf8_lossy(&received)
        );
        received
    }

    #[tokio::test]
    async fn at_capacity_a_buffered_request_and_its_pending_write_survive_eviction() {
        let (first, one) = buffered(COMPLETE).await;
        let (last, two) = buffered(COMPLETE).await;
        let queued = Queued(std::sync::Mutex::new(VecDeque::from([one, two])));
        let app = Router::new().route("/healthz", get(|| async { "z".repeat(1024) }));
        let (stop, shutdown) = watch::channel(false);
        let task = tokio::spawn(serve(
            queued,
            app,
            Limits {
                connections: 1,
                ..SHORT
            },
            shutdown,
        ));
        tokio::task::yield_now().await;
        for client in [first, last] {
            assert!(complete_response(client).await.ends_with(&[b'z'; 1024]));
        }
        stop.send(true).unwrap();
        task.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_reader_at_capacity_gets_only_a_bounded_drain() {
        let (_not_reading, one) = buffered(COMPLETE).await;
        let (last, two) = buffered(COMPLETE).await;
        let queued = Queued(std::sync::Mutex::new(VecDeque::from([one, two])));
        let app = Router::new().route("/healthz", get(|| async { "z".repeat(1024) }));
        let (stop, shutdown) = watch::channel(false);
        let began = tokio::time::Instant::now();
        let task = tokio::spawn(serve(
            queued,
            app,
            Limits {
                connections: 1,
                head: Duration::from_secs(30),
                ..SHORT
            },
            shutdown,
        ));
        assert!(complete_response(last).await.ends_with(&[b'z'; 1024]));
        assert!(began.elapsed() >= SHORT.body && began.elapsed() < Duration::from_secs(1));
        stop.send(true).unwrap();
        task.await.unwrap();
    }

    #[tokio::test]
    async fn an_admitted_request_does_not_hold_a_waiter_behind_an_idle_connection() {
        let (first, one) =
            buffered(b"GET /slow HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await;
        let (_idle, two) = buffered(HALF_HEAD).await;
        let (last, three) = buffered(COMPLETE).await;
        let queued = Queued(std::sync::Mutex::new(VecDeque::from([one, two, three])));
        let gate = Arc::new(Notify::new());
        let hold = Arc::clone(&gate);
        let app = app().route(
            "/slow",
            get(move || async move {
                hold.notified().await;
                "done"
            }),
        );
        let (stop, shutdown) = watch::channel(false);
        let task = tokio::spawn(serve(
            queued,
            app,
            Limits {
                head: Duration::from_secs(30),
                ..SHORT
            },
            shutdown,
        ));
        assert!(complete_response(last).await.ends_with(b"ok"));
        gate.notify_one();
        assert!(complete_response(first).await.ends_with(b"done"));
        stop.send(true).unwrap();
        task.await.unwrap();
    }

    #[tokio::test]
    async fn a_head_that_never_ends_and_an_idle_connection_are_closed_in_time() {
        let server = start(app(), SHORT).await;
        let began = Instant::now();
        let mut half = send(&server, HALF_HEAD).await;
        let mut idle = send(&server, GET).await;
        let (_, closed) = read(&mut half, Duration::from_secs(3)).await;
        assert!(closed, "a head that never ends is not waited for");
        let (got, closed) = read(&mut idle, Duration::from_secs(3)).await;
        assert!(got.starts_with(b"HTTP/1.1 200"), "{got:?}");
        assert!(closed, "a kept-alive connection that sits idle is closed");
        assert!(began.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn at_the_cap_a_new_connection_closes_the_oldest_one_outside_a_request() {
        let limits = Limits {
            head: Duration::from_secs(30),
            ..SHORT
        };
        let server = start(app(), limits).await;
        let mut oldest = send(&server, HALF_HEAD).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut second = send(&server, HALF_HEAD).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut third = send(&server, GET).await;
        let (got, _) = read(&mut third, Duration::from_millis(500)).await;
        assert!(got.starts_with(b"HTTP/1.1 200"), "{got:?}");
        assert!(
            read(&mut oldest, Duration::from_millis(100)).await.1,
            "the oldest is closed"
        );
        assert!(
            !read(&mut second, Duration::from_millis(100)).await.1,
            "only the oldest"
        );
    }

    #[tokio::test]
    async fn at_the_cap_a_new_connection_waits_while_every_one_is_in_a_request() {
        let app = app().route(
            "/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(400)).await;
                "late"
            }),
        );
        let server = start(app, SHORT).await;
        let slow = b"GET /slow HTTP/1.1\r\nHost: x\r\n\r\n";
        let mut first = send(&server, slow).await;
        let mut second = send(&server, slow).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut third = send(&server, GET).await;
        let (got, _) = read(&mut third, Duration::from_millis(200)).await;
        assert!(got.is_empty(), "served while both requests ran: {got:?}");
        let (got, _) = read(&mut third, Duration::from_millis(500)).await;
        assert!(got.starts_with(b"HTTP/1.1 200"), "{got:?}");
        for running in [&mut first, &mut second] {
            let (got, _) = read(running, Duration::from_millis(100)).await;
            assert!(got.ends_with(b"late"), "a request was cut off: {got:?}");
        }
    }

    /// Three connections at once need room for three: at the cap, the third would close
    /// whichever of the others is not inside its request at that moment, which is what
    /// `at_the_cap_a_new_connection_closes_the_oldest_one_outside_a_request` is about.
    #[tokio::test]
    async fn a_body_that_is_slow_or_too_large_is_refused_with_an_error_body() {
        let limits = Limits {
            connections: 3,
            ..SHORT
        };
        let server = start(app(), limits).await;
        let mut slow = send(
            &server,
            b"POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\n\r\nabc",
        )
        .await;
        let mut large = send(
            &server,
            &[
                &b"POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 100\r\n\r\n"[..],
                &[b'a'; 100],
            ]
            .concat(),
        )
        .await;
        let mut fine = send(
            &server,
            b"POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc",
        )
        .await;
        let (status, body) = answer(&read(&mut slow, Duration::from_secs(2)).await.0);
        assert_eq!((status, &body["ok"]), (408, &Value::Bool(false)));
        assert_eq!(body["error"]["code"], "invalid_argument");
        let (status, body) = answer(&read(&mut large, Duration::from_secs(2)).await.0);
        assert_eq!(
            (status, &body["error"]["code"]),
            (413, &Value::from("invalid_argument"))
        );
        let (got, _) = read(&mut fine, Duration::from_secs(2)).await;
        assert!(
            got.starts_with(b"HTTP/1.1 200") && got.ends_with(b"abc"),
            "{got:?}"
        );
    }

    /// Pause after the first chunk so the client can check the waiting connection
    /// while the response is still live, even on a busy runner.
    fn ticking(pieces: usize, resume: Arc<Notify>) -> Body {
        Body::from_stream(futures_util::stream::unfold(
            (0, resume),
            move |(sent, resume)| async move {
                if sent == pieces {
                    return None;
                }
                if sent == 1 {
                    resume.notified().await;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
                Some((
                    Ok::<_, std::convert::Infallible>("tick\n"),
                    (sent + 1, resume),
                ))
            },
        ))
    }

    /// A body that is far over the limit, sent while the server already knows it is: the
    /// refusal arrives, although the server stopped reading before the end.
    #[tokio::test]
    async fn a_body_that_is_too_large_and_still_coming_is_refused_not_reset() {
        let server = start(app(), SHORT).await;
        let length = 100_000;
        let head = format!("POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: {length}\r\n\r\n");
        let mut large = send(&server, head.as_bytes()).await;
        for _ in 0..10 {
            large.write_all(&[b'a'; 10_000]).await.unwrap();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let (status, body) = answer(&read(&mut large, Duration::from_secs(2)).await.0);
        assert_eq!(
            (status, &body["error"]["code"]),
            (413, &Value::from("invalid_argument"))
        );
    }

    /// A handler that has returned has not answered yet. While the body of its response is
    /// still going out, the connection is inside its request: a new connection at the cap
    /// waits for it, and no time limit for requests ends it.
    #[tokio::test]
    async fn a_response_that_is_a_stream_outlives_the_limits_and_is_not_closed_for_room() {
        let limits = Limits {
            connections: 1,
            ..SHORT
        };
        let resume = Arc::new(Notify::new());
        let gate = Arc::clone(&resume);
        let app = app().route("/stream", get(move || async move { ticking(8, gate) }));
        let server = start(app, limits).await;
        let began = Instant::now();
        let mut stream = send(&server, b"GET /stream HTTP/1.1\r\nHost: x\r\n\r\n").await;
        // A successful TCP connect only puts the client in the accept queue.
        // Wait for response bytes without consuming any of the stream below.
        let first = tokio::time::timeout(Duration::from_secs(3), stream.peek(&mut [0; 1]))
            .await
            .expect("the stream did not start")
            .expect("stream read");
        assert_eq!(first, 1, "the stream closed before its response");
        let mut waiting = send(&server, GET).await;
        let (got, closed) = read(&mut waiting, Duration::from_millis(200)).await;
        assert!(
            !closed && got.is_empty(),
            "served or closed while the stream ran: {got:?}"
        );
        resume.notify_one();
        // The whole stream arrives, longer after its head than a head or a body may take.
        let (got, _) = read(&mut stream, Duration::from_secs(3)).await;
        let text = String::from_utf8_lossy(&got);
        assert_eq!(text.matches("tick").count(), 8, "{text}");
        assert!(text.ends_with("0\r\n\r\n"), "the stream was cut: {text}");
        assert!(began.elapsed() > SHORT.head + SHORT.body);
        // Then the connection that waited is served.
        let (got, _) = read(&mut waiting, Duration::from_millis(500)).await;
        assert!(got.starts_with(b"HTTP/1.1 200"), "{got:?}");
    }

    /// The agent's calls on TCP, however long they wait, never hold every connection of the
    /// listener: past their own limit they are refused at once, and a probe or a person still
    /// gets in.
    #[tokio::test]
    async fn agent_calls_cannot_take_every_connection_from_a_probe() {
        use crate::config::{Secret, Tokens};
        use crate::http::access::{AGENT_CALLS, Access, Listener, authorize};
        const AGENT: &str = "agent-token-0123456789abcdef0123456789";
        let limits = Limits {
            head: Duration::from_secs(30),
            connections: AGENT_CALLS + 4,
            ..SHORT
        };
        let tokens = Arc::new(Tokens {
            agent: Some(Secret::new(AGENT)),
            control: None,
        });
        let access = Access::new(Listener::Tcp, tokens, Arc::default());
        let app = app()
            .route(
                "/v1/tools/{tool}",
                post(std::future::pending::<&'static str>),
            )
            .layer(from_fn_with_state(access, authorize));
        let server = start(app, limits).await;
        let call = format!(
            "POST /v1/tools/act HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {AGENT}\r\n\
             Content-Length: 2\r\n\r\n{{}}"
        );
        let mut agents = Vec::new();
        for _ in 0..limits.connections {
            agents.push(send(&server, call.as_bytes()).await);
        }
        let mut refused = 0;
        for agent in &mut agents {
            let (got, _) = read(agent, Duration::from_millis(50)).await;
            if !got.is_empty() {
                assert_eq!(answer(&got).0, 503);
                refused += 1;
            }
        }
        assert_eq!(refused, limits.connections - AGENT_CALLS);
        let mut probe = send(&server, GET).await;
        let (got, _) = read(&mut probe, Duration::from_secs(1)).await;
        assert!(got.starts_with(b"HTTP/1.1 200"), "{got:?}");
    }

    #[tokio::test]
    async fn a_client_that_hangs_up_drops_its_handler() {
        struct Dropped(Arc<AtomicBool>);
        impl Drop for Dropped {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }
        let dropped = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&dropped);
        let app = Router::new().route(
            "/hang",
            post(move || {
                let guard = Dropped(Arc::clone(&flag));
                async move {
                    std::future::pending::<()>().await;
                    drop(guard);
                }
            }),
        );
        let server = start(app, SHORT).await;
        let client = send(
            &server,
            b"POST /hang HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\n{}",
        )
        .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!dropped.load(Ordering::Acquire));
        drop(client);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !dropped.load(Ordering::Acquire) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            dropped.load(Ordering::Acquire),
            "the call outlived its client"
        );
    }

    #[tokio::test]
    async fn the_stop_answers_what_runs_and_then_closes_what_never_finishes() {
        let limits = Limits {
            head: Duration::from_secs(30),
            ..SHORT
        };
        let app = app().route(
            "/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                "late"
            }),
        );
        let server = start(app, limits).await;
        let mut stalled = send(&server, HALF_HEAD).await;
        let mut slow = send(&server, b"GET /slow HTTP/1.1\r\nHost: x\r\n\r\n").await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let began = Instant::now();
        server.stop.send_replace(true);
        server.servers.stop(Duration::from_millis(300)).await;
        let took = began.elapsed();
        assert!(
            (Duration::from_millis(300)..Duration::from_secs(1)).contains(&took),
            "{took:?}"
        );
        let (got, closed) = read(&mut slow, Duration::from_millis(100)).await;
        assert!(
            got.starts_with(b"HTTP/1.1 200") && got.ends_with(b"late"),
            "{got:?}"
        );
        assert!(closed, "no keep-alive once stopping");
        let (_, closed) = read(&mut stalled, Duration::from_millis(100)).await;
        assert!(closed);
        assert!(TcpStream::connect(server.addr).await.is_err());
    }
}
