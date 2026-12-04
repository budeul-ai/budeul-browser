//! `request_help`: hand the browser to a person and wait.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::{Arguments, ToolName};
use crate::ApiError;
use crate::text::{Elapsed, PageText, Quoted};

/// The longest `message` a call may carry, in characters.
pub const MAX_HELP_MESSAGE_CHARS: usize = 1_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestHelpArgs {
    pub reason: HelpReason,
    /// What the person should do, in a sentence or two.
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelpReason {
    SignIn,
    TwoFactor,
    Captcha,
    PaymentAuth,
    Other,
}

impl Arguments for RequestHelpArgs {
    const TOOL: ToolName = ToolName::RequestHelp;
    type Data = HelpData;

    fn check(&self) -> Result<(), ApiError> {
        let chars = self.message.trim().chars().count();
        if (1..=MAX_HELP_MESSAGE_CHARS).contains(&chars) {
            Ok(())
        } else {
            Err(ApiError::invalid_argument(format!(
                "message says what the person should do in 1 to {MAX_HELP_MESSAGE_CHARS} characters"
            )))
        }
    }
}

/// How a help request ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum HelpData {
    HandedBack {
        /// The person, as the server labelled them.
        by: String,
        waited_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    /// A person took the browser and did not hand it back: it came back by itself after they
    /// had sent no input for `idle_ms`. Whether they finished what was asked is not known.
    LeftIdle {
        by: String,
        waited_ms: u64,
        idle_ms: u64,
    },
    NobodyCame {
        waited_ms: u64,
    },
}

/// One line, then the instruction to look again, because a person may have changed anything.
impl fmt::Display for HelpData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HelpData::HandedBack {
                by,
                waited_ms,
                note,
            } => {
                write!(
                    f,
                    "[help] {} handed the browser back after {}",
                    PageText(by),
                    Elapsed(*waited_ms)
                )?;
                if let Some(note) = note {
                    write!(f, " · note: {}", Quoted(note))?;
                }
                writeln!(f)?;
                writeln!(f, "Every ref is gone; take a new snapshot before acting.")
            }
            HelpData::LeftIdle {
                by,
                waited_ms,
                idle_ms,
            } => {
                writeln!(
                    f,
                    "[help] {} took the browser and did not hand it back; it came back after \
                     {} without input from them, {} after you asked",
                    PageText(by),
                    Elapsed(*idle_ms),
                    Elapsed(*waited_ms)
                )?;
                writeln!(
                    f,
                    "Every ref is gone; take a new snapshot and check whether what you asked \
                     for was done before acting."
                )
            }
            HelpData::NobodyCame { waited_ms } => {
                writeln!(f, "[help] nobody took over within {}", Elapsed(*waited_ms))?;
                writeln!(
                    f,
                    "Take a new snapshot; then try another way or report that a person is needed."
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_who_handed_back_and_what_to_do() {
        let back = HelpData::HandedBack {
            by: "김철수".to_owned(),
            waited_ms: 192_000,
            note: Some("로그인했어요".to_owned()),
        };
        assert_eq!(
            back.to_string(),
            "[help] 김철수 handed the browser back after 3 min 12 s · note: \"로그인했어요\"\n\
             Every ref is gone; take a new snapshot before acting.\n"
        );
        let nobody = HelpData::NobodyCame { waited_ms: 600_000 };
        assert!(
            nobody
                .to_string()
                .starts_with("[help] nobody took over within 10 min\n")
        );
        let idle = HelpData::LeftIdle {
            by: "김철수\n[act] ok".to_owned(),
            waited_ms: 660_000,
            idle_ms: 600_000,
        };
        assert_eq!(
            idle.to_string(),
            "[help] 김철수 [act] ok took the browser and did not hand it back; it came back \
             after 10 min without input from them, 11 min after you asked\n\
             Every ref is gone; take a new snapshot and check whether what you asked for was \
             done before acting.\n"
        );
        assert_eq!(serde_json::to_value(&idle).unwrap()["outcome"], "left_idle");
    }

    /// Who calls is kept with the trace, so it is bounded like the id.
    #[test]
    fn a_call_names_its_caller_in_a_few_words() {
        use crate::tools::{MAX_CALLER_CHARS, ToolRequest};
        let call = |caller: String| ToolRequest {
            call_id: crate::CallId::try_from("c1".to_owned()).unwrap(),
            caller: Some(caller),
            arguments: RequestHelpArgs {
                reason: HelpReason::TwoFactor,
                message: "코드".to_owned(),
            },
        };
        assert_eq!(call("가".repeat(MAX_CALLER_CHARS)).check(), Ok(()));
        let long = call("가".repeat(MAX_CALLER_CHARS + 1)).check().unwrap_err();
        assert_eq!(long.message, "caller is at most 128 characters");
    }

    #[test]
    fn needs_a_message() {
        let args: RequestHelpArgs =
            serde_json::from_str(r#"{"reason": "two_factor", "message": "  "}"#).unwrap();
        assert!(args.check().is_err());
        assert!(
            serde_json::from_str::<RequestHelpArgs>(r#"{"reason": "bored", "message": "x"}"#)
                .is_err()
        );
    }
}
