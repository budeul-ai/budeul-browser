//! One tool answer, read as the `nb-api` types say: reading it is itself a check of the contract.

use nb_api::{ApiError, ErrorCode, ToolResponse};
use nb_cli::client::Answer;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// A tool answer with HTTP 200. `raw` is the body as JSON, for checks on the wire form.
#[derive(Debug)]
pub struct Reply<D> {
    pub raw: Value,
    pub response: ToolResponse<D>,
}

impl<D: DeserializeOwned> Reply<D> {
    /// Fails the test unless the answer is HTTP 200 with a body of the tool's response type.
    pub(crate) fn read(what: &str, answer: &Answer) -> Self {
        let body = String::from_utf8_lossy(&answer.body);
        assert_eq!(answer.status, 200, "{what}: HTTP {}: {body}", answer.status);
        let raw: Value = serde_json::from_slice(&answer.body)
            .unwrap_or_else(|error| panic!("{what}: the body is not JSON ({error}): {body}"));
        let response = serde_json::from_value(raw.clone()).unwrap_or_else(|error| {
            panic!("{what}: the answer does not match nb-api ({error}):\n{raw:#}")
        });
        Self { raw, response }
    }
}

impl<D> Reply<D> {
    #[must_use]
    pub fn text(&self) -> &str {
        &self.response.text
    }

    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.response.ok
    }

    /// The data of a successful answer.
    pub fn ok(self) -> D {
        assert!(
            self.response.ok,
            "expected ok, got {:?}:\n{}",
            self.response.error, self.response.text
        );
        self.response
            .data
            .unwrap_or_else(|| panic!("ok without data:\n{}", self.response.text))
    }

    /// The data, which a failed `act` still has.
    pub fn data(&self) -> &D {
        self.response
            .data
            .as_ref()
            .unwrap_or_else(|| panic!("no data:\n{}", self.response.text))
    }

    /// Checks that the call failed with `code` and that the text says the code and what to do
    /// next; returns the error.
    pub fn failed(&self, code: ErrorCode) -> &ApiError {
        let error = self
            .response
            .error
            .as_ref()
            .unwrap_or_else(|| panic!("expected {code:?}, got ok:\n{}", self.response.text));
        assert!(!self.response.ok, "ok is true with an error: {error:?}");
        assert_eq!(error.code, code, "{}", self.response.text);
        for part in [code.as_str(), code.next_step()] {
            assert!(
                self.response.text.contains(part),
                "the text does not say {part:?}:\n{}",
                self.response.text
            );
        }
        error
    }
}
