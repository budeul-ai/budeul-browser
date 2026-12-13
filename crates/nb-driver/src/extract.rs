//! `extract`: what a part of the page says, without acting.
//!
//! The content is written from the tab's outline, the capture the snapshots use, and returned
//! in pages of `max_chars` characters. A page starts at `offset` and ends at a line end when one
//! fits. The offsets are places in the content as it is at each call: when the page changes
//! between two calls, their pages need not join up.
//!
//! ```text
//! [extract] text of main [ref=e7] · 31,412 chars
//! # 주문 내역
//! 지난 30일 동안의 주문입니다.
//! - 첫 번째 항목
//! 번호 | 지역 | 금액
//! [cut] showed 20,000 of 31,412 chars; continue with offset 20000
//! ```
//!
//! - `text`: one line per block. Headings start with `#` marks, list items with `- `; a table
//!   row is its cells with ` | ` between; links and described images are in line. What a
//!   button, a tab or a menu item says is text like that of a link: sites put an address, a
//!   phone number or a whole route into one. Fields and their values are left out.
//! - `links`: one outline line per link, followed by ` -> ` and its address.
//! - `table`: one line `table "name" [ref=eN] · N rows` per table, then its rows as in `text`.
//! - `form`: the outline lines of the fields, under the forms, groups and headings that hold
//!   them, and under each select its options. A secret field says `secret value=<hidden>` or
//!   `secret empty`.
//!
//! On a page that looks like a bot check or a block page, a `[note]` line under the first one
//! says so in the words of the outline's note.
//!
//! Without a `ref` the main content is read: the `main` landmark of the top document, or the
//! whole page when it has none or when `main` holds nothing of what was asked for.

use std::fmt::Write;
use std::ops::Range;

use nb_api::tools::{ExtractArgs, ExtractData, ExtractWhat};
use nb_api::{ApiError, ErrorCode, Ref, ToolName};

use crate::refs::Binding;
use crate::render::{
    NAME_CHARS, push_page_char, push_page_line, push_quoted, write_line, write_picked,
};
use crate::roles::Kind;
use crate::snapshot::{binding, bot_check_note};
use crate::tree::{Node, ROW_BAR, Tree, flag};
use crate::{Cancel, Inner, max_chars};

/// An address is written up to this many characters.
const ADDRESS_CHARS: usize = 1_000;
/// A cell of a row that was not folded says this much.
const CELL_CHARS: usize = 2_000;

fn children(tree: &Tree, index: usize) -> impl Iterator<Item = usize> + '_ {
    let end = (tree.nodes[index].end as usize).min(tree.nodes.len());
    let mut next = index + 1;
    std::iter::from_fn(move || {
        (next < end).then(|| {
            let child = next;
            next = (tree.nodes[child].end as usize).max(child + 1);
            child
        })
    })
}

/// The nodes at the top of a range: those whose parent is not in it.
fn tops(tree: &Tree, range: Range<usize>) -> impl Iterator<Item = usize> + '_ {
    let end = range.end.min(tree.nodes.len());
    let mut next = range.start;
    std::iter::from_fn(move || {
        (next < end).then(|| {
            let top = next;
            next = (tree.nodes[top].end as usize).max(top + 1);
            top
        })
    })
}

fn is_table(node: &Node) -> bool {
    matches!(&*node.role, "table" | "grid" | "treegrid")
}

/// A row as one line: its cells with a bar between them.
fn row_line(tree: &Tree, index: usize, out: &mut String) {
    let row = &tree.nodes[index];
    if !row.name.is_empty() {
        out.push_str(&row.name);
        return;
    }
    for (count, cell) in children(tree, index).enumerate() {
        if count > 0 {
            out.push_str(ROW_BAR);
        }
        out.push_str(&tree.text_under(cell, CELL_CHARS));
    }
}

/// Writes the readable text of a part of the outline.
struct Prose<'t> {
    tree: &'t Tree,
    out: String,
    line: String,
    /// What the next line starts with, once it has something to say.
    prefix: String,
    /// The bottom edge of the link or button last written on this line, to see where the page
    /// starts a new line between two of them.
    control_bottom: Option<f32>,
    /// The names of the links and buttons the walk is inside, without white space: what is in
    /// one of them is in its name already, unless the page gave it a name of its own.
    held: Vec<String>,
}

fn tight(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

impl Prose<'_> {
    fn say(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.line.is_empty() {
            self.line.push_str(&self.prefix);
            self.prefix.clear();
        } else if !self.line.ends_with(' ') {
            self.line.push(' ');
        }
        self.line.push_str(text);
    }

    /// Says a node's name, unless a link or button around it says the same.
    fn say_name(&mut self, node: &Node) {
        if !self.is_held(&node.name) {
            self.say(node.said());
        }
    }

    fn is_held(&self, name: &str) -> bool {
        if self.held.is_empty() || name.is_empty() {
            return false;
        }
        let name = tight(name);
        self.held.iter().any(|held| held.contains(&name))
    }

    fn end_line(&mut self) {
        if !self.line.is_empty() {
            push_page_line(&mut self.out, self.line.trim_end());
            self.line.clear();
        }
        self.control_bottom = None;
    }

    /// A link, a button, a tab or a menu item: its name, and what is in it that the name does
    /// not say. Two of them that the page draws on two lines are two lines here.
    fn control(&mut self, index: usize, lists: usize) {
        let node = &self.tree.nodes[index];
        let boxed = node.rect.is_some() && node.rect.has_area();
        if boxed
            && self
                .control_bottom
                .is_some_and(|bottom| node.rect.y0 >= bottom - 0.5)
        {
            self.end_line();
        }
        self.say_name(node);
        self.held.push(tight(&node.name));
        self.inside(index, lists, "");
        self.held.pop();
        if boxed {
            self.control_bottom = Some(node.rect.y1);
        }
    }

    /// Starts a block: what was said so far is a line of its own.
    fn block(&mut self, prefix: Option<String>) {
        self.end_line();
        if let Some(prefix) = prefix {
            self.prefix = prefix;
        }
    }

    fn end_block(&mut self) {
        self.end_line();
        self.prefix.clear();
    }

    /// The children of `index`, but those whose name `said` already holds.
    fn inside(&mut self, index: usize, lists: usize, said: &str) {
        let tree = self.tree;
        let items = tree.nodes[index].role == "list";
        for child in children(tree, index) {
            let name = &*tree.nodes[child].name;
            if !said.is_empty() && !name.is_empty() && said.contains(name) {
                continue;
            }
            if items {
                self.block(Some(format!("{}- ", "  ".repeat(lists.saturating_sub(1)))));
                self.node(child, lists);
                self.end_block();
            } else {
                self.node(child, lists);
            }
        }
    }

    fn node(&mut self, index: usize, lists: usize) {
        let tree = self.tree;
        let node = &tree.nodes[index];
        if node.has(flag::SECRET) {
            return;
        }
        if node.has(flag::TEXT) {
            // Text the page draws below a button is on a line of its own, as the label of
            // the next row of a panel is.
            if node.rect.is_some()
                && self
                    .control_bottom
                    .is_some_and(|bottom| node.rect.y0 >= bottom - 0.5)
            {
                self.end_line();
            }
            self.say_name(node);
            return;
        }
        let kind = node.kind;
        if node.role == "img" {
            if !node.name.is_empty() && !self.is_held(&node.name) {
                self.say(&format!("[image: {}]", node.name));
            }
            return;
        }
        // What a field holds is in `form`, and what cannot be said in text is left out.
        if kind.is(Kind::FIELD | Kind::ATOMIC) {
            return;
        }
        if kind.is(Kind::INTERACTIVE) {
            self.control(index, lists);
            return;
        }
        if node.has(flag::INLINE) && !kind.is(Kind::NO_FOLD) {
            // Part of the line it stands in.
            self.say_name(node);
            self.inside(index, lists, &node.name);
            return;
        }
        match &*node.role {
            "heading" => {
                let marks = "#".repeat(usize::from(node.level.clamp(1, 6)));
                self.block(Some(format!("{marks} ")));
            }
            "row" => {
                self.block(None);
                let mut line = String::new();
                row_line(tree, index, &mut line);
                self.say(&line);
                self.end_block();
                return;
            }
            _ => self.block(None),
        }
        let mut said = "";
        if kind.is(Kind::NO_FOLD) {
            // A label, which the page may not show: only a caption or a legend is surely text.
            if !node.name.is_empty()
                && (is_table(node) || matches!(&*node.role, "group" | "radiogroup"))
            {
                self.say(&node.name);
                self.end_line();
            }
        } else {
            self.say_name(node);
            said = &node.name;
        }
        let lists = lists + usize::from(node.role == "list");
        self.inside(index, lists, said);
        self.end_block();
    }
}

fn text_of(tree: &Tree, range: Range<usize>) -> String {
    let mut prose = Prose {
        tree,
        out: String::new(),
        line: String::new(),
        prefix: String::new(),
        control_bottom: None,
        held: Vec::new(),
    };
    for top in tops(tree, range) {
        prose.node(top, 0);
    }
    prose.end_block();
    prose.out
}

fn links_of(tree: &Tree, range: Range<usize>, issue: &mut dyn FnMut(&Node) -> Ref) -> String {
    let mut out = String::new();
    let end = range.end.min(tree.nodes.len());
    for node in &tree.nodes[range.start..end] {
        if !(node.kind.is(Kind::LINK) && node.has(flag::REFABLE)) {
            continue;
        }
        write_line(&mut out, node, 0, Some(issue(node)), &node.name, [0; 3]);
        if let Some(address) = &node.href {
            out.pop();
            out.push_str(" -> ");
            let mut written = address.chars();
            written
                .by_ref()
                .take(ADDRESS_CHARS)
                .for_each(|c| push_page_char(&mut out, c));
            if written.next().is_some() {
                out.push('…');
            }
            out.push('\n');
        }
    }
    out
}

fn tables_of(tree: &Tree, range: Range<usize>, issue: &mut dyn FnMut(&Node) -> Ref) -> String {
    let mut out = String::new();
    let end = range.end.min(tree.nodes.len());
    let mut index = range.start;
    while index < end {
        let node = &tree.nodes[index];
        if !is_table(node) {
            index += 1;
            continue;
        }
        let table_end = (node.end as usize).min(end);
        let rows = || (index + 1..table_end).filter(|&row| tree.nodes[row].role == "row");
        write_line(
            &mut out,
            node,
            0,
            node.has(flag::REFABLE).then(|| issue(node)),
            &node.name,
            [0; 3],
        );
        out.pop();
        let count = rows().count();
        let _ = writeln!(
            out,
            " · {count} {}",
            if count == 1 { "row" } else { "rows" }
        );
        let mut line = String::new();
        for row in rows() {
            line.clear();
            row_line(tree, row, &mut line);
            push_page_line(&mut out, &line);
        }
        // A table inside a table was written with its rows.
        index = table_end.max(index + 1);
    }
    out
}

fn form_of(tree: &Tree, range: Range<usize>, issue: &mut dyn FnMut(&Node) -> Ref) -> String {
    let fields = |node: &Node| node.kind.is(Kind::FIELD) && node.has(flag::REFABLE);
    if !tree.nodes[range.clone()].iter().any(fields) {
        return String::new();
    }
    write_picked(tree, range, &fields, true, &mut |_, node| issue(node))
}

/// What `what` finds in a range of the outline.
pub(crate) fn content(
    tree: &Tree,
    range: Range<usize>,
    what: ExtractWhat,
    issue: &mut dyn FnMut(&Node) -> Ref,
) -> String {
    let range = range.start.min(tree.nodes.len())..range.end.min(tree.nodes.len());
    match what {
        ExtractWhat::Downloads => unreachable!("workspace files are read separately"),
        ExtractWhat::Text => text_of(tree, range),
        ExtractWhat::Links => links_of(tree, range, issue),
        ExtractWhat::Table => tables_of(tree, range, issue),
        ExtractWhat::Form => form_of(tree, range, issue),
    }
}

/// A page of `text`: its bytes, and where it is in the whole.
pub(crate) fn page(text: &str, offset: u32, max_chars: u32) -> (Range<usize>, ExtractData) {
    let total = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    let offset = offset.min(total);
    let start = text
        .char_indices()
        .nth(offset as usize)
        .map_or(text.len(), |(at, _)| at);
    let mut end = start;
    let mut shown = 0u32;
    let mut line_end = None;
    for (at, c) in text[start..].char_indices() {
        if shown == max_chars {
            break;
        }
        shown += 1;
        end = start + at + c.len_utf8();
        if c == '\n' {
            line_end = Some((end, shown));
        }
    }
    if end < text.len()
        && let Some((at, chars)) = line_end
    {
        end = at;
        shown = chars;
    }
    let data = ExtractData {
        offset,
        total_chars: total,
        next_offset: (offset + shown < total).then_some(offset + shown),
    };
    (start..end, data)
}

/// The top document's `main`, or the whole outline.
fn main_content(tree: &Tree) -> Option<usize> {
    tree.nodes
        .iter()
        .position(|node| node.frame == 0 && node.role == "main")
}

/// `main [ref=e7]`, `table "주문" [ref=e12]`: a scope as the result names it.
fn named(node: &Node, reference: Option<Ref>) -> String {
    let mut out = String::from(&*node.role);
    if !node.name.is_empty() {
        out.push(' ');
        push_quoted(&mut out, &node.name, NAME_CHARS / 2);
    }
    if let Some(reference) = reference {
        let _ = write!(out, " [ref={reference}]");
    }
    out
}

impl Inner {
    pub(crate) async fn extract(
        &self,
        args: &ExtractArgs,
        cancel: &Cancel,
    ) -> Result<(ExtractData, String), ApiError> {
        let _turn = self.enter(ToolName::Extract, cancel).await?;
        let tab = self.ready_tab(args.tab, cancel).await?;
        let bound: Option<Binding> = match args.scope {
            Some(scope) => Some(self.lock().refs.resolve(scope, tab)?.clone()),
            None => None,
        };
        let capture = self.readable(tab, cancel).await?;
        let tree = &capture.tree;
        let all = 0..tree.nodes.len();
        let scope = match (&bound, args.scope) {
            (Some(bound), Some(written)) => {
                let found = tree.index_of(bound.node, bound.doc);
                if found.is_none() {
                    self.keep_capture(tab, *capture);
                    // Its document may have been replaced while the page was read: then the
                    // ref is stale like any other ref into a document that is gone.
                    self.lock().refs.resolve(written, tab)?;
                    return Err(ApiError::new(
                        ErrorCode::NotFound,
                        format!("{written} ({}) is no longer on the page", bound.role),
                    ));
                }
                found
            }
            _ => main_content(tree),
        };
        let range_of = |scope: Option<usize>| match scope {
            Some(index) => index..(tree.nodes[index].end as usize).max(index + 1),
            None => all.clone(),
        };
        let (whole, scope_name) = {
            let mut state = self.lock();
            let mut issue = |node: &Node| state.refs.issue(binding(tab, tree, node));
            let mut scope = scope;
            let mut whole = content(tree, range_of(scope), args.what, &mut issue);
            // Nothing of the kind in the main content: the rest of the page may have it.
            if whole.is_empty() && bound.is_none() && scope.is_some() {
                scope = None;
                whole = content(tree, all.clone(), args.what, &mut issue);
            }
            let name = match scope.map(|index| &tree.nodes[index]) {
                Some(node) => named(node, node.has(flag::REFABLE).then(|| issue(node))),
                None => "the page".to_owned(),
            };
            (whole, name)
        };
        let (bytes, data) = page(&whole, args.offset.unwrap_or(0), max_chars(args.max_chars));
        let mut text = data.head(args.what, &scope_name).to_string();
        if let Some(whose) = tree.check() {
            // What a bot check says is no content of the site, and the reader should know why.
            let _ = writeln!(text, "[note] {}", bot_check_note(whose));
        }
        // A page that starts inside a line says so. What follows is then not the start of a
        // line of the content, whatever it begins with.
        if bytes.start > 0 && !whole[..bytes.start].ends_with('\n') {
            text.push('…');
        }
        text.push_str(&whole[bytes]);
        if !text.ends_with('\n') {
            text.push('\n');
        }
        let _ = write!(text, "{}", data.tail());
        self.keep_capture(tab, *capture);
        Ok((data, text))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use nb_api::ErrorCode;
    use nb_cdp::fake::{Answer, FakeEvent, Request};
    use serde_json::json;

    use super::page;
    use crate::testkit::{Recorded, expect_text, lines_of};

    /// What `extract` reads from recorded pages, pinned: the files are the grammar.
    #[tokio::test]
    async fn writes_content_as_the_files_say() {
        for (page, name, arguments) in [
            ("form-post", "extract-text", json!({})),
            ("form-post", "extract-form", json!({"what": "form"})),
            ("form-post", "extract-links", json!({"what": "links"})),
            ("checkout", "extract-table", json!({"what": "table"})),
            ("checkout", "extract-text", json!({"what": "text"})),
            ("index", "extract-links", json!({"what": "links"})),
            ("index", "extract-text", json!({})),
            ("unnamed", "extract-text", json!({"what": "text"})),
            ("secrets", "extract-form", json!({"what": "form"})),
            ("frame-nested", "extract-text", json!({"what": "text"})),
            ("selects", "extract-form", json!({"what": "form"})),
            ("real-place-panel", "extract-text", json!({"what": "text"})),
            ("real-directions", "extract-text", json!({"what": "text"})),
            ("real-result-list", "extract-text", json!({"what": "text"})),
            (
                "real-collapsed-selects",
                "extract-form",
                json!({"what": "form"}),
            ),
        ] {
            let recorded = Recorded::open(page).await;
            let read = recorded.extract(arguments).await;
            assert!(read.ok, "{}", read.text);
            expect_text(&format!("{page}.{name}"), &read.text);
        }
    }

    /// The facts of a place and the routes between two places sit in buttons
    /// (`qa/fixtures/site/real/place-panel.html`, `directions.html`). Read without them, the text
    /// of the place panel has no address, hours or homepage, and that of the routes is 50
    /// characters.
    #[tokio::test]
    async fn what_a_button_says_is_text_of_the_page() {
        let recorded = Recorded::open("real-place-panel").await;
        let read = recorded.extract(json!({"what": "text"})).await;
        let lines: Vec<&str> = read.text.lines().collect();
        for line in [
            "주소 서울 용산구 양녕로 445",
            "영업시간 운영 중 · 21시 0분에 운영 종료 · 펼쳐보기",
            "전화번호 · 02-749-4500 복사",
            "홈페이지 https://nodeul.org/ 블로그 인스타그램 유튜브 홈페이지 더보기",
        ] {
            assert!(lines.contains(&line), "{line}\n{}", read.text);
        }
        // Scoped to the panel, the same lines.
        let outline = recorded.snapshot(json!({"mode": "full"})).await;
        let (panel, _) = recorded.ref_in(&outline, "main [ref=");
        let scoped = recorded
            .extract(json!({"what": "text", "ref": panel.to_string()}))
            .await;
        assert!(
            scoped.text.contains("\n전화번호 · 02-749-4500 복사\n"),
            "{}",
            scoped.text
        );

        let recorded = Recorded::open("real-directions").await;
        let read = recorded.extract(json!({"what": "text"})).await;
        let routes: Vec<&str> = read
            .text
            .lines()
            .filter(|line| line.starts_with("- ") && line.contains(" 도착 · "))
            .collect();
        assert_eq!(routes.len(), 6, "{}", read.text);
        assert!(
            routes[0]
                .starts_with("- 최적 · 19분 · 오전 11:54 도착 · 1,550원 도보 4분 4호선 지하철 7분")
                && routes[0].ends_with("하차 이촌역 상세보기"),
            "{}",
            routes[0]
        );
        // What a route says, its name says once: the buttons and the steps inside it are
        // not said again below it.
        assert_eq!(read.text.matches("상세보기").count(), 6, "{}", read.text);
        assert_eq!(read.text.matches("1,550원").count(), 2, "{}", read.text);
        // A tab is text as well; what a field holds is not.
        assert!(lines_of(&read.text, |line| line == "대중교통 자동차 도보 자전거").len() > 1);
        assert!(!read.text.contains("서울역 (고속철도)\n국립중앙박물관"));
    }

    #[tokio::test]
    async fn content_comes_in_pages_that_join_up() {
        let recorded = Recorded::open("unnamed").await;
        let whole = recorded
            .extract(json!({"what": "text", "max_chars": 60000}))
            .await;
        let total = whole.data.unwrap().total_chars;
        let body = |text: &str| -> String {
            lines_of(text, |line| {
                !line.starts_with("[extract]") && !line.starts_with("[cut]")
            })
        };
        assert!(total > 300, "the page is too small for this test: {total}");
        let mut joined = String::new();
        let mut offset = Some(0);
        let mut pages = 0;
        while let Some(at) = offset {
            let part = recorded
                .extract(json!({"what": "text", "max_chars": 120, "offset": at}))
                .await;
            let data = part.data.unwrap();
            assert_eq!((data.offset, data.total_chars), (at, total));
            joined.push_str(&body(&part.text));
            offset = data.next_offset;
            pages += 1;
        }
        assert!(pages > 1);
        assert_eq!(joined, body(&whole.text));
        // One capture served every page.
        assert_eq!(recorded.sent("Accessibility.getFullAXTree"), 1);
    }

    /// A line longer than a page goes on in the next page, and that page says that it starts
    /// inside a line: what a page begins with is then never taken for the start of a line.
    #[tokio::test]
    async fn a_page_that_starts_inside_a_line_says_so() {
        let recorded = Recorded::open("index").await;
        let whole = recorded
            .extract(json!({"what": "text", "max_chars": 60000}))
            .await
            .text;
        let content = whole.split_once('\n').unwrap().1;
        let chars: Vec<char> = content.chars().collect();
        let mut joined = String::new();
        let (mut offset, mut inside) = (Some(0u32), 0);
        while let Some(at) = offset {
            let part = recorded
                .extract(json!({"what": "text", "max_chars": 30, "offset": at}))
                .await;
            let data = part.data.unwrap();
            let shown = data.next_offset.unwrap_or(data.total_chars) - at;
            let body = part.text.split_once('\n').unwrap().1;
            let starts_inside = at > 0 && chars[at as usize - 1] != '\n';
            assert_eq!(body.starts_with('…'), starts_inside, "{}", part.text);
            let body = body.strip_prefix('…').unwrap_or(body);
            joined.extend(body.chars().take(shown as usize));
            inside += usize::from(starts_inside);
            offset = data.next_offset;
        }
        assert!(inside > 0, "no line of the page is longer than a page");
        assert_eq!(joined, content);
    }

    #[tokio::test]
    async fn a_ref_scopes_the_content_and_a_ref_that_is_gone_says_so() {
        let recorded = Recorded::open("form-post").await;
        let form = recorded.find(json!({"role": "form"})).await.data.unwrap();
        let scope = form.matches[0].target;
        let read = recorded
            .extract(json!({"what": "form", "ref": scope}))
            .await;
        assert!(read.ok, "{}", read.text);
        assert!(
            read.text.starts_with("[extract] form of form "),
            "{}",
            read.text
        );
        assert!(
            read.text.contains(&format!("[ref={scope}]")),
            "{}",
            read.text
        );

        let unknown = recorded.extract(json!({"ref": "e99999"})).await;
        assert_eq!(unknown.error.unwrap().code, ErrorCode::UnknownRef);
    }

    /// The scope's document is replaced between the look at the ref and the read of the page.
    #[tokio::test(start_paused = true)]
    async fn a_scope_whose_document_was_replaced_meanwhile_is_stale_not_missing() {
        let recorded = Recorded::open("form-post").await;
        let form = recorded.find(json!({"role": "form"})).await.data.unwrap();
        let scope = form.matches[0].target;

        let (recording, frame) = (Arc::clone(&recorded.page), recorded.frame().to_owned());
        let mut commits = true;
        recorded
            .browser
            .respond("DOMSnapshot.captureSnapshot", move |_: &Request| {
                let events = if std::mem::take(&mut commits) {
                    let frame = json!({"id": frame, "loaderId": "L2", "url": "https://example.com/form-post"});
                    vec![FakeEvent::new(
                        Some("page"),
                        "Page.frameNavigated",
                        json!({"frame": frame, "type": "Navigation"}),
                    )]
                } else {
                    Vec::new()
                };
                let snapshot = recording["sessions"]["page"]["snapshot"].clone();
                (events, Answer::Result(snapshot))
            });
        // Long enough after the last read that the page is read again.
        tokio::time::advance(Duration::from_secs(1)).await;
        let gone = recorded
            .extract(json!({"what": "form", "ref": scope}))
            .await;
        let error = gone.error.unwrap();
        assert_eq!(error.code, ErrorCode::StaleRef, "{}", gone.text);
        assert!(
            error
                .message
                .starts_with(&format!("{scope} is no longer kept"))
        );
    }

    #[tokio::test]
    async fn nothing_of_the_kind_is_an_answer() {
        let recorded = Recorded::open("form-post").await;
        let none = recorded.extract(json!({"what": "table"})).await;
        assert!(none.ok);
        assert_eq!(none.text, "[extract] no table in the page\n");
        let data = none.data.unwrap();
        assert_eq!(
            (data.offset, data.total_chars, data.next_offset),
            (0, 0, None)
        );
    }

    #[test]
    fn a_page_ends_at_a_line_end_when_one_fits() {
        let text = "가나다\n라마바사\n아자\n";
        // The whole.
        let (bytes, data) = page(text, 0, 100);
        assert_eq!(
            (&text[bytes], data.total_chars, data.next_offset),
            (text, 12, None)
        );
        // Two lines fit in 10 characters, the third does not.
        let (bytes, data) = page(text, 0, 10);
        assert_eq!(
            (&text[bytes], data.next_offset),
            ("가나다\n라마바사\n", Some(9))
        );
        let (bytes, data) = page(text, 9, 10);
        assert_eq!(
            (&text[bytes], data.offset, data.next_offset),
            ("아자\n", 9, None)
        );
        // A line longer than a page is cut where the page ends.
        let (bytes, data) = page(text, 4, 3);
        assert_eq!((&text[bytes], data.next_offset), ("라마바", Some(7)));
        // An offset inside a line starts there; one past the end gives nothing.
        let (bytes, data) = page(text, 5, 100);
        assert_eq!(
            (&text[bytes], data.offset, data.next_offset),
            ("마바사\n아자\n", 5, None)
        );
        let (bytes, data) = page(text, 99, 100);
        assert_eq!(
            (&text[bytes], data.offset, data.next_offset),
            ("", 12, None)
        );
    }
}
