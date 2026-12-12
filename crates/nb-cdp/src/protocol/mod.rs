//! Hand-written protocol types, only for the commands this crate's users send.

pub mod accessibility;
pub mod browser;
pub mod dom;
pub mod dom_snapshot;
pub mod emulation;
pub mod input;
pub mod network;
pub mod page;
pub mod runtime;
pub mod target;

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// A command: its parameters are the value itself, its result is `Response`.
pub trait Command: Serialize {
    const METHOD: &'static str;
    type Response: DeserializeOwned;
}

/// The parameters of the event `METHOD`; [`crate::Event::parse`] decodes them. They may borrow
/// strings from the event.
pub trait EventParams<'de>: Deserialize<'de> {
    const METHOD: &'static str;
}

/// Ties a command to its method and result, and an event to its method.
macro_rules! protocol {
    (command $command:ty = $method:literal => $response:ty) => {
        impl $crate::protocol::Command for $command {
            const METHOD: &'static str = $method;
            type Response = $response;
        }
    };
    (event $event:ident = $method:literal) => {
        impl<'de> $crate::protocol::EventParams<'de> for $event {
            const METHOD: &'static str = $method;
        }
    };
    (event $event:ident<'a> = $method:literal) => {
        impl<'de: 'a, 'a> $crate::protocol::EventParams<'de> for $event<'a> {
            const METHOD: &'static str = $method;
        }
    };
}
pub(crate) use protocol;

/// A flat-mode session with one target, as `Target.attachToTarget` returns it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(Arc<str>);

impl SessionId {
    #[must_use]
    pub fn new(id: &str) -> Self {
        Self(id.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The result of a command that returns nothing.
#[derive(Debug, Deserialize)]
pub struct Empty {}
