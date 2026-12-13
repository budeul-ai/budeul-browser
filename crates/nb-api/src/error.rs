//! Stable error codes. Every code comes with one sentence that tells the model what to do next;
//! the text form of an error always ends with it.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::text::PageText;

/// Declares the codes once: variant, wire name, and the sentence that says what to do next.
macro_rules! error_codes {
    ($($variant:ident = $name:literal, $next:literal;)+) => {
        /// What went wrong, as a stable name that is part of the contract.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum ErrorCode {
            $($variant,)+
        }

        impl ErrorCode {
            pub const ALL: &[ErrorCode] = &[$(ErrorCode::$variant,)+];

            /// The wire name, such as `stale_ref`.
            #[must_use]
            pub fn as_str(self) -> &'static str {
                match self {
                    $(ErrorCode::$variant => $name,)+
                }
            }

            /// One sentence that tells the model what to do next.
            #[must_use]
            pub fn next_step(self) -> &'static str {
                match self {
                    $(ErrorCode::$variant => $next,)+
                }
            }
        }
    };
}

error_codes! {
    StaleRef = "stale_ref",
        "The page changed since that ref was issued; use the refs from the newest snapshot.";
    UnknownRef = "unknown_ref",
        "No such ref was issued in this browser session; use a ref from the newest snapshot.";
    NotFound = "not_found",
        "Nothing on the page matched; try find with other words or take a new snapshot.";
    AmbiguousTarget = "ambiguous_target",
        "Inspect the matching candidates and use one explicit ref.";
    NotVisible = "not_visible",
        "The element has no visible area; scroll to it or open the menu or tab that holds it first.";
    Obscured = "obscured",
        "Another element covers the target; close or dismiss that element first, then retry.";
    Disabled = "disabled",
        "The element is disabled; first complete what enables it, such as a required field.";
    NotEditable = "not_editable",
        "The element cannot be set that way; follow the message: fill a text field, or click the option of a custom list.";
    Timeout = "timeout",
        "It did not happen in time; decide the next step from the page in this result, or take a snapshot if it has none.";
    NavigationFailed = "navigation_failed",
        "The page did not load; check the address and retry once, then report the failure.";
    BlockedUrl = "blocked_url",
        "This address is not allowed in this browser; use an http or https address on the public internet.";
    DialogOpen = "dialog_open",
        "A JavaScript dialog is open; answer it with a dialog step before anything else.";
    TabLimit = "tab_limit",
        "Too many tabs are open; close one you no longer need, then retry.";
    ApprovalRequired = "approval_required",
        "This step needs a person's approval; wait for it and do not look for another way around it.";
    PageChanged = "page_changed",
        "The page or the target is not what was approved; take a new snapshot and ask for approval again.";
    DeniedByPolicy = "denied_by_policy",
        "This browser is set up not to do that; do not look for another way to the same end, and tell the person.";
    SecretField = "secret_field",
        "Agents may not type into password, one-time code or card fields; call request_help so a person fills it.";
    BotCheck = "bot_check",
        "A bot check or block page is for a person; call request_help or go elsewhere, and do not try to get past it.";
    HumanInControl = "human_in_control",
        "A person is controlling the browser; wait until they hand it back, then take a new snapshot.";
    Paused = "paused",
        "A person paused the agent; wait until they resume it, then take a new snapshot.";
    Cancelled = "cancelled",
        "The call was cancelled; do not run its steps again unless you are asked to.";
    BrowserRestarted = "browser_restarted",
        "The browser restarted and refs are gone; take a new snapshot and check the page before repeating any step.";
    CallConflict = "call_conflict",
        "This call_id was already used with other arguments and nothing was done; send the call again under a new call_id.";
    Internal = "internal",
        "Something failed inside the browser service; check the page before repeating an act, else retry once, then report it.";
    InvalidArgument = "invalid_argument",
        "The arguments are not valid; fix what the message names and call again.";
    Unauthorized = "unauthorized",
        "The request carries no valid token; send the agent or the control token as a bearer token.";
    Forbidden = "forbidden",
        "This scope may not make this call; use the control socket or the control token.";
    WrongState = "wrong_state",
        "The control state does not allow this call now; read the state and decide again.";
    Busy = "busy",
        "The browser service has too many of these at once; wait a little, then send the call again.";
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An error with what happened in words. The text form is
/// `code: message. What to do next.`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    pub code: ErrorCode,
    /// What happened, without a final period, for example `e99 belongs to a document that is
    /// gone`.
    pub message: String,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidArgument, message)
    }
}

/// One line, whatever the message holds: it may name an address, a title or a key that
/// a page or a caller chose.
impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = self.message.trim().trim_end_matches('.');
        if message.is_empty() {
            write!(f, "{}. {}", self.code, self.code.next_step())
        } else {
            let message = PageText(message);
            write!(f, "{}: {message}. {}", self.code, self.code.next_step())
        }
    }
}

impl std::error::Error for ApiError {}

/// The body of a failed request that is not a tool result, such as a missing token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorResponse {
    /// Always `false`, so every body of this API can be told apart by `ok`.
    pub ok: bool,
    pub error: ApiError,
}

impl From<ApiError> for ErrorResponse {
    fn from(error: ApiError) -> Self {
        Self { ok: false, error }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_has_its_wire_name_and_one_sentence() {
        for &code in ErrorCode::ALL {
            let wire = serde_json::to_value(code).unwrap();
            assert_eq!(wire, code.as_str(), "{code:?}");
            assert_eq!(serde_json::from_value::<ErrorCode>(wire).unwrap(), code);
            let sentence = code.next_step();
            assert!(
                sentence.starts_with(char::is_uppercase),
                "{code}: {sentence}"
            );
            assert!(sentence.ends_with('.'), "{code}: {sentence}");
            assert_eq!(
                sentence.matches(". ").count(),
                0,
                "{code}: more than one sentence"
            );
            assert!(sentence.len() <= 120, "{code}: {} bytes", sentence.len());
        }
        let names: std::collections::HashSet<_> =
            ErrorCode::ALL.iter().map(|code| code.as_str()).collect();
        assert_eq!(names.len(), ErrorCode::ALL.len());
    }

    /// What the sentences must not invite (design §4.9): doing the steps of a cancelled or
    /// cut-off act again, taking a snapshot the result already has, filling where the message
    /// says to click.
    #[test]
    fn the_sentences_do_not_invite_what_the_design_forbids() {
        let cancelled = ErrorCode::Cancelled.next_step();
        assert!(cancelled.contains("do not run its steps again unless you are asked to"));
        assert!(!cancelled.contains("snapshot"), "{cancelled}");
        let restarted = ErrorCode::BrowserRestarted.next_step();
        assert!(restarted.contains("check the page before repeating"));
        assert!(!restarted.contains("tab"), "{restarted}");
        assert!(!restarted.contains("open the page again"), "{restarted}");
        let timeout = ErrorCode::Timeout.next_step();
        assert!(timeout.contains("the page in this result"), "{timeout}");
        let not_editable = ErrorCode::NotEditable.next_step();
        assert!(not_editable.contains("click the option"), "{not_editable}");
        let internal = ErrorCode::Internal.next_step();
        assert!(internal.contains("check the page before repeating an act"));
        // A bot check is never for the agent (design §4.2): a person, or another page.
        let bot_check = ErrorCode::BotCheck.next_step();
        assert!(bot_check.contains("call request_help or go elsewhere"));
        assert!(
            bot_check.contains("do not try to get past it"),
            "{bot_check}"
        );
        // The `deny` policy: no way around it is to be looked for, and a person hears of it.
        let denied = ErrorCode::DeniedByPolicy.next_step();
        assert!(denied.contains("do not look for another way to the same end"));
        assert!(denied.contains("tell the person"), "{denied}");
        assert!(!denied.contains("approval"), "{denied}");
    }

    #[test]
    fn the_codes_of_the_design_are_all_there() {
        for name in [
            "stale_ref",
            "unknown_ref",
            "not_found",
            "not_visible",
            "obscured",
            "disabled",
            "not_editable",
            "timeout",
            "navigation_failed",
            "blocked_url",
            "dialog_open",
            "tab_limit",
            "approval_required",
            "page_changed",
            "secret_field",
            "human_in_control",
            "paused",
            "cancelled",
            "browser_restarted",
            "internal",
            "call_conflict",
            "denied_by_policy",
        ] {
            assert!(
                serde_json::from_value::<ErrorCode>(name.into()).is_ok(),
                "{name} is missing"
            );
        }
    }

    #[test]
    fn the_text_form_ends_with_what_to_do_next() {
        let error = ApiError::new(
            ErrorCode::StaleRef,
            "e99 belongs to a document that is gone.",
        );
        assert_eq!(
            error.to_string(),
            "stale_ref: e99 belongs to a document that is gone. The page changed since that ref \
             was issued; use the refs from the newest snapshot."
        );
        assert_eq!(
            ApiError::new(ErrorCode::Paused, "").to_string(),
            "paused. A person paused the agent; wait until they resume it, then take a new \
             snapshot."
        );
    }

    #[test]
    fn an_error_body_round_trips() {
        let body = ErrorResponse::from(ApiError::new(ErrorCode::Forbidden, "agent scope"));
        let json = serde_json::to_value(&body).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"ok": false, "error": {"code": "forbidden", "message": "agent scope"}})
        );
        assert_eq!(serde_json::from_value::<ErrorResponse>(json).unwrap(), body);
    }
}
