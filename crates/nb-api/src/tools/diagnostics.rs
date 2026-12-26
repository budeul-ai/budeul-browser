//! Typed operations on the current web tab. No raw debugger method, target
//! session, request headers or JavaScript can be supplied by a tool caller.
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ApiError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticOp {
    Start,
    StartVerbose,
    Stop,
    Clear,
    ReloadNoCache,
    ReloadSlow,
}

impl DiagnosticOp {
    pub const DEFAULT_LATENCY_MS: u16 = 200;
    pub const MAX_LATENCY_MS: u16 = 2000;

    pub const NAMES: &[&str] = &[
        Self::Start.as_str(),
        Self::StartVerbose.as_str(),
        Self::Clear.as_str(),
        Self::Stop.as_str(),
        Self::ReloadNoCache.as_str(),
        Self::ReloadSlow.as_str(),
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::StartVerbose => "start_verbose",
            Self::Stop => "stop",
            Self::Clear => "clear",
            Self::ReloadNoCache => "reload_no_cache",
            Self::ReloadSlow => "reload_slow",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CookieOp {
    Set,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SameSite {
    Strict,
    Lax,
    None,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CookieEdit {
    pub op: CookieOp,
    pub origin: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secure: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_site: Option<SameSite>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age_s: Option<u32>,
}

impl fmt::Debug for CookieEdit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CookieEdit")
            .field("op", &self.op)
            .finish_non_exhaustive()
    }
}

impl CookieEdit {
    pub(super) fn validate(&self) -> Result<(), ApiError> {
        if self.name.is_empty()
            || self.name.len() > 256
            || !self
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        {
            return Err(ApiError::invalid_argument("cookie needs one valid name"));
        }
        let host = self
            .origin
            .strip_prefix("https://")
            .or_else(|| self.origin.strip_prefix("http://"));
        if self.origin.len() > 512
            || host.is_none_or(|s| {
                s.is_empty()
                    || s.contains(['/', '?', '#', '@', '\\'])
                    || s.chars().any(char::is_whitespace)
            })
        {
            return Err(ApiError::invalid_argument(
                "origin must match the current web origin, including the port",
            ));
        }
        if self.domain.as_ref().is_some_and(|s| {
            s.is_empty()
                || s.len() > 255
                || s.contains(['/', '?', '#', '@', '\\', ';'])
                || s.chars().any(char::is_whitespace)
        }) || self.path.as_ref().is_some_and(|s| {
            !s.starts_with('/')
                || s.len() > 1024
                || s.contains([';', '?', '#'])
                || s.chars().any(char::is_control)
        }) {
            return Err(ApiError::invalid_argument("invalid cookie domain or path"));
        }
        match self.op {
            CookieOp::Delete
                if self.value.is_some()
                    || self.secure.is_some()
                    || self.http_only.is_some()
                    || self.same_site.is_some()
                    || self.max_age_s.is_some() =>
            {
                Err(ApiError::invalid_argument(
                    "delete accepts only origin, name and optional domain and path",
                ))
            }
            CookieOp::Set
                if self.value.as_deref().is_none_or(|s| {
                    s.len() + self.name.len() > 4096
                        || !s
                            .bytes()
                            .all(|b| b.is_ascii_graphic() && !b"\",;\\".contains(&b))
                }) || self
                    .max_age_s
                    .is_some_and(|s| !(1..=34_560_000).contains(&s)) =>
            {
                Err(ApiError::invalid_argument(
                    "set requires a cookie-safe value and an optional lifetime of 1 to 34560000 seconds",
                ))
            }
            _ => Ok(()),
        }
    }

    pub(super) fn echo(&self) -> Self {
        Self {
            op: self.op,
            origin: super::HIDDEN.into(),
            name: super::HIDDEN.into(),
            value: None,
            domain: None,
            path: None,
            secure: None,
            http_only: None,
            same_site: None,
            max_age_s: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{ActArgs, Arguments, Step};
    use serde_json::json;

    #[test]
    fn cookie_values_stay_out_of_debug_text_and_journal_steps() {
        let marker = "qa-private-value";
        let args: ActArgs = serde_json::from_value(json!({"steps":[{
            "do":"cookie","op":"set","origin":"https://example.org","name":"test","value":marker
        }]}))
        .unwrap();
        args.check().unwrap();
        let step = &args.steps[0];
        assert!(matches!(step, Step::Cookie(_)));
        assert!(!format!("{args:?} {step:?} {step}").contains(marker));
        for sent in [true, false] {
            let serialized = serde_json::to_string(&step.echo(sent)).unwrap();
            assert!(!serialized.contains(marker));
            assert!(!serialized.contains("example.org"));
            assert_eq!(
                serde_json::from_str::<Step>(&serialized)
                    .unwrap()
                    .to_string(),
                "cookie set"
            );
        }
    }

    #[test]
    fn cookie_actions_require_explicit_scope_and_single_safe_attributes() {
        for change in [
            json!({"origin":"https://example.org/path"}),
            json!({"origin":"https://user@example.org"}),
            json!({"name":"two; cookies"}),
            json!({"value":"a; Path=/admin"}),
            json!({"value":"x\r\ny"}),
            json!({"path":"relative"}),
            json!({"max_age_s":0}),
            json!({"op":"delete"}),
        ] {
            let mut edit =
                json!({"op":"set","name":"theme","origin":"https://example.org","value":"blue"});
            edit.as_object_mut()
                .unwrap()
                .extend(change.as_object().unwrap().clone());
            assert!(
                serde_json::from_value::<CookieEdit>(edit)
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
    }
}
