//! `find`: elements anywhere on the page, by text and role.
//!
//! The answer comes from the tab's outline, the same capture the snapshots use, so it covers
//! every frame and asks the browser for nothing when the page did not change.
//!
//! ```text
//! [find] 2 matches for text "전체 보기", role button
//! - button "전체 보기" [ref=e31] · under heading "공지사항" · in view
//! - button "전체 보기" [ref=e44] · under heading "이벤트" · 1,240 px below
//! ```
//!
//! A line is the element's outline line, as a snapshot writes it, followed by where it is: the
//! nearest heading or landmark, and its place relative to the viewport. Elements whose name is
//! the text and nothing more come first; within that, page order. A name longer than a line
//! shows the part around the match.
//!
//! A run of text has no ref of its own, nor has an option of a select that is closed. Its line
//! says which element it is in, with that element's ref:
//!
//! ```text
//! - text "전화번호 02-749-4500" · in main [ref=e105] · in view
//! - option "일본 JPY" · in combobox "통화" [ref=e51] · not shown
//! ```
//!
//! A heading is where a match is only when it is drawn over or beside the part of the page
//! that holds the match: the title of a menu in one column says nothing of the results in the
//! next. A match in a list without a heading says which item it is in (`in item 3 of 24`).
//!
//! What is inside a bot check is no match: it is for a person. A result on a page that shows
//! one says so in a `[note]` line, as a snapshot does.

use std::collections::HashMap;
use std::fmt::Write;

use nb_api::tools::{DEFAULT_FIND_LIMIT, FindArgs, FindData, FindMatch, Position};
use nb_api::{ApiError, ErrorCode, Ref, TabId, ToolName};

use crate::act::dialog_open;
use crate::capture::Capture;
use crate::layout::{NO_NODE, Rect};
use crate::render::{NAME_CHARS, NOT_SHOWN, push_quoted, write_line};
use crate::roles::Kind;
use crate::snapshot::{Captured, binding, bot_check_note, bound_name, still_loading, tab_gone};
use crate::tree::{Needle, Node, Place, Tree, flag};
use tokio::time::Instant;

use crate::{Cancel, Inner};

/// How much of a long name is shown before the part that matched.
const LEAD_CHARS: usize = 60;
/// How much of its name the element that holds a match says.
const HOLDER_CHARS: usize = 40;

/// What a call looks for.
pub(crate) struct Query {
    text: Option<Needle>,
    role: Option<String>,
}

impl Query {
    pub fn new(args: &FindArgs) -> Self {
        let filled = |field: &Option<String>| {
            field
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        Self {
            text: filled(&args.text)
                .map(|text| Needle::new(&text))
                .filter(|needle| !needle.is_empty()),
            role: filled(&args.role).map(|role| outline_name(&role.to_lowercase()).to_owned()),
        }
    }

    /// Whether the node is of the role asked for.
    fn role_fits(&self, node: &Node) -> bool {
        self.role.as_deref().is_none_or(|role| node.role == role)
    }

    /// Whether the node says the text asked for, and where.
    fn text_fits(&self, node: &Node) -> Option<Said> {
        let Some(needle) = &self.text else {
            return Some(Said::Elsewhere);
        };
        if let Some(at) = needle.found_in(&node.name) {
            return Some(Said::InName(at));
        }
        let value = node.value.as_deref().filter(|_| !node.has(flag::SECRET));
        [value, node.hint.as_deref()]
            .into_iter()
            .flatten()
            .any(|text| needle.is_in(text))
            .then_some(Said::Elsewhere)
    }
}

/// Where a node says the text that was asked for.
#[derive(Debug, Clone, Copy)]
enum Said {
    /// In its name, from this character on.
    InName(usize),
    /// In its value or hint, or no text was asked for.
    Elsewhere,
}

/// The outline's name for a role a model may write another way.
fn outline_name(role: &str) -> &str {
    match role {
        "image" => "img",
        "textfield" | "input" | "edit" => "textbox",
        "select" | "dropdown" => "combobox",
        "anchor" | "a" => "link",
        other => other,
    }
}

/// One match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hit {
    /// The node that matched.
    pub node: u32,
    /// The node the ref names: the same, or the element that holds a run of text, or the
    /// select that holds an option.
    pub target: u32,
    pub context: Context,
    /// Where in the node's name the text is, in characters.
    pub at: Option<usize>,
}

/// What says where a match is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Context {
    Nothing,
    /// A heading, a named region, or the nearest landmark, frame or dialog without a name.
    Node(u32),
    /// An item of a list that no heading and no named region says more of: which of how
    /// many, and the landmark without a name around the list, or [`NO_NODE`].
    Item {
        nth: u32,
        of: u32,
        within: u32,
    },
}

pub(crate) struct Found {
    /// The first matches, at most as many as the call's limit.
    pub hits: Vec<Hit>,
    pub total: u32,
    /// With a role that nothing of the text has: how many elements of other roles say the text.
    pub of_other_roles: u32,
}

/// Only visit the contiguous subtree selected by the caller. Heading slots
/// and context walks are local to it, while hits retain absolute tree indices.
pub(crate) fn search(tree: &Tree, root: Option<usize>, query: &Query, limit: usize) -> Found {
    let start = root.unwrap_or(0);
    let end = root.map_or(tree.nodes.len(), |i| tree.nodes[i].end as usize);
    let count = end - start;
    // The last heading seen among the children of each node; the last slot is the top level.
    let mut headings = vec![NO_NODE; count + 1];
    let mut lists = ListPositions::default();
    let mut exact: Vec<Hit> = Vec::new();
    let mut others: Vec<Hit> = Vec::new();
    let mut total = 0u32;
    let mut of_other_roles = 0u32;
    // Where the bot check that is being passed over ends: nothing in one gets a ref, so
    // nothing in one is a match.
    let mut check_until = if tree.page_check.is_some() {
        usize::MAX
    } else {
        0
    };
    for (offset, node) in tree.nodes[start..end].iter().enumerate() {
        let index = start + offset;
        let own = u32::try_from(index).unwrap_or(NO_NODE);
        if node.has(flag::CHALLENGE) {
            check_until = check_until.max(node.end as usize);
        }
        let select = select_of(tree, node);
        if index < check_until || !(listable(node) || select != NO_NODE) {
            // Not something a ref can name.
        } else if !query.role_fits(node) {
            // Counted only for the hint a result without matches gives.
            if total == 0 && query.text.is_some() && query.text_fits(node).is_some() {
                of_other_roles += 1;
            }
        } else if let Some(said) = query.text_fits(node) {
            total += 1;
            let is_exact = query
                .text
                .as_ref()
                .is_some_and(|needle| needle.is(&node.name));
            if exact.len() < limit && (is_exact || exact.len() + others.len() < limit) {
                let list = if is_exact { &mut exact } else { &mut others };
                list.push(Hit {
                    node: own,
                    target: if select != NO_NODE {
                        select
                    } else if node.has(flag::TEXT) {
                        node.parent
                    } else {
                        own
                    },
                    context: context_of(tree, &headings, index, root, &mut lists),
                    at: match said {
                        Said::InName(at) => Some(at),
                        Said::Elsewhere => None,
                    },
                });
            }
        }
        if node.kind.is(Kind::HEADING) && !node.name.is_empty() {
            let slot = if node.parent == NO_NODE || root == Some(index) {
                count
            } else {
                node.parent as usize - start
            };
            headings[slot] = own;
        }
    }
    exact.extend(others);
    exact.truncate(limit);
    Found {
        hits: exact,
        total,
        of_other_roles: if total == 0 { of_other_roles } else { 0 },
    }
}

/// Whether `find` lists the node: anything a ref can name. A run of text at the top with no
/// element cannot be.
fn listable(node: &Node) -> bool {
    if node.has(flag::TEXT) {
        return node.parent != NO_NODE;
    }
    node.backend != 0 && (node.has(flag::REFABLE) || !node.kind.is(Kind::INTERACTIVE))
}

/// The select an option belongs to, or [`NO_NODE`] for anything else. `select` picks such an
/// option, so it has no ref; the outline of a closed select does not list it, and `find` is
/// how a reader learns which select has it.
fn select_of(tree: &Tree, node: &Node) -> u32 {
    if node.role != "option" || node.has(flag::REFABLE) {
        return NO_NODE;
    }
    let mut at = node.parent;
    while let Some(holder) = tree.nodes.get(at as usize) {
        if holder.options > 0 {
            return at;
        }
        // Chromium can place additional wrappers between a select and its groups.
        at = holder.parent;
    }
    NO_NODE
}

/// Where a node is: going up from it, the last heading before it among the children of each
/// ancestor, or the ancestor itself when it is a heading or a named region. Without any, the
/// item of the nearest list it is in, and the nearest landmark, frame or dialog that has no
/// name.
fn context_of(
    tree: &Tree,
    headings: &[u32],
    index: usize,
    root: Option<usize>,
    lists: &mut ListPositions,
) -> Context {
    let top = headings.len() - 1;
    let is_heading = tree.nodes[index].kind.is(Kind::HEADING);
    let mut nameless = NO_NODE;
    let mut item = None;
    let mut at = index;
    while Some(at) != root {
        let parent = tree.nodes[at].parent;
        let slot = if parent == NO_NODE {
            top
        } else {
            parent as usize - root.unwrap_or(0)
        };
        // A heading is not under the heading before it.
        let heading = headings[slot];
        if heading != NO_NODE && !(at == index && is_heading) && heads(tree, heading, at, index) {
            return Context::Node(heading);
        }
        let Some(holder) = tree.nodes.get(parent as usize) else {
            break;
        };
        let kind = holder.kind;
        if kind.is(Kind::HEADING | Kind::LANDMARK | Kind::SCOPE) {
            if !holder.name.is_empty() {
                return Context::Node(parent);
            }
            let says_where = kind.is(Kind::LANDMARK)
                || matches!(&*holder.role, "iframe" | "dialog" | "alertdialog");
            if nameless == NO_NODE && says_where {
                nameless = parent;
            }
        }
        if item.is_none()
            && nameless == NO_NODE
            && holder.role == "list"
            && tree.nodes[parent as usize + 1].end < holder.end
        {
            item = Some((parent as usize, at));
        }
        at = parent as usize;
    }
    match item.and_then(|(list, child)| lists.position(tree, list, child)) {
        Some((nth, of)) => Context::Item {
            nth,
            of,
            within: nameless,
        },
        None if nameless != NO_NODE => Context::Node(nameless),
        None => Context::Nothing,
    }
}

/// Whether a heading is drawn where it can head the part of the page at `part`, which holds
/// the match at `index`: over it or beside it. A heading that stands in another column, as
/// the title of a menu does next to a list of results, heads something else. A match that
/// stands next to the heading itself is under it wherever it is drawn.
fn heads(tree: &Tree, heading: u32, part: usize, index: usize) -> bool {
    let head = tree.nodes[heading as usize].rect;
    let part_box = tree.nodes[part].rect;
    let boxed = |rect: Rect| rect.is_some() && rect.has_area();
    if part == index || !boxed(head) || !boxed(part_box) {
        return true;
    }
    let over = head.x0 < part_box.x1 && part_box.x0 < head.x1;
    let beside = head.y0 < part_box.y1 && part_box.y0 < head.y1;
    over || beside
}

/// Only lists needed for a displayed hit are indexed, once per query.
#[derive(Default)]
struct ListPositions(HashMap<usize, Vec<usize>>);

impl ListPositions {
    fn position(&mut self, tree: &Tree, list: usize, item: usize) -> Option<(u32, u32)> {
        let children = self.0.entry(list).or_insert_with(|| {
            let mut children = Vec::new();
            let end = (tree.nodes[list].end as usize).min(tree.nodes.len());
            let mut child = list + 1;
            while child < end {
                children.push(child);
                child = (tree.nodes[child].end as usize).max(child + 1);
            }
            children
        });
        let index = children.binary_search(&item).ok()?;
        Some((
            u32::try_from(index + 1).ok()?,
            u32::try_from(children.len()).ok()?,
        ))
    }
}

/// Where a node is relative to the viewport `view`, in page coordinates.
pub(crate) fn position(tree: &Tree, index: usize, view: Rect) -> Position {
    let Some(boxed) = tree.boxed(index) else {
        return Position::Hidden;
    };
    let rect = boxed.rect;
    match boxed.place {
        Place::InView => Position::InView,
        Place::Above => Position::Above {
            px: pixels(view.y0 - rect.y1),
        },
        Place::Below => Position::Below {
            px: pixels(rect.y0 - view.y1),
        },
        Place::Aside | Place::Clipped => Position::Clipped,
        Place::Unknown => Position::Hidden,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a distance in pixels, made non-negative and finite first"
)]
fn pixels(distance: f32) -> u32 {
    if distance.is_finite() {
        distance.max(0.0).round() as u32
    } else {
        0
    }
}

/// `heading "배송 정보"`, `main`: a node as a result says where a match is, with at most
/// `max` characters of its name.
fn described(node: &Node, max: usize) -> String {
    let mut out = String::from(&*node.role);
    if !node.name.is_empty() {
        out.push(' ');
        push_quoted(&mut out, &node.name, max);
    }
    out
}

/// A context as a result says it: `heading "배송 정보"`, `main`, `item 3 of 24`,
/// `main, item 3 of 24`.
fn context_text(tree: &Tree, context: Context) -> Option<String> {
    match context {
        Context::Nothing => None,
        Context::Node(node) => tree
            .nodes
            .get(node as usize)
            .map(|node| described(node, NAME_CHARS)),
        Context::Item { nth, of, within } => {
            let item = format!("item {nth} of {of}");
            Some(match tree.nodes.get(within as usize) {
                Some(within) => format!("{}, {item}", described(within, NAME_CHARS)),
                None => item,
            })
        }
    }
}

/// The part of a long name around the match, so that the line shows why it matched.
fn excerpt(name: &str, at: usize, needle_chars: usize) -> Option<String> {
    if at + needle_chars <= NAME_CHARS {
        return None;
    }
    let from = at.saturating_sub(LEAD_CHARS);
    let mut out = String::from("…");
    out.extend(name.chars().skip(from).take(NAME_CHARS - 1));
    Some(out)
}

/// One definition of a named control for actions and read-only waits.
/// Count disabled and undrawn duplicates too, just as the next action will.
pub(crate) struct ControlQuery {
    pub role: String,
    pub name: String,
}

impl ControlQuery {
    pub fn new(role: &str, name: &str) -> Self {
        Self {
            role: outline_name(&role.trim().to_ascii_lowercase()).to_owned(),
            name: name.split_whitespace().collect::<Vec<_>>().join(" "),
        }
    }

    fn matches<'a>(&'a self, tree: &'a Tree) -> impl Iterator<Item = &'a Node> {
        tree.nodes.iter().filter(|node| {
            node.backend != 0
                && node.has(flag::REFABLE)
                && node.has(flag::CONTROL)
                && *node.role == self.role
                && *node.name == self.name
        })
    }

    pub fn ready(&self, tree: &Tree) -> bool {
        if tree.truncated || tree.check().is_some() {
            return false;
        }
        let mut matches = self.matches(tree);
        matches
            .next()
            .is_some_and(|node| node.place != Place::Unknown && !node.has(flag::DISABLED))
            && matches.next().is_none()
    }
}

impl Inner {
    /// A named action is stricter than find. Never fall back to a substring,
    /// a field value, a hint, or a parent holding another node's text.
    pub(crate) fn exact_target(
        &self,
        tab: TabId,
        tree: &Tree,
        role: &str,
        name: &str,
    ) -> Result<Ref, ApiError> {
        if tree.truncated {
            return Err(ApiError::new(
                ErrorCode::AmbiguousTarget,
                "cannot establish a unique target on a truncated page, use an explicit ref",
            ));
        }
        let query = ControlQuery::new(role, name);
        let mut matches = query.matches(tree);
        let Some(first) = matches.next() else {
            return Err(ApiError::new(
                ErrorCode::NotFound,
                "no control has that exact role and accessible name",
            ));
        };
        let mut state = self.lock();
        let reference = state.refs.issue(binding(tab, tree, first));
        let Some(second) = matches.next() else {
            return Ok(reference);
        };
        let mut candidates = vec![reference.to_string()];
        for node in std::iter::once(second).chain(matches).take(4) {
            candidates.push(state.refs.issue(binding(tab, tree, node)).to_string());
        }
        Err(ApiError::new(
            ErrorCode::AmbiguousTarget,
            format!(
                "multiple controls match (candidate refs: {})",
                candidates.join(", ")
            ),
        ))
    }

    pub(crate) async fn find(
        &self,
        args: &FindArgs,
        cancel: &Cancel,
    ) -> Result<(FindData, String), ApiError> {
        let _turn = self.enter(ToolName::Find, cancel).await?;
        let tab = self.ready_tab(args.tab, cancel).await?;
        let (capture, root) = self.readable_in(tab, args.scope, cancel).await?;
        let query = Query::new(args);
        let limit = args.limit.unwrap_or(DEFAULT_FIND_LIMIT) as usize;
        let tree = &capture.tree;
        let found = search(tree, root, &query, limit);
        let needle_chars = query.text.as_ref().map_or(0, Needle::chars);
        let mut matches = Vec::with_capacity(found.hits.len());
        let mut lines = String::new();
        {
            let mut state = self.lock();
            for hit in &found.hits {
                let node = &tree.nodes[hit.node as usize];
                let Some(target) = tree.nodes.get(hit.target as usize) else {
                    continue;
                };
                let reference: Ref = state.refs.issue(binding(tab, tree, target));
                let found = FindMatch {
                    target: reference,
                    ref_role: (hit.target != hit.node).then(|| target.role.to_string()),
                    role: node.role.to_string(),
                    name: bound_name(&node.name).to_owned(),
                    context: context_text(tree, hit.context),
                    position: position(tree, hit.node as usize, capture.view.rect),
                };
                // The ref is the match's own, or that of the element the match is in.
                let held = hit.target != hit.node;
                let part = hit.at.and_then(|at| excerpt(&node.name, at, needle_chars));
                write_line(
                    &mut lines,
                    node,
                    0,
                    (!held).then_some(reference),
                    part.as_deref().unwrap_or(node.said()),
                    [0; 3],
                );
                // The place goes on the same line, and says "not shown" itself.
                lines.pop();
                if lines.ends_with(NOT_SHOWN) {
                    lines.truncate(lines.len() - NOT_SHOWN.len());
                }
                if held {
                    let _ = write!(
                        lines,
                        " · in {} [ref={reference}]",
                        described(target, HOLDER_CHARS)
                    );
                }
                if held && hit.context == Context::Node(hit.target) {
                    let _ = writeln!(lines, " · {}", found.position);
                } else {
                    let _ = writeln!(lines, "{}", found.place());
                }
                matches.push(found);
            }
        }
        let data = FindData {
            matches,
            total: found.total,
        };
        let mut text = data.head(args).to_string();
        if let Some(whose) = tree.check() {
            // Nothing in a bot check is a match, and the reader should know why.
            let _ = writeln!(text, "[note] {}", bot_check_note(whose));
        }
        if found.of_other_roles > 0 {
            let _ = writeln!(
                text,
                "[note] {} of other roles say the text; find without role lists them",
                if found.of_other_roles == 1 {
                    "1 element".to_owned()
                } else {
                    format!("{} elements", found.of_other_roles)
                }
            );
        }
        text.push_str(&lines);
        self.keep_capture(tab, *capture);
        Ok((data, text))
    }

    /// Both find and extract bind the root before reading. Never widen a
    /// missing scope to the whole page, including during a navigation.
    pub(crate) async fn readable_in(
        &self,
        tab: TabId,
        scope: Option<Ref>,
        cancel: &Cancel,
    ) -> Result<(Box<Capture>, Option<usize>), ApiError> {
        let bound = scope
            .map(|id| self.lock().refs.resolve(id, tab).cloned())
            .transpose()?;
        let capture = self.readable(tab, cancel).await?;
        let (Some(written), Some(bound)) = (scope, bound) else {
            return Ok((capture, None));
        };
        if let Some(index) = capture.tree.index_of(bound.node, bound.doc) {
            return Ok((capture, Some(index)));
        }
        self.keep_capture(tab, *capture);
        // Prefer stale_ref if the document disappeared during capture.
        self.lock().refs.resolve(written, tab)?;
        Err(ApiError::new(
            ErrorCode::NotFound,
            format!("{written} ({}) is no longer on the page", bound.role),
        ))
    }

    /// The tab's outline for a call that only reads, or why it cannot be read: a dialog holds
    /// the page, or the tab is still waiting for a navigation's answer after the time a step
    /// may take.
    async fn readable(&self, tab: TabId, cancel: &Cancel) -> Result<Box<Capture>, ApiError> {
        let patience = Instant::now() + self.options.step_timeout;
        match self.capture(tab, cancel, patience).await? {
            Captured::Page(capture) => Ok(capture),
            Captured::Loading(url) => Err(still_loading(tab, &url)),
            Captured::Dialog => {
                let state = self.lock();
                Err(
                    match state.tabs.get(&tab).and_then(|tab| tab.dialog.as_ref()) {
                        Some(dialog) => dialog_open(tab, &dialog.open),
                        None => tab_gone(tab),
                    },
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use nb_api::tools::Position;
    use serde_json::json;

    use super::excerpt;
    use crate::testkit::{Recorded, expect_text};

    /// The results on recorded pages, pinned: the files are the grammar.
    #[tokio::test]
    async fn writes_matches_as_the_files_say() {
        for (page, name, arguments) in [
            (
                "unnamed",
                "find-duplicates",
                json!({"text": "전체 보기", "role": "button"}),
            ),
            ("form-post", "find-textboxes", json!({"role": "textbox"})),
            ("form-post", "find-text", json!({"text": "이름"})),
            ("states", "find-buttons", json!({"role": "button"})),
            (
                "scroll",
                "find-clipped",
                json!({"text": "알림 1", "limit": 6}),
            ),
            (
                "frame-nested",
                "find-in-frames",
                json!({"text": "입력", "role": "textbox"}),
            ),
            ("real-place-panel", "find-phone", json!({"text": "02-749"})),
            (
                "real-result-list",
                "find-title",
                json!({"text": "소년이 온다", "limit": 10}),
            ),
            (
                "real-collapsed-selects",
                "find-option",
                json!({"text": "일본"}),
            ),
        ] {
            let recorded = Recorded::open(page).await;
            let found = recorded.find(arguments).await;
            assert!(found.ok, "{}", found.text);
            expect_text(&format!("{page}.{name}"), &found.text);
        }
    }

    #[tokio::test]
    async fn scoped_search_never_counts_or_reports_matches_outside_the_panel() {
        let recorded = Recorded::open("real-place-panel").await;
        let outline = recorded.snapshot(json!({"mode":"full"})).await;
        let (panel, _) = recorded.ref_in(&outline, "iframe \"장소 정보\"");
        let all = recorded.find(json!({"role":"button","text":"저장"})).await;
        let scoped = recorded
            .find(json!({"ref":panel,"role":"button","text":"저장","limit":1}))
            .await;
        assert!(
            scoped.text.contains(&format!("within {panel}")),
            "{}",
            scoped.text
        );
        let data = scoped.data.unwrap();
        assert_eq!(data.total, 1);
        assert_eq!(data.matches[0].ref_role, None);
        let all = all.data.unwrap();
        assert!(all.total > 1);
        assert!(all.matches.contains(&data.matches[0]));
        let button = data.matches[0].target;
        let itself = recorded.find(json!({"ref":button,"role":"button"})).await;
        assert_eq!(itself.data.unwrap().matches[0].context, None);
        let empty = recorded
            .find(json!({"ref":panel,"text":"지도 홈","role":"link"}))
            .await;
        assert_eq!(empty.data.unwrap().total, 0);
        assert!(!empty.text.contains("other roles"));
        let missing = recorded.find(json!({"ref":"e999999","text":"저장"})).await;
        assert_eq!(missing.error.unwrap().code, nb_api::ErrorCode::UnknownRef);
    }

    /// A run of text has no ref (`qa/fixtures/site/real/place-panel.html`). Given the ref of the
    /// element around it, the line would say `text "전화번호02-749-4500" [ref=e105] · scrolled
    /// out of view`, where e105 is the whole panel and the number is in view.
    #[tokio::test]
    async fn a_run_of_text_says_which_element_it_is_in() {
        let recorded = Recorded::open("real-place-panel").await;
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (panel, _) = recorded.ref_in(&outline, "main [ref=");
        let found = recorded.find(json!({"text": "02-749"})).await;
        assert_eq!(
            found.text,
            format!(
                "[find] 1 match for text \"02-749\"\n- text \"전화번호 · 02-749-4500\" · in main \
                 [ref={panel}] · in iframe \"장소 정보\" · in view\n"
            )
        );
        let data = found.data.unwrap();
        assert_eq!(data.matches[0].target, panel);
        assert_eq!(data.matches[0].role, "text");
        assert_eq!(data.matches[0].ref_role.as_deref(), Some("main"));
        assert_eq!(data.matches[0].position, Position::InView);
        // The name of a place on the map is text inside the box that takes the click, in the
        // words the outline has for that box.
        let pins = recorded.find(json!({"text": "노들섬공원"})).await;
        let line = pins.text.lines().nth(1).unwrap_or_default();
        assert!(
            line.starts_with("- text \"노들섬공원\" · in generic [ref=e")
                && line.ends_with(" · in view"),
            "{}",
            pins.text
        );
        let pin = format!(
            "generic [ref={}] clickable",
            pins.data.unwrap().matches[0].target
        );
        assert!(outline.contains(&pin), "{pin}\n{outline}");
    }

    /// The last heading before a list of results (`qa/fixtures/site/real/result-list.html`) is the
    /// title of a menu in the page's header, a box of 110 pixels in another column. Taken by
    /// order alone, every result would be "under" it.
    #[tokio::test]
    async fn a_heading_in_another_column_is_not_where_a_match_is() {
        let recorded = Recorded::open("real-result-list").await;
        let found = recorded
            .find(json!({"text": "소년이 온다", "role": "link", "limit": 100}))
            .await;
        let data = found.data.unwrap();
        let contexts: Vec<&str> = data
            .matches
            .iter()
            .map(|found| found.context.as_deref().unwrap_or(""))
            .collect();
        assert!(
            !contexts
                .iter()
                .any(|context| context.contains("빠른분야찾기")),
            "{}",
            found.text
        );
        assert_eq!(contexts[0], "item 1 of 6", "{}", found.text);
        assert!(
            found.text.contains("] · in item 2 of 6 · ")
                && contexts.contains(&"heading \"시리즈 (1)\"")
                && contexts.contains(&"heading \"중고샵 (28)\""),
            "{}",
            found.text
        );
        // The heading itself, and the link in it, are still found.
        let menu = recorded.find(json!({"text": "빠른분야찾기"})).await;
        assert_eq!(menu.data.unwrap().total, 2, "{}", menu.text);
    }

    #[tokio::test]
    async fn a_match_carries_its_ref_context_and_position() {
        let recorded = Recorded::open("unnamed").await;
        let found = recorded
            .find(json!({"text": "전체 보기", "role": "button"}))
            .await;
        let data = found.data.unwrap();
        assert_eq!(data.total, 2);
        let contexts: Vec<_> = data
            .matches
            .iter()
            .map(|found| found.context.clone().unwrap())
            .collect();
        assert_eq!(contexts, ["heading \"공지사항\"", "heading \"이벤트\""]);
        assert!(
            data.matches
                .iter()
                .all(|found| found.role == "button" && found.name == "전체 보기")
        );
        // The snapshot gives the same elements the same refs.
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        for found in &data.matches {
            assert!(
                outline.contains(&format!("button \"전체 보기\" [ref={}]", found.target)),
                "{outline}"
            );
        }
        // Finding asked the browser for one capture and the snapshot for none.
        assert_eq!(recorded.sent("Accessibility.getFullAXTree"), 1);
    }

    #[tokio::test]
    async fn the_exact_name_comes_first_and_the_limit_cuts_the_list() {
        let recorded = Recorded::open("secrets").await;
        let all = recorded.find(json!({"text": "로그인"})).await;
        let data = all.data.unwrap();
        let names: Vec<&str> = data.matches.iter().map(|found| &*found.name).collect();
        let exact = names.iter().take_while(|&&name| name == "로그인").count();
        assert!(exact >= 2 && exact < names.len(), "{}", all.text);
        assert!(
            names[exact..].iter().all(|&name| name != "로그인"),
            "{}",
            all.text
        );

        let one = recorded.find(json!({"text": "로그인", "limit": 1})).await;
        let cut = one.data.unwrap();
        assert_eq!((cut.matches.len(), cut.total), (1, data.total));
        assert!(
            one.text.starts_with(&format!(
                "[find] 1 of {} matches for text \"로그인\"; ",
                data.total
            )),
            "{}",
            one.text
        );
    }

    #[tokio::test]
    async fn no_match_is_an_answer_and_says_when_other_roles_have_the_text() {
        let recorded = Recorded::open("form-post").await;
        let none = recorded.find(json!({"text": "이 글은 없습니다"})).await;
        assert!(none.ok);
        assert_eq!(none.text, "[find] no match for text \"이 글은 없습니다\"\n");
        assert_eq!(none.data.unwrap().total, 0);

        let wrong_role = recorded
            .find(json!({"text": "이름", "role": "button"}))
            .await;
        assert!(wrong_role.ok);
        let lines: Vec<&str> = wrong_role.text.lines().collect();
        assert_eq!(lines[0], "[find] no match for text \"이름\", role button");
        assert!(
            lines[1].starts_with("[note] ")
                && lines[1].ends_with(" of other roles say the text; find without role lists them"),
            "{}",
            wrong_role.text
        );
    }

    #[tokio::test]
    async fn secret_values_are_neither_matched_nor_shown() {
        let recorded = Recorded::open("secrets").await;
        let fields = recorded.find(json!({"role": "textbox"})).await;
        assert!(
            fields
                .text
                .contains("- textbox \"비밀번호\" [ref=e2] secret value=<hidden>"),
            "{}",
            fields.text
        );
        let written = serde_json::to_string(&fields).unwrap();
        assert!(!written.contains("Fixture-Pass-7391"), "{written}");
        // Nor is a value found by asking for it, which would tell a guess from a miss.
        let guessed = recorded.find(json!({"text": "Fixture-Pass-7391"})).await;
        assert_eq!(guessed.data.unwrap().total, 0, "{}", guessed.text);
        assert_eq!(
            guessed.text,
            "[find] no match for text \"Fixture-Pass-7391\"\n"
        );

        // A filled one-time code and a card's security code, on a page where the browser
        // puts them into the names of the cells around them and of what those label.
        let recorded = Recorded::open("secret-names").await;
        for value in ["482913", "739"] {
            let guessed = recorded.find(json!({"text": value})).await;
            assert_eq!(guessed.data.unwrap().total, 0, "{}", guessed.text);
        }
        // What the page itself writes out as text is the page's to show.
        let shown = recorded.find(json!({"text": "4111 1111"})).await;
        let data = shown.data.unwrap();
        assert_eq!(data.total, 1, "{}", shown.text);
        assert_eq!(data.matches[0].role, "paragraph");
        let all = recorded.find(json!({"role": "textbox"})).await;
        let written = serde_json::to_string(&all).unwrap();
        assert!(
            !written.contains("4111") && !written.contains("482913"),
            "{written}"
        );

        // A field the page draws as dots is a secret as well.
        let recorded = Recorded::open("text-security").await;
        let guessed = recorded.find(json!({"text": "4821"})).await;
        assert_eq!(guessed.data.unwrap().total, 0, "{}", guessed.text);
        let fields = recorded.find(json!({"role": "textbox"})).await;
        assert!(
            fields.text.contains("textbox \"계좌 비밀번호\"")
                && fields.text.contains("value=\"110-123-456789\"")
                && !fields.text.contains("4821"),
            "{}",
            fields.text
        );
    }

    #[tokio::test]
    async fn positions_follow_the_viewport() {
        let recorded = Recorded::open("scroll").await;
        let items = recorded
            .find(json!({"text": "알림 1", "limit": 100}))
            .await
            .data
            .unwrap();
        assert!(
            items
                .matches
                .iter()
                .any(|found| found.position == Position::InView),
            "{items:#?}"
        );
        assert!(
            items
                .matches
                .iter()
                .any(|found| found.position == Position::Clipped),
            "{items:#?}"
        );
        let recorded = Recorded::open("states").await;
        let none = recorded
            .find(json!({"text": "크기 없는 버튼"}))
            .await
            .data
            .unwrap();
        assert_eq!(none.matches[0].position, Position::Hidden);
    }

    #[test]
    fn a_long_name_shows_the_part_around_the_match() {
        let name: String = "가".repeat(500) + "고래" + &"나".repeat(500);
        assert_eq!(excerpt("짧은 이름 고래", 6, 2), None);
        let part = excerpt(&name, 500, 2).unwrap();
        assert_eq!(part.chars().count(), 200);
        assert!(part.starts_with('…') && part.contains("고래"));
    }
}
