//! A small RFB client for trying the live relay against a real Xvnc. A test tool.
//!
//! ```text
//! probe TO TOKEN_FILE CHECK [ARGS]
//! ```
//!
//! `TO` is `HOST:PORT` (the live WebSocket, `/v1/live`, the token offered as the subprotocol
//! `live-token.<token>` beside `binary`, as the viewer page does) or the path of
//! Xvnc's Unix socket (plain RFB, for comparison; `TOKEN_FILE` is then ignored, give `-`).
//! The token is read from the file and never printed. Checks, each printing what it saw:
//!
//! - `screen [N] [plain]`: handshake, the size from `ServerInit`, then N full-screen updates in
//!   Raw (default 1) with `ExtendedDesktopSize` and `DesktopSize` asked for too (Raw only with
//!   `plain`); says what came and how long each took.
//! - `shared`: two connections that both ask not to share; the first still gets updates.
//! - `input X Y TEXT`: a click at X,Y, then TEXT typed (lower-case ASCII), then an update round
//!   trip so that Xvnc has handled it all.
//! - `paste X Y TEXT [HOLD]`: `ClientCutText` TEXT (none when TEXT is `-`), a click at X,Y,
//!   Ctrl+A, Ctrl+V, then a second on the connection (Xvnc drops a client's clipboard when it
//!   leaves), then HOLD more seconds with the connection open (as a person still watching).
//! - `paste-utf8 X Y TEXT`: TEXT through the extended clipboard as noVNC sends it: the
//!   pseudo-encoding, noVNC's capabilities once Xvnc's came, a notify of text, a click at X,Y,
//!   Ctrl+A, Ctrl+V, and the provide (UTF-8, zlib) when Xvnc asks; says what Xvnc sent.
//! - `copy X Y SECONDS`: a click at X,Y, Ctrl+A, Ctrl+C, then updates for SECONDS; says whether
//!   any `ServerCutText` came.
//! - `send TYPE`: after the handshake, a message of that type with 15 zero bytes; says how the
//!   connection ended.
//! - `text`: a text WebSocket message; says how the connection ended.
//! - `idle SECONDS`: opens a connection and sends nothing; says what came and how it ended, or
//!   that nothing came for SECONDS.
//! - `stall SECONDS`: a socket with a 4 KiB receive buffer asks for three full Raw updates,
//!   reads nothing for SECONDS, then reads until the end or 3 s of quiet; says how much came
//!   and whether and how it ended.
//! - `limit N`: opens N connections at once and says which were refused.
//! - `control take|release`: `POST /v1/control/{take,release}` with the token as bearer token
//!   (the example server's gate); prints the status line.
//! - `keys SPEC...`: after the handshake, each SPEC pressed in turn, then an update round trip:
//!   a chord such as `ctrl+t`, `ctrl+shift+i`, `f12`, `enter`, `escape`, or `text:STRING`, each
//!   character of STRING pressed alone (outside Latin-1 as its Unicode keysym); `wait:MS`
//!   pauses.
//! - `watch SECONDS`: the handshake, then incremental updates asked for and read; says when and
//!   how the connection ended, or that it was still open after SECONDS.

use std::error::Error;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream, UnixStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};

type Fallible<T> = Result<T, Box<dyn Error>>;

const RAW: i32 = 0;
const EXTENDED_DESKTOP_SIZE: i32 = -308;
const DESKTOP_SIZE: i32 = -223;
const LAST_RECT: i32 = -224;
const CONTROL_L: u32 = 0xffe3;
const EXTENDED_CLIPBOARD: i32 = 0xc0a1_e5ce_u32.cast_signed();
const CLIPBOARD_TEXT: u32 = 1;
const CLIPBOARD_CAPS: u32 = 1 << 24;
const CLIPBOARD_REQUEST: u32 = 1 << 25;
const CLIPBOARD_NOTIFY: u32 = 1 << 27;
const CLIPBOARD_PROVIDE: u32 = 1 << 28;
const SHIFT_L: u32 = 0xffe1;
const ALT_L: u32 = 0xffe9;
const RETURN: u32 = 0xff0d;
const ESCAPE: u32 = 0xff1b;
const F1: u32 = 0xffbe;

enum Transport {
    Ws(Box<WebSocketStream<TcpStream>>),
    Unix(UnixStream),
}

/// Why reading stopped.
#[derive(Debug)]
enum Ended {
    Closed { code: u16, reason: String },
    Eof,
    Error(String),
}

impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ended::Closed { code, reason } => write!(f, "close frame {code} \"{reason}\""),
            Ended::Eof => f.write_str("end of stream without a close frame"),
            Ended::Error(error) => write!(f, "error: {error}"),
        }
    }
}

impl Error for Ended {}

struct Rfb {
    transport: Transport,
    buffer: Vec<u8>,
    width: u16,
    height: u16,
    name: String,
}

struct Target {
    to: String,
    token: String,
}

impl Target {
    async fn connect(&self, small_buffer: bool) -> Fallible<Result<Transport, u16>> {
        if self.to.starts_with('/') {
            return Ok(Ok(Transport::Unix(UnixStream::connect(&self.to).await?)));
        }
        let address = tokio::net::lookup_host(&self.to)
            .await?
            .next()
            .ok_or("no address")?;
        let socket = if address.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        if small_buffer {
            socket.set_recv_buffer_size(4096)?;
        }
        // As browsers do: no Nagle, so a short message is not held for the server's ACK.
        socket.set_nodelay(true)?;
        let stream = socket.connect(address).await?;
        let mut request = format!("ws://{}/v1/live", self.to).into_client_request()?;
        request.headers_mut().insert(
            "sec-websocket-protocol",
            format!("binary, live-token.{}", self.token).parse()?,
        );
        match tokio_tungstenite::client_async(request, stream).await {
            Ok((ws, _)) => Ok(Ok(Transport::Ws(Box::new(ws)))),
            Err(tungstenite::Error::Http(response)) => Ok(Err(response.status().as_u16())),
            Err(error) => Err(error.into()),
        }
    }

    async fn open(&self, shared: u8) -> Fallible<Rfb> {
        let transport = self
            .connect(false)
            .await?
            .map_err(|status| format!("refused with HTTP {status}"))?;
        Rfb::handshake(transport, shared).await
    }
}

impl Rfb {
    async fn handshake(transport: Transport, shared: u8) -> Fallible<Self> {
        let mut rfb = Self {
            transport,
            buffer: Vec::new(),
            width: 0,
            height: 0,
            name: String::new(),
        };
        let version = rfb.read(12).await?;
        if version != b"RFB 003.008\n" {
            return Err(format!("server version {version:?}").into());
        }
        rfb.send(&version).await?;
        let count = rfb.read(1).await?[0];
        let types = rfb.read(usize::from(count)).await?;
        if !types.contains(&1) {
            return Err(format!("security types {types:?}").into());
        }
        rfb.send(&[1]).await?;
        if rfb.read(4).await? != [0, 0, 0, 0] {
            return Err("security result not OK".into());
        }
        rfb.send(&[shared]).await?;
        let init = rfb.read(24).await?;
        rfb.width = u16::from_be_bytes([init[0], init[1]]);
        rfb.height = u16::from_be_bytes([init[2], init[3]]);
        let length = u32::from_be_bytes([init[20], init[21], init[22], init[23]]);
        rfb.name = String::from_utf8_lossy(&rfb.read(usize::try_from(length)?).await?).into_owned();
        // 32 bits per pixel, depth 24, little-endian, true colour.
        rfb.send(&[
            0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0,
        ])
        .await?;
        Ok(rfb)
    }

    async fn send(&mut self, bytes: &[u8]) -> Fallible<()> {
        match &mut self.transport {
            Transport::Ws(ws) => ws.send(Message::binary(bytes.to_vec())).await?,
            Transport::Unix(stream) => stream.write_all(bytes).await?,
        }
        Ok(())
    }

    /// More bytes from the server, or why there are none.
    async fn fill(&mut self) -> Result<(), Ended> {
        match &mut self.transport {
            Transport::Ws(ws) => loop {
                match ws.next().await {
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
            },
            Transport::Unix(stream) => {
                self.buffer.reserve(65536);
                match stream.read_buf(&mut self.buffer).await {
                    Ok(0) => Err(Ended::Eof),
                    Ok(_) => Ok(()),
                    Err(error) => Err(Ended::Error(error.to_string())),
                }
            }
        }
    }

    async fn read(&mut self, length: usize) -> Result<Vec<u8>, Ended> {
        while self.buffer.len() < length {
            self.fill().await?;
        }
        Ok(self.buffer.drain(..length).collect())
    }

    async fn encodings(&mut self, list: &[i32]) -> Fallible<()> {
        let mut message = vec![2, 0];
        message.extend(u16::try_from(list.len())?.to_be_bytes());
        for encoding in list {
            message.extend(encoding.to_be_bytes());
        }
        self.send(&message).await
    }

    async fn request(&mut self, incremental: bool) -> Fallible<()> {
        let mut message = vec![3, u8::from(incremental), 0, 0, 0, 0];
        message.extend(self.width.to_be_bytes());
        message.extend(self.height.to_be_bytes());
        self.send(&message).await
    }

    async fn key(&mut self, down: bool, keysym: u32) -> Fallible<()> {
        let mut message = vec![4, u8::from(down), 0, 0];
        message.extend(keysym.to_be_bytes());
        self.send(&message).await
    }

    async fn press(&mut self, keys: &[u32]) -> Fallible<()> {
        for &key in keys {
            self.key(true, key).await?;
        }
        for &key in keys.iter().rev() {
            self.key(false, key).await?;
        }
        Ok(())
    }

    async fn pointer(&mut self, buttons: u8, x: u16, y: u16) -> Fallible<()> {
        let mut message = vec![5, buttons];
        message.extend(x.to_be_bytes());
        message.extend(y.to_be_bytes());
        self.send(&message).await
    }

    async fn click(&mut self, x: u16, y: u16) -> Fallible<()> {
        self.pointer(0, x, y).await?;
        self.pointer(1, x, y).await?;
        self.pointer(0, x, y).await
    }

    /// An extended clipboard message: flags, then the rest.
    async fn extended(&mut self, flags: u32, rest: &[u8]) -> Fallible<()> {
        let length = i32::try_from(4 + rest.len())?;
        let mut message = vec![6, 0, 0, 0];
        message.extend((-length).to_be_bytes());
        message.extend(flags.to_be_bytes());
        message.extend(rest);
        self.send(&message).await
    }

    async fn cut_text(&mut self, text: &str) -> Fallible<()> {
        let mut message = vec![6, 0, 0, 0];
        message.extend(u32::try_from(text.len())?.to_be_bytes());
        message.extend(text.as_bytes());
        self.send(&message).await
    }

    /// Reads server messages until one framebuffer update is whole or an extended clipboard
    /// message came.
    async fn update(&mut self, seen: &mut Seen) -> Result<(), Ended> {
        loop {
            let kind = self.read(1).await?[0];
            if std::env::var_os("PROBE_TRACE").is_some() {
                eprintln!("server message type {kind}");
            }
            match kind {
                0 => {
                    let header = self.read(3).await?;
                    let count = u16::from_be_bytes([header[1], header[2]]);
                    for _ in 0..count {
                        let rect = self.read(12).await?;
                        let w = u64::from(u16::from_be_bytes([rect[4], rect[5]]));
                        let h = u64::from(u16::from_be_bytes([rect[6], rect[7]]));
                        let encoding = i32::from_be_bytes([rect[8], rect[9], rect[10], rect[11]]);
                        if std::env::var_os("PROBE_TRACE").is_some() {
                            eprintln!(
                                "rect {:?} encoding {encoding} ({count} in the update)",
                                &rect[..8]
                            );
                        }
                        seen.encodings.push(encoding);
                        match encoding {
                            RAW => {
                                self.read(usize::try_from(w * h * 4).unwrap_or(usize::MAX))
                                    .await?;
                                seen.pixels += w * h;
                            }
                            EXTENDED_DESKTOP_SIZE => {
                                let screens = self.read(4).await?[0];
                                self.read(16 * usize::from(screens)).await?;
                            }
                            LAST_RECT => break,
                            DESKTOP_SIZE => {}
                            other => {
                                return Err(Ended::Error(format!("unexpected encoding {other}")));
                            }
                        }
                    }
                    return Ok(());
                }
                1 => {
                    let header = self.read(5).await?;
                    let colours = u16::from_be_bytes([header[3], header[4]]);
                    self.read(6 * usize::from(colours)).await?;
                }
                2 => seen.bells += 1,
                3 => {
                    let header = self.read(7).await?;
                    let length = i32::from_be_bytes([header[3], header[4], header[5], header[6]]);
                    let size = usize::try_from(length.unsigned_abs()).unwrap_or(0);
                    let body = self.read(size).await?;
                    if length >= 0 {
                        seen.cut_texts.push(body.len());
                    } else {
                        let flags = body
                            .get(..4)
                            .map_or(0, |f| u32::from_be_bytes([f[0], f[1], f[2], f[3]]));
                        seen.clipboard.push(flags);
                        // Xvnc's request waits on an X client's paste: answer it at once.
                        return Ok(());
                    }
                }
                other => return Err(Ended::Error(format!("unexpected message type {other}"))),
            }
        }
    }

    /// Reads until the server closes; how much came and why it ended.
    /// Reads until the connection ends or nothing comes for `quiet`; `None`: it is still open.
    async fn drain(&mut self, quiet: Duration) -> (usize, Option<Ended>) {
        let mut total = self.buffer.len();
        self.buffer.clear();
        loop {
            match tokio::time::timeout(quiet, self.fill()).await {
                Err(_) => return (total, None),
                Ok(Err(ended)) => return (total, Some(ended)),
                Ok(Ok(())) => {}
            }
            total += self.buffer.len();
            self.buffer.clear();
        }
    }
}

#[derive(Debug, Default)]
struct Seen {
    encodings: Vec<i32>,
    pixels: u64,
    bells: u32,
    cut_texts: Vec<usize>,
    /// The flags of every extended clipboard message.
    clipboard: Vec<u32>,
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

fn ending(ended: Option<Ended>) -> String {
    ended.map_or_else(
        || "nothing for 5 s, the connection still open".to_owned(),
        |ended| ended.to_string(),
    )
}

/// Text to keysyms: Latin-1 as the character codes, everything else as its Unicode keysym
/// (`0x0100_0000` plus the code point), which Xvnc maps to a free key code on the fly.
fn keysyms(text: &str) -> Vec<u32> {
    text.chars()
        .map(|char| match u32::from(char) {
            code @ 0..=0xff => code,
            code => 0x0100_0000 | code,
        })
        .collect()
}

fn number<T: std::str::FromStr>(args: &[String], at: usize) -> Fallible<T> {
    args.get(at)
        .ok_or_else(|| format!("argument {at} is missing"))?
        .parse()
        .map_err(|_| format!("argument {at} is not a number").into())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Fallible<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [to, token_file, check, rest @ ..] = args.as_slice() else {
        return Err("usage: probe TO TOKEN_FILE CHECK [ARGS]".into());
    };
    let token = if token_file == "-" {
        String::new()
    } else {
        std::fs::read_to_string(token_file)?.trim().to_owned()
    };
    let target = Target {
        to: to.clone(),
        token,
    };
    match check.as_str() {
        "screen" => {
            let rounds = rest.first().map_or(Ok(1), |n| n.parse())?;
            screen(
                &target,
                rounds,
                rest.get(1).is_some_and(|plain| plain == "plain"),
            )
            .await
        }
        "shared" => shared(&target).await,
        "input" => {
            input(
                &target,
                number(rest, 0)?,
                number(rest, 1)?,
                rest.get(2).ok_or("TEXT")?,
            )
            .await
        }
        "paste" => {
            paste(
                &target,
                number(rest, 0)?,
                number(rest, 1)?,
                rest.get(2).ok_or("TEXT")?,
                if rest.len() > 3 { number(rest, 3)? } else { 0 },
            )
            .await
        }
        "paste-utf8" => {
            paste_utf8(
                &target,
                number(rest, 0)?,
                number(rest, 1)?,
                rest.get(2).ok_or("TEXT")?,
            )
            .await
        }
        "copy" => {
            copy(
                &target,
                number(rest, 0)?,
                number(rest, 1)?,
                number(rest, 2)?,
            )
            .await
        }
        "send" => send(&target, number(rest, 0)?).await,
        "text" => text(&target).await,
        "idle" => idle(&target, number(rest, 0)?).await,
        "stall" => stall(&target, number(rest, 0)?).await,
        "limit" => limit(&target, number(rest, 0)?).await,
        "control" => control(&target, rest.first().ok_or("take or release")?).await,
        "keys" => keys(&target, rest).await,
        "watch" => watch(&target, number(rest, 0)?).await,
        other => Err(format!("unknown check {other}").into()),
    }
}

async fn screen(target: &Target, rounds: u32, plain: bool) -> Fallible<()> {
    let began = Instant::now();
    let mut rfb = target.open(0).await?;
    let handshake = began.elapsed();
    println!(
        "server init: {}x{} \"{}\" (handshake {} ms)",
        rfb.width,
        rfb.height,
        rfb.name,
        handshake.as_millis()
    );
    if plain {
        rfb.encodings(&[RAW]).await?;
    } else {
        rfb.encodings(&[RAW, EXTENDED_DESKTOP_SIZE, DESKTOP_SIZE])
            .await?;
    }
    for round in 1..=rounds {
        let began = Instant::now();
        let mut seen = Seen::default();
        // An update that brings no pixels (a size change) answers the request: ask again.
        while seen.pixels < u64::from(rfb.width) * u64::from(rfb.height) {
            rfb.request(false).await?;
            tokio::time::timeout(Duration::from_secs(10), rfb.update(&mut seen))
                .await
                .map_err(|_| "no update within 10 s")??;
        }
        println!(
            "full update {round}: {} pixels in {} ms, encodings {:?}",
            seen.pixels,
            began.elapsed().as_millis(),
            dedup(&seen.encodings)
        );
    }
    Ok(())
}

fn dedup(list: &[i32]) -> Vec<i32> {
    let mut out: Vec<i32> = Vec::new();
    for item in list {
        if !out.contains(item) {
            out.push(*item);
        }
    }
    out
}

async fn shared(target: &Target) -> Fallible<()> {
    let mut first = target.open(0).await?;
    first.encodings(&[RAW]).await?;
    let mut second = target.open(0).await?;
    second.encodings(&[RAW]).await?;
    println!("both connected, each with shared flag 0");
    tokio::time::sleep(Duration::from_millis(500)).await;
    first.request(false).await?;
    let mut seen = Seen::default();
    match tokio::time::timeout(Duration::from_secs(5), first.update(&mut seen)).await {
        Ok(Ok(())) => println!("the first still gets updates: {} pixels", seen.pixels),
        Ok(Err(ended)) => println!("the first was dropped: {ended}"),
        Err(_) => println!("the first got nothing in 5 s"),
    }
    Ok(())
}

/// An update round trip: Xvnc handles messages in order, so everything sent before it is done.
async fn settle(rfb: &mut Rfb) -> Fallible<()> {
    rfb.encodings(&[RAW]).await?;
    rfb.request(false).await?;
    let mut seen = Seen::default();
    while seen.pixels < u64::from(rfb.width) * u64::from(rfb.height) {
        rfb.update(&mut seen)
            .await
            .map_err(|ended| format!("{ended}"))?;
    }
    Ok(())
}

async fn input(target: &Target, x: u16, y: u16, text: &str) -> Fallible<()> {
    let mut rfb = target.open(0).await?;
    rfb.click(x, y).await?;
    for key in keysyms(text) {
        rfb.press(&[key]).await?;
    }
    settle(&mut rfb).await?;
    println!("sent a click at {x},{y} and {} keys", text.chars().count());
    Ok(())
}

async fn paste(target: &Target, x: u16, y: u16, text: &str, hold: u64) -> Fallible<()> {
    let mut rfb = target.open(0).await?;
    if text != "-" {
        rfb.cut_text(text).await?;
    }
    rfb.click(x, y).await?;
    rfb.press(&[CONTROL_L, u32::from('a')]).await?;
    rfb.press(&[CONTROL_L, u32::from('v')]).await?;
    settle(&mut rfb).await?;
    // The browser fetches the clipboard from Xvnc after Ctrl+V, and Xvnc gives up the clipboard
    // when the connection that sent it closes: stay a while.
    tokio::time::sleep(Duration::from_secs(1)).await;
    settle(&mut rfb).await?;
    if text == "-" {
        println!("sent no clipboard text, a click and Ctrl+A, Ctrl+V");
    } else {
        println!(
            "sent {} bytes of clipboard text, a click and Ctrl+A, Ctrl+V",
            text.len()
        );
    }
    if hold > 0 {
        let until = Instant::now() + Duration::from_secs(hold);
        let mut seen = Seen::default();
        while Instant::now() < until {
            rfb.request(true).await?;
            match tokio::time::timeout_at(until.into(), rfb.update(&mut seen)).await {
                Ok(Ok(())) | Err(_) => {}
                Ok(Err(ended)) => return Err(format!("{ended}").into()),
            }
        }
        println!("held the connection open {hold} s more");
    }
    Ok(())
}

/// Reads updates until an extended clipboard message whose flags `wanted` likes came, for up
/// to 5 s; asks for incremental updates meanwhile.
async fn wait_for_clipboard(
    rfb: &mut Rfb,
    seen: &mut Seen,
    wanted: impl Fn(u32) -> bool,
) -> Fallible<bool> {
    let until = Instant::now() + Duration::from_secs(5);
    while !seen.clipboard.iter().any(|&flags| wanted(flags)) {
        if Instant::now() >= until {
            return Ok(false);
        }
        rfb.request(true).await?;
        match tokio::time::timeout_at(until.into(), rfb.update(seen)).await {
            Ok(Ok(())) | Err(_) => {}
            Ok(Err(ended)) => return Err(format!("{ended}").into()),
        }
    }
    Ok(true)
}

async fn paste_utf8(target: &Target, x: u16, y: u16, text: &str) -> Fallible<()> {
    let mut rfb = target.open(0).await?;
    rfb.encodings(&[RAW, EXTENDED_CLIPBOARD]).await?;
    let mut seen = Seen::default();
    let caps = wait_for_clipboard(&mut rfb, &mut seen, |flags| flags & CLIPBOARD_CAPS != 0).await?;
    println!(
        "Xvnc's clipboard capabilities: {:?}",
        seen.clipboard
            .iter()
            .map(|flags| format!("{flags:#010x}"))
            .collect::<Vec<_>>()
    );
    if !caps {
        return Err("no capabilities came".into());
    }
    // noVNC's answer: every action, text, 0 bytes.
    rfb.extended(0x1f00_0000 | CLIPBOARD_TEXT, &[0; 4]).await?;
    rfb.extended(CLIPBOARD_NOTIFY | CLIPBOARD_TEXT, &[]).await?;
    rfb.click(x, y).await?;
    rfb.press(&[CONTROL_L, u32::from('a')]).await?;
    rfb.press(&[CONTROL_L, u32::from('v')]).await?;
    let asked = wait_for_clipboard(&mut rfb, &mut seen, |flags| {
        flags & CLIPBOARD_REQUEST != 0 && flags & CLIPBOARD_CAPS == 0
    })
    .await?;
    if asked {
        let mut data = text.as_bytes().to_vec();
        data.push(0);
        let mut plain = u32::try_from(data.len())?.to_be_bytes().to_vec();
        plain.extend(data);
        rfb.extended(CLIPBOARD_PROVIDE | CLIPBOARD_TEXT, &zlib_stored(&plain))
            .await?;
    }
    settle(&mut rfb).await?;
    tokio::time::sleep(Duration::from_secs(1)).await;
    settle(&mut rfb).await?;
    println!(
        "Xvnc asked for the text: {asked}; extended messages from Xvnc: {:?}; plain cut texts: {}",
        seen.clipboard
            .iter()
            .map(|flags| format!("{flags:#010x}"))
            .collect::<Vec<_>>(),
        seen.cut_texts.len()
    );
    Ok(())
}

async fn copy(target: &Target, x: u16, y: u16, seconds: u64) -> Fallible<()> {
    let mut rfb = target.open(0).await?;
    rfb.encodings(&[RAW]).await?;
    rfb.click(x, y).await?;
    rfb.press(&[CONTROL_L, u32::from('a')]).await?;
    rfb.press(&[CONTROL_L, u32::from('c')]).await?;
    let mut seen = Seen::default();
    let until = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < until {
        rfb.request(true).await?;
        match tokio::time::timeout_at(until.into(), rfb.update(&mut seen)).await {
            Ok(Ok(())) => {}
            Ok(Err(ended)) => return Err(format!("{ended}").into()),
            Err(_) => break,
        }
    }
    if seen.cut_texts.is_empty() {
        println!("no ServerCutText in {seconds} s");
    } else {
        println!("ServerCutText came: {:?} bytes", seen.cut_texts);
    }
    Ok(())
}

async fn send(target: &Target, kind: u8) -> Fallible<()> {
    let mut rfb = target.open(0).await?;
    let mut message = vec![kind];
    message.extend([0; 15]);
    rfb.send(&message).await?;
    let (bytes, ended) = rfb.drain(Duration::from_secs(5)).await;
    println!(
        "after type {kind}: {bytes} more bytes, then {}",
        ending(ended)
    );
    Ok(())
}

async fn idle(target: &Target, seconds: u64) -> Fallible<()> {
    let transport = target
        .connect(false)
        .await?
        .map_err(|status| format!("refused with HTTP {status}"))?;
    let mut rfb = Rfb {
        transport,
        buffer: Vec::new(),
        width: 0,
        height: 0,
        name: String::new(),
    };
    let began = Instant::now();
    let (bytes, ended) = rfb.drain(Duration::from_secs(seconds)).await;
    println!(
        "sent nothing; got {bytes} bytes, then after {} ms {}",
        began.elapsed().as_millis(),
        ending(ended)
    );
    Ok(())
}

/// The keysyms of one SPEC of `keys`, pressed together.
fn chord(spec: &str) -> Fallible<Vec<u32>> {
    spec.split('+')
        .map(|key| {
            Ok(match key {
                "ctrl" => CONTROL_L,
                "shift" => SHIFT_L,
                "alt" => ALT_L,
                "enter" => RETURN,
                "escape" => ESCAPE,
                _ if key.len() == 1 => u32::from(key.chars().next().ok_or("a key")?),
                _ => match key.strip_prefix('f').map(str::parse::<u32>) {
                    Some(Ok(number @ 1..=12)) => F1 + number - 1,
                    _ => return Err(format!("unknown key {key}").into()),
                },
            })
        })
        .collect()
}

async fn keys(target: &Target, specs: &[String]) -> Fallible<()> {
    let mut rfb = target.open(0).await?;
    for spec in specs {
        if let Some(text) = spec.strip_prefix("text:") {
            for key in keysyms(text) {
                rfb.press(&[key]).await?;
            }
        } else if let Some(millis) = spec.strip_prefix("wait:") {
            settle(&mut rfb).await?;
            tokio::time::sleep(Duration::from_millis(millis.parse()?)).await;
        } else {
            rfb.press(&chord(spec)?).await?;
        }
    }
    settle(&mut rfb).await?;
    println!("pressed {}", specs.join(" "));
    Ok(())
}

async fn watch(target: &Target, seconds: u64) -> Fallible<()> {
    let began = Instant::now();
    let mut rfb = target.open(0).await?;
    rfb.encodings(&[RAW]).await?;
    let until = began + Duration::from_secs(seconds);
    let mut seen = Seen::default();
    while Instant::now() < until {
        rfb.request(true).await?;
        match tokio::time::timeout_at(until.into(), rfb.update(&mut seen)).await {
            Ok(Ok(())) => {}
            Ok(Err(ended)) => {
                println!(
                    "the connection ended after {} ms: {ended}",
                    began.elapsed().as_millis()
                );
                return Ok(());
            }
            Err(_) => break,
        }
    }
    println!("still open after {seconds} s");
    Ok(())
}

async fn text(target: &Target) -> Fallible<()> {
    let Ok(Transport::Ws(mut ws)) = target.connect(false).await? else {
        return Err("needs the WebSocket".into());
    };
    ws.send(Message::text("RFB 003.008\n")).await?;
    let mut rfb = Rfb {
        transport: Transport::Ws(ws),
        buffer: Vec::new(),
        width: 0,
        height: 0,
        name: String::new(),
    };
    let (bytes, ended) = rfb.drain(Duration::from_secs(5)).await;
    println!(
        "after a text message: {bytes} bytes, then {}",
        ending(ended)
    );
    Ok(())
}

async fn stall(target: &Target, seconds: u64) -> Fallible<()> {
    let transport = target
        .connect(true)
        .await?
        .map_err(|status| format!("refused with HTTP {status}"))?;
    let mut rfb = Rfb::handshake(transport, 0).await?;
    rfb.encodings(&[RAW]).await?;
    for _ in 0..3 {
        rfb.request(false).await?;
    }
    let frame = 4 * u64::from(rfb.width) * u64::from(rfb.height);
    println!("asked for three full updates of {frame} bytes each; reading nothing for {seconds} s");
    tokio::time::sleep(Duration::from_secs(seconds)).await;
    let began = Instant::now();
    let (bytes, ended) = rfb.drain(Duration::from_secs(3)).await;
    let took = began.elapsed().as_millis();
    match ended {
        Some(ended) => {
            println!("then read {bytes} bytes in {took} ms and the connection ended: {ended}");
        }
        None => println!("then read {bytes} bytes; the connection is still open (quiet for 3 s)"),
    }
    Ok(())
}

async fn limit(target: &Target, count: usize) -> Fallible<()> {
    let mut open = Vec::new();
    for number in 1..=count {
        match target.connect(false).await? {
            Ok(transport) => {
                println!("connection {number}: open");
                open.push(transport);
            }
            Err(status) => println!("connection {number}: refused with HTTP {status}"),
        }
    }
    Ok(())
}

async fn control(target: &Target, action: &str) -> Fallible<()> {
    let mut stream = TcpStream::connect(&target.to).await?;
    let request = format!(
        "POST /v1/control/{action} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\n\
         Content-Length: 0\r\nConnection: close\r\n\r\n",
        target.to, target.token
    );
    stream.write_all(request.as_bytes()).await?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await?;
    println!("{action}: {}", answer.lines().next().unwrap_or("no answer"));
    Ok(())
}
