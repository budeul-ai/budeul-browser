//! `find`: elements anywhere on the page, by text and role.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::{Arguments, ToolName};
use crate::text::{Quoted, Thousands};
use crate::{ApiError, Ref, TabId};

/// The number of matches a call returns when it does not set `limit`.
pub const DEFAULT_FIND_LIMIT: u32 = 20;
/// The largest `limit` a call may ask for.
pub const MAX_FIND_LIMIT: u32 = 100;

/// At least one of `text` and `role`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindArgs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<TabId>,
    /// Search this element and its descendants only.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub scope: Option<Ref>,
    /// Matched against the accessible name and the visible text, ignoring case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// An ARIA role such as `button`, `link` or `textbox`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

impl Arguments for FindArgs {
    const TOOL: ToolName = ToolName::Find;
    type Data = FindData;

    fn check(&self) -> Result<(), ApiError> {
        let blank =
            |field: &Option<String>| field.as_deref().is_none_or(|text| text.trim().is_empty());
        if blank(&self.text) && blank(&self.role) {
            return Err(ApiError::invalid_argument(
                r#"find needs text, role or both, for example {"role":"button"}"#,
            ));
        }
        match self.limit {
            Some(limit) if !(1..=MAX_FIND_LIMIT).contains(&limit) => Err(
                ApiError::invalid_argument(format!("limit must be between 1 and {MAX_FIND_LIMIT}")),
            ),
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindData {
    pub matches: Vec<FindMatch>,
    /// How many elements matched, including those past `limit`.
    pub total: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindMatch {
    #[serde(rename = "ref")]
    pub target: Ref,
    /// When the ref belongs to the holder of a text or option, the holder's role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_role: Option<String>,
    pub role: String,
    pub name: String,
    /// The nearest heading or landmark, such as `heading "배송 정보"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    pub position: Position,
}

/// Where an element is relative to the viewport. `px` is the distance between the element and
/// the edge of the viewport it is beyond.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "where", rename_all = "snake_case")]
pub enum Position {
    Above {
        px: u32,
    },
    InView,
    Below {
        px: u32,
    },
    /// Scrolled out of sight inside a scroll area or a frame, or beside the viewport. A step on
    /// the element scrolls it into view.
    Clipped,
    /// The element has no box, for example inside a closed menu.
    Hidden,
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Position::Above { px } => write!(f, "{} px above", Thousands(px.into())),
            Position::InView => f.write_str("in view"),
            Position::Below { px } => write!(f, "{} px below", Thousands(px.into())),
            Position::Clipped => f.write_str("scrolled out of view"),
            Position::Hidden => f.write_str("not shown"),
        }
    }
}

impl FindArgs {
    /// What was asked for, as the result says it: `text "고래", role link`.
    fn asked(&self) -> impl fmt::Display + '_ {
        struct Asked<'a>(&'a FindArgs);
        impl fmt::Display for Asked<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fn filled(field: Option<&str>) -> Option<&str> {
                    field.map(str::trim).filter(|text| !text.is_empty())
                }
                let text = filled(self.0.text.as_deref());
                let role = filled(self.0.role.as_deref());
                if let Some(text) = text {
                    write!(f, "text {}", Quoted(text))?;
                }
                if let Some(role) = role {
                    let comma = if text.is_some() { ", " } else { "" };
                    write!(f, "{comma}role {role}")?;
                }
                if let Some(scope) = self.0.scope {
                    write!(f, " within {scope}")?;
                }
                Ok(())
            }
        }
        Asked(self)
    }
}

impl FindData {
    /// The first line of the result, ending in a line break: how many elements matched what,
    /// and what to do when the list is not all of them.
    ///
    /// ```text
    /// [find] 2 matches for text "전체 보기", role button
    /// [find] 20 of 4,012 matches for text "고래"; add a role or a longer text to narrow it
    /// [find] no match for text "고래", role link
    /// ```
    #[must_use]
    pub fn head<'a>(&'a self, args: &'a FindArgs) -> impl fmt::Display + 'a {
        struct Head<'a>(&'a FindData, &'a FindArgs);
        impl fmt::Display for Head<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let Head(data, args) = *self;
                let shown = u32::try_from(data.matches.len()).unwrap_or(u32::MAX);
                let total = Thousands(data.total.into());
                let asked = args.asked();
                match data.total {
                    0 => writeln!(f, "[find] no match for {asked}"),
                    1 => writeln!(f, "[find] 1 match for {asked}"),
                    _ if shown < data.total => writeln!(
                        f,
                        "[find] {} of {total} matches for {asked}; add a role or a longer text to narrow it",
                        Thousands(shown.into()),
                    ),
                    _ => writeln!(f, "[find] {total} matches for {asked}"),
                }
            }
        }
        Head(self, args)
    }
}

impl FindMatch {
    /// What follows a match's outline line: ` · under heading "배송 정보" · 1,240 px below`.
    #[must_use]
    pub fn place(&self) -> impl fmt::Display + '_ {
        struct Place<'a>(&'a FindMatch);
        impl fmt::Display for Place<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                if let Some(context) = &self.0.context {
                    let word = if context.starts_with("heading") {
                        "under"
                    } else {
                        "in"
                    };
                    write!(f, " · {word} {context}")?;
                }
                write!(f, " · {}", self.0.position)
            }
        }
        Place(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(context: Option<&str>, position: Position) -> FindMatch {
        FindMatch {
            target: Ref(31),
            ref_role: None,
            role: "button".to_owned(),
            name: "전체 보기".to_owned(),
            context: context.map(str::to_owned),
            position,
        }
    }

    #[test]
    fn the_first_line_says_how_many_matched_what() {
        let both = FindArgs {
            text: Some(" 전체 보기 ".to_owned()),
            role: Some("button".to_owned()),
            ..FindArgs::default()
        };
        let text_only = FindArgs {
            text: Some("고래".to_owned()),
            ..FindArgs::default()
        };
        let role_only = FindArgs {
            role: Some("link".to_owned()),
            ..FindArgs::default()
        };
        let mut data = FindData {
            matches: vec![found(None, Position::InView), found(None, Position::InView)],
            total: 2,
        };
        assert_eq!(
            data.head(&both).to_string(),
            "[find] 2 matches for text \"전체 보기\", role button\n"
        );
        data.total = 4_012;
        assert_eq!(
            data.head(&text_only).to_string(),
            "[find] 2 of 4,012 matches for text \"고래\"; add a role or a longer text to narrow it\n"
        );
        data.matches.truncate(1);
        data.total = 1;
        assert_eq!(
            data.head(&role_only).to_string(),
            "[find] 1 match for role link\n"
        );
        data.matches.clear();
        data.total = 0;
        assert_eq!(
            data.head(&role_only).to_string(),
            "[find] no match for role link\n"
        );
    }

    #[test]
    fn a_match_says_where_it_is() {
        let places = [
            (
                found(Some("heading \"공지사항\""), Position::InView),
                " · under heading \"공지사항\" · in view",
            ),
            (
                found(Some("navigation \"메뉴\""), Position::Above { px: 1_240 }),
                " · in navigation \"메뉴\" · 1,240 px above",
            ),
            (found(None, Position::Below { px: 12 }), " · 12 px below"),
            (found(None, Position::Clipped), " · scrolled out of view"),
            (found(None, Position::Hidden), " · not shown"),
        ];
        for (found, text) in places {
            assert_eq!(found.place().to_string(), text);
        }
    }

    #[test]
    fn a_position_is_tagged_by_where() {
        let json = serde_json::to_value(Position::Below { px: 7 }).unwrap();
        assert_eq!(json, serde_json::json!({"where": "below", "px": 7}));
        let json = serde_json::to_value(Position::Clipped).unwrap();
        assert_eq!(json, serde_json::json!({"where": "clipped"}));
    }
}
