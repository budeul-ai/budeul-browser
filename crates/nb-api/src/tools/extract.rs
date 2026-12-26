//! `extract`: readable content without acting.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::{Arguments, ToolName, check_max_chars};
use crate::text::Thousands;
use crate::{ApiError, Ref, TabId};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractArgs {
    /// A named site preference is separate from the attribute-only list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookie_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<TabId>,
    /// The element to read; default the page's main content.
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Ref>,
    #[serde(default)]
    pub what: ExtractWhat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_chars: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtractWhat {
    #[default]
    Text,
    Links,
    Table,
    /// Fields with their current values; secret values are hidden.
    Form,
    Downloads,
    Performance,
    Requests,
    Console,
    Cookies,
}

impl ExtractWhat {
    #[must_use]
    pub fn diagnostic(self) -> bool {
        matches!(
            self,
            Self::Performance | Self::Requests | Self::Console | Self::Cookies
        )
    }

    /// The word a call says: `text`, `links`, `table` or `form`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ExtractWhat::Text => "text",
            ExtractWhat::Links => "links",
            ExtractWhat::Table => "table",
            ExtractWhat::Form => "form",
            ExtractWhat::Downloads => "downloads",
            ExtractWhat::Performance => "performance",
            ExtractWhat::Requests => "requests",
            ExtractWhat::Console => "console",
            ExtractWhat::Cookies => "cookies",
        }
    }
}

impl Arguments for ExtractArgs {
    const TOOL: ToolName = ToolName::Extract;
    type Data = ExtractData;

    fn check(&self) -> Result<(), ApiError> {
        if (self.cookie_name.is_some() || self.origin.is_some())
            && (self.what != ExtractWhat::Cookies
                || self
                    .cookie_name
                    .as_ref()
                    .is_none_or(|n| n.is_empty() || n.len() > 256)
                || self
                    .origin
                    .as_ref()
                    .is_none_or(|o| o.is_empty() || o.len() > 512))
        {
            return Err(ApiError::invalid_argument(
                "use cookie_name and origin together only with cookies",
            ));
        }
        if self.what == ExtractWhat::Downloads {
            if self.scope.is_some()
                || self.tab.is_some()
                || self.offset.is_some()
                || self.max_chars.is_some()
            {
                return Err(ApiError::invalid_argument("downloads accepts only file_id"));
            }
            if let Some(id) = &self.file_id
                && (id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(ApiError::invalid_argument(
                    "use a file_id from extract downloads",
                ));
            }
        } else if self.file_id.is_some() {
            return Err(ApiError::invalid_argument("file_id requires downloads"));
        }
        if self.what.diagnostic() && self.scope.is_some() {
            return Err(ApiError::invalid_argument(
                "diagnostics are tab-scoped; omit ref",
            ));
        }
        check_max_chars(self.max_chars)
    }
}

/// The content itself is the text; this says where the page of it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractData {
    pub offset: u32,
    pub total_chars: u32,
    /// Where to continue, when the content was cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<u32>,
}

impl ExtractData {
    /// The first line of the result, ending in a line break. `scope` says what was read, such
    /// as `main [ref=e7]` or `the page`.
    ///
    /// ```text
    /// [extract] text of main [ref=e7] · 31,412 chars
    /// [extract] text of main [ref=e7] · 31,412 chars · from offset 20000
    /// [extract] no links in main [ref=e7]
    /// ```
    #[must_use]
    pub fn head<'a>(&'a self, what: ExtractWhat, scope: &'a str) -> impl fmt::Display + 'a {
        struct Head<'a>(&'a ExtractData, ExtractWhat, &'a str);
        impl fmt::Display for Head<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let Head(data, what, scope) = *self;
                if data.total_chars == 0 {
                    return writeln!(f, "[extract] no {} in {scope}", what.as_str());
                }
                write!(
                    f,
                    "[extract] {} of {scope} · {} chars",
                    what.as_str(),
                    Thousands(data.total_chars.into())
                )?;
                if data.offset > 0 {
                    write!(f, " · from offset {}", data.offset)?;
                }
                writeln!(f)
            }
        }
        Head(self, what, scope)
    }

    /// The line below content that was cut, ending in a line break; nothing when it was not.
    ///
    /// ```text
    /// [cut] showed 20,000 of 31,412 chars; continue with offset 20000
    /// ```
    #[must_use]
    pub fn tail(&self) -> impl fmt::Display + '_ {
        struct Tail<'a>(&'a ExtractData);
        impl fmt::Display for Tail<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let Some(next) = self.0.next_offset else {
                    return Ok(());
                };
                writeln!(
                    f,
                    "[cut] showed {} of {} chars; continue with offset {next}",
                    Thousands(next.saturating_sub(self.0.offset).into()),
                    Thousands(self.0.total_chars.into())
                )
            }
        }
        Tail(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_around_the_content_say_where_it_is() {
        let mut data = ExtractData {
            offset: 0,
            total_chars: 31_412,
            next_offset: Some(20_000),
        };
        assert_eq!(
            data.head(ExtractWhat::Text, "main [ref=e7]").to_string(),
            "[extract] text of main [ref=e7] · 31,412 chars\n"
        );
        assert_eq!(
            data.tail().to_string(),
            "[cut] showed 20,000 of 31,412 chars; continue with offset 20000\n"
        );
        data.offset = 20_000;
        data.next_offset = None;
        assert_eq!(
            data.head(ExtractWhat::Links, "the page").to_string(),
            "[extract] links of the page · 31,412 chars · from offset 20000\n"
        );
        assert_eq!(data.tail().to_string(), "");
        data.offset = 0;
        data.total_chars = 0;
        assert_eq!(
            data.head(ExtractWhat::Table, "main [ref=e7]").to_string(),
            "[extract] no table in main [ref=e7]\n"
        );
    }
}
