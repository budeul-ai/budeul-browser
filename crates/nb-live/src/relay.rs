//! One viewer's connection to Xvnc: the bytes from the display go to the viewer as they come,
//! the viewer's go through the [`Filter`].
//!
//! The relay goes through Xvnc's half of the handshake itself before the viewer says anything
//! ([`open_display`]), one connection at a time. Xvnc counts every connection that has not
//! authenticated yet against the peer's address, and all of ours share one (the socket's path):
//! the sixth at once, or five that left before authenticating, would get the socket blacklisted
//! (`BlacklistThreshold`, 10 s and doubling) for every viewer. So no viewer's speed or behaviour
//! can leave a connection unauthenticated at Xvnc.
//!
//! Nothing is buffered beyond one read in each direction. When the viewer does not take what
//! the display sends, the relay stops reading the display (Xvnc then holds back its updates,
//! as RFB updates come only when asked for), and a viewer that has not taken a chunk within the
//! stall limit is disconnected.
//!
//! Once input has passed, the relay looks every [`INPUT_CHECK`] whether it still may: when it
//! may not (the browser was handed back), it lets go of held keys and empties the clipboard
//! at once ([`Filter::let_go`]), without waiting for the viewer's next message.

use std::future::Future;
use std::io;
use std::path::Path;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::Mutex;
use tokio::time::MissedTickBehavior;

use crate::filter::{Filter, Input, Refusal, SECURITY_NONE, VERSION};

/// The most read from the display at once, and so the most held per connection on that side.
const CHUNK: usize = 64 * 1024;
/// How often a connection whose input passed looks whether it still may send.
pub const INPUT_CHECK: Duration = Duration::from_millis(100);
/// WebSocket close codes (RFC 6455 §7.4.1).
const NORMAL: u16 = 1000;
const GOING_AWAY: u16 = 1001;
const PROTOCOL_ERROR: u16 = 1002;
const UNSUPPORTED_DATA: u16 = 1003;
const POLICY: u16 = 1008;
const INTERNAL: u16 = 1011;
/// The most of a refusal's reason from Xvnc that is read and logged.
const MAX_REASON: u32 = 256;

/// The viewer's end of a connection: binary messages in and out.
pub trait Viewer {
    /// The next binary message; `None` once the viewer closed.
    fn recv(&mut self) -> impl Future<Output = Option<Result<Bytes, End>>> + Send;
    fn send(&mut self, data: Bytes) -> impl Future<Output = Result<(), End>> + Send;
}

/// Why a connection ended.
#[derive(Debug, thiserror::Error)]
pub enum End {
    #[error("the viewer closed the connection")]
    ViewerClosed,
    #[error("the viewer sent a text message; RFB goes in binary messages")]
    Text,
    #[error("{0}")]
    Refused(#[from] Refusal),
    #[error("the viewer's WebSocket failed: {0}")]
    Viewer(String),
    #[error("the viewer took nothing for {0} s")]
    Stalled(u64),
    #[error("the viewer did not finish the RFB handshake in {0} s")]
    Handshake(u64),
    #[error("the display closed the connection")]
    DisplayClosed,
    #[error("the display connection failed: {0}")]
    Display(io::Error),
    #[error("the live token expired")]
    Expired,
    #[error("the live token was revoked")]
    Revoked,
}

impl End {
    /// The WebSocket close code the viewer gets.
    #[must_use]
    pub fn close_code(&self) -> u16 {
        match self {
            End::ViewerClosed => NORMAL,
            End::Text => UNSUPPORTED_DATA,
            End::Refused(_) | End::Stalled(_) | End::Handshake(_) | End::Expired | End::Revoked => {
                POLICY
            }
            End::Viewer(_) => PROTOCOL_ERROR,
            End::DisplayClosed => GOING_AWAY,
            End::Display(_) => INTERNAL,
        }
    }
}

/// Why the relay could not open the display.
#[derive(Debug, thiserror::Error)]
pub enum DisplayError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("the display gave no answer in {0} ms")]
    Timeout(u128),
    #[error("the display speaks {0:?}, not RFB 3.8")]
    Version(String),
    #[error("the display refused the connection: {0}")]
    Refused(String),
    #[error("the display does not offer security type None")]
    NoSecurityNone,
}

/// Connects to Xvnc's socket at `path` and goes through the RFB 3.8 handshake with security type
/// None, so that the connection is authenticated before any viewer byte arrives. Connections
/// take `turn` one at a time, so at most one of ours is ever unauthenticated at Xvnc. `limit`
/// covers the wait for the turn too.
pub async fn open_display(
    path: &Path,
    turn: &Mutex<()>,
    limit: Duration,
) -> Result<UnixStream, DisplayError> {
    let open = async {
        let _turn = turn.lock().await;
        let mut stream = UnixStream::connect(path).await?;
        authenticate(&mut stream).await?;
        Ok(stream)
    };
    tokio::time::timeout(limit, open)
        .await
        .map_err(|_| DisplayError::Timeout(limit.as_millis()))?
}

/// The client's half of the RFB 3.8 handshake up to `SecurityResult`, choosing None.
async fn authenticate(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
) -> Result<(), DisplayError> {
    let mut version = [0; 12];
    stream.read_exact(&mut version).await?;
    if &version != VERSION {
        // RFB 3.3, how Xvnc turns away a blacklisted address: security type 0, then why.
        if &version == b"RFB 003.003\n" && stream.read_u32().await? == 0 {
            return Err(DisplayError::Refused(reason(stream).await?));
        }
        let shown = String::from_utf8_lossy(&version).trim_end().to_owned();
        return Err(DisplayError::Version(shown));
    }
    stream.write_all(VERSION).await?;
    let count = stream.read_u8().await?;
    if count == 0 {
        return Err(DisplayError::Refused(reason(stream).await?));
    }
    let mut types = vec![0; usize::from(count)];
    stream.read_exact(&mut types).await?;
    if !types.contains(&SECURITY_NONE) {
        return Err(DisplayError::NoSecurityNone);
    }
    stream.write_all(&[SECURITY_NONE]).await?;
    if stream.read_u32().await? != 0 {
        return Err(DisplayError::Refused(reason(stream).await?));
    }
    Ok(())
}

/// A reason string as RFB sends one (length, then text), cut to [`MAX_REASON`] bytes.
async fn reason(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<String> {
    let length = stream.read_u32().await?.min(MAX_REASON);
    let mut text = vec![0; usize::try_from(length).unwrap_or(0)];
    stream.read_exact(&mut text).await?;
    Ok(String::from_utf8_lossy(&text).escape_debug().to_string())
}

/// Relays until either side ends or breaks a rule, or `stop` resolves; then lets go of whatever
/// keys and buttons the viewer still holds down on the display, empties the clipboard if input
/// passed, and says why it ended. Closing the viewer's WebSocket is the caller's.
///
/// `display` must have come from [`open_display`]: the relay greets the viewer with the version,
/// answers its half of the handshake, and passes on everything from `ClientInit` on. A viewer that
/// has not sent `ClientInit` within `handshake` is disconnected.
pub async fn relay(
    viewer: &mut impl Viewer,
    display: &mut UnixStream,
    input: &impl Input,
    stall: Duration,
    handshake: Duration,
    stop: impl Future<Output = End>,
) -> End {
    let (mut from_display, mut to_display) = display.split();
    let mut filter = Filter::default();
    let mut chunk = BytesMut::with_capacity(CHUNK);
    let mut passed = Vec::new();
    let mut reply = Vec::new();
    let handshake_ends = tokio::time::sleep(handshake);
    tokio::pin!(handshake_ends);
    tokio::pin!(stop);
    let mut input_check = tokio::time::interval(INPUT_CHECK);
    input_check.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let end = match send(viewer, Bytes::from_static(VERSION), stall).await {
        Err(end) => end,
        Ok(()) => loop {
            tokio::select! {
                end = &mut stop => break end,
                () = &mut handshake_ends, if !filter.past_handshake() => {
                    break End::Handshake(handshake.as_secs());
                }
                _ = input_check.tick(), if filter.touched() => {
                    if input.may_send() {
                        continue;
                    }
                    passed.clear();
                    filter.let_go(&mut passed);
                    if let Err(end) = write(&mut to_display, &passed, stall).await {
                        break end;
                    }
                }
                message = viewer.recv() => {
                    let data = match message {
                        Some(Ok(data)) => data,
                        Some(Err(end)) => break end,
                        None => break End::ViewerClosed,
                    };
                    passed.clear();
                    reply.clear();
                    if let Err(refusal) = filter.feed(&data, input, &mut passed, &mut reply) {
                        break End::Refused(refusal);
                    }
                    if !reply.is_empty()
                        && let Err(end) = send(viewer, Bytes::copy_from_slice(&reply), stall).await
                    {
                        break end;
                    }
                    if let Err(end) = write(&mut to_display, &passed, stall).await {
                        break end;
                    }
                }
                read = from_display.read_buf(&mut chunk) => {
                    match read {
                        Ok(0) => break End::DisplayClosed,
                        Ok(_) => {}
                        Err(error) => break End::Display(error),
                    }
                    if let Err(end) = send(viewer, chunk.split().freeze(), stall).await {
                        break end;
                    }
                    // Takes back the buffer just sent, now that the viewer has it.
                    chunk.reserve(CHUNK);
                }
            }
        },
    };
    passed.clear();
    filter.let_go(&mut passed);
    if let Err(error) = write(&mut to_display, &passed, stall).await {
        tracing::debug!(%error, "cannot let go of the keys a live connection held");
    }
    end
}

/// Sends to the viewer; one that has not taken it within `stall` is [`End::Stalled`].
async fn send(viewer: &mut impl Viewer, data: Bytes, stall: Duration) -> Result<(), End> {
    match tokio::time::timeout(stall, viewer.send(data)).await {
        Ok(result) => result,
        Err(_) => Err(End::Stalled(stall.as_secs())),
    }
}

async fn write(
    to: &mut (impl AsyncWrite + Unpin),
    bytes: &[u8],
    stall: Duration,
) -> Result<(), End> {
    if bytes.is_empty() {
        return Ok(());
    }
    match tokio::time::timeout(stall, to.write_all(bytes)).await {
        Ok(result) => result.map_err(End::Display),
        Err(_) => Err(End::Display(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("the display took nothing for {} s", stall.as_secs()),
        ))),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use tokio::io::AsyncReadExt;
    use tokio::sync::{mpsc, oneshot};

    use super::*;
    use crate::filter::VERSION;

    /// A viewer made of two channels; a full outgoing channel is a viewer that does not read.
    pub struct FakeViewer {
        pub from: mpsc::Receiver<Result<Bytes, End>>,
        pub to: mpsc::Sender<Bytes>,
    }

    impl Viewer for FakeViewer {
        async fn recv(&mut self) -> Option<Result<Bytes, End>> {
            self.from.recv().await
        }

        async fn send(&mut self, data: Bytes) -> Result<(), End> {
            self.to
                .send(data)
                .await
                .map_err(|_| End::Viewer("gone".to_owned()))
        }
    }

    #[derive(Default)]
    struct Gate {
        open: AtomicBool,
        seen: AtomicU32,
    }

    impl Input for Gate {
        fn may_send(&self) -> bool {
            self.open.load(Ordering::Acquire)
        }
        fn seen(&self) {
            self.seen.fetch_add(1, Ordering::AcqRel);
        }
    }

    struct Setup {
        to_relay: mpsc::Sender<Result<Bytes, End>>,
        from_relay: mpsc::Receiver<Bytes>,
        /// The fake Xvnc's end.
        server: UnixStream,
        gate: Arc<Gate>,
        /// Ends the relay from outside, as the token's expiry or revocation does.
        stop: oneshot::Sender<End>,
        relay: tokio::task::JoinHandle<End>,
    }

    fn start(outgoing: usize, stall: Duration, handshake: Duration) -> Setup {
        let (to_relay, from) = mpsc::channel(16);
        let (to, from_relay) = mpsc::channel(outgoing);
        let (server, mut display) = UnixStream::pair().unwrap();
        let gate = Arc::new(Gate::default());
        let input = Arc::clone(&gate);
        let (stop, stopped) = oneshot::channel();
        let stopped = async move {
            match stopped.await {
                Ok(end) => end,
                Err(_) => std::future::pending().await,
            }
        };
        let relay = tokio::spawn(async move {
            let mut viewer = FakeViewer { from, to };
            relay(
                &mut viewer,
                &mut display,
                &*input,
                stall,
                handshake,
                stopped,
            )
            .await
        });
        Setup {
            to_relay,
            from_relay,
            server,
            gate,
            stop,
            relay,
        }
    }

    /// The viewer's half of the handshake, in one message; Xvnc gets `ClientInit`.
    async fn handshake(setup: &mut Setup) {
        assert_eq!(&viewer_gets(&mut setup.from_relay).await[..], VERSION);
        let viewer = [&VERSION[..], b"\x01\x00"].concat();
        setup.to_relay.send(Ok(viewer.into())).await.unwrap();
        let mut answer = Vec::new();
        while answer.len() < 6 {
            answer.extend(viewer_gets(&mut setup.from_relay).await);
        }
        assert_eq!(answer, b"\x01\x01\0\0\0\0");
        assert_eq!(read_exactly(&mut setup.server, 1).await, b"\x01");
    }

    async fn read_exactly(server: &mut UnixStream, length: usize) -> Vec<u8> {
        let mut bytes = vec![0; length];
        tokio::time::timeout(Duration::from_secs(2), server.read_exact(&mut bytes))
            .await
            .unwrap()
            .unwrap();
        bytes
    }

    const KEY_A: [u8; 8] = [4, 1, 0, 0, 0, 0, 0, 0x61];
    const KEY_A_UP: [u8; 8] = [4, 0, 0, 0, 0, 0, 0, 0x61];
    const EMPTY_CUT_TEXT: [u8; 8] = [6, 0, 0, 0, 0, 0, 0, 0];
    const UPDATE: [u8; 10] = [3, 1, 0, 0, 0, 0, 5, 0, 3, 32];

    const SECONDS: Duration = Duration::from_secs(5);

    /// The next message the viewer gets.
    async fn viewer_gets(from_relay: &mut mpsc::Receiver<Bytes>) -> Bytes {
        tokio::time::timeout(Duration::from_secs(2), from_relay.recv())
            .await
            .unwrap()
            .unwrap()
    }

    #[tokio::test]
    async fn the_display_passes_through_and_the_viewer_passes_the_filter() {
        let mut setup = start(4, SECONDS, SECONDS);
        // The relay greets the viewer and answers its half of the handshake, split over
        // messages; Xvnc gets only ClientInit, shared forced to 1.
        assert_eq!(&viewer_gets(&mut setup.from_relay).await[..], VERSION);
        for (part, answer) in [
            (&VERSION[..5], &b""[..]),
            (&VERSION[5..], b"\x01\x01"),
            (b"\x01", b"\0\0\0\0"),
            (b"\x00", b""),
        ] {
            setup
                .to_relay
                .send(Ok(Bytes::copy_from_slice(part)))
                .await
                .unwrap();
            if !answer.is_empty() {
                assert_eq!(&viewer_gets(&mut setup.from_relay).await[..], answer);
            }
        }
        assert_eq!(read_exactly(&mut setup.server, 1).await, b"\x01");
        // Server to viewer: unparsed, whatever it is.
        setup.server.write_all(&[0xff; 300]).await.unwrap();
        let mut got = Vec::new();
        while got.len() < 300 {
            got.extend(viewer_gets(&mut setup.from_relay).await);
        }
        assert_eq!(got, [0xff; 300]);
        // Input dropped while the gate is shut, passed when open, packed with an update.
        let packed = [&KEY_A[..], &UPDATE].concat();
        setup
            .to_relay
            .send(Ok(packed.clone().into()))
            .await
            .unwrap();
        assert_eq!(read_exactly(&mut setup.server, 10).await, UPDATE);
        setup.gate.open.store(true, Ordering::Release);
        setup
            .to_relay
            .send(Ok(packed.clone().into()))
            .await
            .unwrap();
        assert_eq!(read_exactly(&mut setup.server, 18).await, packed);
        assert_eq!(setup.gate.seen.load(Ordering::Acquire), 1);
        // The viewer goes: the key it holds down is let go, the clipboard emptied.
        drop(setup.to_relay);
        let end = setup.relay.await.unwrap();
        assert!(matches!(end, End::ViewerClosed), "{end:?}");
        assert_eq!(end.close_code(), NORMAL);
        assert_eq!(
            read_exactly(&mut setup.server, 16).await,
            [KEY_A_UP, EMPTY_CUT_TEXT].concat()
        );
    }

    /// The browser is handed back while the person holds a key and says nothing more: the key
    /// is let go and the clipboard emptied all the same, soon after.
    #[tokio::test]
    async fn when_input_stops_passing_the_relay_lets_go_without_waiting_for_the_viewer() {
        let mut setup = start(4, SECONDS, SECONDS);
        handshake(&mut setup).await;
        setup.gate.open.store(true, Ordering::Release);
        setup
            .to_relay
            .send(Ok(Bytes::from_static(&KEY_A)))
            .await
            .unwrap();
        assert_eq!(read_exactly(&mut setup.server, 8).await, KEY_A);
        // Still allowed: nothing more comes.
        let mut byte = [0];
        let quiet = tokio::time::timeout(INPUT_CHECK * 3, setup.server.read(&mut byte)).await;
        assert!(quiet.is_err(), "{quiet:?}");
        let began = tokio::time::Instant::now();
        setup.gate.open.store(false, Ordering::Release);
        assert_eq!(
            read_exactly(&mut setup.server, 16).await,
            [KEY_A_UP, EMPTY_CUT_TEXT].concat()
        );
        assert!(began.elapsed() < INPUT_CHECK * 3, "{:?}", began.elapsed());
        // Once only; the relay goes on.
        let quiet = tokio::time::timeout(INPUT_CHECK * 3, setup.server.read(&mut byte)).await;
        assert!(quiet.is_err(), "{quiet:?}");
        setup
            .to_relay
            .send(Ok(Bytes::from_static(&UPDATE)))
            .await
            .unwrap();
        assert_eq!(read_exactly(&mut setup.server, 10).await, UPDATE);
    }

    #[tokio::test]
    async fn the_stop_from_outside_ends_the_connection_and_lets_go() {
        let mut setup = start(4, SECONDS, SECONDS);
        handshake(&mut setup).await;
        setup.gate.open.store(true, Ordering::Release);
        setup
            .to_relay
            .send(Ok(Bytes::from_static(&KEY_A)))
            .await
            .unwrap();
        assert_eq!(read_exactly(&mut setup.server, 8).await, KEY_A);
        setup.stop.send(End::Revoked).unwrap();
        let end = tokio::time::timeout(SECONDS, setup.relay)
            .await
            .expect("the relay ends at the stop")
            .unwrap();
        assert!(matches!(end, End::Revoked), "{end:?}");
        assert_eq!(end.close_code(), POLICY);
        assert_eq!(end.to_string(), "the live token was revoked");
        assert_eq!(End::Expired.close_code(), POLICY);
        assert_eq!(
            read_exactly(&mut setup.server, 16).await,
            [KEY_A_UP, EMPTY_CUT_TEXT].concat()
        );
    }

    #[tokio::test]
    async fn a_refused_message_ends_the_connection_with_a_policy_close() {
        let mut setup = start(4, SECONDS, SECONDS);
        let stream = [
            &VERSION[..],
            b"\x01\x01",
            &UPDATE,
            &[150, 1, 0, 0, 0, 0, 0, 0, 0, 0],
        ]
        .concat();
        setup.to_relay.send(Ok(stream.into())).await.unwrap();
        let end = setup.relay.await.unwrap();
        assert!(
            matches!(end, End::Refused(Refusal::MessageType(150))),
            "{end:?}"
        );
        assert_eq!(end.close_code(), POLICY);
        // Nothing of that WebSocket message reached the display, not even what came before
        // the message that broke the rule.
        let mut rest = Vec::new();
        setup.server.read_to_end(&mut rest).await.unwrap();
        assert!(rest.is_empty(), "{rest:?}");
    }

    #[tokio::test]
    async fn text_messages_and_websocket_errors_end_the_connection() {
        let setup = start(4, SECONDS, SECONDS);
        setup.to_relay.send(Err(End::Text)).await.unwrap();
        let end = setup.relay.await.unwrap();
        assert_eq!(end.close_code(), UNSUPPORTED_DATA);
    }

    #[tokio::test]
    async fn a_viewer_that_stops_reading_is_disconnected_after_the_stall_limit() {
        let stall = Duration::from_millis(200);
        let mut setup = start(1, stall, SECONDS);
        let began = tokio::time::Instant::now();
        // The display keeps sending; the viewer takes the first chunk and then nothing.
        let flood = tokio::spawn(async move {
            let chunk = [0u8; 16 * 1024];
            while setup.server.write_all(&chunk).await.is_ok() {}
        });
        assert_eq!(&viewer_gets(&mut setup.from_relay).await[..], VERSION);
        let first = viewer_gets(&mut setup.from_relay).await;
        assert!(!first.is_empty());
        let end = setup.relay.await.unwrap();
        assert!(matches!(end, End::Stalled(_)), "{end:?}");
        assert_eq!(end.close_code(), POLICY);
        let took = began.elapsed();
        assert!((stall..stall * 5).contains(&took), "{took:?}");
        flood.abort();
    }

    #[tokio::test]
    async fn the_display_closing_ends_the_connection() {
        let setup = start(4, SECONDS, SECONDS);
        drop(setup.server);
        let end = setup.relay.await.unwrap();
        assert!(matches!(end, End::DisplayClosed), "{end:?}");
        assert_eq!(end.close_code(), GOING_AWAY);
    }

    #[tokio::test]
    async fn a_viewer_that_does_not_finish_the_handshake_in_time_is_disconnected() {
        let handshake = Duration::from_millis(200);
        let mut setup = start(4, SECONDS, handshake);
        assert_eq!(&viewer_gets(&mut setup.from_relay).await[..], VERSION);
        setup
            .to_relay
            .send(Ok(Bytes::from_static(VERSION)))
            .await
            .unwrap();
        let end = setup.relay.await.unwrap();
        assert!(matches!(end, End::Handshake(_)), "{end:?}");
        assert_eq!(end.close_code(), POLICY);
    }

    /// A fake Xvnc's half of the handshake up to `SecurityResult`; what it read.
    async fn serve_handshake(server: &mut UnixStream, types: &[u8], result: u32) -> Vec<u8> {
        server.write_all(VERSION).await.unwrap();
        let mut got = read_exactly(server, 12).await;
        server
            .write_u8(u8::try_from(types.len()).unwrap())
            .await
            .unwrap();
        server.write_all(types).await.unwrap();
        got.extend(read_exactly(server, 1).await);
        server.write_u32(result).await.unwrap();
        if result != 0 {
            server.write_u32(4).await.unwrap();
            server.write_all(b"no\n!").await.unwrap();
        }
        got
    }

    #[tokio::test]
    async fn the_relay_authenticates_at_xvnc_with_rfb_3_8_and_security_none() {
        let (mut server, mut client) = UnixStream::pair().unwrap();
        let (got, done) = tokio::join!(
            serve_handshake(&mut server, &[2, 1, 16], 0),
            authenticate(&mut client)
        );
        done.unwrap();
        assert_eq!(got, b"RFB 003.008\n\x01");
        // Refused after the choice, with a reason.
        let (mut server, mut client) = UnixStream::pair().unwrap();
        let (_, done) = tokio::join!(
            serve_handshake(&mut server, &[1], 1),
            authenticate(&mut client)
        );
        assert_eq!(
            done.unwrap_err().to_string(),
            "the display refused the connection: no\\n!"
        );
        // None not offered: nothing is chosen.
        let (mut server, mut client) = UnixStream::pair().unwrap();
        server.write_all(VERSION).await.unwrap();
        server.write_all(&[1, 2]).await.unwrap();
        let done = authenticate(&mut client).await;
        assert!(
            matches!(done, Err(DisplayError::NoSecurityNone)),
            "{done:?}"
        );
        // How Xvnc turns away a blacklisted address.
        let (mut server, mut client) = UnixStream::pair().unwrap();
        let refusal = b"Too many security failures";
        server
            .write_all(b"RFB 003.003\n\0\0\0\0\0\0\0\x1a")
            .await
            .unwrap();
        server.write_all(refusal).await.unwrap();
        let done = authenticate(&mut client).await;
        assert_eq!(
            done.unwrap_err().to_string(),
            "the display refused the connection: Too many security failures"
        );
        // Another version.
        let (mut server, mut client) = UnixStream::pair().unwrap();
        server.write_all(b"RFB 003.007\n").await.unwrap();
        let done = authenticate(&mut client).await;
        assert!(matches!(done, Err(DisplayError::Version(_))), "{done:?}");
    }

    #[tokio::test]
    async fn connections_to_xvnc_authenticate_one_at_a_time_within_the_limit() {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "nb-live-relay-{}-{}.sock",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&path);
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        // Counts connections accepted and not yet authenticated; slow to greet.
        let pending = Arc::new(AtomicU32::new(0));
        let most = Arc::new(AtomicU32::new(0));
        let (counted, seen) = (Arc::clone(&pending), Arc::clone(&most));
        let xvnc = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let now = counted.fetch_add(1, Ordering::AcqRel) + 1;
                seen.fetch_max(now, Ordering::AcqRel);
                let counted = Arc::clone(&counted);
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    stream.write_all(VERSION).await.unwrap();
                    let _ = read_exactly(&mut stream, 12).await;
                    stream.write_all(&[1, 1]).await.unwrap();
                    let _ = read_exactly(&mut stream, 1).await;
                    counted.fetch_sub(1, Ordering::AcqRel);
                    stream.write_u32(0).await.unwrap();
                    // Holds the connection open.
                    let _ = stream.read_u8().await;
                });
            }
        });
        let turn = Mutex::new(());
        let open = || open_display(&path, &turn, SECONDS);
        let opened = tokio::join!(open(), open(), open(), open());
        let opened = [opened.0, opened.1, opened.2, opened.3];
        assert!(opened.iter().all(Result::is_ok), "{opened:?}");
        assert_eq!(most.load(Ordering::Acquire), 1);
        // A display that never speaks: the limit.
        xvnc.abort();
        let silent = tokio::net::UnixListener::bind({
            let _ = std::fs::remove_file(&path);
            &path
        })
        .unwrap();
        let limit = Duration::from_millis(100);
        let done = open_display(&path, &turn, limit).await;
        assert!(matches!(done, Err(DisplayError::Timeout(100))), "{done:?}");
        drop(silent);
        let _ = std::fs::remove_file(&path);
    }
}
