//! `request_help`: hand the browser to a person and wait.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::{Arguments, ToolName};
use crate::ApiError;
use crate::text::{Elapsed, PageText, Quoted};

/// The longest `message` a call may carry, in characters.
pub const MAX_HELP_MESSAGE_CHARS: usize = 1_000;

/// Ask for a person, or ask how an earlier sign-in request stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Wire", into = "Wire")]
pub enum RequestHelpArgs {
    Ask {
        reason: HelpReason,
        /// What the person should do, in a sentence or two.
        message: String,
    },
    /// How the request stands that was answered `pending`.
    Status { request_id: String },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<HelpReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
}

impl TryFrom<Wire> for RequestHelpArgs {
    type Error = &'static str;

    fn try_from(wire: Wire) -> Result<Self, Self::Error> {
        match wire {
            Wire {
                reason: None,
                message: None,
                request_id: Some(request_id),
            } => Ok(RequestHelpArgs::Status { request_id }),
            Wire {
                request_id: Some(_),
                ..
            } => Err(
                "request_id asks about an earlier request; send it alone, or reason and \
                      message to start one",
            ),
            Wire { reason: None, .. } => Err("missing field `reason`"),
            Wire { message: None, .. } => Err("missing field `message`"),
            Wire {
                reason: Some(reason),
                message: Some(message),
                ..
            } => Ok(RequestHelpArgs::Ask { reason, message }),
        }
    }
}

impl From<RequestHelpArgs> for Wire {
    fn from(args: RequestHelpArgs) -> Self {
        match args {
            RequestHelpArgs::Ask { reason, message } => Wire {
                reason: Some(reason),
                message: Some(message),
                request_id: None,
            },
            RequestHelpArgs::Status { request_id } => Wire {
                reason: None,
                message: None,
                request_id: Some(request_id),
            },
        }
    }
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
        let message = match self {
            RequestHelpArgs::Ask { message, .. } => message,
            RequestHelpArgs::Status { request_id } if is_request_id(request_id) => return Ok(()),
            RequestHelpArgs::Status { .. } => {
                return Err(ApiError::invalid_argument(
                    "request_id is the id a request_help answered with, such as help-9c1f22ab-3",
                ));
            }
        };
        let chars = message.trim().chars().count();
        if (1..=MAX_HELP_MESSAGE_CHARS).contains(&chars) {
            Ok(())
        } else {
            Err(ApiError::invalid_argument(format!(
                "message says what the person should do in 1 to {MAX_HELP_MESSAGE_CHARS} characters"
            )))
        }
    }
}

/// The shape of the ids of sign-in requests: `help-`, what this start of the daemon is called,
/// and a number.
fn is_request_id(id: &str) -> bool {
    let mut parts = id.split('-');
    let word = |part: Option<&str>| {
        part.is_some_and(|part| {
            (1..=20).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
        })
    };
    parts.next() == Some("help")
        && word(parts.next())
        && word(parts.next())
        && parts.next().is_none()
}

/// Where a sign-in request stands that has not ended (design §8.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputStage {
    /// Nobody has opened it.
    Waiting,
    /// The person has it open.
    Open,
}

/// What the tab showed when a sign-in request ended. Not a statement that the person is signed
/// in: only the page the site shows next says that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteSeen {
    LeftLoginPage,
    StillOnLoginPage,
    PersonCheck,
    Unknown,
}

/// Why a sign-in request cannot begin on the page that is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputUnsupported {
    /// The operator registered no sign-in for this address.
    NotRegistered,
    /// The address is registered, and the page is not what was registered.
    Unrecognized,
    /// The site wants to see a person first.
    PersonCheck,
    /// No tab, or a page that does not answer.
    Unreachable,
    /// The operator's rules cannot be read.
    Rules,
}

/// How a help request ended, or where it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum HelpData {
    HandedBack {
        /// The person, as the server labelled them.
        by: String,
        waited_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        /// Only of a sign-in request.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        site: Option<SiteSeen>,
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
    /// A sign-in request that a person has not finished. It goes on without this call.
    Pending {
        request_id: String,
        stage: InputStage,
        /// The origin of the sign-in page.
        site: String,
    },
    /// The person, or the app they were asked in, turned the sign-in down.
    Declined {
        waited_ms: u64,
    },
    Unsupported {
        why: InputUnsupported,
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
                site,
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
                if let Some(site) = site {
                    writeln!(f, "{}", site.said())?;
                }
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
            HelpData::Pending {
                request_id,
                stage,
                site,
            } => {
                let stands = match stage {
                    InputStage::Waiting => "waits for the person to open it",
                    InputStage::Open => "is open; the person is signing in",
                };
                writeln!(
                    f,
                    "[help] {request_id}: the sign-in at {} {stands}",
                    PageText(site)
                )?;
                writeln!(
                    f,
                    "End your turn and say that a sign-in is needed, or call request_help with \
                     only this request_id to wait for it. Do not start another one and do not ask \
                     for a password."
                )
            }
            HelpData::Declined { waited_ms } => {
                writeln!(
                    f,
                    "[help] the sign-in was turned down after {}",
                    Elapsed(*waited_ms)
                )?;
                writeln!(
                    f,
                    "Do not ask again; go on without signing in or report that it is needed."
                )
            }
            HelpData::Unsupported { why } => {
                writeln!(f, "[help] {}", why.said())?;
                writeln!(
                    f,
                    "Do not ask for the password yourself; report what the person has to do."
                )
            }
        }
    }
}

impl SiteSeen {
    fn said(self) -> &'static str {
        match self {
            SiteSeen::LeftLoginPage => {
                "The site went on from its login page; check on the page whether the sign-in worked."
            }
            SiteSeen::StillOnLoginPage => {
                "The site still shows its login page: it did not take what was entered."
            }
            SiteSeen::PersonCheck => {
                "The site asks for a check that only a person can pass; do not try to pass it."
            }
            SiteSeen::Unknown => "What the site shows now was not recognized.",
        }
    }
}

impl InputUnsupported {
    fn said(self) -> &'static str {
        match self {
            InputUnsupported::NotRegistered => {
                "no sign-in is registered for the page that is open; open the site's login page \
                 first, or the site is not supported here"
            }
            InputUnsupported::Unrecognized => {
                "the page that is open is not the login page that was registered"
            }
            InputUnsupported::PersonCheck => {
                "the site asks for a check that only a person can pass"
            }
            InputUnsupported::Unreachable => {
                "there is no page to sign in on, or it does not answer"
            }
            InputUnsupported::Rules => "the sign-in rules of this browser cannot be read",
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
            site: None,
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
            arguments: RequestHelpArgs::Ask {
                reason: HelpReason::TwoFactor,
                message: "코드".to_owned(),
            },
        };
        assert_eq!(call("가".repeat(MAX_CALLER_CHARS)).check(), Ok(()));
        let long = call("가".repeat(MAX_CALLER_CHARS + 1)).check().unwrap_err();
        assert_eq!(long.message, "caller is at most 128 characters");
    }

    #[test]
    fn a_sign_in_says_what_to_do_next_and_never_asks_for_a_value() {
        let pending = HelpData::Pending {
            request_id: "help-9c1f22ab-3".to_owned(),
            stage: InputStage::Waiting,
            site: "https://login.example".to_owned(),
        };
        assert!(
            pending.to_string().starts_with(
                "[help] help-9c1f22ab-3: the sign-in at https://login.example waits for the person \
                 to open it\nEnd your turn"
            ),
            "{pending}"
        );
        assert_eq!(
            serde_json::to_value(&pending).unwrap(),
            serde_json::json!({
                "outcome": "pending", "request_id": "help-9c1f22ab-3",
                "stage": "waiting", "site": "https://login.example",
            })
        );
        let back = HelpData::HandedBack {
            by: "김철수".to_owned(),
            waited_ms: 9_000,
            note: None,
            site: Some(SiteSeen::LeftLoginPage),
        };
        assert_eq!(
            serde_json::to_value(&back).unwrap()["site"],
            "left_login_page"
        );
        assert!(
            back.to_string().contains("check on the page whether"),
            "{back}"
        );
        let unsupported = HelpData::Unsupported {
            why: InputUnsupported::NotRegistered,
        };
        assert_eq!(
            serde_json::to_value(&unsupported).unwrap(),
            serde_json::json!({"outcome": "unsupported", "why": "not_registered"})
        );
    }

    #[test]
    fn asks_or_names_an_earlier_request_and_never_both() {
        let read = |json: &str| serde_json::from_str::<RequestHelpArgs>(json);
        let status = read(r#"{"request_id": "help-9c1f22ab-3"}"#).unwrap();
        assert_eq!(status.check(), Ok(()));
        assert_eq!(
            serde_json::to_string(&status).unwrap(),
            r#"{"request_id":"help-9c1f22ab-3"}"#
        );
        for bad in [
            "",
            "help",
            "help-1",
            "help-a-1-2",
            "help-a/..-1",
            "other-a-1",
            "help--1",
        ] {
            let args = RequestHelpArgs::Status {
                request_id: bad.to_owned(),
            };
            assert!(args.check().is_err(), "{bad}");
        }
        for both in [
            r#"{"request_id": "help-a-1", "message": "x"}"#,
            r#"{"request_id": "help-a-1", "reason": "sign_in", "message": "x"}"#,
            "{}",
        ] {
            assert!(read(both).is_err(), "{both}");
        }
        // What the journal of an earlier version fingerprinted stays what it was.
        let ask = read(r#"{"message": "x", "reason": "sign_in"}"#).unwrap();
        assert_eq!(
            serde_json::to_string(&ask).unwrap(),
            r#"{"reason":"sign_in","message":"x"}"#
        );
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
