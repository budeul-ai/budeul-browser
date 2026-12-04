//! The viewer's half of RFB, read strictly as a stream (design §6.3).
//!
//! Bytes from a viewer reach Xvnc only through [`Filter::feed`]. It answers the viewer's half of
//! the RFB 3.8 handshake itself (the relay has gone through Xvnc's already, see
//! [`crate::relay::open_display`]), then reads one message at a time: `SetPixelFormat` (0),
//! `SetEncodings` (2), `FramebufferUpdateRequest` (3), `KeyEvent` (4), `PointerEvent` (5) and
//! `ClientCutText` (6), each with its exact length. Anything else is a [`Refusal`], and the relay
//! closes the connection. A message is passed on only once it is whole, so one split over
//! WebSocket messages waits for its last byte, and several packed into one are taken one by one.
//!
//! - The version must be `RFB 003.008` and the security type None (1); neither reaches Xvnc.
//!   `ClientInit` is the first byte Xvnc gets, with the shared flag set to 1 whatever the viewer
//!   sent, so that a new viewer never makes Xvnc drop the others.
//! - `SetEncodings` keeps only the encodings [`allowed`] says, in the viewer's order. Without
//!   `ExtendedDesktopSize`, Fence, `ContinuousUpdates`, the QEMU key events and the rest, Xvnc
//!   never offers an extension whose messages this filter would refuse, and no viewer can resize
//!   the screen.
//! - The extended clipboard is taken in one direction, from the person towards the browser, so
//!   that pasted text is UTF-8 (plain `ClientCutText` is Latin-1: Korean arrives garbled). Of
//!   its messages (a `ClientCutText` with a negative length) the viewer's capabilities pass
//!   as fixed ones that offer Xvnc nothing but answering its requests for text; a notify for
//!   text and a provide of text are input; a request or a peek, which would ask for the
//!   browser's clipboard, and every other format are refused. Xvnc runs with `SendCutText=0`
//!   besides, so nothing of the browser's clipboard comes the other way.
//! - Tight's quality levels stop at 8 and the compression levels of Tight and ZRLE at 6, so
//!   that no viewer makes Xvnc, which is also the X server, spend its time in zlib's slowest
//!   level.
//! - Key, pointer and clipboard messages pass only while [`Input::may_send`] says so; otherwise
//!   they are dropped without a word. When input stops passing and when the connection ends,
//!   [`Filter::let_go`] lets go of every key and button that went down while it passed, so the
//!   next person does not find Shift or a mouse button held, and, if any input passed, empties
//!   the clipboard: an empty `ClientCutText` makes this connection the owner of the CLIPBOARD and
//!   PRIMARY selections in Xvnc, so that neither text the person pasted in nor text they copied
//!   inside the browser is there for the agent to paste.

use std::ops::RangeInclusive;

/// The one version the relay speaks; Xvnc offers it too.
pub const VERSION: &[u8; 12] = b"RFB 003.008\n";
/// Security type None: Xvnc listens on a socket only the daemon's user can open.
pub(crate) const SECURITY_NONE: u8 = 1;
/// What the viewer gets after its version: one security type, None.
const SECURITY_TYPES: [u8; 2] = [1, SECURITY_NONE];
/// What the viewer gets after it chose None: `SecurityResult` OK.
const SECURITY_OK: [u8; 4] = [0; 4];
/// `ClientInit`'s shared flag.
const SHARED: u8 = 1;
/// More than any viewer lists: noVNC 1.7 sends 27, the allowed ones are 25 values.
pub const MAX_ENCODINGS: u16 = 64;
/// The longest clipboard text a person may paste in, in bytes.
pub const MAX_CUT_TEXT: u32 = 64 * 1024;
/// Keys held down at once that are tracked to be let go; more than a person holds.
const MAX_HELD_KEYS: usize = 16;
/// Pending bytes are kept in a buffer of at most this capacity once a large message is gone.
const KEEP_CAPACITY: usize = 4 * 1024;

const SET_PIXEL_FORMAT: u8 = 0;
const SET_ENCODINGS: u8 = 2;
const UPDATE_REQUEST: u8 = 3;
const KEY_EVENT: u8 = 4;
const POINTER_EVENT: u8 = 5;
const CUT_TEXT: u8 = 6;
/// `ClientCutText` with no text.
const EMPTY_CUT_TEXT: [u8; 8] = [CUT_TEXT, 0, 0, 0, 0, 0, 0, 0];
/// The extended clipboard's flags: the format in the low bits, the action in the high ones.
const CLIPBOARD_TEXT: u32 = 1;
const CLIPBOARD_FORMATS: u32 = 0xffff;
const CLIPBOARD_CAPS: u32 = 1 << 24;
const CLIPBOARD_REQUEST: u32 = 1 << 25;
const CLIPBOARD_NOTIFY: u32 = 1 << 27;
const CLIPBOARD_PROVIDE: u32 = 1 << 28;
const CLIPBOARD_ACTIONS: u32 = 0xff00_0000;
/// The capabilities Xvnc hears from every viewer, whatever it said: it may ask the viewer
/// for text (and the viewer takes at most 0 bytes, none ever being sent to it).
const VIEWER_CLIPBOARD_CAPS: [u8; 16] = {
    let flags = (CLIPBOARD_CAPS | CLIPBOARD_REQUEST | CLIPBOARD_TEXT).to_be_bytes();
    let length = (-8i32).to_be_bytes();
    [
        CUT_TEXT, 0, 0, 0, length[0], length[1], length[2], length[3], flags[0], flags[1],
        flags[2], flags[3], 0, 0, 0, 0,
    ]
};

const RAW: i32 = 0;
const COPY_RECT: i32 = 1;
const HEXTILE: i32 = 5;
const TIGHT: i32 = 7;
const ZRLE: i32 = 16;
const DESKTOP_SIZE: i32 = -223;
const LAST_RECT: i32 = -224;
const CURSOR: i32 = -239;
const EXTENDED_CLIPBOARD: i32 = 0xc0a1_e5ce_u32.cast_signed();
/// Tight's JPEG quality levels 0 to 8 (of 9).
const QUALITY_LEVELS: RangeInclusive<i32> = -32..=-24;
/// Tight's and ZRLE's compression levels 0 to 6 (of 9).
const COMPRESS_LEVELS: RangeInclusive<i32> = -256..=-250;

/// Whether a viewer may ask Xvnc for this encoding or pseudo-encoding.
#[must_use]
pub fn allowed(encoding: i32) -> bool {
    matches!(
        encoding,
        RAW | COPY_RECT
            | HEXTILE
            | TIGHT
            | ZRLE
            | DESKTOP_SIZE
            | LAST_RECT
            | CURSOR
            | EXTENDED_CLIPBOARD
    ) || QUALITY_LEVELS.contains(&encoding)
        || COMPRESS_LEVELS.contains(&encoding)
}

/// Why the relay closes a connection: the viewer sent something the filter does not pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("only RFB 3.8 is spoken here")]
    Version,
    #[error("security type {0} was chosen; only None (1) is offered")]
    Security(u8),
    #[error("message type {0} is not allowed")]
    MessageType(u8),
    #[error("SetPixelFormat asks for a pixel format that is not valid")]
    PixelFormat,
    #[error("SetEncodings lists {0} encodings; at most {MAX_ENCODINGS} are taken")]
    Encodings(u16),
    #[error("ClientCutText of {0} bytes is longer than {MAX_CUT_TEXT} bytes")]
    CutTextLength(u32),
    #[error("an extended clipboard message of {0} bytes is shorter than its flags")]
    ClipboardLength(u32),
    #[error(
        "extended clipboard flags {0:#010x}: only capabilities, and a notify or provide of text, \
         are taken"
    )]
    ClipboardAction(u32),
}

/// Whether a connection's input may reach the display now; asked once per input message.
pub trait Input {
    fn may_send(&self) -> bool;
    /// An input message was passed on.
    fn seen(&self);
}

/// The viewer-to-Xvnc direction of one connection.
#[derive(Debug, Default)]
pub struct Filter {
    stage: Stage,
    /// The start of a message whose last bytes have not come yet.
    pending: Vec<u8>,
    held: Held,
    /// Input passed since the clipboard was last emptied.
    touched: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Stage {
    #[default]
    Version,
    Security,
    ClientInit,
    Messages,
}

impl Filter {
    /// Takes the next bytes from the viewer and appends to `out` what Xvnc gets of every message
    /// they complete, and to `reply` what the viewer gets back during the handshake. Bytes of a
    /// message that is not whole yet are kept for the next call.
    pub fn feed(
        &mut self,
        data: &[u8],
        input: &impl Input,
        out: &mut Vec<u8>,
        reply: &mut Vec<u8>,
    ) -> Result<(), Refusal> {
        let mut bytes = std::mem::take(&mut self.pending);
        bytes.extend_from_slice(data);
        let mut at = 0;
        while let Some(length) = self.whole(&bytes[at..])? {
            self.pass(&bytes[at..at + length], input, out, reply)?;
            at += length;
        }
        bytes.drain(..at);
        if bytes.capacity() > KEEP_CAPACITY && bytes.len() <= KEEP_CAPACITY {
            bytes.shrink_to(KEEP_CAPACITY);
        }
        self.pending = bytes;
        Ok(())
    }

    /// Whether the viewer has finished the handshake (sent `ClientInit`).
    #[must_use]
    pub fn past_handshake(&self) -> bool {
        self.stage == Stage::Messages
    }

    /// Whether input passed since the clipboard was last emptied: until [`Self::let_go`], the
    /// relay watches for input to stop passing.
    #[must_use]
    pub fn touched(&self) -> bool {
        self.touched
    }

    /// Appends to `out` the messages that let go of every key and button this connection
    /// holds down and, if any input passed since the last time, empty the clipboard; nothing
    /// when there is nothing to undo.
    pub fn let_go(&mut self, out: &mut Vec<u8>) {
        self.held.release(out);
        if std::mem::take(&mut self.touched) {
            out.extend_from_slice(&EMPTY_CUT_TEXT);
        }
    }

    /// The length of the message at the start of `bytes` when all of it is there.
    fn whole(&self, bytes: &[u8]) -> Result<Option<usize>, Refusal> {
        let length = match self.stage {
            Stage::Version => VERSION.len(),
            Stage::Security | Stage::ClientInit => 1,
            Stage::Messages => match message_length(bytes)? {
                Some(length) => length,
                None => return Ok(None),
            },
        };
        Ok((bytes.len() >= length).then_some(length))
    }

    /// Handles one whole message.
    fn pass(
        &mut self,
        message: &[u8],
        input: &impl Input,
        out: &mut Vec<u8>,
        reply: &mut Vec<u8>,
    ) -> Result<(), Refusal> {
        match self.stage {
            Stage::Version => {
                if message != VERSION {
                    return Err(Refusal::Version);
                }
                reply.extend_from_slice(&SECURITY_TYPES);
                self.stage = Stage::Security;
            }
            Stage::Security => {
                if message[0] != SECURITY_NONE {
                    return Err(Refusal::Security(message[0]));
                }
                reply.extend_from_slice(&SECURITY_OK);
                self.stage = Stage::ClientInit;
            }
            Stage::ClientInit => {
                out.push(SHARED);
                self.stage = Stage::Messages;
            }
            Stage::Messages => match message[0] {
                SET_PIXEL_FORMAT => {
                    check_pixel_format(&message[4..])?;
                    out.extend_from_slice(message);
                }
                SET_ENCODINGS => rewrite_encodings(message, out),
                UPDATE_REQUEST => out.extend_from_slice(message),
                CUT_TEXT if is_clipboard_caps(message)? => {
                    out.extend_from_slice(&VIEWER_CLIPBOARD_CAPS);
                }
                // KeyEvent, PointerEvent, ClientCutText: `message_length` lets nothing else by.
                _ if input.may_send() => {
                    self.held.note(message);
                    self.touched = true;
                    out.extend_from_slice(message);
                    input.seen();
                }
                _ => self.let_go(out),
            },
        }
        Ok(())
    }
}

/// The length of the message at the start of `bytes` once its header is there; a refusal as
/// soon as the header shows one.
fn message_length(bytes: &[u8]) -> Result<Option<usize>, Refusal> {
    let Some(&kind) = bytes.first() else {
        return Ok(None);
    };
    let length = match kind {
        SET_PIXEL_FORMAT => 20,
        SET_ENCODINGS => {
            let Some(&[high, low]) = bytes.get(2..4) else {
                return Ok(None);
            };
            let count = u16::from_be_bytes([high, low]);
            if count > MAX_ENCODINGS {
                return Err(Refusal::Encodings(count));
            }
            4 + 4 * usize::from(count)
        }
        UPDATE_REQUEST => 10,
        KEY_EVENT => 8,
        POINTER_EVENT => 6,
        CUT_TEXT => {
            let Some(&[a, b, c, d]) = bytes.get(4..8) else {
                return Ok(None);
            };
            // A negative length is the extended clipboard's.
            let signed = i32::from_be_bytes([a, b, c, d]);
            let length = signed.unsigned_abs();
            if length > MAX_CUT_TEXT {
                return Err(Refusal::CutTextLength(length));
            }
            if signed < 0 && length < 4 {
                return Err(Refusal::ClipboardLength(length));
            }
            // At most 64 KiB, so it fits whatever the platform.
            8 + usize::try_from(length).unwrap_or(usize::MAX - 8)
        }
        other => return Err(Refusal::MessageType(other)),
    };
    Ok(Some(length))
}

/// Whether a whole `ClientCutText` is the extended clipboard's capabilities; refuses an extended
/// message that is not those, a notify of text or a provide of text.
fn is_clipboard_caps(message: &[u8]) -> Result<bool, Refusal> {
    if message[4] & 0x80 == 0 {
        return Ok(false);
    }
    let flags = u32::from_be_bytes([message[8], message[9], message[10], message[11]]);
    let (action, formats) = (flags & CLIPBOARD_ACTIONS, flags & CLIPBOARD_FORMATS);
    if action & CLIPBOARD_CAPS != 0 {
        return Ok(true);
    }
    let text_only = formats & !CLIPBOARD_TEXT == 0;
    let taken = match action {
        CLIPBOARD_NOTIFY => text_only && message.len() == 12,
        CLIPBOARD_PROVIDE => formats == CLIPBOARD_TEXT,
        _ => false,
    };
    if taken {
        Ok(false)
    } else {
        Err(Refusal::ClipboardAction(flags))
    }
}

/// The pixel format of `SetPixelFormat` (16 bytes): bits per pixel 8, 16 or 32, a depth that fits
/// them, and flags that are 0 or 1.
fn check_pixel_format(format: &[u8]) -> Result<(), Refusal> {
    let (bits, depth, big_endian, true_colour) = (format[0], format[1], format[2], format[3]);
    let valid = matches!(bits, 8 | 16 | 32)
        && (1..=bits).contains(&depth)
        && big_endian <= 1
        && true_colour <= 1;
    if valid {
        Ok(())
    } else {
        Err(Refusal::PixelFormat)
    }
}

/// `SetEncodings` with only the allowed encodings, in the viewer's order.
fn rewrite_encodings(message: &[u8], out: &mut Vec<u8>) {
    let start = out.len();
    out.extend_from_slice(&[SET_ENCODINGS, 0, 0, 0]);
    let mut kept: u16 = 0;
    for encoding in message[4..].as_chunks::<4>().0 {
        if allowed(i32::from_be_bytes(*encoding)) {
            out.extend_from_slice(encoding);
            kept += 1;
        }
    }
    out[start + 2..start + 4].copy_from_slice(&kept.to_be_bytes());
}

/// What a connection holds down on the display: keys and pointer buttons it pressed and has not
/// let go of.
#[derive(Debug, Default)]
struct Held {
    keys: Vec<u32>,
    buttons: u8,
    x: [u8; 2],
    y: [u8; 2],
}

impl Held {
    /// Follows a key or pointer message that was passed on.
    fn note(&mut self, message: &[u8]) {
        match message[0] {
            KEY_EVENT => {
                let keysym = u32::from_be_bytes([message[4], message[5], message[6], message[7]]);
                if message[1] == 0 {
                    self.keys.retain(|&held| held != keysym);
                } else if !self.keys.contains(&keysym) && self.keys.len() < MAX_HELD_KEYS {
                    self.keys.push(keysym);
                }
            }
            POINTER_EVENT => {
                self.buttons = message[1];
                self.x = [message[2], message[3]];
                self.y = [message[4], message[5]];
            }
            _ => {}
        }
    }

    fn release(&mut self, out: &mut Vec<u8>) {
        for keysym in self.keys.drain(..) {
            out.extend_from_slice(&[KEY_EVENT, 0, 0, 0]);
            out.extend_from_slice(&keysym.to_be_bytes());
        }
        if self.buttons != 0 {
            out.extend_from_slice(&[POINTER_EVENT, 0]);
            out.extend_from_slice(&self.x);
            out.extend_from_slice(&self.y);
            self.buttons = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// A gate that can be flipped, and counts what it saw.
    #[derive(Default)]
    struct Gate {
        open: Cell<bool>,
        seen: Cell<u32>,
    }

    impl Input for Gate {
        fn may_send(&self) -> bool {
            self.open.get()
        }
        fn seen(&self) {
            self.seen.set(self.seen.get() + 1);
        }
    }

    fn open() -> Gate {
        let gate = Gate::default();
        gate.open.set(true);
        gate
    }

    const HANDSHAKE: &[u8] = b"RFB 003.008\n\x01\x00";

    /// A filter past the handshake.
    fn ready() -> Filter {
        let mut filter = Filter::default();
        feed(&mut filter, &Gate::default(), HANDSHAKE).unwrap();
        assert!(filter.past_handshake());
        filter
    }

    /// What Xvnc gets; nothing goes back to the viewer past the handshake.
    fn feed(filter: &mut Filter, gate: &Gate, data: &[u8]) -> Result<Vec<u8>, Refusal> {
        let was_past = filter.past_handshake();
        let (out, reply) = feed_both(filter, gate, data)?;
        if was_past {
            assert_eq!(reply, b"", "a reply past the handshake");
        }
        Ok(out)
    }

    /// What Xvnc gets and what goes back to the viewer.
    fn feed_both(
        filter: &mut Filter,
        gate: &Gate,
        data: &[u8],
    ) -> Result<(Vec<u8>, Vec<u8>), Refusal> {
        let (mut out, mut reply) = (Vec::new(), Vec::new());
        filter
            .feed(data, gate, &mut out, &mut reply)
            .map(|()| (out, reply))
    }

    fn key(down: bool, keysym: u32) -> Vec<u8> {
        let mut message = vec![KEY_EVENT, u8::from(down), 0, 0];
        message.extend(keysym.to_be_bytes());
        message
    }

    fn pointer(buttons: u8, x: u16, y: u16) -> Vec<u8> {
        let mut message = vec![POINTER_EVENT, buttons];
        message.extend(x.to_be_bytes());
        message.extend(y.to_be_bytes());
        message
    }

    fn cut_text(text: &[u8]) -> Vec<u8> {
        let mut message = vec![CUT_TEXT, 0, 0, 0];
        message.extend(u32::try_from(text.len()).unwrap().to_be_bytes());
        message.extend(text);
        message
    }

    fn encodings(list: &[i32]) -> Vec<u8> {
        let mut message = vec![SET_ENCODINGS, 0];
        message.extend(u16::try_from(list.len()).unwrap().to_be_bytes());
        for encoding in list {
            message.extend(encoding.to_be_bytes());
        }
        message
    }

    const PIXEL_FORMAT: [u8; 20] = [
        0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0,
    ];
    const UPDATE: [u8; 10] = [3, 0, 0, 0, 0, 0, 5, 0, 3, 32];

    #[test]
    fn the_handshake_is_answered_here_and_only_client_init_reaches_xvnc_shared() {
        for shared in [0, 1, 7] {
            let mut filter = Filter::default();
            let gate = Gate::default();
            let (out, reply) = feed_both(&mut filter, &gate, VERSION).unwrap();
            assert_eq!(
                (out, reply),
                (vec![], vec![1, 1]),
                "one security type, None"
            );
            let (out, reply) = feed_both(&mut filter, &gate, &[SECURITY_NONE]).unwrap();
            assert_eq!((out, reply), (vec![], vec![0; 4]), "SecurityResult OK");
            assert!(!filter.past_handshake());
            let (out, reply) = feed_both(&mut filter, &gate, &[shared]).unwrap();
            assert_eq!((out, reply), (vec![SHARED], vec![]), "shared flag {shared}");
            assert!(filter.past_handshake());
        }
    }

    #[test]
    fn a_handshake_split_into_single_bytes_or_sent_at_once_gives_the_same_bytes() {
        let mut filter = Filter::default();
        let (mut out, mut reply) = (Vec::new(), Vec::new());
        for byte in HANDSHAKE {
            filter
                .feed(&[*byte], &Gate::default(), &mut out, &mut reply)
                .unwrap();
        }
        assert_eq!(
            (&out[..], &reply[..]),
            (&b"\x01"[..], &b"\x01\x01\0\0\0\0"[..])
        );
        let at_once = feed_both(&mut Filter::default(), &Gate::default(), HANDSHAKE).unwrap();
        assert_eq!(at_once, (out, reply));
    }

    #[test]
    fn other_versions_and_security_types_are_refused() {
        for version in [
            &b"RFB 003.003\n"[..],
            b"RFB 003.007\n",
            b"RFB 003.889\n",
            b"RFB 004.001\n",
            b"rfb 003.008\n",
            b"RFB 003.008\r",
        ] {
            assert_eq!(
                feed(&mut Filter::default(), &Gate::default(), version),
                Err(Refusal::Version),
                "{version:?}"
            );
        }
        for security in [0, 2, 16, 19, 30, 113, 255] {
            let mut filter = Filter::default();
            let result = feed(
                &mut filter,
                &Gate::default(),
                &[&VERSION[..], &[security]].concat(),
            );
            assert_eq!(result, Err(Refusal::Security(security)));
        }
    }

    #[test]
    fn every_allowed_message_passes_with_its_exact_length() {
        let gate = open();
        let mut filter = ready();
        let messages = [
            PIXEL_FORMAT.to_vec(),
            encodings(&[RAW]),
            UPDATE.to_vec(),
            key(true, 0x61),
            pointer(0, 10, 20),
            cut_text(b"hello"),
        ];
        for message in &messages {
            assert_eq!(&feed(&mut filter, &gate, message).unwrap(), message);
        }
        assert_eq!(
            gate.seen.get(),
            3,
            "key, pointer and clipboard count as input"
        );
        // All of them packed into one WebSocket message: the same bytes in the same order.
        let packed = messages.concat();
        assert_eq!(feed(&mut ready(), &gate, &packed).unwrap(), packed);
    }

    #[test]
    fn messages_split_anywhere_come_out_whole_and_only_once_complete() {
        let gate = open();
        let stream = [
            PIXEL_FORMAT.to_vec(),
            encodings(&[TIGHT, -308, ZRLE]),
            UPDATE.to_vec(),
            key(true, 0x61),
            key(false, 0x61),
            pointer(1, 300, 400),
            pointer(0, 300, 400),
            cut_text(&[b'x'; 300]),
        ]
        .concat();
        let whole = feed(&mut ready(), &gate, &stream).unwrap();
        let ends = boundaries(&stream);
        for split in 1..stream.len() {
            let mut filter = ready();
            let mut out = feed(&mut filter, &gate, &stream[..split]).unwrap();
            // Only the messages that ended before the split came out.
            let complete = ends.iter().copied().filter(|&end| end <= split).max();
            let expected = complete.map_or_else(Vec::new, |end| {
                feed(&mut ready(), &gate, &stream[..end]).unwrap()
            });
            assert_eq!(out, expected, "split at {split}");
            out.extend(feed(&mut filter, &gate, &stream[split..]).unwrap());
            assert_eq!(out, whole, "split at {split}");
        }
    }

    /// Where each message of `stream` ends (the stream starts after the handshake).
    fn boundaries(stream: &[u8]) -> Vec<usize> {
        let mut ends = Vec::new();
        let mut at = 0;
        while at < stream.len() {
            at += message_length(&stream[at..]).unwrap().unwrap();
            ends.push(at);
        }
        ends
    }

    #[test]
    fn unknown_message_types_close_the_connection() {
        // Every type but the six, including the extensions the allow-list keeps Xvnc from
        // offering: xvp 250, SetDesktopSize 251, Fence 248, EnableContinuousUpdates 150, QEMU 255.
        for kind in (0..=255u8).filter(|kind| !matches!(kind, 0 | 2 | 3 | 4 | 5 | 6)) {
            assert_eq!(
                feed(&mut ready(), &open(), &[kind, 0, 0, 0, 0, 0, 0, 0]),
                Err(Refusal::MessageType(kind)),
                "type {kind}"
            );
        }
        // Known first, unknown packed after it: refused.
        let packed = [&UPDATE[..], &[251, 0, 5, 0, 3, 32, 1, 0]].concat();
        assert_eq!(
            feed(&mut ready(), &open(), &packed),
            Err(Refusal::MessageType(251))
        );
    }

    #[test]
    fn set_encodings_keeps_only_the_allowed_ones_in_the_viewers_order() {
        // noVNC 1.7's list at full depth, without H.264.
        let novnc = [
            1,
            7,
            -260,
            16,
            21,
            5,
            2,
            6,
            0,
            -26,
            -254,
            -223,
            -224,
            -258,
            -261,
            -308,
            -309,
            -312,
            -313,
            -307,
            0xc0a1_e5ce_u32.cast_signed(),
            -316,
            0x574d_5664,
            -239,
        ];
        let out = feed(&mut ready(), &open(), &encodings(&novnc)).unwrap();
        assert_eq!(
            out,
            encodings(&[
                1,
                7,
                16,
                5,
                0,
                -26,
                -254,
                -223,
                -224,
                EXTENDED_CLIPBOARD,
                -239
            ])
        );
        // Nothing allowed: an empty list, which leaves Raw.
        let out = feed(&mut ready(), &open(), &encodings(&[-308, -312, -313])).unwrap();
        assert_eq!(out, encodings(&[]));
        // The level ranges end where they should: quality up to 8, compression up to 6.
        for (encoding, kept) in [
            (-33, false),
            (-32, true),
            (-24, true),
            (-23, false),
            (-257, false),
            (-256, true),
            (-250, true),
            (-249, false),
            (-247, false),
        ] {
            assert_eq!(allowed(encoding), kept, "{encoding}");
        }
        // SetEncodings is not input: it passes whatever the gate says.
        assert_eq!(
            feed(&mut ready(), &Gate::default(), &encodings(&[RAW])).unwrap(),
            encodings(&[RAW])
        );
    }

    #[test]
    fn set_encodings_with_too_many_entries_is_refused_from_its_header() {
        let list = vec![RAW; usize::from(MAX_ENCODINGS)];
        assert!(feed(&mut ready(), &open(), &encodings(&list)).is_ok());
        let header = [SET_ENCODINGS, 0, 0, 65];
        assert_eq!(
            feed(&mut ready(), &open(), &header),
            Err(Refusal::Encodings(65))
        );
        assert_eq!(
            feed(&mut ready(), &open(), &[SET_ENCODINGS, 0, 0xff, 0xff]),
            Err(Refusal::Encodings(u16::MAX))
        );
    }

    #[test]
    fn invalid_pixel_formats_are_refused() {
        assert!(feed(&mut ready(), &open(), &PIXEL_FORMAT).is_ok());
        for (at, value) in [(4, 24), (4, 0), (5, 0), (5, 33), (6, 2), (7, 2)] {
            let mut format = PIXEL_FORMAT;
            format[at] = value;
            assert_eq!(
                feed(&mut ready(), &open(), &format),
                Err(Refusal::PixelFormat),
                "byte {at} = {value}"
            );
        }
    }

    #[test]
    fn input_passes_only_while_the_gate_is_open_and_counts_as_seen() {
        let gate = Gate::default();
        let mut filter = ready();
        for message in [key(true, 0x61), pointer(0, 1, 2), cut_text(b"secret")] {
            assert_eq!(feed(&mut filter, &gate, &message).unwrap(), b"");
        }
        assert_eq!(gate.seen.get(), 0);
        gate.open.set(true);
        let message = key(true, 0x62);
        assert_eq!(feed(&mut filter, &gate, &message).unwrap(), message);
        assert_eq!(gate.seen.get(), 1);
        // The gate is asked per message, also within one WebSocket message.
        gate.open.set(false);
        let packed = [key(false, 0x62), UPDATE.to_vec()].concat();
        let out = feed(&mut filter, &gate, &packed).unwrap();
        assert_eq!(
            out,
            [key(false, 0x62), EMPTY_CUT_TEXT.to_vec(), UPDATE.to_vec()].concat(),
            "b is let go and the clipboard emptied"
        );
    }

    #[test]
    fn keys_and_buttons_held_when_input_stops_are_let_go_once() {
        let gate = open();
        let mut filter = ready();
        let shift = 0xffe1;
        feed(&mut filter, &gate, &key(true, shift)).unwrap();
        feed(&mut filter, &gate, &key(true, 0x61)).unwrap();
        feed(&mut filter, &gate, &key(false, 0x61)).unwrap();
        feed(&mut filter, &gate, &pointer(1, 640, 300)).unwrap();
        assert!(filter.touched());
        gate.open.set(false);
        let out = feed(&mut filter, &gate, &pointer(1, 650, 310)).unwrap();
        assert_eq!(
            out,
            [
                key(false, shift),
                pointer(0, 640, 300),
                EMPTY_CUT_TEXT.to_vec()
            ]
            .concat()
        );
        assert!(!filter.touched());
        assert_eq!(feed(&mut filter, &gate, &key(true, 0x62)).unwrap(), b"");
        // At the end of the connection there is nothing left to let go of.
        let mut out = Vec::new();
        filter.let_go(&mut out);
        assert_eq!(out, b"");
        // Held at the end: let go then.
        gate.open.set(true);
        feed(&mut filter, &gate, &pointer(4, 1, 1)).unwrap();
        filter.let_go(&mut out);
        assert_eq!(out, [pointer(0, 1, 1), EMPTY_CUT_TEXT.to_vec()].concat());
    }

    /// Text pasted in, or copied inside the browser, while input passed is gone once it stops:
    /// the empty text goes after whatever the person sent, and only once.
    #[test]
    fn the_clipboard_is_emptied_once_after_input_stops_passing() {
        let gate = open();
        let mut filter = ready();
        let mut out = Vec::new();
        filter.let_go(&mut out);
        assert_eq!(out, b"", "no input, nothing to empty");
        assert_eq!(
            feed(&mut filter, &gate, &cut_text(b"secret")).unwrap(),
            cut_text(b"secret")
        );
        gate.open.set(false);
        assert_eq!(
            feed(&mut filter, &gate, &cut_text(b"late")).unwrap(),
            EMPTY_CUT_TEXT
        );
        assert_eq!(feed(&mut filter, &gate, &key(true, 0x61)).unwrap(), b"");
        filter.let_go(&mut out);
        assert_eq!(out, b"");
    }

    #[test]
    fn clipboard_text_is_capped_and_a_negative_length_closes_the_connection() {
        let text = vec![b'a'; usize::try_from(MAX_CUT_TEXT).unwrap()];
        let message = cut_text(&text);
        assert_eq!(feed(&mut ready(), &open(), &message).unwrap(), message);
        let header = [&[CUT_TEXT, 0, 0, 0][..], &(MAX_CUT_TEXT + 1).to_be_bytes()].concat();
        assert_eq!(
            feed(&mut ready(), &open(), &header),
            Err(Refusal::CutTextLength(MAX_CUT_TEXT + 1))
        );
        let extended = [&[CUT_TEXT, 0, 0, 0][..], &(-65_537i32).to_be_bytes()].concat();
        assert_eq!(
            feed(&mut ready(), &open(), &extended),
            Err(Refusal::CutTextLength(65_537))
        );
        let lowest = [&[CUT_TEXT, 0, 0, 0][..], &i32::MIN.to_be_bytes()].concat();
        assert_eq!(
            feed(&mut ready(), &open(), &lowest),
            Err(Refusal::CutTextLength(1 << 31))
        );
        // Dropped when the gate is shut, and the stream goes on after it.
        let packed = [cut_text(b"secret"), UPDATE.to_vec()].concat();
        assert_eq!(
            feed(&mut ready(), &Gate::default(), &packed).unwrap(),
            UPDATE
        );
    }

    /// An extended clipboard message: the flags, then the rest.
    fn extended(flags: u32, rest: &[u8]) -> Vec<u8> {
        let length = i32::try_from(4 + rest.len()).unwrap();
        let mut message = vec![CUT_TEXT, 0, 0, 0];
        message.extend((-length).to_be_bytes());
        message.extend(flags.to_be_bytes());
        message.extend(rest);
        message
    }

    /// noVNC's answer to Xvnc's capabilities: every action, text, and 0 bytes for it.
    fn novnc_caps() -> Vec<u8> {
        extended(0x1f00_0001, &[0; 4])
    }

    #[test]
    fn the_viewer_s_clipboard_capabilities_pass_as_fixed_ones_whatever_the_gate() {
        let shut = Gate::default();
        let mut filter = ready();
        assert_eq!(
            feed(&mut filter, &shut, &novnc_caps()).unwrap(),
            VIEWER_CLIPBOARD_CAPS
        );
        assert_eq!(
            VIEWER_CLIPBOARD_CAPS.to_vec(),
            extended(0x0300_0001, &[0; 4])
        );
        // Whatever formats and sizes the viewer names.
        let odd = extended(CLIPBOARD_CAPS | 0x1f, &[0xff; 20]);
        assert_eq!(
            feed(&mut filter, &shut, &odd).unwrap(),
            VIEWER_CLIPBOARD_CAPS
        );
        assert_eq!(shut.seen.get(), 0, "not input");
        assert!(!filter.touched());
    }

    /// Text pasted as UTF-8 goes towards the browser as input: a notify of text, then the
    /// provide Xvnc asks for, passed as they are (the provide is zlib, not read here).
    #[test]
    fn a_notify_and_a_provide_of_text_are_input() {
        let gate = open();
        let mut filter = ready();
        let notify = extended(CLIPBOARD_NOTIFY | CLIPBOARD_TEXT, &[]);
        let emptied = extended(CLIPBOARD_NOTIFY, &[]);
        let provide = extended(CLIPBOARD_PROVIDE | CLIPBOARD_TEXT, &[0x78, 0x01, 1, 2, 3]);
        for message in [&notify, &emptied, &provide] {
            assert_eq!(&feed(&mut filter, &gate, message).unwrap(), message);
        }
        assert_eq!(gate.seen.get(), 3);
        assert!(filter.touched());
        gate.open.set(false);
        assert_eq!(feed(&mut filter, &gate, &provide).unwrap(), EMPTY_CUT_TEXT);
        assert_eq!(feed(&mut filter, &gate, &notify).unwrap(), b"");
    }

    /// Nothing asks for the browser's clipboard, and only text goes in.
    #[test]
    fn requests_peeks_and_other_formats_are_refused() {
        for flags in [
            CLIPBOARD_REQUEST | CLIPBOARD_TEXT,
            (1 << 26) | CLIPBOARD_TEXT,
            CLIPBOARD_NOTIFY | (1 << 2),
            CLIPBOARD_PROVIDE | (1 << 2),
            CLIPBOARD_PROVIDE,
            CLIPBOARD_PROVIDE | CLIPBOARD_NOTIFY | CLIPBOARD_TEXT,
            CLIPBOARD_TEXT,
            0,
        ] {
            assert_eq!(
                feed(&mut ready(), &open(), &extended(flags, &[])),
                Err(Refusal::ClipboardAction(flags)),
                "{flags:#x}"
            );
        }
        // Refused whatever the gate: a viewer that only watches is closed too.
        let request = extended(CLIPBOARD_REQUEST | CLIPBOARD_TEXT, &[]);
        assert!(feed(&mut ready(), &Gate::default(), &request).is_err());
        // A notify carries nothing after its flags.
        let long = extended(CLIPBOARD_NOTIFY | CLIPBOARD_TEXT, &[0]);
        assert!(feed(&mut ready(), &open(), &long).is_err());
        // Shorter than its flags.
        let short = [&[CUT_TEXT, 0, 0, 0][..], &(-3i32).to_be_bytes(), &[0; 3]].concat();
        assert_eq!(
            feed(&mut ready(), &open(), &short),
            Err(Refusal::ClipboardLength(3))
        );
    }

    #[test]
    fn a_partial_message_waits_and_the_buffer_does_not_stay_large() {
        let gate = open();
        let mut filter = ready();
        let message = cut_text(&vec![b'z'; 60_000]);
        let out = feed(&mut filter, &gate, &message[..59_000]).unwrap();
        assert_eq!(out, b"");
        let out = feed(&mut filter, &gate, &message[59_000..]).unwrap();
        assert_eq!(out, message);
        feed(&mut filter, &gate, &UPDATE).unwrap();
        assert!(filter.pending.capacity() <= KEEP_CAPACITY);
    }
}
