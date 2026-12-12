//! End-to-end test support. `scripts/e2e.sh` starts the daemon's image as the container
//! `budeul-browser-e2e` on 127.0.0.1:17312 with the fixture server inside it, then runs the tests
//! of this crate against the daemon's HTTP API. The tests check the structured `data` of each
//! answer, and the `text` only where a case pins it. `tests/e2e/` and `tests/restart.rs` run
//! against a daemon with the default settings; `tests/settings.rs` against a second one with
//! short limits, a denied category and a strict origin (see `scripts/e2e.sh`).
//!
//! [`control`] reaches the control plane, [`events`] follows the event stream and [`live`]
//! speaks RFB over the live view's WebSocket. Tokens they get stay in memory: no message of a
//! failed case holds one.
//!
//! The tests are `#[ignore]`d so that `cargo test` skips them; without the variables that
//! `scripts/e2e.sh` sets they fail at once with a message that says so.

#![allow(
    clippy::missing_panics_doc,
    reason = "a test fails by panicking, with the daemon's answer in the message"
)]

pub mod control;
mod env;
pub mod events;
pub mod live;
mod reply;
mod session;

pub use env::{Env, ORIGIN_A, ORIGIN_B, a, b, env};
pub use reply::Reply;
pub use session::{Session, field_value};
