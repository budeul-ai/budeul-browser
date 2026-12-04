//! Live view of the display for people (design §6.2-§6.5): an RFB relay between a WebSocket and
//! Xvnc's Unix socket with a strict input filter, short-lived live tokens, and a built-in viewer
//! page with vendored noVNC.
//!
//! The daemon makes one [`LiveTokens`] (it issues tokens on `POST /v1/live-tokens` and checks
//! them on take and release), implements [`InputGate`] on its control state, and serves
//! [`router`] on the TCP listener and the control socket, outside its own token check: these
//! routes check live tokens themselves.
//!
//! Routes:
//! - `GET /v1/live`: the RFB WebSocket. The client offers the subprotocols `binary` and
//!   `live-token.<token>` (a browser cannot set other headers on a WebSocket; noVNC's
//!   `wsProtocols`), and the server answers `binary`; a client that can set headers may send
//!   `Authorization: Bearer` instead. The token is never in the address. A `controller` token
//!   has at most one connection, a `viewer` token two. A connection ends when its token is
//!   revoked, and when it expires unless the connection holds control: then when the browser is
//!   handed back.
//! - `GET /v1/live/state`: what the viewer page shows ([`LiveStateResponse`]); the live token as
//!   a bearer token.
//! - `GET /live/`: the viewer page, which takes its token from the URL fragment
//!   (`/live/#token=...`), and `GET /live/{file}`: its script, style and noVNC.

mod filter;
mod gate;
mod http;
mod relay;
mod sha256;
mod token;
mod viewer;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, Semaphore};

pub use filter::{MAX_CUT_TEXT, MAX_ENCODINGS, Refusal};
pub use gate::{InputGate, LiveStateResponse, LiveView};
pub use http::router;
pub use token::{DEFAULT_TTL, Issued, LiveSecret, LiveTokens, MAX_TTL, RandomError, TokenInfo};

/// What the live view allows.
#[derive(Debug, Clone, Copy)]
pub struct LiveLimits {
    /// Live connections open at once; one more is refused with 503. `viewer` tokens get one
    /// fewer between them, so that a `controller` always finds a place.
    pub connections: usize,
    /// Connections one `controller` token may have open: the one whose input reaches the
    /// display. One more is refused with 409.
    pub per_controller: usize,
    /// Connections one `viewer` token may have open; one more is refused with 409.
    pub per_viewer: usize,
    /// A viewer that has not taken what the display sent within this long is disconnected.
    pub stall: Duration,
    /// A viewer that has not finished the RFB handshake (sent `ClientInit`) within this long
    /// after the WebSocket opened is disconnected.
    pub handshake: Duration,
}

impl Default for LiveLimits {
    fn default() -> Self {
        Self {
            connections: 8,
            per_controller: 1,
            per_viewer: 2,
            stall: Duration::from_secs(10),
            handshake: Duration::from_secs(10),
        }
    }
}

/// The live view of one daemon: its tokens, the gate, Xvnc's socket and the limits.
pub struct Live {
    tokens: Arc<LiveTokens>,
    gate: Arc<dyn InputGate>,
    display: PathBuf,
    limits: LiveLimits,
    /// One per open connection.
    slots: Arc<Semaphore>,
    /// One per open connection of a `viewer` token, one fewer than `slots`.
    viewer_slots: Arc<Semaphore>,
    /// Connections to Xvnc are opened one at a time (see `relay::open_display`).
    connecting: Mutex<()>,
}

impl Live {
    /// `display` is the path of Xvnc's RFB socket (`-rfbunixpath`). Each live connection opens
    /// its own connection to it.
    #[must_use]
    pub fn new(
        tokens: Arc<LiveTokens>,
        gate: Arc<dyn InputGate>,
        display: PathBuf,
        limits: LiveLimits,
    ) -> Self {
        Self {
            tokens,
            gate,
            display,
            slots: Arc::new(Semaphore::new(limits.connections)),
            viewer_slots: Arc::new(Semaphore::new(limits.connections.saturating_sub(1))),
            limits,
            connecting: Mutex::new(()),
        }
    }

    #[must_use]
    pub fn tokens(&self) -> &Arc<LiveTokens> {
        &self.tokens
    }
}
