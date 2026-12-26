//! The live routes as the daemon serves them: a real WebSocket client on TCP, the router, and a
//! fake Xvnc on a Unix socket.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use futures_util::{SinkExt, StreamExt};
use nb_api::control::{ControlState, LiveRole, LiveTokenId};
use nb_live::{InputGate, Live, LiveLimits, LiveStateResponse, LiveTokens, LiveView, TokenInfo};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UnixListener};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tower::ServiceExt;

const MINUTE: Duration = Duration::from_secs(60);
const KEY_A: [u8; 8] = [4, 1, 0, 0, 0, 0, 0, 0x61];
const UPDATE: [u8; 10] = [3, 1, 0, 0, 0, 0, 5, 0, 3, 32];

#[derive(Default)]
struct Gate {
    open: AtomicBool,
    seen: AtomicU32,
    opened: Mutex<Vec<LiveTokenId>>,
    closed: Mutex<Vec<LiveTokenId>>,
}

impl InputGate for Gate {
    fn may_send(&self, _token: LiveTokenId) -> bool {
        self.open.load(Ordering::Acquire)
    }

    fn input_seen(&self, _token: LiveTokenId) {
        self.seen.fetch_add(1, Ordering::AcqRel);
    }

    fn view(&self, _token: LiveTokenId) -> LiveView {
        let open = self.open.load(Ordering::Acquire);
        LiveView {
            control: if open {
                ControlState::Human
            } else {
                ControlState::Agent
            },
            holder: open.then(|| "김철수".to_owned()),
            holds_input: open,
            help: None,
        }
    }

    fn opened(&self, token: &TokenInfo) {
        self.opened.lock().expect("the list").push(token.id);
    }

    fn closed(&self, token: LiveTokenId) {
        self.closed.lock().expect("the list").push(token);
    }
}

struct Server {
    addr: std::net::SocketAddr,
    app: Router,
    tokens: Arc<LiveTokens>,
    gate: Arc<Gate>,
    /// What the fake Xvnc read, per connection in the order they opened.
    display: mpsc::UnboundedReceiver<(usize, Vec<u8>)>,
    socket: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
    }
}

async fn start(limits: LiveLimits) -> Server {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let socket = std::env::temp_dir().join(format!(
        "nb-live-{}-{}.sock",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&socket);
    let xvnc = UnixListener::bind(&socket).expect("a socket");
    let (got, display) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        for number in 0.. {
            let Ok((mut stream, _)) = xvnc.accept().await else {
                return;
            };
            let got = got.clone();
            tokio::spawn(async move {
                // Xvnc's half of the handshake up to SecurityResult; what the relay sent in it
                // is reported first.
                stream
                    .write_all(b"RFB 003.008\n")
                    .await
                    .expect("a greeting");
                let mut handshake = [0; 13];
                stream
                    .read_exact(&mut handshake[..12])
                    .await
                    .expect("a version");
                stream.write_all(&[1, 1]).await.expect("security types");
                stream
                    .read_exact(&mut handshake[12..])
                    .await
                    .expect("a choice");
                stream.write_all(&[0; 4]).await.expect("a result");
                let _ = got.send((number, handshake.to_vec()));
                let mut buffer = [0; 4096];
                while let Ok(read @ 1..) = stream.read(&mut buffer).await {
                    let _ = got.send((number, buffer[..read].to_vec()));
                }
            });
        }
    });
    let tokens = Arc::new(LiveTokens::new());
    let gate = Arc::new(Gate::default());
    let live = Arc::new(Live::new(
        Arc::clone(&tokens),
        Arc::clone(&gate) as Arc<dyn InputGate>,
        socket.clone(),
        limits,
    ));
    let app: Router = nb_live::router(live);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let addr = listener.local_addr().expect("an address");
    tokio::spawn(axum::serve(listener, app.clone()).into_future());
    Server {
        addr,
        app,
        tokens,
        gate,
        display,
        socket,
    }
}

type Client = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// How a client presents its live token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Carry {
    /// As the viewer page does: subprotocols `binary` and `live-token.<token>`.
    Protocol,
    /// The token subprotocol alone.
    ProtocolWithoutBinary,
    /// `Authorization: Bearer`, offering `binary`.
    Bearer,
    /// In the query, as before; no longer taken.
    Query,
}

/// Opens the live WebSocket as the viewer page does.
async fn open(server: &Server, token: &str) -> Result<Client, StatusCode> {
    open_with(server, token, Carry::Protocol).await
}

async fn open_with(server: &Server, token: &str, carry: Carry) -> Result<Client, StatusCode> {
    let url = if carry == Carry::Query {
        format!("ws://{}/v1/live?token={token}", server.addr)
    } else {
        format!("ws://{}/v1/live", server.addr)
    };
    let mut request = url.into_client_request().expect("a request");
    let protocols = match carry {
        Carry::Protocol => format!("binary, live-token.{token}"),
        Carry::ProtocolWithoutBinary => format!("live-token.{token}"),
        Carry::Bearer | Carry::Query => "binary".to_owned(),
    };
    request.headers_mut().insert(
        header::SEC_WEBSOCKET_PROTOCOL,
        protocols.parse().expect("a header"),
    );
    if carry == Carry::Bearer {
        request.headers_mut().insert(
            header::AUTHORIZATION,
            format!("Bearer {token}").parse().expect("a header"),
        );
    }
    let stream = TcpStream::connect(server.addr).await.expect("a connection");
    match tokio_tungstenite::client_async(request, MaybeTlsStream::Plain(stream)).await {
        Ok((client, response)) => {
            // The server answers `binary` and nothing of the token.
            let answered = response.headers().get_all(header::SEC_WEBSOCKET_PROTOCOL);
            assert_eq!(answered.iter().collect::<Vec<_>>(), ["binary"]);
            if !token.is_empty() {
                for (name, value) in response.headers() {
                    let value = value.to_str().unwrap_or_default();
                    assert!(!value.contains(token), "{name} carries the token");
                }
            }
            Ok(client)
        }
        Err(tungstenite::Error::Http(response)) => Err(response.status()),
        Err(error) => panic!("{error}"),
    }
}

/// Reads binary messages until `length` bytes came.
async fn read(client: &mut Client, length: usize) -> Vec<u8> {
    let mut got = Vec::new();
    while got.len() < length {
        let message = tokio::time::timeout(Duration::from_secs(2), client.next())
            .await
            .expect("a message in time")
            .expect("an open connection")
            .expect("a good message");
        got.extend(message.into_data());
    }
    got
}

/// The next close frame's code and reason.
async fn closed(client: &mut Client) -> (CloseCode, String) {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(2), client.next())
            .await
            .expect("a message in time");
        if let Some(Ok(Message::Close(Some(frame)))) = message {
            return (frame.code, frame.reason.to_string());
        }
        assert!(
            matches!(message, Some(Ok(_))),
            "closed without a frame: {message:?}"
        );
    }
}

/// What the fake Xvnc reads next on connection `number`, `length` bytes.
async fn display_got(server: &mut Server, number: usize, length: usize) -> Vec<u8> {
    let mut got = Vec::new();
    while got.len() < length {
        let (from, bytes) = tokio::time::timeout(Duration::from_secs(2), server.display.recv())
            .await
            .expect("bytes in time")
            .expect("the fake display");
        assert_eq!(from, number, "bytes from another connection");
        got.extend(bytes);
    }
    got
}

/// The viewer's half of the handshake, answered by the relay; shared flag 0.
async fn handshake(client: &mut Client) {
    assert_eq!(read(client, 12).await, b"RFB 003.008\n");
    client
        .send(Message::binary(&b"RFB 003.008\n"[..]))
        .await
        .expect("sent");
    assert_eq!(read(client, 2).await, [1, 1], "one security type, None");
    client.send(Message::binary(&[1][..])).await.expect("sent");
    assert_eq!(read(client, 4).await, [0; 4], "SecurityResult OK");
    client.send(Message::binary(&[0][..])).await.expect("sent");
}

#[tokio::test]
async fn the_socket_takes_a_fresh_live_token_as_a_subprotocol_or_a_bearer_token() {
    let server = start(LiveLimits::default()).await;
    let issued = server.tokens.issue(LiveRole::Viewer, "a", MINUTE).unwrap();
    let token = issued.secret.expose();
    let short = server
        .tokens
        .issue(LiveRole::Controller, "b", Duration::from_millis(1))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    let wrong = "0".repeat(64);
    for (presented, carry) in [
        ("", Carry::Protocol),
        (wrong.as_str(), Carry::Protocol),
        (wrong.as_str(), Carry::Bearer),
        (short.secret.expose(), Carry::Protocol),
        // The query is not read: the address is what proxies log.
        (token, Carry::Query),
    ] {
        assert_eq!(
            open_with(&server, presented, carry).await.err(),
            Some(StatusCode::UNAUTHORIZED),
            "{carry:?}"
        );
    }
    assert_eq!(
        open_with(&server, token, Carry::ProtocolWithoutBinary)
            .await
            .err(),
        Some(StatusCode::BAD_REQUEST)
    );
    assert!(open(&server, token).await.is_ok());
    assert!(open_with(&server, token, Carry::Bearer).await.is_ok());
}

#[tokio::test]
async fn rfb_flows_through_the_filter_and_input_follows_the_gate_and_the_role() {
    let mut server = start(LiveLimits::default()).await;
    let controller = server
        .tokens
        .issue(LiveRole::Controller, "c", MINUTE)
        .unwrap();
    let viewer = server.tokens.issue(LiveRole::Viewer, "v", MINUTE).unwrap();
    let mut first = open(&server, controller.secret.expose()).await.unwrap();
    handshake(&mut first).await;
    assert_eq!(
        display_got(&mut server, 0, 14).await,
        b"RFB 003.008\n\x01\x01",
        "shared forced to 1"
    );
    let mut second = open_with(&server, viewer.secret.expose(), Carry::Bearer)
        .await
        .unwrap();
    handshake(&mut second).await;
    assert_eq!(
        display_got(&mut server, 1, 14).await,
        b"RFB 003.008\n\x01\x01"
    );
    let packed = [&KEY_A[..], &UPDATE].concat();
    // The gate is shut: only the update request passes, from both.
    first.send(Message::binary(packed.clone())).await.unwrap();
    assert_eq!(display_got(&mut server, 0, 10).await, UPDATE);
    // Open: the controller's key passes, the viewer's never does.
    server.gate.open.store(true, Ordering::Release);
    second.send(Message::binary(packed.clone())).await.unwrap();
    assert_eq!(display_got(&mut server, 1, 10).await, UPDATE);
    first.send(Message::binary(packed.clone())).await.unwrap();
    assert_eq!(display_got(&mut server, 0, 18).await, packed);
    assert_eq!(server.gate.seen.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn refused_and_text_messages_close_with_a_code_and_a_reason() {
    let server = start(LiveLimits::default()).await;
    let issued = server
        .tokens
        .issue(LiveRole::Controller, "c", MINUTE)
        .unwrap();
    let mut client = open(&server, issued.secret.expose()).await.unwrap();
    handshake(&mut client).await;
    client
        .send(Message::binary(vec![150, 1, 0, 0, 0, 0, 0, 0, 0, 0]))
        .await
        .unwrap();
    assert_eq!(
        closed(&mut client).await,
        (
            CloseCode::Policy,
            "message type 150 is not allowed".to_owned()
        )
    );
    let other = server.tokens.issue(LiveRole::Viewer, "v", MINUTE).unwrap();
    let mut client = open(&server, other.secret.expose()).await.unwrap();
    client.send(Message::text("RFB 003.008\n")).await.unwrap();
    assert_eq!(closed(&mut client).await.0, CloseCode::Unsupported);
}

/// Waits until `check` holds, for up to a second.
async fn eventually(mut check: impl FnMut() -> bool) -> bool {
    for _ in 0..50 {
        if check() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    check()
}

/// Opens a connection with `token`, retrying while the one before still counts.
async fn open_again(server: &Server, token: &str) -> Client {
    for _ in 0..50 {
        if let Ok(client) = open(server, token).await {
            return client;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the closed connection's place did not come back");
}

/// A controller link has one connection, the one whose input reaches the display; a viewer
/// link two. The gate hears of each token's first and last connection.
#[tokio::test]
async fn each_token_has_its_own_cap_and_the_gate_hears_of_it_once() {
    let server = start(LiveLimits::default()).await;
    let controller = server
        .tokens
        .issue(LiveRole::Controller, "c", MINUTE)
        .unwrap();
    let viewer = server.tokens.issue(LiveRole::Viewer, "v", MINUTE).unwrap();
    let (controller_token, viewer_token) = (controller.secret.expose(), viewer.secret.expose());
    let first = open(&server, controller_token).await.unwrap();
    for carry in [Carry::Protocol, Carry::Bearer] {
        assert_eq!(
            open_with(&server, controller_token, carry).await.err(),
            Some(StatusCode::CONFLICT),
            "a second connection of the controller link, {carry:?}"
        );
    }
    let watching = (
        open(&server, viewer_token).await.unwrap(),
        open(&server, viewer_token).await.unwrap(),
    );
    assert_eq!(
        open(&server, viewer_token).await.err(),
        Some(StatusCode::CONFLICT)
    );
    assert_eq!(
        *server.gate.opened.lock().unwrap(),
        [controller.info.id, viewer.info.id]
    );
    // Its one connection closed: the link may open one again.
    drop(first);
    let again = open_again(&server, controller_token).await;
    assert_eq!(*server.gate.closed.lock().unwrap(), [controller.info.id]);
    drop((again, watching));
    assert!(eventually(|| server.gate.closed.lock().unwrap().len() == 3).await);
    assert_eq!(
        *server.gate.opened.lock().unwrap(),
        [controller.info.id, viewer.info.id, controller.info.id]
    );
}

/// Viewers share one place fewer than there are, so a controller always finds one.
#[tokio::test]
async fn viewers_cannot_take_every_place_from_a_controller() {
    let server = start(LiveLimits {
        connections: 3,
        ..LiveLimits::default()
    })
    .await;
    let mut open_clients = Vec::new();
    for label in ["a", "b"] {
        let viewer = server
            .tokens
            .issue(LiveRole::Viewer, label, MINUTE)
            .unwrap();
        let token = viewer.secret.expose().to_owned();
        if label == "a" {
            open_clients.push(open(&server, &token).await.unwrap());
            open_clients.push(open(&server, &token).await.unwrap());
        } else {
            assert_eq!(
                open(&server, &token).await.err(),
                Some(StatusCode::SERVICE_UNAVAILABLE),
                "the viewers' places are taken"
            );
        }
    }
    let controller = server
        .tokens
        .issue(LiveRole::Controller, "c", MINUTE)
        .unwrap();
    open_clients.push(open(&server, controller.secret.expose()).await.unwrap());
    let another = server
        .tokens
        .issue(LiveRole::Controller, "d", MINUTE)
        .unwrap();
    assert_eq!(
        open(&server, another.secret.expose()).await.err(),
        Some(StatusCode::SERVICE_UNAVAILABLE),
        "every place is taken"
    );
    // The refused tries were not counted for their tokens.
    assert_eq!(server.gate.opened.lock().unwrap().len(), 2);
    assert!(server.gate.closed.lock().unwrap().is_empty());
}

async fn state_status(server: &Server, token: &str) -> StatusCode {
    get(&server.app, "/v1/live/state", Some(token))
        .await
        .status()
}

/// At expiry a viewer's connection closes; a controller's that holds control stays until the
/// browser is handed back, and the page's state answers meanwhile.
#[tokio::test]
async fn connections_end_at_expiry_unless_they_hold_control() {
    let server = start(LiveLimits::default()).await;
    let ttl = Duration::from_millis(400);
    let viewer = server.tokens.issue(LiveRole::Viewer, "v", ttl).unwrap();
    let controller = server.tokens.issue(LiveRole::Controller, "c", ttl).unwrap();
    let mut watching = open(&server, viewer.secret.expose()).await.unwrap();
    let mut holding = open(&server, controller.secret.expose()).await.unwrap();
    handshake(&mut watching).await;
    handshake(&mut holding).await;
    server.gate.open.store(true, Ordering::Release);
    assert_eq!(
        closed(&mut watching).await,
        (CloseCode::Policy, "the live token expired".to_owned())
    );
    assert_eq!(
        state_status(&server, viewer.secret.expose()).await,
        StatusCode::UNAUTHORIZED
    );
    // Holding control: still open past the expiry, and its state answers.
    let quiet = tokio::time::timeout(Duration::from_millis(1500), holding.next()).await;
    assert!(quiet.is_err(), "{quiet:?}");
    assert_eq!(
        state_status(&server, controller.secret.expose()).await,
        StatusCode::OK
    );
    // A new connection of it is refused.
    assert_eq!(
        open(&server, controller.secret.expose()).await.err(),
        Some(StatusCode::UNAUTHORIZED)
    );
    // Handed back: it closes too, and the token is good for nothing.
    server.gate.open.store(false, Ordering::Release);
    let (code, reason) = tokio::time::timeout(Duration::from_secs(3), closed(&mut holding))
        .await
        .expect("closed after the hand-back");
    assert_eq!(
        (code, reason.as_str()),
        (CloseCode::Policy, "the live token expired")
    );
    let token = controller.secret.expose();
    assert!(
        eventually(|| server.tokens.check_connected(token).is_none()).await,
        "forgotten with its last connection"
    );
    assert_eq!(state_status(&server, token).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_revoked_token_s_connections_close_and_it_opens_nothing_more() {
    let server = start(LiveLimits::default()).await;
    let issued = server.tokens.issue(LiveRole::Viewer, "v", MINUTE).unwrap();
    let other = server.tokens.issue(LiveRole::Viewer, "w", MINUTE).unwrap();
    let token = issued.secret.expose();
    let mut first = open(&server, token).await.unwrap();
    let mut second = open(&server, token).await.unwrap();
    let mut kept = open(&server, other.secret.expose()).await.unwrap();
    handshake(&mut first).await;
    assert!(server.tokens.revoke(issued.info.id));
    for client in [&mut first, &mut second] {
        assert_eq!(
            closed(client).await,
            (CloseCode::Policy, "the live token was revoked".to_owned())
        );
    }
    assert_eq!(
        open(&server, token).await.err(),
        Some(StatusCode::UNAUTHORIZED)
    );
    assert_eq!(state_status(&server, token).await, StatusCode::UNAUTHORIZED);
    // The other token's connection goes on.
    handshake(&mut kept).await;
    assert!(eventually(|| server.gate.closed.lock().unwrap().len() == 1).await);
}

#[tokio::test]
async fn without_the_display_the_socket_answers_503() {
    let server = start(LiveLimits::default()).await;
    std::fs::remove_file(&server.socket).unwrap();
    let issued = server.tokens.issue(LiveRole::Viewer, "v", MINUTE).unwrap();
    assert_eq!(
        open(&server, issued.secret.expose()).await.err(),
        Some(StatusCode::SERVICE_UNAVAILABLE)
    );
    // The try was not counted: both of the link's connections are still to be had.
    assert!(server.tokens.check(issued.secret.expose()).is_some());
    assert_eq!(server.gate.closed.lock().unwrap().len(), 1);
}

async fn get(app: &Router, path: &str, token: Option<&str>) -> axum::response::Response {
    let mut request = Request::builder().uri(path);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    app.clone()
        .oneshot(request.body(Body::empty()).expect("a request"))
        .await
        .expect("an answer")
}

async fn body(response: axum::response::Response) -> Vec<u8> {
    axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body")
        .to_vec()
}

#[tokio::test]
async fn the_state_is_the_view_of_the_tokens_person() {
    let server = start(LiveLimits::default()).await;
    let issued = server
        .tokens
        .issue(LiveRole::Controller, "이영희", MINUTE)
        .unwrap();
    let response = get(&server.app, "/v1/live/state", None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let error: serde_json::Value = serde_json::from_slice(&body(response).await).unwrap();
    assert_eq!(error["error"]["code"], "unauthorized");
    server.gate.open.store(true, Ordering::Release);
    let response = get(&server.app, "/v1/live/state", Some(issued.secret.expose())).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let state: LiveStateResponse = serde_json::from_slice(&body(response).await).unwrap();
    assert_eq!(state.label, "이영희");
    assert_eq!(state.role, LiveRole::Controller);
    assert_eq!(state.view.control, ControlState::Human);
    assert!(state.view.holds_input);
    // The token is not accepted in the query here.
    let path = format!("/v1/live/state?token={}", issued.secret.expose());
    assert_eq!(
        get(&server.app, &path, None).await.status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn the_page_and_its_files_are_served_with_their_headers() {
    let server = start(LiveLimits::default()).await;
    let response = get(&server.app, "/live/", None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let headers = response.headers().clone();
    assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
    let policy = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(
        policy.starts_with("default-src 'none'; script-src 'self';"),
        "{policy}"
    );
    let page = String::from_utf8(body(response).await).unwrap();
    assert!(page.contains(r#"<script type="module" src="viewer.js">"#));
    assert!(page.contains(r#"rel="icon" type="image/svg+xml" href="icon.svg""#));
    assert!(page.contains(r#"<img src="icon.svg""#));
    assert!(!page.contains("<script>"), "no inline script");
    let response = get(&server.app, "/live", None).await;
    assert_eq!(response.status(), StatusCode::PERMANENT_REDIRECT);
    assert_eq!(response.headers()[header::LOCATION], "live/");
    // Cached and asked again: the same file is 304 without a body.
    let response = get(&server.app, "/live/novnc/core/rfb.js", None).await;
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
    let tag = response.headers()[header::ETAG].clone();
    assert!(tag.to_str().unwrap().starts_with('"'));
    let again = Request::builder()
        .uri("/live/novnc/core/rfb.js")
        .header(header::IF_NONE_MATCH, tag.clone())
        .body(Body::empty())
        .unwrap();
    let response = server.app.clone().oneshot(again).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(response.headers()[header::ETAG], tag);
    assert_eq!(body(response).await, b"");
    for (path, kind) in [
        ("/live/viewer.js", "text/javascript; charset=utf-8"),
        ("/live/icon.svg", "image/svg+xml"),
        ("/live/viewer.css", "text/css; charset=utf-8"),
        ("/live/novnc/core/rfb.js", "text/javascript; charset=utf-8"),
        (
            "/live/novnc/vendor/pako/lib/zlib/inflate.js",
            "text/javascript; charset=utf-8",
        ),
        ("/live/novnc/LICENSE.txt", "text/plain; charset=utf-8"),
    ] {
        let response = get(&server.app, path, None).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(response.headers()[header::CONTENT_TYPE], kind, "{path}");
        assert_eq!(
            response.headers()[header::X_CONTENT_TYPE_OPTIONS],
            "nosniff"
        );
    }
    for missing in [
        "/live/nothing.js",
        "/live/novnc/core/",
        "/live/../Cargo.toml",
    ] {
        let response = get(&server.app, missing, None).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{missing}");
    }
    // A plain GET of the socket with a good token: not a WebSocket.
    let issued = server.tokens.issue(LiveRole::Viewer, "v", MINUTE).unwrap();
    let response = get(&server.app, "/v1/live", Some(issued.secret.expose())).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}
