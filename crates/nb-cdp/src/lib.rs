//! A Chrome DevTools Protocol client for one browser over `--remote-debugging-pipe`.
//!
//! [`Cdp`] sends commands and routes what comes back: answers by `id` to the caller waiting for
//! them, events by `sessionId` to the subscribers of that session. Messages travel over a
//! [`Transport`]: [`ChromiumPipe`] for a real browser, or, with the `fake` feature, the scripted
//! browser in the `fake` module.
//!
//! Protocol types are written by hand, only for the commands the daemon sends. Fields they do
//! not name are ignored when decoding, so a newer Chromium does not break them.

mod connection;
mod error;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod frame;
mod message;
mod pipe;
pub mod protocol;

pub use connection::{Cdp, CdpOptions, Events};
pub use error::CdpError;
pub use message::{Event, Reply};
pub use pipe::{ChromiumPipe, Transport};
pub use protocol::{Command, SessionId};
