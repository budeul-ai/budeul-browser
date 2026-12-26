//! The outline as text: one line per node.
//!
//! ```text
//! - role "name" [ref=e12] [level=2] checked disabled value="..." options=4 hint="..." [hidden: 3 above, 190 below]
//! ```
//!
//! Children are indented by two spaces. The name is left out when there is none, the ref when
//! the node cannot be acted on or scoped to. State words come in a fixed order: `checked` or
//! `mixed`, `selected`, `expanded` or `collapsed`, `pressed`, `disabled`, `readonly`,
//! `required`, `invalid`, `focused`, `clickable`, and `ad` for a list item that the page marks
//! as an advertisement. A secret field says `secret value=<hidden>` or `secret empty` and
//! never its value. Names, values and hints are cut at [`NAME_CHARS`] characters with `…`; a
//! `"` or `\` inside them is escaped with `\`.
//!
//! A name that the page draws in parts has ` · ` between the parts
//! (`button "노들섬 · 복합문화공간"`); `find` and `until` take the name with or without the marks.
//! A select says how many options it has (`options=30`) and not which: `extract` with
//! `what: form` lists them, and so does the outline of an open list. The frame of a bot check
//! says `[bot check: for a person]` and nothing in it has a ref. A control that neither has a
//! box nor holds anything that has one says `[not shown]`: nobody can point at it.

use std::fmt::Write;
use std::ops::Range;

use nb_api::Ref;
use nb_api::tools::{OutOfView, SnapshotMode};

use crate::layout::{NO_NODE, Rect};
use crate::roles::Kind;
use crate::tree::{Node, Place, Tree, flag};

mod feedback;

/// Names, values and hints are cut at this many characters.
pub(crate) const NAME_CHARS: usize = 200;
/// A row or a list item that gives context in `interactive` mode says this much of its text.
const SUMMARY_CHARS: usize = 80;
/// What the line of a control says that the page does not draw ([`flag::UNDRAWN`]), in the
/// words `find` has for it. Such a control is no line of the `viewport` mode.
pub(crate) const NOT_SHOWN: &str = " [not shown]";

const STATES: [(u32, &str); 13] = [
    (flag::CHECKED, "checked"),
    (flag::MIXED, "mixed"),
    (flag::SELECTED, "selected"),
    (flag::EXPANDED, "expanded"),
    (flag::COLLAPSED, "collapsed"),
    (flag::PRESSED, "pressed"),
    (flag::DISABLED, "disabled"),
    (flag::READONLY, "readonly"),
    (flag::REQUIRED, "required"),
    (flag::INVALID, "invalid"),
    (flag::FOCUSED, "focused"),
    (flag::CLICKABLE, "clickable"),
    (flag::AD, "ad"),
];

/// The outline of a tree and what a viewport outline left out.
#[derive(Debug, Default)]
pub(crate) struct Outline {
    pub text: String,
    pub more_button_labels: bool,
    pub above: Option<OutOfView>,
    pub below: Option<OutOfView>,
    /// What is left or right of the viewport, counted; `px` is not used.
    pub beside: Option<OutOfView>,
}

/// Where the viewport is on the page.
#[derive(Debug, Clone, Copy)]
pub(crate) struct View {
    /// In page coordinates.
    pub rect: Rect,
    pub page_height: f32,
}

impl View {
    pub fn top(&self) -> u32 {
        pixels(self.rect.y0)
    }

    pub fn bottom(&self) -> u32 {
        pixels(self.rect.y1)
    }

    pub fn page_height(&self) -> u32 {
        pixels(self.page_height.max(self.rect.y1))
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a pixel count, made non-negative and finite first"
)]
fn pixels(value: f32) -> u32 {
    if value.is_finite() {
        value.max(0.0).round() as u32
    } else {
        0
    }
}

/// Writes the outline of `tree`. `issue` gives the ref of a node that takes one.
pub(crate) fn outline(
    tree: &Tree,
    mode: SnapshotMode,
    root: Option<usize>,
    view: &View,
    issue: &mut dyn FnMut(usize, &Node) -> Ref,
) -> Outline {
    let range = root.map_or(0..tree.nodes.len(), |i| i..tree.nodes[i].end as usize);
    match mode {
        SnapshotMode::Full => Outline {
            text: write_lines(tree, range, None, issue),
            more_button_labels: false,
            above: None,
            below: None,
            beside: None,
        },
        SnapshotMode::Viewport => {
            let nodes = &tree.nodes[range.clone()];
            let mut shown = vec![false; nodes.len()];
            let mut more_button_labels = false;
            for (index, node) in nodes.iter().enumerate().rev() {
                if node.place == Place::InView {
                    shown[index] = true;
                } else if !shown[index] && node.has(flag::BUTTON_LABEL) {
                    more_button_labels = true;
                }
                if shown[index] && node.parent != NO_NODE && node.parent as usize >= range.start {
                    shown[node.parent as usize - range.start] = true;
                }
            }
            let mut above = OutOfView {
                px: view.top(),
                ..OutOfView::default()
            };
            let mut below = OutOfView {
                px: view.page_height().saturating_sub(view.bottom()),
                ..OutOfView::default()
            };
            let mut beside = OutOfView::default();
            if root.is_some() {
                above.px = 0;
                below.px = 0;
            }
            for node in nodes {
                let side = match node.place {
                    // What ends before the page begins, as a skip link does until it has the
                    // focus, is above the view and no scrolling shows it.
                    Place::Above if node.rect.y1 <= 0.0 => continue,
                    Place::Above => {
                        if root.is_some() {
                            above.px = above.px.max(pixels(view.rect.y0 - node.rect.y0));
                        }
                        &mut above
                    }
                    Place::Below => {
                        if root.is_some() {
                            below.px = below.px.max(pixels(node.rect.y1 - view.rect.y1));
                        }
                        &mut below
                    }
                    Place::Aside => &mut beside,
                    _ => continue,
                };
                let kind = node.kind;
                side.headings += u32::from(kind.is(Kind::HEADING));
                side.links += u32::from(kind.is(Kind::LINK));
                side.buttons += u32::from(kind.is(Kind::BUTTON));
                side.fields += u32::from(kind.is(Kind::FIELD));
                side.forms += u32::from(kind.is(Kind::FORM));
            }
            let left_out = |side: OutOfView| (side.px > 0 || side.counted() > 0).then_some(side);
            Outline {
                text: write_lines(tree, range, Some(&shown), issue),
                more_button_labels,
                above: left_out(above),
                below: left_out(below),
                beside: left_out(beside),
            }
        }
        SnapshotMode::Interactive => Outline {
            text: write_picked(tree, range, Pick::Interactive, issue),
            more_button_labels: false,
            above: None,
            below: None,
            beside: None,
        },
    }
}

/// Every node, or those `shown` marks, each under its parent.
fn write_lines(
    tree: &Tree,
    range: Range<usize>,
    shown: Option<&[bool]>,
    issue: &mut dyn FnMut(usize, &Node) -> Ref,
) -> String {
    let nodes = &tree.nodes[range.clone()];
    let mut out = String::with_capacity(nodes.len().min(4_096) * 48);
    let depth = nodes.first().map_or(0, |node| node.depth);
    // The list of a select that is closed is not written: the select's line says how many
    // options there are, and `extract` lists them.
    let mut closed_until = 0;
    for (offset, node) in nodes.iter().enumerate() {
        let index = range.start + offset;
        if index < closed_until || shown.is_some_and(|shown| !shown[offset]) {
            continue;
        }
        if node.options > 0 && !node.has(flag::EXPANDED) {
            closed_until = node.end as usize;
        }
        let reference = node.has(flag::REFABLE).then(|| issue(index, node));
        // Without the viewport filter, what is scrolled out of sight is listed itself.
        let hidden = if shown.is_some() { node.hidden } else { [0; 3] };
        write_line(
            &mut out,
            node,
            usize::from(node.depth.saturating_sub(depth)),
            reference,
            node.said(),
            hidden,
        );
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pick {
    Interactive,
    Form,
}

impl Pick {
    fn wants(self, node: &Node) -> bool {
        match self {
            // An unnamed image without a hint offers nothing to choose by.
            Self::Interactive => {
                node.has(flag::CONTROL)
                    && !(node.role == "img" && node.name.is_empty() && node.hint.is_none())
            }
            Self::Form => node.kind.is(Kind::FIELD) && node.has(flag::REFABLE),
        }
    }
}

/// A small table can have a control only on a secondary row (e.g. a help
/// button). Keep its visible label/value pairs together or omit the group.
/// This never adds a ref or selects a table that had no controls.
fn include_pairs(nodes: &[Node], marked: &mut [bool], remaining: &mut usize) {
    const LIMIT: usize = 4;
    if *remaining == 0 || nodes.len() > 128 {
        return;
    }
    let mut indices = [0; LIMIT];
    let mut pairs = 0;
    let mut rows = 0;
    let mut has_control = false;
    for (i, node) in nodes.iter().enumerate().skip(1) {
        if node.has(flag::SECRET) || matches!(&*node.role, "table" | "grid" | "treegrid" | "iframe")
        {
            return;
        }
        if node.role == "row" {
            rows += 1;
            if rows > 8 {
                return;
            }
        }
        if node.place != Place::InView {
            continue;
        }
        has_control |= marked[i] && node.has(flag::CONTROL);
        if !marked[i]
            && node.has(flag::CELL_PAIR)
            && !node.has(flag::REFABLE | flag::CONTROL)
            && node.said().chars().count() <= SUMMARY_CHARS
        {
            if pairs == LIMIT.min(*remaining) {
                return;
            }
            indices[pairs] = i;
            pairs += 1;
        }
    }
    if has_control {
        for &index in &indices[..pairs] {
            marked[index] = true;
        }
        *remaining -= pairs;
    }
}

/// The selected nodes under their landmarks, groups, rows and headings.
/// Only the form extraction includes the options of a select.
pub(crate) fn write_picked(
    tree: &Tree,
    range: Range<usize>,
    pick: Pick,
    issue: &mut dyn FnMut(usize, &Node) -> Ref,
) -> String {
    let start = range.start;
    let nodes = &tree.nodes[range];
    if pick == Pick::Form && !nodes.iter().any(|node| pick.wants(node)) {
        return String::new();
    }
    // A node's parent within the range: parents come before their children.
    let parent_of = |node: &Node| {
        (node.parent as usize)
            .checked_sub(start)
            .filter(|_| node.parent != NO_NODE)
    };
    let mut marked = vec![false; nodes.len()];
    let mut tables = Vec::new();
    let mut heading: Option<usize> = None;
    let mut focus = None;
    let mut contains_secret = false;
    for (index, node) in nodes.iter().enumerate() {
        contains_secret |= node.has(flag::SECRET);
        if pick == Pick::Interactive && node.role == "table" {
            tables.push(index);
        }
        if node.kind.is(Kind::HEADING) {
            heading = Some(index);
        }
        if !pick.wants(node) {
            continue;
        }
        if node.has(flag::FOCUSED) && node.kind.is(Kind::BUTTON) && node.place == Place::InView {
            focus = Some(index);
        }
        marked[index] = true;
        let mut at = parent_of(node);
        while let Some(index) = at {
            let ancestor = &nodes[index];
            if ancestor.kind.is(Kind::CONTEXT) || ancestor.kind.is(Kind::HEADING) {
                marked[index] = true;
            }
            at = parent_of(ancestor);
        }
        if let Some(heading) = heading.take() {
            marked[heading] = true;
        }
    }
    if pick == Pick::Interactive && !contains_secret {
        if let Some(index) = focus {
            feedback::following(nodes, start, index, &mut marked);
        } else if nodes.len() <= 32 && !marked.contains(&true) {
            feedback::read_only(nodes, start, &mut marked);
        }
    }
    // Ancestor row summaries must see all marked descendants, including
    // those in a nested table that comes later in the outline.
    let mut remaining_pairs = 6;
    for index in tables {
        if marked[index] {
            let end = (nodes[index].end as usize)
                .saturating_sub(start)
                .min(nodes.len());
            include_pairs(
                &nodes[index..end],
                &mut marked[index..end],
                &mut remaining_pairs,
            );
        }
        if remaining_pairs == 0 {
            break;
        }
    }
    let mut depths = vec![0usize; nodes.len()];
    let mut out = String::new();
    for (index, node) in nodes.iter().enumerate() {
        if !marked[index] {
            continue;
        }
        let mut at = parent_of(node);
        let mut depth = 0;
        while let Some(ancestor) = at {
            if marked[ancestor] {
                depth = depths[ancestor] + 1;
                break;
            }
            at = parent_of(&nodes[ancestor]);
        }
        depths[index] = depth;
        let reference = node.has(flag::REFABLE).then(|| issue(start + index, node));
        // A row or an item without a name says what it holds besides the lines below it, so
        // that "삭제" has a subject. So does a box that takes clicks: what it holds is what
        // tells it from the next one.
        let summary;
        let holds = matches!(&*node.role, "row" | "listitem") || node.has(flag::CLICKABLE);
        let name = if node.name.is_empty() && holds {
            summary = summary_of(nodes, start, index, &marked);
            &summary
        } else {
            node.said()
        };
        write_line(&mut out, node, depth, reference, name, [0; 3]);
        if pick == Pick::Form && node.options > 0 {
            let end = (node.end as usize).saturating_sub(start).min(nodes.len());
            for option in &nodes[index + 1..end] {
                let below = usize::from(option.depth.saturating_sub(node.depth));
                write_line(&mut out, option, depth + below, None, option.said(), [0; 3]);
            }
        }
    }
    out
}

/// The text of the row or item at `index` that none of the `marked` lines under it says: what
/// a person reads there besides its controls, cut at [`SUMMARY_CHARS`]. `nodes` is the part of
/// the tree that begins at its node `start`.
fn summary_of(nodes: &[Node], start: usize, index: usize, marked: &[bool]) -> String {
    let mut out = String::new();
    let end_of = |node: &Node| (node.end as usize).saturating_sub(start).min(nodes.len());
    let end = end_of(&nodes[index]);
    let mut at = index + 1;
    while at < end {
        let node = &nodes[at];
        if marked[at] {
            // A line of its own says it. A group with a line holds more than its line says;
            // an item inside the item says the rest itself.
            let holds_more =
                node.kind.is(Kind::CONTEXT) && !matches!(&*node.role, "row" | "listitem");
            at = if holds_more {
                at + 1
            } else {
                end_of(node).max(at + 1)
            };
            continue;
        }
        if !node.name.is_empty() && !node.kind.is(Kind::LANDMARK | Kind::SCOPE) {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&node.name);
            if out.len() > SUMMARY_CHARS * 4 {
                break;
            }
        }
        at += 1;
    }
    crate::tree::cut(&out, SUMMARY_CHARS)
}

pub(crate) fn write_line(
    out: &mut String,
    node: &Node,
    depth: usize,
    reference: Option<Ref>,
    name: &str,
    hidden: [u16; 3],
) {
    for _ in 0..depth {
        out.push_str("  ");
    }
    out.push_str("- ");
    out.push_str(&node.role);
    if !name.is_empty() {
        out.push(' ');
        push_quoted(out, name, NAME_CHARS);
    }
    // Writing to a String cannot fail.
    if let Some(reference) = reference {
        let _ = write!(out, " [ref={reference}]");
    }
    if node.level > 0 {
        let _ = write!(out, " [level={}]", node.level);
    }
    for (bit, word) in STATES {
        if node.has(bit) {
            out.push(' ');
            out.push_str(word);
        }
    }
    if node.has(flag::SECRET) {
        out.push_str(if node.has(flag::FILLED) {
            " secret value=<hidden>"
        } else {
            " secret empty"
        });
    } else if let Some(value) = &node.value {
        out.push_str(" value=");
        push_quoted(out, value, NAME_CHARS);
    }
    if node.options > 0 {
        let _ = write!(out, " options={}", node.options);
    }
    if let Some(hint) = &node.hint {
        out.push_str(" hint=");
        push_quoted(out, hint, NAME_CHARS);
    }
    // A frame whose content is not below its line says why.
    if node.has(flag::LOADING) {
        out.push_str(" [still loading]");
    }
    if node.has(flag::REFUSED) {
        out.push_str(" [not shown: this browser does not open its address]");
    }
    if node.has(flag::CHALLENGE) {
        out.push_str(" [bot check: for a person]");
    }
    if node.has(flag::UNDRAWN) {
        out.push_str(NOT_SHOWN);
    }
    if hidden != [0; 3] {
        out.push_str(" [hidden: ");
        let mut first = true;
        for (count, side) in hidden.into_iter().zip(["above", "below", "beside"]) {
            if count > 0 {
                if !first {
                    out.push_str(", ");
                }
                let _ = write!(out, "{count} {side}");
                first = false;
            }
        }
        out.push(']');
    }
    out.push('\n');
}

/// `text` in double quotes, cut at `max` characters with `…`, with `"` and `\` escaped and
/// everything else by the rule for page text: the same form as `nb_api::Quoted`.
pub(crate) fn push_quoted(out: &mut String, text: &str, max: usize) {
    out.push('"');
    for (count, c) in text.chars().enumerate() {
        if count == max {
            out.push('…');
            break;
        }
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => push_page_char(out, c),
        }
    }
    out.push('"');
}

/// One character a page chose, by the one rule for page text ([`nb_api::page_char`]): it
/// cannot break the line, drive a terminal or reorder what is around it.
pub(crate) fn push_page_char(out: &mut String, c: char) {
    // Writing to a String cannot fail.
    let _ = nb_api::write_page_char(out, c);
}

/// A line of page text that stands at the start of a line of a result, with its line break.
/// A `[` that would begin the line gets a backslash before it: only the tool's own lines
/// begin with `[`.
pub(crate) fn push_page_line(out: &mut String, line: &str) {
    if line.starts_with('[') {
        out.push('\\');
    }
    line.chars().for_each(|c| push_page_char(out, c));
    out.push('\n');
}

/// A part of a rendered outline, cut at a line end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Slice {
    /// Byte range of the part.
    pub start: usize,
    pub end: usize,
    /// Character position of the part's start, and how many characters it holds.
    pub offset: u32,
    pub shown: u32,
    /// Characters in the whole text.
    pub total: u32,
}

impl Slice {
    /// Where to continue, when the part does not reach the end of the text.
    pub fn next_offset(&self) -> Option<u32> {
        let next = self.offset + self.shown;
        (next < self.total).then_some(next)
    }
}

/// The lines of `text` from the line that holds character `offset`, as many whole lines as fit
/// in `max_chars`; at least one line.
pub(crate) fn slice(text: &str, offset: u32, max_chars: u32) -> Slice {
    let mut slice = Slice {
        start: text.len(),
        end: text.len(),
        offset: 0,
        shown: 0,
        total: 0,
    };
    let mut started = false;
    let mut full = false;
    let mut bytes = 0;
    for line in text.split_inclusive('\n') {
        let chars = u32::try_from(line.chars().count()).unwrap_or(u32::MAX);
        let line_start = slice.total;
        slice.total = slice.total.saturating_add(chars);
        if !started && slice.total > offset {
            started = true;
            slice.start = bytes;
            slice.end = bytes;
            slice.offset = line_start;
        }
        if started && !full {
            if slice.shown > 0 && slice.shown + chars > max_chars {
                full = true;
            } else {
                slice.shown += chars;
                slice.end = bytes + line.len();
            }
        }
        bytes += line.len();
    }
    if !started {
        slice.offset = slice.total;
    }
    slice
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_like_the_api_does() {
        for text in ["plain", "a \"b\" c", "back\\slash", "한강 공원", ""] {
            let mut out = String::new();
            push_quoted(&mut out, text, NAME_CHARS);
            assert_eq!(out, nb_api::Quoted(text).to_string());
        }
        let mut out = String::new();
        push_quoted(&mut out, "abcdef", 3);
        assert_eq!(out, "\"abc…\"");
    }

    #[test]
    fn slices_whole_lines_and_says_where_to_go_on() {
        let text = "- a\n- 한강\n- c\n";
        let all = slice(text, 0, 1_000);
        assert_eq!(
            (all.start, all.end, all.shown, all.total),
            (0, text.len(), 13, 13)
        );
        assert_eq!(all.next_offset(), None);

        let first = slice(text, 0, 5);
        assert_eq!(&text[first.start..first.end], "- a\n");
        assert_eq!((first.shown, first.next_offset()), (4, Some(4)));

        let rest = slice(text, 4, 9);
        assert_eq!(&text[rest.start..rest.end], "- 한강\n- c\n");
        assert_eq!((rest.offset, rest.shown, rest.next_offset()), (4, 9, None));

        // An offset inside a line starts at that line; one line is always shown.
        let inside = slice(text, 6, 1);
        assert_eq!(&text[inside.start..inside.end], "- 한강\n");
        assert_eq!((inside.offset, inside.next_offset()), (4, Some(9)));

        let past = slice(text, 99, 10);
        assert_eq!(
            (past.start, past.end, past.shown, past.offset),
            (text.len(), text.len(), 0, 13)
        );
    }
}
