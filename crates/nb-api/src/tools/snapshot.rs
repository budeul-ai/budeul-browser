//! `snapshot`: the page as an accessibility outline.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::{Arguments, ToolName, check_max_chars};
use crate::control::ControlState;
use crate::text::{Counted, PageText, Quoted, Thousands};
use crate::{ApiError, Ref, SnapshotId, TabId};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotArgs {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub visual: bool,
    /// Default: the active tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<TabId>,
    /// Read only this element and its descendants in the requested mode.
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Ref>,
    #[serde(default)]
    pub mode: SnapshotMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_chars: Option<u32>,
    /// Continues a cut result from the same capture instead of taking a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<SnapshotId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotMode {
    /// What intersects the viewport, with its ancestors, and a count of what is above and below.
    #[default]
    Viewport,
    Full,
    /// Only what a person can act on, each with its nearest heading or landmark.
    Interactive,
}

impl Arguments for SnapshotArgs {
    const TOOL: ToolName = ToolName::Snapshot;
    type Data = SnapshotData;

    fn check(&self) -> Result<(), ApiError> {
        check_max_chars(self.max_chars)?;
        if self.visual && (self.scope.is_some() || self.snapshot_id.is_some()) {
            return Err(ApiError::invalid_argument(
                "visual needs a fresh whole viewport",
            ));
        }
        if self.scope.is_some() && self.snapshot_id.is_some() {
            return Err(ApiError::invalid_argument(
                "snapshot_id already identifies the saved outline and its scope; omit ref to continue it",
            ));
        }
        if self.offset.is_some() && self.snapshot_id.is_none() {
            return Err(ApiError::invalid_argument(
                "offset continues a cut result and needs its snapshot_id",
            ));
        }
        Ok(())
    }
}

/// A snapshot without the outline itself, which is only in the text. The text is
/// [`SnapshotData::head`], the outline, then [`SnapshotData::tail`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotData {
    pub page: PageHeader,
    pub view: View,
    /// Root of a scoped outline, including on continuation pages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Ref>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above: Option<OutOfView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub below: Option<OutOfView>,
    /// What a viewport snapshot left out because it is left or right of the viewport, on a
    /// page that is wider than the window. `px` is not used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beside: Option<OutOfView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut: Option<Cut>,
    /// What the reader should know about this result, one sentence each: the page was still
    /// changing, the outline is incomplete.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// The tab the result is about, and what blocks it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageHeader {
    pub tab: TabId,
    /// How many tabs are open.
    pub tabs: u32,
    pub url: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialog: Option<OpenDialog>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub file_chooser: bool,
}

/// A JavaScript dialog waiting for an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenDialog {
    pub kind: DialogKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DialogKind {
    Alert,
    Confirm,
    Prompt,
    Beforeunload,
}

impl fmt::Display for DialogKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DialogKind::Alert => "alert",
            DialogKind::Confirm => "confirm",
            DialogKind::Prompt => "prompt",
            DialogKind::Beforeunload => "beforeunload",
        })
    }
}

/// Where the viewport is on the page, in CSS pixels from the top.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub top: u32,
    pub bottom: u32,
    pub page_height: u32,
    pub snapshot_id: SnapshotId,
    pub control: ControlState,
}

/// What a viewport snapshot left out on one side, counted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutOfView {
    pub px: u32,
    pub headings: u32,
    pub links: u32,
    pub buttons: u32,
    pub fields: u32,
    pub forms: u32,
}

/// A result cut at `max_chars`, and how to read on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cut {
    pub shown: u32,
    pub total: u32,
    pub next_offset: u32,
}

/// What a result says of a page that looks like a bot check or a block page, `whose` check it
/// is (`Cloudflare`): such a page is for a person. The outline, `find`, `extract` and an `act`
/// that shows no page say it in these words, so that a model learns one form.
#[must_use]
pub fn bot_check_note(whose: &str) -> String {
    format!(
        "this looks like a bot check or a block page ({whose}); it is for a person, not for \
         you: do not try to pass it, call request_help"
    )
}

impl SnapshotData {
    /// The lines above the outline: `[browser]`, `[dialog]`, `[file chooser]`, `[view]`,
    /// `[note]`, `[beside]` and `[above]`, each ending in a line break.
    #[must_use]
    pub fn head(&self) -> impl fmt::Display + '_ {
        Head(self)
    }

    /// The lines below the outline: `[below]` and `[cut]`, each ending in a line break.
    #[must_use]
    pub fn tail(&self) -> impl fmt::Display + '_ {
        Tail(self)
    }
}

struct Head<'a>(&'a SnapshotData);

impl fmt::Display for Head<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let SnapshotData {
            page,
            view,
            above,
            beside,
            notes,
            ..
        } = self.0;
        writeln!(
            f,
            "[browser] tab {} of {} · {} · {}",
            page.tab,
            page.tabs,
            PageText(&page.url),
            Quoted(&page.title)
        )?;
        if let Some(dialog) = &page.dialog {
            writeln!(
                f,
                "[dialog] {} {} is open; answer it with a dialog step",
                dialog.kind,
                Quoted(&dialog.message)
            )?;
        }
        if page.file_chooser {
            writeln!(f, "[file chooser] a file chooser is waiting")?;
        }
        writeln!(
            f,
            "[view] {}-{} of {} px · snapshot {} · control: {}",
            Thousands(view.top.into()),
            Thousands(view.bottom.into()),
            Thousands(view.page_height.into()),
            view.snapshot_id,
            view.control
        )?;
        if let Some(scope) = self.0.scope {
            writeln!(f, "[scope] {scope} and its descendants")?;
        }
        for note in notes {
            writeln!(f, "[note] {}", PageText(note))?;
        }
        if let Some(beside) = beside {
            writeln!(
                f,
                "[beside] {} left or right of the view; snapshot mode full lists them",
                Tally(beside)
            )?;
        }
        if let Some(above) = above {
            writeln!(f, "[above] {}", Left(above))?;
        }
        Ok(())
    }
}

struct Tail<'a>(&'a SnapshotData);

impl fmt::Display for Tail<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(below) = &self.0.below {
            writeln!(f, "[below] {}", Left(below))?;
        }
        if let Some(cut) = &self.0.cut {
            writeln!(
                f,
                "[cut] showed {} of {} chars; continue with snapshot_id {} offset {}",
                Thousands(cut.shown.into()),
                Thousands(cut.total.into()),
                self.0.view.snapshot_id,
                cut.next_offset
            )?;
        }
        Ok(())
    }
}

/// `8,620 px more: 14 headings, 212 links, 3 forms`, naming only what is there.
struct Left<'a>(&'a OutOfView);

impl fmt::Display for Left<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let left = self.0;
        write!(f, "{} px more", Thousands(left.px.into()))?;
        if left.counted() > 0 {
            write!(f, ": {}", Tally(left))?;
        }
        Ok(())
    }
}

/// `14 headings, 212 links, 3 forms`, naming only what is there.
struct Tally<'a>(&'a OutOfView);

impl fmt::Display for Tally<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let left = self.0;
        let counts = [
            (left.headings, "heading"),
            (left.links, "link"),
            (left.buttons, "button"),
            (left.fields, "field"),
            (left.forms, "form"),
        ];
        let mut first = true;
        for (count, noun) in counts.into_iter().filter(|&(count, _)| count > 0) {
            f.write_str(if first { "" } else { ", " })?;
            write!(f, "{}", Counted(count.into(), noun))?;
            first = false;
        }
        Ok(())
    }
}

impl OutOfView {
    /// How many things were counted, of all kinds.
    #[must_use]
    pub fn counted(&self) -> u32 {
        self.headings + self.links + self.buttons + self.fields + self.forms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> SnapshotData {
        SnapshotData {
            scope: None,
            page: PageHeader {
                tab: TabId(2),
                tabs: 3,
                url: "https://search.naver.com/search.naver?query=x".to_owned(),
                title: "한강 공원 : 네이버 검색".to_owned(),
                dialog: None,
                file_chooser: false,
            },
            view: View {
                top: 0,
                bottom: 800,
                page_height: 9_420,
                snapshot_id: SnapshotId(41),
                control: ControlState::Agent,
            },
            above: None,
            below: Some(OutOfView {
                px: 8_620,
                headings: 14,
                links: 212,
                forms: 3,
                ..OutOfView::default()
            }),
            beside: None,
            cut: Some(Cut {
                shown: 20_000,
                total: 31_412,
                next_offset: 20_000,
            }),
            notes: Vec::new(),
        }
    }

    #[test]
    fn writes_the_lines_around_the_outline() {
        let data = data();
        assert_eq!(
            data.head().to_string(),
            "[browser] tab t2 of 3 · https://search.naver.com/search.naver?query=x · \"한강 공원 : 네이버 검색\"\n\
             [view] 0-800 of 9,420 px · snapshot s41 · control: agent\n"
        );
        assert_eq!(
            data.tail().to_string(),
            "[below] 8,620 px more: 14 headings, 212 links, 3 forms\n\
             [cut] showed 20,000 of 31,412 chars; continue with snapshot_id s41 offset 20000\n"
        );
    }

    #[test]
    fn says_what_blocks_the_page() {
        let mut data = data();
        data.page.dialog = Some(OpenDialog {
            kind: DialogKind::Confirm,
            message: "Leave this page?".to_owned(),
        });
        data.page.file_chooser = true;
        data.above = Some(OutOfView {
            px: 1,
            buttons: 1,
            ..OutOfView::default()
        });
        data.notes = vec!["the page was still changing".to_owned()];
        let head = data.head().to_string();
        assert!(head.contains("\n[note] the page was still changing\n"));
        assert!(head.contains(
            "\n[dialog] confirm \"Leave this page?\" is open; answer it with a dialog step\n"
        ));
        assert!(head.contains("\n[file chooser] a file chooser is waiting\n"));
        assert!(head.ends_with("\n[above] 1 px more: 1 button\n"));
    }

    #[test]
    fn counts_what_is_left_or_right_of_the_view() {
        let mut data = data();
        assert!(!data.head().to_string().contains("[beside]"));
        data.beside = Some(OutOfView {
            links: 12,
            buttons: 1,
            ..OutOfView::default()
        });
        assert!(data.head().to_string().ends_with(
            "\n[beside] 12 links, 1 button left or right of the view; snapshot mode full lists them\n"
        ));
        let json = serde_json::to_value(&data).unwrap();
        assert_eq!(json["beside"]["links"], 12);
    }

    #[test]
    fn data_round_trips_and_leaves_out_what_is_absent() {
        let data = data();
        let json = serde_json::to_value(&data).unwrap();
        assert!(json.get("above").is_none());
        assert!(json.get("notes").is_none());
        assert!(json["page"].get("dialog").is_none());
        assert!(json["page"].get("file_chooser").is_none());
        assert_eq!(serde_json::from_value::<SnapshotData>(json).unwrap(), data);
    }
}
