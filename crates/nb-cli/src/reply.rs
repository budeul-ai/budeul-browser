//! Reading the daemon's answers without rendering any text of our own: a tool result is shown by
//! its `text`, a refusal by the error the daemon sent.

pub use nb_api::new_call_id;

use hyper::StatusCode;
use nb_api::{ErrorResponse, PageText};
use serde::Deserialize;

use crate::client::Answer;

pub use nb_api::mcp::ToolReply;

/// How a call ended, as the CLI's exit code and the MCP result need it.
#[derive(Debug)]
pub enum Outcome {
    /// HTTP 200 with a tool result; `ok` may be false.
    Tool(ToolReply),
    /// HTTP 400: the daemon refused the arguments.
    Invalid(String),
    /// Any other status, or a body this client cannot read.
    Refused(String),
}

impl Outcome {
    pub fn of(answer: &Answer, path: &str) -> Self {
        if answer.status == StatusCode::OK {
            return match serde_json::from_slice::<ToolReply>(&answer.body) {
                Ok(reply) => Outcome::Tool(reply),
                Err(error) => Outcome::Refused(format!(
                    "the daemon answered {path} with a body this client cannot read: {error}"
                )),
            };
        }
        let refusal = refusal(answer, path);
        if answer.status == StatusCode::BAD_REQUEST {
            Outcome::Invalid(refusal)
        } else {
            Outcome::Refused(refusal)
        }
    }
}

#[derive(Deserialize)]
struct LooseError {
    error: LooseApiError,
}

#[derive(Deserialize)]
struct LooseApiError {
    code: String,
    message: String,
}

/// The daemon's error in its own words: `code: message. What to do next.` when the code is known
/// to this build, `code: message` when it is not, else the status. Control characters and
/// bidirectional marks in it are written as escapes, whatever sent them.
pub fn refusal(answer: &Answer, path: &str) -> String {
    if let Ok(known) = serde_json::from_slice::<ErrorResponse>(&answer.body) {
        return known.error.to_string();
    }
    if let Ok(loose) = serde_json::from_slice::<LooseError>(&answer.body) {
        return format!(
            "{}: {}",
            PageText(&loose.error.code),
            PageText(&loose.error.message)
        );
    }
    format!("the daemon answered {} to {path}", answer.status)
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use super::*;

    fn answer(status: StatusCode, body: &str) -> Answer {
        Answer {
            status,
            body: Bytes::from(body.to_owned()),
        }
    }

    #[test]
    fn reads_a_tool_result_and_ignores_the_rest() {
        let body = r#"{"ok":false,"text":"[act] stopped\n","data":null,"error":{"code":"call_conflict","message":"x"}}"#;
        match Outcome::of(&answer(StatusCode::OK, body), "/v1/tools/act") {
            Outcome::Tool(reply) => {
                assert!(!reply.ok);
                assert_eq!(reply.text, "[act] stopped\n");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn says_what_the_daemon_refused() {
        let known = r#"{"ok":false,"error":{"code":"invalid_argument","message":"steps holds 1 to 20 steps"}}"#;
        match Outcome::of(&answer(StatusCode::BAD_REQUEST, known), "/v1/tools/act") {
            Outcome::Invalid(text) => assert_eq!(
                text,
                "invalid_argument: steps holds 1 to 20 steps. The arguments are not valid; fix what \
                 the message names and call again."
            ),
            other => panic!("{other:?}"),
        }
        let unknown = r#"{"ok":false,"error":{"code":"brand_new","message":"m\u001b[2J\u202e"}}"#;
        match Outcome::of(&answer(StatusCode::CONFLICT, unknown), "/v1/x") {
            Outcome::Refused(text) => assert_eq!(text, "brand_new: m\\u{1b}[2J\\u{202e}"),
            other => panic!("{other:?}"),
        }
        match Outcome::of(&answer(StatusCode::NOT_FOUND, ""), "/v1/tools/find") {
            Outcome::Refused(text) => {
                assert_eq!(text, "the daemon answered 404 Not Found to /v1/tools/find");
            }
            other => panic!("{other:?}"),
        }
        match Outcome::of(&answer(StatusCode::OK, "{}"), "/v1/tools/find") {
            Outcome::Refused(text) => assert!(text.contains("cannot read"), "{text}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn call_ids_are_valid_and_new_each_time() {
        let first = new_call_id("cli").unwrap();
        let second = new_call_id("cli").unwrap();
        assert_ne!(first, second);
        assert!(first.as_str().starts_with("cli-"), "{first}");
        assert!(new_call_id("has space").is_err());
    }
}
