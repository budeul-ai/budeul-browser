//! What arrives from the browser: answers to commands and events.

use std::borrow::Cow;

use bytes::Bytes;
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::protocol::EventParams;

const EMPTY_OBJECT: &[u8] = b"{}";

/// The fields of an incoming message that routing needs. `params` and `result` stay raw JSON
/// borrowed from the read buffer; everything else is skipped.
#[derive(Deserialize)]
pub(crate) struct Envelope<'a> {
    pub(crate) id: Option<u64>,
    #[serde(borrow)]
    pub(crate) method: Option<Cow<'a, str>>,
    #[serde(borrow, rename = "sessionId")]
    pub(crate) session_id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    pub(crate) params: Option<&'a RawValue>,
    #[serde(borrow)]
    pub(crate) result: Option<&'a RawValue>,
    pub(crate) error: Option<ProtocolError>,
}

/// An error answer from the browser.
#[derive(Debug, Deserialize)]
pub(crate) struct ProtocolError {
    pub(crate) code: i64,
    pub(crate) message: String,
}

/// The `result` of a command as JSON. It shares the buffer it was read into.
#[derive(Debug, Clone)]
pub struct Reply(Bytes);

impl Reply {
    pub(crate) fn from_message(message: &Bytes, result: Option<&RawValue>) -> Self {
        Self(result.map_or_else(
            || Bytes::from_static(EMPTY_OBJECT),
            |result| message.slice_ref(result.get().as_bytes()),
        ))
    }

    /// Decodes the result. The type may borrow strings from the reply.
    pub fn decode<'a, T: Deserialize<'a>>(&'a self) -> Result<T, serde_json::Error> {
        serde_json::from_slice(&self.0)
    }

    #[must_use]
    pub fn json(&self) -> &[u8] {
        &self.0
    }
}

/// An event from the browser. It shares the buffer it was read into.
///
/// The stream of [`crate::Cdp::subscribe_all`] also carries marks, which are not events of
/// the browser: a mark says that the answer to a [`crate::Cdp::round_trip`] arrived at this
/// point of the stream. A mark has no method and no parameters.
#[derive(Debug, Clone)]
pub struct Event {
    method: Bytes,
    params: Bytes,
    /// Empty for an event of the browser target itself.
    session: Bytes,
    /// The number of the round trip this marks; 0 for an event.
    mark: u64,
}

impl Event {
    pub(crate) fn from_message(
        message: &Bytes,
        method: Cow<'_, str>,
        session: Option<Cow<'_, str>>,
        params: Option<&RawValue>,
    ) -> Self {
        Self {
            method: shared(message, method),
            params: params.map_or_else(
                || Bytes::from_static(EMPTY_OBJECT),
                |params| message.slice_ref(params.get().as_bytes()),
            ),
            session: session.map_or_else(Bytes::new, |session| shared(message, session)),
            mark: 0,
        }
    }

    /// The mark of round trip `id`, answered on `session`.
    pub(crate) fn mark_of(id: u64, session: Option<Cow<'_, str>>) -> Self {
        Self {
            method: Bytes::new(),
            params: Bytes::from_static(EMPTY_OBJECT),
            session: session.map_or_else(Bytes::new, |session| Bytes::from(session.into_owned())),
            mark: id,
        }
    }

    /// The number of the round trip whose answer arrived here, when this is a mark and not an
    /// event.
    #[must_use]
    pub fn mark(&self) -> Option<u64> {
        (self.mark != 0).then_some(self.mark)
    }

    #[must_use]
    pub fn method(&self) -> &str {
        std::str::from_utf8(&self.method).unwrap_or_default()
    }

    /// The session the event came from, or `None` for the browser target itself.
    #[must_use]
    pub fn session(&self) -> Option<&str> {
        if self.session.is_empty() {
            None
        } else {
            std::str::from_utf8(&self.session).ok()
        }
    }

    /// Decodes the parameters. The type may borrow strings from the event.
    pub fn params<'a, T: Deserialize<'a>>(&'a self) -> Result<T, serde_json::Error> {
        serde_json::from_slice(&self.params)
    }

    /// The parameters as `E` if this is the event `E::METHOD`, else `None`.
    #[must_use]
    pub fn parse<'a, E: EventParams<'a>>(&'a self) -> Option<Result<E, serde_json::Error>> {
        (self.method() == E::METHOD).then(|| serde_json::from_slice(&self.params))
    }

    #[must_use]
    pub fn params_json(&self) -> &[u8] {
        &self.params
    }
}

/// A view of `text` in `message` when it was read without unescaping, else a copy.
fn shared(message: &Bytes, text: Cow<'_, str>) -> Bytes {
    match text {
        Cow::Borrowed(text) => message.slice_ref(text.as_bytes()),
        Cow::Owned(text) => Bytes::from(text),
    }
}
