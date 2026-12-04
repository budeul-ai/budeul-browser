//! A small RFB 3.8 client over the live view's WebSocket (`/v1/live`), for the tests that act
//! as the person: the handshake, pointer and key events, the clipboard (plain and extended),
//! and reading what the server sends. The live token goes as the subprotocol
//! `live-token.<token>` beside `binary`, as the viewer page sends it; [`connect_with`] also
//! sends it the other ways, to see them refused. Nothing here prints it. The same as
//! `crates/nb-live/examples/probe.rs` does, cut to what the cases need.

use std::fmt;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpSocket, TcpStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{self, Message};

use crate::env::env;

const RAW: i32 = 0;
const EXTENDED_DESKTOP_SIZE: i32 = -308;
const DESKTOP_SIZE: i32 = -223;
const LAST_RECT: i32 = -224;
pub const CONTROL_L: u32 = 0xffe3;
pub const RETURN: u32 = 0xff0d;
pub const TAB: u32 = 0xff09;
pub const F11: u32 = 0xffc8;
/// The pseudo-encoding that offers the extended clipboard.
pub const EXTENDED_CLIPBOARD: i32 = 0xc0a1_e5ce_u32.cast_signed();
pub const CLIPBOARD_TEXT: u32 = 1;
pub const CLIPBOARD_CAPS: u32 = 1 << 24;
pub const CLIPBOARD_REQUEST: u32 = 1 << 25;
pub const CLIPBOARD_PEEK: u32 = 1 << 26;
pub const CLIPBOARD_NOTIFY: u32 = 1 << 27;
pub const CLIPBOARD_PROVIDE: u32 = 1 << 28;

/// How a connection carries its live token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carry {
    /// `Sec-WebSocket-Protocol: binary, live-token.<token>`, as the viewer page sends it.
    Protocol,
    /// `live-token.<token>` without `binary`.
    ProtocolAlone,
    /// `Authorization: Bearer <token>`, for clients that are not browsers.
    Bearer,
    /// `?token=<token>` in the address, which the live view no longer reads.
    Query,
}

/// How a connection ended, or that it did not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    Closed {
        code: u16,
        reason: String,
    },
    Eof,
    Error(String),
    /// Nothing came for the time given and the connection is still open.
    Open,
}

impl fmt::Display for Ended {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ended::Closed { code, reason } => write!(f, "close frame {code} \"{reason}\""),
            Ended::Eof => f.write_str("end of stream without a close frame"),
            Ended::Error(error) => write!(f, "error: {error}"),
            Ended::Open => f.write_str("still open"),
        }
    }
}

/// What the server sent, as far as the cases look.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    pub updates: u32,
    pub encodings: Vec<i32>,
    pub pixels: u64,
    pub bells: u32,
    /// The text of each `ServerCutText`.
    pub cut_texts: Vec<Vec<u8>>,
    /// The flags of each extended clipboard message.
    pub clipboard: Vec<u32>,
}

pub struct Rfb {
    ws: WebSocketStream<TcpStream>,
    buffer: Vec<u8>,
    pub width: u16,
    pub height: u16,
    pub name: String,
    pub seen: Seen,
}

/// Opens the WebSocket with `token` as the viewer page sends it; `Err` is the HTTP status of a
/// refusal.
pub async fn connect(token: &str) -> Result<WebSocketStream<TcpStream>, u16> {
    connect_with(token, Carry::Protocol).await.map(|(ws, _)| ws)
}

/// Opens the WebSocket with `token` carried as `carry` says. With the socket comes the
/// response's headers, names and values, to see what the server answered.
pub async fn connect_with(
    token: &str,
    carry: Carry,
) -> Result<(WebSocketStream<TcpStream>, Vec<(String, String)>), u16> {
    let address = &env().address;
    let socket_address = tokio::net::lookup_host(address.as_str())
        .await
        .ok()
        .and_then(|mut found| found.next())
        .unwrap_or_else(|| panic!("cannot resolve {address}"));
    let socket = if socket_address.is_ipv4() {
        TcpSocket::new_v4()
    } else {
        TcpSocket::new_v6()
    }
    .unwrap_or_else(|error| panic!("a socket: {error}"));
    // As browsers do: no Nagle, so a short message is not held back.
    socket
        .set_nodelay(true)
        .unwrap_or_else(|error| panic!("TCP_NODELAY: {error}"));
    let stream = socket
        .connect(socket_address)
        .await
        .unwrap_or_else(|error| panic!("connect to {address}: {error}"));
    let url = if carry == Carry::Query {
        format!("ws://{address}/v1/live?token={token}")
    } else {
        format!("ws://{address}/v1/live")
    };
    let mut request = url
        .into_client_request()
        .unwrap_or_else(|_| panic!("a WebSocket request to {address}"));
    let header = |value: String| {
        HeaderValue::from_str(&value)
            .unwrap_or_else(|_| panic!("the live token is not a header value"))
    };
    match carry {
        Carry::Protocol => {
            let protocols = header(format!("binary, live-token.{token}"));
            request
                .headers_mut()
                .insert("sec-websocket-protocol", protocols);
        }
        Carry::ProtocolAlone => {
            let protocol = header(format!("live-token.{token}"));
            request
                .headers_mut()
                .insert("sec-websocket-protocol", protocol);
        }
        Carry::Bearer => {
            let bearer = header(format!("Bearer {token}"));
            request.headers_mut().insert("authorization", bearer);
        }
        Carry::Query => {}
    }
    match tokio_tungstenite::client_async(request, stream).await {
        Ok((ws, response)) => {
            let headers = response
                .headers()
                .iter()
                .map(|(name, value)| {
                    (
                        name.as_str().to_owned(),
                        String::from_utf8_lossy(value.as_bytes()).into_owned(),
                    )
                })
                .collect();
            Ok((ws, headers))
        }
        Err(tungstenite::Error::Http(response)) => Err(response.status().as_u16()),
        // The error names the request, which may hold the token: only its kind is shown.
        Err(error) => panic!("the WebSocket handshake failed: {}", kind(&error)),
    }
}

/// What went wrong in a handshake, without the request it names.
fn kind(error: &tungstenite::Error) -> &'static str {
    match error {
        tungstenite::Error::Protocol(_) => "a protocol error",
        tungstenite::Error::Io(_) => "an I/O error",
        tungstenite::Error::Url(_) => "a bad address",
        _ => "another error",
    }
}

impl Rfb {
    /// Connects and does the RFB handshake (no authentication; the token was the gate), asking
    /// to share the display, then sets 32-bit true colour and Raw encoding.
    pub async fn open(token: &str) -> Self {
        let ws = connect(token)
            .await
            .unwrap_or_else(|status| panic!("the live view refused the token: HTTP {status}"));
        let mut rfb = Self {
            ws,
            buffer: Vec::new(),
            width: 0,
            height: 0,
            name: String::new(),
            seen: Seen::default(),
        };
        let version = rfb.read(12).await;
        assert_eq!(version, b"RFB 003.008\n", "the server's version");
        rfb.send(&version).await;
        let count = rfb.read(1).await[0];
        let types = rfb.read(usize::from(count)).await;
        assert_eq!(types, [1], "security types: None only");
        rfb.send(&[1]).await;
        assert_eq!(rfb.read(4).await, [0, 0, 0, 0], "security result");
        rfb.send(&[1]).await;
        let init = rfb.read(24).await;
        rfb.width = u16::from_be_bytes([init[0], init[1]]);
        rfb.height = u16::from_be_bytes([init[2], init[3]]);
        let length = u32::from_be_bytes([init[20], init[21], init[22], init[23]]);
        let name = rfb
            .read(usize::try_from(length).unwrap_or(usize::MAX))
            .await;
        rfb.name = String::from_utf8_lossy(&name).into_owned();
        // 32 bits per pixel, depth 24, little-endian, true colour.
        rfb.send(&[
            0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0,
        ])
        .await;
        rfb.encodings(&[RAW]).await;
        rfb
    }

    pub async fn send(&mut self, bytes: &[u8]) {
        self.ws
            .send(Message::binary(bytes.to_vec()))
            .await
            .unwrap_or_else(|error| panic!("sending to the live view: {error}"));
    }

    /// Sends a WebSocket text message, which RFB does not use.
    pub async fn send_text(&mut self, text: &str) {
        self.ws
            .send(Message::text(text))
            .await
            .unwrap_or_else(|error| panic!("sending to the live view: {error}"));
    }

    /// More bytes from the server, or how the connection ended.
    async fn fill(&mut self) -> Result<(), Ended> {
        loop {
            match self.ws.next().await {
                Some(Ok(Message::Binary(data))) => {
                    self.buffer.extend_from_slice(&data);
                    return Ok(());
                }
                Some(Ok(Message::Close(frame))) => {
                    return Err(frame.map_or(Ended::Eof, |frame| Ended::Closed {
                        code: frame.code.into(),
                        reason: frame.reason.to_string(),
                    }));
                }
                Some(Ok(_)) => {}
                Some(Err(error)) => return Err(Ended::Error(error.to_string())),
                None => return Err(Ended::Eof),
            }
        }
    }

    async fn try_read(&mut self, length: usize) -> Result<Vec<u8>, Ended> {
        while self.buffer.len() < length {
            self.fill().await?;
        }
        Ok(self.buffer.drain(..length).collect())
    }

    async fn read(&mut self, length: usize) -> Vec<u8> {
        self.try_read(length)
            .await
            .unwrap_or_else(|ended| panic!("the live view ended: {ended}"))
    }

    pub async fn encodings(&mut self, list: &[i32]) {
        let mut message = vec![2, 0];
        message.extend(u16::try_from(list.len()).unwrap_or(u16::MAX).to_be_bytes());
        for encoding in list {
            message.extend(encoding.to_be_bytes());
        }
        self.send(&message).await;
    }

    /// `FramebufferUpdateRequest` for the whole screen.
    pub async fn request(&mut self, incremental: bool) {
        let mut message = vec![3, u8::from(incremental), 0, 0, 0, 0];
        message.extend(self.width.to_be_bytes());
        message.extend(self.height.to_be_bytes());
        self.send(&message).await;
    }

    pub async fn key(&mut self, down: bool, keysym: u32) {
        let mut message = vec![4, u8::from(down), 0, 0];
        message.extend(keysym.to_be_bytes());
        self.send(&message).await;
    }

    /// Presses the keys in order and lets them go in reverse, as a chord such as Ctrl+V.
    pub async fn chord(&mut self, keys: &[u32]) {
        for &key in keys {
            self.key(true, key).await;
        }
        for &key in keys.iter().rev() {
            self.key(false, key).await;
        }
    }

    /// Types ASCII text, one key press each (Latin-1 keysyms are the character codes).
    pub async fn type_ascii(&mut self, text: &str) {
        assert!(text.is_ascii(), "only ASCII has a keysym equal to its code");
        for c in text.chars() {
            self.chord(&[u32::from(c)]).await;
        }
    }

    pub async fn pointer(&mut self, buttons: u8, x: u16, y: u16) {
        let mut message = vec![5, buttons];
        message.extend(x.to_be_bytes());
        message.extend(y.to_be_bytes());
        self.send(&message).await;
    }

    /// Moves there, presses the left button and lets it go.
    pub async fn click(&mut self, x: u16, y: u16) {
        self.pointer(0, x, y).await;
        self.pointer(1, x, y).await;
        self.pointer(0, x, y).await;
    }

    /// An extended clipboard message: a negative length, the flags, then `rest`.
    pub async fn extended(&mut self, flags: u32, rest: &[u8]) {
        let length = i32::try_from(4 + rest.len()).unwrap_or(i32::MAX);
        let mut message = vec![6, 0, 0, 0];
        message.extend((-length).to_be_bytes());
        message.extend(flags.to_be_bytes());
        message.extend(rest);
        self.send(&message).await;
    }

    /// Pastes `text` (any Unicode) the way noVNC's `clipboardPasteFrom` does, over the
    /// extended clipboard: offers it, waits for Xvnc's capabilities, answers with its own,
    /// says text is there (notify), presses Ctrl+V into what has the focus and provides the
    /// text, UTF-8, when Xvnc asks. Returns whether Xvnc asked within 5 s.
    pub async fn paste_utf8(&mut self, text: &str) -> bool {
        self.encodings(&[RAW, EXTENDED_CLIPBOARD]).await;
        assert!(
            self.wait_clipboard(Duration::from_secs(5), |flags| flags & CLIPBOARD_CAPS != 0)
                .await,
            "no clipboard capabilities from the live view within 5 s"
        );
        // noVNC's answer: every action, text only, no size limit given.
        self.extended(0x1f00_0000 | CLIPBOARD_TEXT, &[0; 4]).await;
        self.extended(CLIPBOARD_NOTIFY | CLIPBOARD_TEXT, &[]).await;
        self.chord(&[CONTROL_L, u32::from('v')]).await;
        let asked = self
            .wait_clipboard(Duration::from_secs(5), |flags| {
                flags & CLIPBOARD_REQUEST != 0 && flags & CLIPBOARD_CAPS == 0
            })
            .await;
        if asked {
            let mut data = text.as_bytes().to_vec();
            data.push(0);
            let mut plain = u32::try_from(data.len())
                .unwrap_or(u32::MAX)
                .to_be_bytes()
                .to_vec();
            plain.extend(data);
            self.extended(CLIPBOARD_PROVIDE | CLIPBOARD_TEXT, &zlib_stored(&plain))
                .await;
        }
        self.round_trip().await;
        asked
    }

    /// Reads server messages, asking for incremental updates, until an extended clipboard
    /// message whose flags `wanted` takes has come (counting those that came before), or
    /// `within` has passed.
    pub async fn wait_clipboard(&mut self, within: Duration, wanted: impl Fn(u32) -> bool) -> bool {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            if self.seen.clipboard.iter().any(|&flags| wanted(flags)) {
                return true;
            }
            self.request(true).await;
            match tokio::time::timeout_at(deadline, self.message()).await {
                Err(_) => return false,
                Ok(Err(ended)) => panic!("the live view ended: {ended}"),
                Ok(Ok(_)) => {}
            }
        }
    }

    /// `ClientCutText`: puts Latin-1 `text` on the display's clipboard.
    pub async fn cut_text(&mut self, text: &str) {
        let mut message = vec![6, 0, 0, 0];
        message.extend(u32::try_from(text.len()).unwrap_or(u32::MAX).to_be_bytes());
        message.extend(text.as_bytes());
        self.send(&message).await;
    }

    /// Reads one server message; `true` when it was a whole framebuffer update. Bells and
    /// clipboard messages are noted in `seen`.
    async fn message(&mut self) -> Result<bool, Ended> {
        let kind = self.try_read(1).await?[0];
        match kind {
            0 => {
                let header = self.try_read(3).await?;
                let count = u16::from_be_bytes([header[1], header[2]]);
                for _ in 0..count {
                    let rect = self.try_read(12).await?;
                    let w = u64::from(u16::from_be_bytes([rect[4], rect[5]]));
                    let h = u64::from(u16::from_be_bytes([rect[6], rect[7]]));
                    let encoding = i32::from_be_bytes([rect[8], rect[9], rect[10], rect[11]]);
                    self.seen.encodings.push(encoding);
                    match encoding {
                        RAW => {
                            self.try_read(usize::try_from(w * h * 4).unwrap_or(usize::MAX))
                                .await?;
                            self.seen.pixels += w * h;
                        }
                        EXTENDED_DESKTOP_SIZE => {
                            let screens = self.try_read(4).await?[0];
                            self.try_read(16 * usize::from(screens)).await?;
                        }
                        LAST_RECT => break,
                        DESKTOP_SIZE => {}
                        other => {
                            return Err(Ended::Error(format!("unexpected encoding {other}")));
                        }
                    }
                }
                self.seen.updates += 1;
                Ok(true)
            }
            1 => {
                let header = self.try_read(5).await?;
                let colours = u16::from_be_bytes([header[3], header[4]]);
                self.try_read(6 * usize::from(colours)).await?;
                Ok(false)
            }
            2 => {
                self.seen.bells += 1;
                Ok(false)
            }
            3 => {
                let header = self.try_read(7).await?;
                let length = i32::from_be_bytes([header[3], header[4], header[5], header[6]]);
                let size = usize::try_from(length.unsigned_abs()).unwrap_or(0);
                let body = self.try_read(size).await?;
                if length >= 0 {
                    self.seen.cut_texts.push(body);
                } else {
                    let flags = body
                        .get(..4)
                        .map_or(0, |f| u32::from_be_bytes([f[0], f[1], f[2], f[3]]));
                    self.seen.clipboard.push(flags);
                }
                Ok(false)
            }
            other => Err(Ended::Error(format!("unexpected message type {other}"))),
        }
    }

    /// Reads server messages until one framebuffer update is whole, noting bells and
    /// clipboard messages on the way.
    pub async fn update(&mut self) -> Result<(), Ended> {
        while !self.message().await? {}
        Ok(())
    }

    /// A whole-screen update round trip: once it is back, Xvnc has handled every message sent
    /// before it.
    pub async fn round_trip(&mut self) {
        self.request(false).await;
        tokio::time::timeout(Duration::from_secs(10), self.update())
            .await
            .unwrap_or_else(|_| panic!("no update within 10 s"))
            .unwrap_or_else(|ended| panic!("the live view ended: {ended}"));
    }

    /// Reads until the connection ends, or until nothing comes for `quiet` (then `Open`).
    pub async fn ending(&mut self, quiet: Duration) -> Ended {
        self.buffer.clear();
        loop {
            match tokio::time::timeout(quiet, self.fill()).await {
                Err(_) => return Ended::Open,
                Ok(Err(ended)) => return ended,
                Ok(Ok(())) => self.buffer.clear(),
            }
        }
    }

    /// Keeps reading updates for `during`, asking for incremental ones, to see what else the
    /// server sends (a clipboard, a bell); returns how it ended if it did.
    pub async fn watch(&mut self, during: Duration) -> Option<Ended> {
        let deadline = tokio::time::Instant::now() + during;
        loop {
            self.request(true).await;
            match tokio::time::timeout_at(deadline, self.update()).await {
                Err(_) => return None,
                Ok(Err(ended)) => return Some(ended),
                Ok(Ok(())) => {}
            }
        }
    }
}

/// Clicks at `at`, waits so that the page has the focus (keys sent in the same instant as the
/// first click on a new page are lost), then types `text`, and waits until Xvnc has handled it
/// all.
pub async fn click_and_type(rfb: &mut Rfb, at: (u16, u16), text: &str) {
    rfb.click(at.0, at.1).await;
    rfb.round_trip().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    rfb.type_ascii(text).await;
    rfb.round_trip().await;
}

/// `data` as a zlib stream of stored (uncompressed) blocks, which any inflater reads.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut blocks = data.chunks(0xffff).peekable();
    if blocks.peek().is_none() {
        out.extend([1, 0, 0, 0xff, 0xff]);
    }
    while let Some(block) = blocks.next() {
        out.push(u8::from(blocks.peek().is_none()));
        let length = u16::try_from(block.len()).unwrap_or(u16::MAX);
        out.extend(length.to_le_bytes());
        out.extend((!length).to_le_bytes());
        out.extend(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    out.extend(((b << 16) | a).to_be_bytes());
    out
}
