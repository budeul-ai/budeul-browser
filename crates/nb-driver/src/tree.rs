//! The page as one outline: the accessibility trees of all frames joined into one tree and
//! reduced to what a model needs to read and act.
//!
//! [`build`] decides the structure from the accessibility nodes and the DOM's attributes;
//! [`Tree::place`] then says where each node is relative to the viewport. A scroll changes
//! only the second, so it is redone alone.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use nb_cdp::protocol::accessibility::{AxNode, AxScalar, AxTree};
use nb_cdp::protocol::dom::BackendNodeId;

use nb_api::tools::HIDDEN;

use crate::layout::{
    CLICKABLE, DocLayout, DomDoc, MASKED, NO_NODE, OVERFLOWING, POINTER, Rect, SCROLLS,
};
use crate::roles::{Kind, is_inline, is_wrapper, outline_role, says_nothing_when_empty};

mod button_hints;

/// A capture holds at most this many outline nodes; the rest of a larger page is left out and
/// the result says so.
pub(crate) const MAX_NODES: usize = 60_000;
/// One text of the page is kept up to this many characters.
const MAX_TEXT_CHARS: usize = 20_000;
/// Accessibility trees deeper than this are not followed further.
const MAX_DEPTH: u32 = 400;
/// How many options of a native select the outline lists.
const MAX_OPTIONS: usize = 300;
/// The longest row written as one line.
const ROW_CHARS: usize = 200;
/// What stands between the cells of a row written as one line.
pub(crate) const ROW_BAR: &str = " | ";
/// What stands between two parts of a control's text that the page draws apart, such as a
/// name and a category: `노들섬 · 복합문화공간`.
pub(crate) const PART: &str = " · ";
/// A box of at most this many pixels a side that clips what is inside it hides a label from
/// the eye and leaves it to screen readers (`.sr-only`, `.blind`, `.visually-hidden`).
const LABEL_BOX: f32 = 2.0;
/// How far below its one-pixel box a hidden label is taken to reach, to tell which line of
/// text it belongs to.
const LABEL_LINE: f32 = 12.0;

pub(crate) mod flag {
    pub const CHECKED: u32 = 1;
    pub const MIXED: u32 = 1 << 1;
    pub const SELECTED: u32 = 1 << 2;
    pub const EXPANDED: u32 = 1 << 3;
    pub const COLLAPSED: u32 = 1 << 4;
    pub const PRESSED: u32 = 1 << 5;
    pub const DISABLED: u32 = 1 << 6;
    pub const READONLY: u32 = 1 << 7;
    pub const REQUIRED: u32 = 1 << 8;
    pub const INVALID: u32 = 1 << 9;
    pub const FOCUSED: u32 = 1 << 10;
    /// Not a control by its role, but it answers clicks.
    pub const CLICKABLE: u32 = 1 << 11;
    /// A secret field: its value is never written.
    pub const SECRET: u32 = 1 << 12;
    /// A secret field that holds something.
    pub const FILLED: u32 = 1 << 13;
    /// The line carries a ref.
    pub const REFABLE: u32 = 1 << 14;
    /// A run of the page's text.
    pub const TEXT: u32 = 1 << 15;
    /// A person can scroll inside it and there is something to scroll to.
    pub const SCROLLER: u32 = 1 << 16;
    /// Takes typed text.
    pub const EDITABLE: u32 = 1 << 17;
    /// The modal property: a dialog that makes the rest of the page inert.
    pub const MODAL: u32 = 1 << 18;
    /// Something a person acts on, as opposed to a region that only has a ref for `extract`.
    pub const CONTROL: u32 = 1 << 19;
    /// An element that runs in a line of text unless a style says otherwise, such as `span`.
    pub const INLINE: u32 = 1 << 20;
    /// A frame that is left out because its new document has not come yet.
    pub const LOADING: u32 = 1 << 21;
    /// A frame that is left out because its document is at an address this browser does not
    /// open.
    pub const REFUSED: u32 = 1 << 22;
    /// A list item or an article that the page itself marks as an advertisement.
    pub const AD: u32 = 1 << 23;
    /// A frame that holds a bot check; see [`super::CHALLENGES`].
    pub const CHALLENGE: u32 = 1 << 24;
    /// A control the page does not draw: neither its element nor anything in it has a box, as
    /// a marker of a map that only carries a label for screen readers. Nobody can point at
    /// it. A field is never marked so: pages hide the real check box or radio button and
    /// draw their own next to it.
    pub const UNDRAWN: u32 = 1 << 25;
    /// Preserve structural provenance for site readers even when the text outline
    /// elides a nameless wrapper with a single child.
    pub const ONLY_IN_ROW: u32 = 1 << 26;
    pub const ONLY_IN_LIST: u32 = 1 << 27;
    /// Visible label distinguishing otherwise identically named buttons.
    pub const BUTTON_LABEL: u32 = 1 << 28;
    /// Only real cells with unambiguous separators can be unpacked by a
    /// plugin. A row's accessible label alone is never structured data.
    pub const FOLDED_CELLS: u32 = 1 << 29;
}

/// Where a node is relative to the viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// Before [`Tree::place`]: not placed yet; a node without a box of its own gets its
    /// parent's place. After it: a control that the page does not draw ([`flag::UNDRAWN`]),
    /// and what is in it.
    Unknown,
    InView,
    Above,
    Below,
    /// Left or right of the viewport.
    Aside,
    /// Scrolled out of sight inside a scroll container or a frame.
    Clipped,
}

#[derive(Debug, Clone)]
pub(crate) struct Node {
    /// The index of the parent, or [`NO_NODE`] at the top.
    pub parent: u32,
    /// The index after the last node of this node's subtree.
    pub end: u32,
    pub depth: u16,
    /// Index into [`Tree::frames`].
    pub frame: u16,
    pub level: u8,
    pub role: Cow<'static, str>,
    pub kind: Kind,
    pub flags: u32,
    /// The accessible name, or the text of a text node, with white space collapsed. It is the
    /// browser's own name of the node but for white space: refs are bound and found by it.
    pub name: Box<str>,
    /// The name as a line writes it, when the page draws it in parts: the same text with
    /// [`PART`] between the parts.
    pub shown: Option<Box<str>>,
    /// How many options a select has; they are lines of `extract form` only.
    pub options: u16,
    pub value: Option<Box<str>>,
    pub hint: Option<Box<str>>,
    /// Where a link goes.
    pub href: Option<Box<str>>,
    /// A link may expose itself as a button and omit its URL in the AX tree.
    /// Keep this only for binding an action, never for the rendered outline.
    pub anchor: Option<Box<str>>,
    /// The DOM node, or 0 when the accessibility node has none.
    pub backend: BackendNodeId,
    pub rect: Rect,
    pub place: Place,
    /// Items scrolled out of sight inside this node: above, below, and to the sides.
    pub hidden: [u16; 3],
}

impl Node {
    pub fn has(&self, flags: u32) -> bool {
        self.flags & flags != 0
    }

    /// The name as a reader gets it: in parts where the page draws parts.
    pub fn said(&self) -> &str {
        self.shown.as_deref().unwrap_or(&self.name)
    }

    /// The value as something the page shows: not a secret, and not what a person or the
    /// agent entered into a field. A field nobody can change shows what the page put there.
    fn shown_value(&self) -> Option<&str> {
        let entered = self.kind.is(Kind::FIELD) && !self.has(flag::READONLY | flag::DISABLED);
        self.value
            .as_deref()
            .filter(|_| !entered && !self.has(flag::SECRET))
    }
}

/// A frame whose document is part of the tree.
#[derive(Debug, Clone)]
pub(crate) struct TreeFrame {
    pub id: Arc<str>,
    /// The model's number of the frame's document.
    pub doc: u64,
}

#[derive(Debug, Default)]
pub(crate) struct Tree {
    /// In document order: every node before its children.
    pub nodes: Vec<Node>,
    pub frames: Vec<TreeFrame>,
    /// The page had more than [`MAX_NODES`] nodes.
    pub truncated: bool,
    /// The frames that hold a bot check: the frame element, the frame it is in, and whose
    /// check it is.
    pub checks: Vec<(BackendNodeId, u16, &'static str)>,
    /// Whose bot check or block page the page itself is, by its title or its words: nothing
    /// on such a page has a ref.
    pub page_check: Option<&'static str>,
}

/// What one frame brings to [`build`].
pub(crate) struct FrameSource<'s, 'a> {
    pub id: Arc<str>,
    pub doc: u64,
    pub ax: Option<&'s AxTree<'a>>,
    pub dom: Option<DomDoc<'s, 'a>>,
    pub layout: Option<&'s DocLayout>,
    /// The frames inside this one: the frame element in this frame's document, and the index
    /// of the child in the list given to [`build`].
    pub children: Vec<(BackendNodeId, usize)>,
    /// The frames inside this one that are left out: the frame element, and why.
    pub left_out: Vec<(BackendNodeId, LeftOut)>,
}

/// Why a frame is not read, as its `iframe` line says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeftOut {
    /// It runs in a process of its own and is on its way to a new document: its session
    /// answers nothing until that is there. Or its first document has not arrived.
    Loading,
    /// Its document is at an address this browser does not open.
    Refused,
}

/// Builds the outline of a tab from its frames; the first is the top frame. `view` is the
/// viewport in page coordinates, `answered` how the server answered for the top document.
pub(crate) fn build(frames: &[FrameSource<'_, '_>], view: Rect, answered: Answered) -> Tree {
    let contexts: Vec<FrameContext<'_, '_>> = frames.iter().map(FrameContext::new).collect();
    let mut builder = Builder {
        frames: &contexts,
        view_area: (view.width() * view.height()).max(1.0),
        created: 0,
        truncated: false,
        checks: Vec::new(),
    };
    let mut top = Vec::new();
    builder.frame_content(0, 0, &mut top);
    builder.merge_texts(&mut top, false);
    let mut tree = Tree {
        nodes: Vec::with_capacity(builder.created),
        frames: frames
            .iter()
            .map(|frame| TreeFrame {
                id: Arc::clone(&frame.id),
                doc: frame.doc,
            })
            .collect(),
        truncated: builder.truncated,
        checks: std::mem::take(&mut builder.checks),
        page_check: None,
    };
    for piece in top {
        flatten(piece, NO_NODE, 0, &mut tree.nodes);
    }
    // The root of the top document is named by the document's title.
    let title = frames
        .first()
        .and_then(|frame| frame.ax)
        .and_then(|ax| ax.nodes.first())
        .and_then(|root| root.name.as_ref())
        .and_then(|name| name.text())
        .unwrap_or("");
    tree.page_check = answered.check().or_else(|| tree.page_check_of(title));
    if tree.page_check.is_some() {
        // The page is the check: nothing on it is for a step.
        for node in &mut tree.nodes {
            node.flags &= !(flag::REFABLE | flag::CONTROL | flag::CLICKABLE);
        }
    } else {
        builder.distinguish_buttons(&mut tree.nodes);
    }
    let layouts: Vec<Option<&DocLayout>> = frames.iter().map(|frame| frame.layout).collect();
    tree.place(&layouts, view);
    tree
}

struct FrameContext<'s, 'a> {
    source: &'s FrameSource<'s, 'a>,
    /// Accessibility node ids to their place in the list.
    ids: HashMap<&'a str, usize>,
    /// Elements that name another node: a `<label>` whose text the control's name repeats.
    labels: HashSet<BackendNodeId>,
    secrets: Secrets,
}

/// What the secret fields of a frame hold, to keep it out of the names of other nodes.
///
/// The browser's rules for names take the value of a text field into the name of what the
/// field is inside (a table cell, a row, a group with a legend) and of whatever that is the
/// label of (`aria-labelledby`, `<label>`). Chromium masks only `type=password` there. So the
/// values are taken out of the names of exactly those nodes; text that the page itself
/// writes somewhere else is the page's, and a security code of 739 does not turn a total of
/// 1,739 into something hidden.
#[derive(Default)]
struct Secrets {
    /// The value of each filled secret field, as [`clean`] writes it, and the field's node.
    values: Vec<(String, BackendNodeId)>,
    /// The field and every element around it, each with the indexes of the values it holds.
    holders: HashMap<BackendNodeId, Vec<usize>>,
    /// Nothing says which fields are secret and what they are inside (the frame came
    /// without its DOM): every text field counts, and its value is taken out of every name.
    everywhere: bool,
}

impl Secrets {
    fn find(source: &FrameSource<'_, '_>) -> Self {
        let mut secrets = Self::default();
        let Some(dom) = &source.dom else {
            secrets.everywhere = true;
            let fields = source.ax.iter().flat_map(|ax| &ax.nodes).filter(|node| {
                let role = node.role.as_ref().and_then(|role| role.text());
                role.is_some_and(|role| Kind::of(&outline_role(role)).is(Kind::TEXT_FIELD))
            });
            for field in fields {
                if let Some(AxScalar::Text(text)) = field.value.as_ref().map(|value| &value.value)
                    && let value = clean(text)
                    && !value.is_empty()
                {
                    secrets
                        .values
                        .push((value, field.backend_dom_node_id.unwrap_or(0)));
                }
            }
            return secrets;
        };
        let nodes = &dom.document.nodes;
        let backend = |node: u32| nodes.backend_node_id.get(node as usize).copied();
        for &field in &nodes.input_value.index {
            let value = clean(dom.input_value(field).unwrap_or(""));
            if value.is_empty() || !is_secret(dom, source.layout, field) {
                continue;
            }
            let index = secrets.values.len();
            secrets.values.push((value, backend(field).unwrap_or(0)));
            let mut at = Some(field);
            while let Some(node) = at {
                if let Some(backend) = backend(node) {
                    secrets.holders.entry(backend).or_default().push(index);
                }
                // A parent comes before its children; anything else is not a parent.
                at = nodes
                    .parent_index
                    .get(node as usize)
                    .and_then(|&parent| u32::try_from(parent).ok())
                    .filter(|&parent| parent < node);
            }
        }
        secrets
    }

    /// The name the browser gave `node`, without the values of the secret fields that are
    /// inside the node or inside what labels it. A field's own name is made of its label
    /// and never of its value, so its own value is not looked for in it.
    fn kept_out_of(&self, node: &AxNode<'_>, name: &str) -> String {
        if self.values.is_empty() {
            return clean(name);
        }
        let own = node.backend_dom_node_id;
        let mut values: Vec<&str> = Vec::new();
        if self.everywhere {
            values.extend(self.values.iter().map(|(value, _)| value.as_str()));
        } else {
            let labels = node
                .properties
                .iter()
                .filter(|property| property.name == "labelledby")
                .flat_map(|property| &property.value.related);
            for holder in own.iter().chain(labels) {
                for &index in self.holders.get(holder).into_iter().flatten() {
                    let (value, field) = &self.values[index];
                    if Some(*field) != own && !values.contains(&value.as_str()) {
                        values.push(value);
                    }
                }
            }
        }
        if values.is_empty() {
            return clean(name);
        }
        // Before the name is cut, so that no part of a value is left at its end.
        clean(&without(&squeezed(name, usize::MAX), &values))
    }
}

/// `text` with every one of `values` in it replaced by `<hidden>`. Where two begin at the same
/// place the longer one goes.
fn without(text: &str, values: &[&str]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let found = values
            .iter()
            .filter(|value| rest.starts_with(**value))
            .max_by_key(|value| value.len());
        if let Some(value) = found {
            out.push_str(HIDDEN);
            rest = &rest[value.len()..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

impl<'s, 'a> FrameContext<'s, 'a> {
    fn new(source: &'s FrameSource<'s, 'a>) -> Self {
        let mut ids = HashMap::new();
        let mut labels = HashSet::new();
        if let Some(ax) = source.ax {
            ids.reserve(ax.nodes.len());
            for (index, node) in ax.nodes.iter().enumerate() {
                ids.insert(node.node_id, index);
                for property in &node.properties {
                    if property.name == "labelledby" {
                        labels.extend(&property.value.related);
                    }
                }
            }
        }
        Self {
            source,
            ids,
            labels,
            secrets: Secrets::find(source),
        }
    }
}

/// A node under construction with what will be its children.
struct Build {
    node: Node,
    children: Vec<Piece>,
    /// The hint is only the element's id or name: text next to the control says more.
    weak_hint: bool,
}

enum Piece {
    /// A run of text as the page has it, white space included.
    Text {
        text: String,
        /// The first text node of the run.
        backend: BackendNodeId,
        /// The last text node of the run, to see whether the next run is drawn apart from it.
        last: BackendNodeId,
        frame: u16,
        /// The text of a label whose control already carries it as its name: dropped unless
        /// it is part of a sentence.
        label: bool,
        /// The same text with [`PART`] where the page draws two parts of a control apart;
        /// `None` when it has no such place.
        parts: Option<String>,
    },
    Node(Box<Build>),
}

impl Piece {
    /// A run of text that no text node of the page stands behind.
    fn text(text: String, backend: BackendNodeId, frame: u16) -> Piece {
        Piece::Text {
            text,
            backend,
            last: backend,
            frame,
            label: false,
            parts: None,
        }
    }
}

struct Builder<'s, 'a> {
    frames: &'s [FrameContext<'s, 'a>],
    view_area: f32,
    created: usize,
    truncated: bool,
    checks: Vec<(BackendNodeId, u16, &'static str)>,
}

/// What the properties of an accessibility node say.
#[derive(Default)]
struct Facts {
    flags: u32,
    level: u8,
    focusable: bool,
    editable: bool,
    href: Option<Box<str>>,
}

impl Facts {
    fn read(node: &AxNode<'_>) -> Self {
        let mut facts = Facts::default();
        for property in &node.properties {
            let value = &property.value;
            let on = value.is_true();
            let bit = match property.name {
                "checked" => match value.text() {
                    Some("mixed") => flag::MIXED,
                    _ if on => flag::CHECKED,
                    _ => 0,
                },
                "pressed" if on || value.text() == Some("mixed") => flag::PRESSED,
                "selected" if on => flag::SELECTED,
                "expanded" => {
                    if on {
                        flag::EXPANDED
                    } else {
                        flag::COLLAPSED
                    }
                }
                "disabled" if on => flag::DISABLED,
                "readonly" if on => flag::READONLY,
                "required" if on => flag::REQUIRED,
                "invalid" if value.text().is_some_and(|kind| kind != "false") => flag::INVALID,
                "focused" if on => flag::FOCUSED,
                "modal" if on => flag::MODAL,
                "focusable" => {
                    facts.focusable = on;
                    0
                }
                "editable" => {
                    facts.editable = value.text().is_some();
                    0
                }
                "level" => {
                    if let AxScalar::Number(level) = value.value {
                        #[expect(
                            clippy::cast_possible_truncation,
                            clippy::cast_sign_loss,
                            reason = "clamped to a heading level first"
                        )]
                        {
                            facts.level = level.clamp(0.0, 99.0) as u8;
                        }
                    }
                    0
                }
                "url" => {
                    facts.href = value.text().map(Into::into);
                    0
                }
                _ => 0,
            };
            facts.flags |= bit;
        }
        facts
    }
}

impl<'a> Builder<'_, 'a> {
    /// The content of a frame's document, without a line for the document itself.
    fn frame_content(&mut self, frame: usize, depth: u32, out: &mut Vec<Piece>) {
        let Some(ax) = self.frames.get(frame).and_then(|frame| frame.source.ax) else {
            return;
        };
        let Some(root) = ax.nodes.first() else {
            return;
        };
        for child in &root.child_ids {
            self.collect(frame, child, depth + 1, false, None, out);
        }
    }

    /// Adds what the accessibility node `id` and its descendants contribute to `out`.
    #[expect(
        clippy::too_many_lines,
        reason = "one node's facts are gathered once and used by every rule below"
    )]
    fn collect(
        &mut self,
        frame: usize,
        id: &str,
        depth: u32,
        in_control: bool,
        mut menu_options: Option<&mut usize>,
        out: &mut Vec<Piece>,
    ) {
        let frames = self.frames;
        let context = &frames[frame];
        let Some(ax) = context.source.ax else { return };
        let Some(node) = context.ids.get(id).and_then(|&index| ax.nodes.get(index)) else {
            return;
        };
        if depth > MAX_DEPTH || self.created >= MAX_NODES {
            self.truncated |= self.created >= MAX_NODES;
            return;
        }
        let role = node
            .role
            .as_ref()
            .and_then(|role| role.text())
            .unwrap_or("");
        // Count option leaves, including those inside optgroups or wrappers Chromium
        // adds. Share one limit across the whole menu, not one limit per group.
        if let Some(count) = menu_options.as_deref_mut() {
            if role == "option" && !node.ignored {
                *count += 1;
                if *count > MAX_OPTIONS {
                    return;
                }
            } else if *count >= MAX_OPTIONS {
                // Walk omitted groups only to count the options beyond the limit.
                for child in &node.child_ids {
                    self.collect(frame, child, depth + 1, true, Some(count), out);
                }
                return;
            }
        }
        let backend = node.backend_dom_node_id.unwrap_or(0);
        let frame_index = u16::try_from(frame).unwrap_or(u16::MAX);
        match role {
            "InlineTextBox" | "ListMarker" => return,
            "LineBreak" => {
                out.push(Piece::text("\n".to_owned(), 0, frame_index));
                return;
            }
            "StaticText" => {
                if let Some(text) = node.name.as_ref().and_then(|name| name.text())
                    && !node.ignored
                {
                    out.push(Piece::text(text.to_owned(), backend, frame_index));
                }
                return;
            }
            _ => {}
        }
        if node.ignored || is_inline(role) || matches!(role, "Legend" | "LayoutTable") {
            for child in &node.child_ids {
                self.collect(
                    frame,
                    child,
                    depth + 1,
                    in_control,
                    menu_options.as_deref_mut(),
                    out,
                );
            }
            return;
        }
        if role == "LabelText" {
            // The control's name already says what its label says.
            let mut inner = Vec::new();
            for child in &node.child_ids {
                self.collect(
                    frame,
                    child,
                    depth + 1,
                    in_control,
                    menu_options.as_deref_mut(),
                    &mut inner,
                );
            }
            if context.labels.contains(&backend) {
                for piece in &mut inner {
                    if let Piece::Text { label, .. } = piece {
                        *label = true;
                    }
                }
            }
            out.append(&mut inner);
            return;
        }

        let layout = context.source.layout;
        let dom_node = layout.and_then(|layout| layout.node(backend));
        let dom_flags = match (layout, dom_node) {
            (Some(layout), Some(dom_node)) => layout.flags(dom_node),
            _ => 0,
        };
        let facts = Facts::read(node);
        let mut name = context.secrets.kept_out_of(
            node,
            node.name
                .as_ref()
                .and_then(|name| name.text())
                .unwrap_or(""),
        );
        let mut out_role = outline_role(role);
        let mut flags = facts.flags;

        // A plain element that takes text is a text box to the model.
        let editing_host = facts.editable && facts.focusable && role == "generic";
        if editing_host {
            out_role = Cow::Borrowed("textbox");
        }
        let kind = Kind::of(&out_role);
        if facts.editable && kind.is(Kind::TEXT_FIELD) {
            flags |= flag::EDITABLE;
        }
        let scroller = dom_flags & SCROLLS != 0 && dom_flags & OVERFLOWING != 0;
        if scroller {
            flags |= flag::SCROLLER;
        }
        let clickable = !in_control
            && !kind.is(Kind::INTERACTIVE)
            && dom_flags & (CLICKABLE | POINTER) != 0
            && !self.fills_the_view(layout, dom_node);
        if clickable {
            flags |= flag::CLICKABLE;
        }
        let keeps = kind.is(Kind::INTERACTIVE) || clickable || scroller || facts.focusable;
        if out_role == "img" && !keeps && name.is_empty() {
            // A picture nobody described says nothing in text.
            return;
        }
        if is_wrapper(role) && !keeps && name.is_empty() {
            for child in &node.child_ids {
                self.collect(
                    frame,
                    child,
                    depth + 1,
                    in_control,
                    menu_options.as_deref_mut(),
                    out,
                );
            }
            return;
        }
        if keeps {
            flags |= flag::CONTROL | flag::REFABLE;
            // The options of a select have no box until its list is open, and are picked
            // without one.
            if !kind.is(Kind::FIELD)
                && out_role != "option"
                && let Some(layout) = layout
                && let Some((dom, dom_node)) = context.source.dom.as_ref().zip(dom_node)
                && !is_drawn(layout, dom, dom_node)
            {
                flags |= flag::UNDRAWN;
            }
        }
        if let Some((dom, dom_node)) = context.source.dom.as_ref().zip(dom_node)
            && runs_in_line(dom.tag(dom_node))
        {
            flags |= flag::INLINE;
        }
        if kind.is(Kind::SCOPE) {
            flags |= flag::REFABLE;
        }

        let mut value = None;
        if kind.is(Kind::FIELD) || out_role == "progressbar" || out_role == "meter" {
            value = node.value.as_ref().and_then(|value| match &value.value {
                AxScalar::Text(text) => Some(clean(text)),
                AxScalar::Number(number) => Some(format!("{number}")),
                _ => None,
            });
        }
        if kind.is(Kind::TEXT_FIELD) {
            let dom = context.source.dom.as_ref().zip(dom_node);
            let secret = dom.is_none_or(|(dom, dom_node)| is_secret(dom, layout, dom_node));
            if secret {
                let filled = dom
                    .and_then(|(dom, dom_node)| dom.input_value(dom_node))
                    .map_or(
                        value.as_deref().is_some_and(|value| !value.is_empty()),
                        |value| !value.is_empty(),
                    );
                flags |= flag::SECRET | if filled { flag::FILLED } else { 0 };
                value = None;
            } else if value.is_none() && kind.is(Kind::ATOMIC) {
                // An editable element keeps its text in its children, not in a value.
                let mut text = String::new();
                self.text_of(frame, node, depth, &mut text);
                let text = clean(&text);
                value = (!text.is_empty()).then_some(text);
            }
        }

        let mut hint = None;
        let mut weak_hint = false;
        if name.is_empty()
            && flags & flag::REFABLE != 0
            && !kind.is(Kind::SCOPE)
            && let Some((dom, dom_node)) = context.source.dom.as_ref().zip(dom_node)
        {
            hint = dom_hint(dom, dom_node);
            if hint.is_none() {
                hint = dom_label(dom, dom_node);
                weak_hint = hint.is_some();
            }
        }

        self.created += 1;
        let mut build = Box::new(Build {
            node: Node {
                parent: NO_NODE,
                end: 0,
                depth: 0,
                frame: frame_index,
                // Chromium also numbers list items and rows by depth, which the indent shows.
                level: if kind.is(Kind::HEADING) || out_role == "treeitem" {
                    facts.level
                } else {
                    0
                },
                kind,
                flags,
                name: Box::default(),
                shown: None,
                options: 0,
                value: value.map(Into::into),
                hint: hint.map(Into::into),
                anchor: if out_role == "button" && facts.href.is_none() {
                    context
                        .source
                        .dom
                        .as_ref()
                        .zip(dom_node)
                        .and_then(|(dom, index)| anchor_url(dom, index))
                } else {
                    None
                },
                role: out_role,
                href: facts.href,
                backend,
                rect: Rect::NONE,
                place: Place::Unknown,
                hidden: [0; 3],
            },
            children: Vec::new(),
            weak_hint,
        });
        let inside = in_control || kind.is(Kind::INTERACTIVE) || clickable;
        if build.node.role == "iframe" {
            let child = context
                .source
                .children
                .iter()
                .find(|&&(owner, _)| owner == backend)
                .map(|&(_, child)| child);
            let left_out = context
                .source
                .left_out
                .iter()
                .find(|&&(owner, _)| owner == backend);
            if let Some(child) = child {
                self.frame_content(child, depth, &mut build.children);
            } else if let Some(&(_, why)) = left_out {
                build.node.flags |= match why {
                    LeftOut::Loading => flag::LOADING,
                    LeftOut::Refused => flag::REFUSED,
                };
            }
            // The address of the document inside, or the one the element asks for when that
            // document is not read.
            let inside = child
                .and_then(|child| frames.get(child))
                .and_then(|frame| frame.source.dom.as_ref())
                .map(|dom| dom.snapshot.string(dom.document.document_url))
                .filter(|address| !address.is_empty());
            let asked = context
                .source
                .dom
                .as_ref()
                .zip(dom_node)
                .and_then(|(dom, dom_node)| dom.attribute(dom_node, dom.keys.src));
            if let Some(whose) = [inside, asked].into_iter().flatten().find_map(check_frame) {
                // A check is for a person: nothing in it can be named in a step.
                build.node.flags |= flag::CHALLENGE;
                build.node.flags &= !(flag::REFABLE | flag::CONTROL);
                without_refs(&mut build.children);
                self.checks.push((backend, frame_index, whose));
            }
        } else if build.node.role == "combobox" {
            let options = self.options(frame, node, depth, &mut build.children);
            build.node.options = u16::try_from(options).unwrap_or(u16::MAX);
        } else if !kind.is(Kind::ATOMIC) {
            for child in &node.child_ids {
                self.collect(
                    frame,
                    child,
                    depth + 1,
                    inside,
                    menu_options.as_deref_mut(),
                    &mut build.children,
                );
            }
        }
        self.finish(&mut build, &mut name, inside);
        build.node.name = name.into();

        // A nameless wrapper around one thing gives its place to that thing.
        let node = &build.node;
        let nameless = node.name.is_empty() && node.flags & flag::REFABLE == 0;
        if node.kind.is(Kind::UNWRAPS)
            && nameless
            && build.children.len() == 1
            && matches!(build.children[0], Piece::Node(_))
        {
            if let [Piece::Node(child)] = build.children.as_mut_slice() {
                match node.role.as_ref() {
                    "listitem" => child.node.flags |= flag::ONLY_IN_ROW,
                    "list" => child.node.flags |= flag::ONLY_IN_LIST,
                    _ => (),
                }
            }
            self.created -= 1;
            out.append(&mut build.children);
            return;
        }
        // A nameless group of nothing says nothing. A map draws each of its tiles as one: the
        // browser calls any element with a `draggable` attribute a group.
        if says_nothing_when_empty(&node.role) && nameless && build.children.is_empty() {
            self.created -= 1;
            return;
        }
        out.push(Piece::Node(build));
    }

    /// The options of a native select, which Chromium keeps under a popup node, and how many
    /// there are. A long list is cut, with a line that says how many more there are.
    fn options(
        &mut self,
        frame: usize,
        node: &AxNode<'a>,
        depth: u32,
        out: &mut Vec<Piece>,
    ) -> usize {
        let frames = self.frames;
        let context = &frames[frame];
        let Some(ax) = context.source.ax else {
            return 0;
        };
        let lookup = |id: &str| context.ids.get(id).and_then(|&index| ax.nodes.get(index));
        let popups = node
            .child_ids
            .iter()
            .filter_map(|id| lookup(id))
            .filter(|child| {
                child.role.as_ref().and_then(|role| role.text()) == Some("MenuListPopup")
            });
        let mut count = 0;
        for popup in popups {
            for id in &popup.child_ids {
                self.collect(frame, id, depth + 2, true, Some(&mut count), out);
            }
        }
        // Every option, including one under an optgroup, is chosen via the select.
        without_refs(out);
        if count > MAX_OPTIONS {
            out.push(Piece::text(
                format!("… {} more options", count - MAX_OPTIONS),
                0,
                u16::try_from(frame).unwrap_or(u16::MAX),
            ));
        }
        count
    }

    /// The text under an accessibility node, in order.
    fn text_of(&self, frame: usize, node: &AxNode<'a>, depth: u32, out: &mut String) {
        let context = &self.frames[frame];
        let Some(ax) = context.source.ax else { return };
        if depth > MAX_DEPTH || out.len() > MAX_TEXT_CHARS {
            return;
        }
        for id in &node.child_ids {
            let Some(child) = context.ids.get(id).and_then(|&index| ax.nodes.get(index)) else {
                continue;
            };
            match child.role.as_ref().and_then(|role| role.text()) {
                Some("StaticText") => {
                    out.push_str(
                        child
                            .name
                            .as_ref()
                            .and_then(|name| name.text())
                            .unwrap_or(""),
                    );
                }
                Some("LineBreak") => out.push('\n'),
                Some("InlineTextBox" | "ListMarker") => {}
                _ => self.text_of(frame, child, depth + 1, out),
            }
        }
    }

    /// Whether the element covers most of the viewport: a click listener there is the page's
    /// own event delegation, not a control.
    fn fills_the_view(&self, layout: Option<&DocLayout>, dom_node: Option<u32>) -> bool {
        let (Some(layout), Some(dom_node)) = (layout, dom_node) else {
            return false;
        };
        let rect = layout.rect(dom_node);
        rect.is_some() && rect.width() * rect.height() >= self.view_area / 2.0
    }
}

impl Builder<'_, '_> {
    /// Tidies the children of a node once all are collected, and settles its name. `control`:
    /// the node is a control or inside one, where text that is drawn in parts is written in
    /// parts.
    fn finish(&self, build: &mut Build, name: &mut String, control: bool) {
        let kind = build.node.kind;
        self.merge_texts(&mut build.children, control);
        if build.node.role == "row"
            && build
                .children
                .iter()
                .any(|piece| matches!(piece, Piece::Node(_)))
        {
            // A row's name is its cells' text over again.
            name.clear();
        }
        if !name.is_empty() {
            // The parts in which the page draws the text that the name says over again.
            let mut drawn: Vec<String> = Vec::new();
            build.children.retain_mut(|piece| match piece {
                Piece::Text { text, parts, .. } => {
                    let said = name.contains(text.as_str()) || spaced(name, text);
                    if said && let Some(parts) = parts.take() {
                        drawn.push(parts);
                    }
                    !said
                }
                Piece::Node(child) => {
                    let node = &child.node;
                    let plain = matches!(&*node.role, "paragraph" | "generic" | "img" | "caption")
                        && child.children.is_empty()
                        && node.flags & flag::REFABLE == 0;
                    !(plain && name.contains(&*node.name))
                }
            });
            if !drawn.is_empty() {
                let mut shown = name.clone();
                for parts in &drawn {
                    mark_parts(&mut shown, parts);
                }
                build.node.shown = (shown != *name).then(|| shown.into());
            }
        }
        if name.is_empty()
            && !kind.is(Kind::NO_FOLD)
            && let [
                Piece::Text {
                    text,
                    backend,
                    parts,
                    ..
                },
            ] = build.children.as_mut_slice()
        {
            *name = std::mem::take(text);
            build.node.shown = parts.take().map(Into::into);
            if build.node.backend == 0 {
                build.node.backend = *backend;
            }
            build.children.clear();
        }
        if !name.is_empty() {
            // A hint stands in for a name.
            build.node.hint = None;
        }
        hint_from_neighbours(&mut build.children);
        if build.node.role == "row" {
            fold_row(build, name);
        }
        if matches!(&*build.node.role, "listitem" | "article")
            && build.children.len() > 1
            && says_ad(&build.children, 0)
        {
            build.node.flags |= flag::AD;
        }
    }

    /// Joins runs of text that only inline formatting kept apart, and collapses their white
    /// space. Two runs the page draws apart, such as a name and a price in two columns, get a
    /// space between them; so does a label that only screen readers get and the text next to
    /// it. With `parts`, runs that are drawn as two parts of a control are kept apart by
    /// [`PART`] in the text's `parts`.
    fn merge_texts(&self, children: &mut Vec<Piece>, parts: bool) {
        let mut merged: Vec<Piece> = Vec::with_capacity(children.len());
        for piece in children.drain(..) {
            match (merged.last_mut(), piece) {
                (
                    Some(Piece::Text {
                        text: before,
                        backend: first,
                        last,
                        frame: frame_before,
                        label: label_before,
                        parts: parts_before,
                    }),
                    Piece::Text {
                        text,
                        backend,
                        last: end,
                        frame,
                        label,
                        parts: parts_after,
                    },
                ) => {
                    // White space alone does not make a label part of a sentence.
                    if !text.trim().is_empty() {
                        *label_before = (*label_before || before.trim().is_empty()) && label;
                    }
                    let touching = before.ends_with(char::is_whitespace)
                        || text.starts_with(char::is_whitespace)
                        || before.is_empty()
                        || text.is_empty();
                    let gap = if touching || *frame_before != frame {
                        Gap::None
                    } else {
                        self.gap(frame, *last, backend)
                    };
                    let part = parts && gap == Gap::Part;
                    if part || parts_before.is_some() || parts_after.is_some() {
                        let marked = parts_before.get_or_insert_with(|| before.clone());
                        if part {
                            marked.push_str(PART);
                        } else if gap != Gap::None {
                            marked.push(' ');
                        }
                        marked.push_str(parts_after.as_deref().unwrap_or(&text));
                    }
                    if gap != Gap::None {
                        before.push(' ');
                    }
                    before.push_str(&text);
                    // The run is where its first drawn text is.
                    if *first == 0
                        || (self.is_label(frame, *first) && !self.is_label(frame, backend))
                    {
                        *first = backend;
                    }
                    if end != 0 {
                        *last = end;
                    }
                }
                (_, piece) => merged.push(piece),
            }
        }
        for piece in &mut merged {
            if let Piece::Text { text, parts, .. } = piece {
                *text = clean(text);
                *parts = parts
                    .take()
                    .map(|parts| clean(&parts))
                    .filter(|parts| parts != text);
            }
        }
        merged.retain(
            |piece| !matches!(piece, Piece::Text { text, label, .. } if text.is_empty() || *label),
        );
        *children = merged;
    }

    /// Where a text node is drawn, and whether it is a label that only screen readers get: such
    /// a label is where its one-pixel box is.
    fn run(&self, frame: u16, backend: BackendNodeId) -> Option<(Rect, bool)> {
        let layout = self.frames.get(usize::from(frame))?.source.layout?;
        let node = layout.node(backend)?;
        if let Some(label) = label_box(layout, node) {
            let line = Rect {
                x1: label.x0,
                y1: label.y0 + LABEL_LINE,
                ..label
            };
            return Some((line, true));
        }
        let rect = layout.rect(node);
        rect.is_some().then_some((rect, false))
    }

    fn is_label(&self, frame: u16, backend: BackendNodeId) -> bool {
        self.run(frame, backend).is_some_and(|(_, label)| label)
    }

    /// How two text nodes of a frame, with no white space between them in the page's source,
    /// are drawn: one after the other, with space between them, or as two parts.
    fn gap(&self, frame: u16, before: BackendNodeId, after: BackendNodeId) -> Gap {
        const GAP: f32 = 2.0;
        // As much as a word space is not: a column, an icon, a bullet in between.
        const WIDE: f32 = 8.0;
        // Text of another size is another part.
        const SIZE: f32 = 1.5;
        let (Some((a, a_label)), Some((b, b_label))) =
            (self.run(frame, before), self.run(frame, after))
        else {
            return Gap::None;
        };
        // Two lines: the boxes of two lines of text may overlap by a pixel or two.
        let shared = a.y1.min(b.y1) - a.y0.max(b.y0);
        if shared < a.height().min(b.height()) / 2.0 {
            return Gap::Part;
        }
        let between = (b.x0 - a.x1).max(a.x0 - b.x1).max(0.0);
        if a_label || b_label {
            // A label and what it labels are two words even where they are drawn as one.
            return if between > GAP { Gap::Part } else { Gap::Space };
        }
        // Layout rounds: eight pixels of margin may come as a hair less.
        if between >= WIDE - 0.5 || (between > GAP && (a.height() - b.height()).abs() > SIZE) {
            Gap::Part
        } else if between > GAP {
            Gap::Space
        } else {
            Gap::None
        }
    }
}

/// What is between two runs of text that the page's source writes without white space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gap {
    None,
    Space,
    /// They are drawn as two things: on two lines, in two columns, in two sizes, or as an
    /// icon and a text.
    Part,
}

/// Whether the element `node` or anything in it has a box a person can see: one with an area
/// that is not the box of a label for screen readers, nor inside such a box.
fn is_drawn(layout: &DocLayout, dom: &DomDoc<'_, '_>, node: u32) -> bool {
    let seen = |node: u32| {
        let rect = layout.rect(node);
        rect.is_some()
            && rect.has_area()
            && (rect.width() > LABEL_BOX || rect.height() > LABEL_BOX)
            && label_box(layout, node).is_none()
    };
    seen(node) || dom.descendants(node).any(seen)
}

/// The box of the element that hides the text node `node` from the eye, when one does: an
/// element of at most [`LABEL_BOX`] pixels a side that clips what is in it.
fn label_box(layout: &DocLayout, node: u32) -> Option<Rect> {
    let clipper = layout.clipper(node);
    let outer = layout.rect(clipper);
    (clipper != NO_NODE
        && outer.is_some()
        && outer.width() <= LABEL_BOX
        && outer.height() <= LABEL_BOX)
        .then_some(outer)
}

/// Whether a list item says of itself that it is an advertisement: something in it, not
/// far down, says nothing but that.
fn says_ad(children: &[Piece], depth: u8) -> bool {
    const WORDS: [&str; 6] = ["광고", "AD", "Ad", "Sponsored", "스폰서", "Promoted"];
    children.iter().any(|piece| match piece {
        Piece::Text { text, .. } => WORDS.contains(&text.as_str()),
        Piece::Node(node) if node.children.is_empty() => WORDS.contains(&&*node.node.name),
        Piece::Node(node) => depth < 2 && says_ad(&node.children, depth + 1),
    })
}

/// Takes the refs from every descendant in a bot check or a native select menu.
fn without_refs(pieces: &mut [Piece]) {
    for piece in pieces {
        if let Piece::Node(build) = piece {
            build.node.flags &= !(flag::REFABLE | flag::CONTROL | flag::CLICKABLE);
            without_refs(&mut build.children);
        }
    }
}

/// Writes [`PART`] into `name` wherever `parts` has one. `parts` says a run of the name's text
/// with the marks between the parts the page draws it in; the white space of the two may
/// differ. A name that does not hold the run stays as it is.
fn mark_parts(name: &mut String, parts: &str) {
    let pieces: Vec<Vec<char>> = parts
        .split(PART)
        .map(|piece| piece.chars().filter(|c| !c.is_whitespace()).collect())
        .collect();
    let Some(&first) = pieces.first().and_then(|piece| piece.first()) else {
        return;
    };
    let chars: Vec<(usize, char)> = name.char_indices().collect();
    let blank = |index: usize| chars.get(index).is_some_and(|&(_, c)| c.is_whitespace());
    'start: for start in 0..chars.len() {
        if chars[start].1 != first {
            continue;
        }
        let mut marked = String::new();
        let mut index = start;
        for (count, piece) in pieces.iter().enumerate() {
            if count > 0 {
                while blank(index) {
                    index += 1;
                }
                marked.push_str(PART);
            }
            for &wanted in piece {
                // The white space inside a part is the name's own.
                let mut next = index;
                while blank(next) {
                    next += 1;
                }
                if chars.get(next).is_none_or(|&(_, c)| c != wanted) {
                    continue 'start;
                }
                marked.extend(chars[index..=next].iter().map(|&(_, c)| c));
                index = next + 1;
            }
        }
        let end = chars.get(index).map_or(name.len(), |&(at, _)| at);
        name.replace_range(chars[start].0..end, &marked);
        return;
    }
}

/// Whether `text` is a part of `name` once white space is left out of both. The browser writes
/// the text of two elements that stand side by side into a name without a space
/// (`운영 중21:00에 운영 종료`), while the text read from the page has the gaps the page draws
/// (`운영 중 21:00에 운영 종료`). Where the text has more white space than that part of the name,
/// the name takes the text's.
fn spaced(name: &mut String, text: &str) -> bool {
    let tight = |text: &str| -> String { text.chars().filter(|c| !c.is_whitespace()).collect() };
    let wanted = tight(text);
    if wanted.is_empty() {
        return false;
    }
    let Some(at) = tight(name).find(&wanted) else {
        return false;
    };
    // The same part in the name as it is written: `at` and the length of `wanted` count the
    // bytes that are not white space.
    let mut passed = 0;
    let mut start = 0;
    for (index, c) in name.char_indices().filter(|(_, c)| !c.is_whitespace()) {
        if passed == at {
            start = index;
        }
        passed += c.len_utf8();
        if passed == at + wanted.len() {
            let end = index + c.len_utf8();
            if text.len() > end - start {
                name.replace_range(start..end, text);
            }
            break;
        }
    }
    true
}

/// A row of nothing but short text is one line, its cells with bars between them:
/// `row "서울 | 1,250원 | 배송 중"`.
fn fold_row(build: &mut Build, name: &mut String) {
    let text_of = |piece: &Piece| match piece {
        Piece::Node(cell)
            if cell.children.is_empty()
                && cell.node.flags & flag::REFABLE == 0
                && cell.node.value.is_none()
                && matches!(
                    &*cell.node.role,
                    "cell" | "gridcell" | "columnheader" | "rowheader"
                ) =>
        {
            Some(cell.node.name.chars().count())
        }
        _ => None,
    };
    let Some(chars) = build
        .children
        .iter()
        .map(text_of)
        .try_fold(0, |sum, chars| {
            chars.map(|chars| sum + chars + ROW_BAR.len())
        })
    else {
        return;
    };
    if build.children.is_empty() || chars > ROW_CHARS {
        return;
    }
    if build.children.iter().all(|piece| {
        matches!(piece,Piece::Node(cell)
        if !cell.node.name.is_empty() && !cell.node.name.contains(ROW_BAR)
        && !cell.node.has(flag::SECRET|flag::UNDRAWN))
    }) {
        build.node.flags |= flag::FOLDED_CELLS;
    }
    name.clear();
    build.node.shown = None;
    for piece in build.children.drain(..) {
        if let Piece::Node(cell) = piece {
            if !name.is_empty() {
                name.push_str(ROW_BAR);
            }
            name.push_str(&cell.node.name);
        }
    }
}

/// Gives a nameless field the text just before it as a hint: the text node in front of it, or
/// the cell in front of its cell.
fn hint_from_neighbours(children: &mut [Piece]) {
    for index in 1..children.len() {
        let (before, after) = children.split_at_mut(index);
        let before = match &before[index - 1] {
            Piece::Text { text, .. } => text.as_str(),
            Piece::Node(node) if node.children.is_empty() => &*node.node.name,
            Piece::Node(_) => "",
        };
        if before.is_empty() {
            continue;
        }
        let Piece::Node(node) = &mut after[0] else {
            continue;
        };
        let target = if needs_hint(node) {
            Some(node)
        } else if let [Piece::Node(only)] = node.children.as_mut_slice()
            && needs_hint(only)
        {
            Some(only)
        } else {
            None
        };
        if let Some(target) = target {
            target.node.hint = Some(cut(before, 80).into());
            target.weak_hint = false;
        }
    }
}

fn needs_hint(build: &Build) -> bool {
    let node = &build.node;
    node.name.is_empty() && (node.hint.is_none() || build.weak_hint) && node.kind.is(Kind::FIELD)
}

/// What the DOM says about a control without a name: its title, the picture inside it, its
/// icon class, its id.
fn anchor_url(dom: &DomDoc<'_, '_>, index: u32) -> Option<Box<str>> {
    if !matches!(dom.tag(index), "A" | "AREA") {
        return None;
    }
    let value = dom.attribute(index, dom.keys.href)?;
    let base = dom.snapshot.string(dom.document.base_url);
    if value.len() > 8192 || base.len() > 8192 {
        return None;
    }
    let target = url::Url::parse(base).ok()?.join(value).ok()?;
    Some(target.as_str().into())
}

fn dom_hint(dom: &DomDoc<'_, '_>, node: u32) -> Option<String> {
    let keys = dom.keys;
    let own = |name: i32| {
        dom.attribute(node, name)
            .filter(|value| !value.trim().is_empty())
    };
    if let Some(title) = own(keys.title).or_else(|| own(keys.placeholder)) {
        return Some(hint_text(title));
    }
    for inner in dom.descendants(node).take(40) {
        let attribute = |name: i32| {
            dom.attribute(inner, name)
                .filter(|value| !value.trim().is_empty())
        };
        match dom.tag(inner) {
            "IMG" | "image" => {
                if let Some(alt) = attribute(keys.alt) {
                    return Some(hint_text(alt));
                }
                if let Some(file) = attribute(keys.src)
                    .or_else(|| attribute(keys.href))
                    .and_then(picture_name)
                {
                    return Some(file);
                }
            }
            "use" => {
                if let Some(icon) = attribute(keys.href).and_then(|href| href.rsplit('#').next()) {
                    return Some(hint_text(icon));
                }
            }
            _ => {
                if let Some(class) = attribute(keys.class)
                    && let Some(icon) = class.split_whitespace().find(|part| names_an_icon(part))
                {
                    return Some(hint_text(icon));
                }
            }
        }
    }
    if let Some(class) = own(keys.class)
        && let Some(icon) = class.split_whitespace().find(|part| names_an_icon(part))
    {
        return Some(hint_text(icon));
    }
    own(keys.href).and_then(page_name)
}

/// The last thing to go by: what the page's author called the element.
fn dom_label(dom: &DomDoc<'_, '_>, node: u32) -> Option<String> {
    let keys = dom.keys;
    let own = |name: i32| {
        dom.attribute(node, name)
            .filter(|value| !value.trim().is_empty())
    };
    own(keys.id)
        .or_else(|| own(keys.name))
        .filter(|label| !is_generated(label))
        .map(hint_text)
}

/// Whether a class says which icon it is, such as `icon-pencil` or `fa-trash`, rather than
/// only that it is one.
fn names_an_icon(class: &str) -> bool {
    ["icon-", "ico-", "fa-", "bi-", "glyphicon-", "mdi-", "-icon"]
        .iter()
        .any(|mark| class.contains(mark))
}

/// The last path segment of an address, without its query.
fn last_segment(address: &str) -> Option<&str> {
    if address.starts_with("data:") || address.starts_with("javascript:") {
        return None;
    }
    let path = address.split(['?', '#']).next().unwrap_or("");
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    (!name.is_empty()).then_some(name)
}

/// What the file of a picture is called, when that is a word or two an author chose:
/// `heart` for `/icons/heart.svg`, `arrow left` for `arrow-left.png`. Never the file name
/// itself, and nothing for a name a machine made (`25388.png`, `2577446_261126095423.jpg`)
/// or that is not a file at all.
fn picture_name(address: &str) -> Option<String> {
    let (stem, extension) = last_segment(address)?.rsplit_once('.')?;
    (!extension.is_empty()).then(|| words_of(stem)).flatten()
}

/// The word an address ends in, for a link that says nothing else: `photo` for
/// `/place/1640249712/photo?from=map`. Nothing for a number, a generated name or a file.
fn page_name(address: &str) -> Option<String> {
    let last = last_segment(address)?;
    (!last.contains('.')).then(|| words_of(last)).flatten()
}

/// `text` as the few plain words it is made of, or nothing when it is not: at most three words
/// of letters, none longer than twelve, with `-`, `_` or `.` between them.
fn words_of(text: &str) -> Option<String> {
    const WORDS: usize = 3;
    const LETTERS: usize = 12;
    let words: Vec<&str> = text
        .split(['-', '_', '.'])
        .filter(|word| !word.is_empty())
        .collect();
    let plain =
        |word: &&str| word.chars().all(char::is_alphabetic) && word.chars().count() <= LETTERS;
    (!words.is_empty() && words.len() <= WORDS && words.iter().all(plain))
        .then(|| hint_text(&words.join(" ")))
}

/// Whether an id or a field name looks made by a machine rather than chosen by an author: it
/// carries a number of three or more digits (`ordCnt_199519618`, `input_search1796351625467`)
/// or the marks of a generated id (`:r1a:`).
fn is_generated(label: &str) -> bool {
    label.chars().filter(char::is_ascii_digit).count() >= 3 || label.contains(':')
}

/// Whether elements of this tag (in upper case) run in a line of text by default.
fn runs_in_line(tag: &str) -> bool {
    matches!(
        tag,
        "SPAN"
            | "A"
            | "B"
            | "I"
            | "U"
            | "S"
            | "EM"
            | "STRONG"
            | "SMALL"
            | "LABEL"
            | "ABBR"
            | "CITE"
            | "Q"
            | "FONT"
    )
}

/// Whether the field is one whose value must never be written: a password, a one-time code, a
/// card number or its security code, or a field whose text the page draws as dots.
pub(crate) fn is_secret(dom: &DomDoc<'_, '_>, layout: Option<&DocLayout>, node: u32) -> bool {
    let keys = dom.keys;
    let password = dom
        .attribute(node, keys.kind)
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("password"));
    password
        || dom
            .attribute(node, keys.autocomplete)
            .is_some_and(secret_autocomplete)
        || layout.is_some_and(|layout| layout.flags(node) & MASKED != 0)
}

/// Whether an `autocomplete` value names a secret.
pub(crate) fn secret_autocomplete(value: &str) -> bool {
    value.split_ascii_whitespace().any(|token| {
        [
            "current-password",
            "new-password",
            "one-time-code",
            "cc-number",
            "cc-csc",
        ]
        .iter()
        .any(|secret| token.eq_ignore_ascii_case(secret))
    })
}

/// White space collapsed to single spaces and trimmed, cut at [`MAX_TEXT_CHARS`].
pub(crate) fn clean(text: &str) -> String {
    squeezed(text, MAX_TEXT_CHARS)
}

/// A hint as a line says it: text of an attribute the page wrote, on one line, 80 characters
/// at most.
fn hint_text(text: &str) -> String {
    cut(&squeezed(text, 80), 80)
}

/// White space collapsed to single spaces and trimmed, cut after the word that passes `max`
/// characters. A control character that is not white space (ESC, BEL, NUL) stays: whoever
/// writes the text into a result writes it as `\u{..}` by the rule for page text
/// (`nb_api::page_char`), so a reader sees that the page put it there.
fn squeezed(text: &str, max: usize) -> String {
    let mut out = String::with_capacity(text.len().min(256));
    let mut chars = 0;
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
            chars += 1;
        }
        out.push_str(word);
        chars += word.chars().count();
        if chars >= max {
            break;
        }
    }
    out
}

/// A text to look for, ignoring case and how white space runs.
pub(crate) struct Needle {
    /// The page may itself contain the middle dots a model copied from the outline.
    folded: String,
    /// A second spelling for names where the outline inserted the separators.
    unmarked: Option<String>,
    chars: usize,
}

impl Needle {
    pub fn new(text: &str) -> Self {
        let folded = clean(text).to_lowercase();
        let mark = PART.trim();
        let unmarked = if folded.split_whitespace().any(|word| word == mark) {
            let words = folded
                .split_whitespace()
                .filter(|word| *word != mark)
                .collect::<Vec<_>>();
            (!words.is_empty()).then(|| words.join(" "))
        } else {
            None
        };
        Self {
            chars: folded.chars().count(),
            folded,
            unmarked,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.folded.is_empty()
    }

    /// How many characters the text has.
    pub fn chars(&self) -> usize {
        self.chars
    }

    /// Where `text` holds the needle, counted in characters.
    pub fn found_in(&self, text: &str) -> Option<usize> {
        // Avoid allocating a lowercase copy for the usual case.
        if let Some(at) = text.find(&self.folded) {
            return Some(text[..at].chars().count());
        }
        let lower;
        let haystack = if text.chars().any(char::is_uppercase) {
            lower = text.to_lowercase();
            if let Some(at) = lower.find(&self.folded) {
                return Some(lower[..at].chars().count());
            }
            &lower
        } else {
            text
        };
        let at = haystack.find(self.unmarked.as_deref()?)?;
        Some(haystack[..at].chars().count())
    }

    pub fn is_in(&self, text: &str) -> bool {
        self.found_in(text).is_some()
    }

    /// Whether either spelling is the entire name.
    pub fn is(&self, text: &str) -> bool {
        let matches = |name: &str| name == self.folded || Some(name) == self.unmarked.as_deref();
        matches(text) || (text.chars().any(char::is_uppercase) && matches(&text.to_lowercase()))
    }

    /// Whether the page shows the text: in one line of the outline, or across lines when its
    /// words break where the lines do. What counts is what the page says (names, text, and
    /// values nobody can enter), not what was entered into its fields: a wait for a text
    /// must not be over because the agent typed that text.
    pub fn shown_by(&self, tree: &Tree) -> bool {
        if self.folded.is_empty() {
            return true;
        }
        let in_a_line = tree.nodes.iter().any(|node| {
            self.is_in(&node.name) || node.shown_value().is_some_and(|value| self.is_in(value))
        });
        in_a_line || self.is_in(&tree.shown_text())
    }
}

/// At most `max` characters of `text`, with `…` when something was cut.
pub(crate) fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        None => text.to_owned(),
        Some((end, _)) => format!("{}…", &text[..end]),
    }
}

fn flatten(piece: Piece, parent: u32, depth: u16, out: &mut Vec<Node>) {
    let index = u32::try_from(out.len()).unwrap_or(NO_NODE);
    match piece {
        Piece::Text {
            text,
            backend,
            frame,
            parts,
            ..
        } => out.push(Node {
            parent,
            end: index + 1,
            depth,
            frame,
            level: 0,
            role: Cow::Borrowed("text"),
            kind: Kind::of("text"),
            flags: flag::TEXT,
            name: text.into(),
            shown: parts.map(Into::into),
            options: 0,
            value: None,
            hint: None,
            href: None,
            anchor: None,
            backend,
            rect: Rect::NONE,
            place: Place::Unknown,
            hidden: [0; 3],
        }),
        Piece::Node(build) => {
            let Build {
                mut node, children, ..
            } = *build;
            node.parent = parent;
            node.depth = depth;
            out.push(node);
            for child in children {
                flatten(child, index, depth.saturating_add(1), out);
            }
            let end = u32::try_from(out.len()).unwrap_or(NO_NODE);
            out[index as usize].end = end;
        }
    }
}

/// How a bot check or a block page is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    /// The title of the top document, whole.
    Title(&'static str),
    /// Words in the text of a short page ([`SHORT_PAGE`]).
    Text(&'static str),
    /// A frame in view whose address holds `path` and does not hold `unless` (empty: nothing
    /// excepts it).
    Frame {
        path: &'static str,
        unless: &'static str,
    },
}

/// The bot checks and block pages the outline knows: whose it is, how it is known, and the
/// recorded page (`testdata/pages`) that shows it. A page that only carries a check nobody
/// sees is none: the badge of an invisible reCAPTCHA (`size=invisible`) and the invisible
/// hCaptcha are excepted, and a frame that is not in view does not count.
///
/// Not in the table, because no page shows it: how the server answered for the top document
/// ([`Answered`]), which the model of the tab keeps.
pub(crate) const CHALLENGES: [(&str, Mark, &str); 10] = [
    (
        "Cloudflare",
        Mark::Title("Just a moment..."),
        "real-bot-check-title",
    ),
    (
        "Cloudflare",
        Mark::Title("잠시만 기다리십시오…"),
        "real-bot-check-cloudflare",
    ),
    (
        "Cloudflare",
        Mark::Frame {
            path: "/cdn-cgi/challenge-platform/",
            unless: "",
        },
        "real-turnstile-form",
    ),
    (
        "reCAPTCHA",
        Mark::Frame {
            path: "/recaptcha/api2/anchor",
            unless: "size=invisible",
        },
        "real-recaptcha-checkbox",
    ),
    (
        "reCAPTCHA",
        Mark::Frame {
            path: "/recaptcha/enterprise/anchor",
            unless: "size=invisible",
        },
        "real-recaptcha-enterprise",
    ),
    (
        "reCAPTCHA",
        Mark::Frame {
            path: "/recaptcha/api2/bframe",
            unless: "",
        },
        "real-recaptcha-challenge",
    ),
    (
        "reCAPTCHA",
        Mark::Frame {
            path: "/recaptcha/enterprise/bframe",
            unless: "",
        },
        "real-recaptcha-enterprise-challenge",
    ),
    (
        "hCaptcha",
        Mark::Frame {
            path: "/static/hcaptcha.html",
            unless: "checkbox-invisible",
        },
        "real-hcaptcha",
    ),
    (
        "Naver",
        Mark::Text("접속이 일시적으로 제한되었습니다"),
        "real-block-page",
    ),
    (
        "Naver",
        Mark::Text("보안 확인을 완료해 주세요"),
        "real-captcha-question",
    ),
];

/// The header Cloudflare puts on the answer that carries a challenge, and its value there.
pub(crate) const CHALLENGE_HEADER: (&str, &str) = ("cf-mitigated", "challenge");

/// How the server answered for the top document of a tab, as far as a bot check shows in the
/// answer. A page that came without an answer the driver saw (out of a cache, back from the
/// history) has none: status 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Answered {
    pub status: u16,
    /// The answer had [`CHALLENGE_HEADER`].
    pub challenge: bool,
}

impl Answered {
    /// Whose check the page is by its answer alone: one of the statuses a refusal comes with
    /// together with the header of a challenge. Known in whatever language the page is
    /// written; its title is known in two.
    pub fn check(self) -> Option<&'static str> {
        (matches!(self.status, 403 | 429 | 503) && self.challenge).then_some("Cloudflare")
    }
}

/// A block page says little: a page of more nodes than this is not taken for one by its words.
const SHORT_PAGE: usize = 60;

/// Whose bot check the frame at `address` is, when it is one.
pub(crate) fn check_frame(address: &str) -> Option<&'static str> {
    CHALLENGES.iter().find_map(|&(whose, mark, _)| match mark {
        Mark::Frame { path, unless }
            if address.contains(path) && (unless.is_empty() || !address.contains(unless)) =>
        {
            Some(whose)
        }
        _ => None,
    })
}

/// The landmarks of what a site puts around every page: its header, menus, sidebars and
/// footer. A sign-in box there is offered on every page and asks nothing of the task at hand.
const CHROME: [&str; 4] = ["banner", "navigation", "complementary", "contentinfo"];

impl Tree {
    /// Whether the page asks for a secret where a reader sees it: a secret field in view that
    /// can be filled, and that is not inside the page's header, menus, sidebars or footer
    /// ([`CHROME`]). A field out of view, not drawn or disabled does not count, nor does a
    /// sign-in box in the header of a site.
    pub fn asks_for_a_secret(&self) -> bool {
        let in_chrome = |node: &Node| {
            let mut at = node.parent;
            while let Some(parent) = self.nodes.get(at as usize) {
                if CHROME.contains(&&*parent.role) {
                    return true;
                }
                at = parent.parent;
            }
            false
        };
        self.nodes.iter().any(|node| {
            node.has(flag::SECRET)
                && node.place == Place::InView
                && !node.has(flag::DISABLED)
                && !in_chrome(node)
        })
    }

    /// Whose bot check or block page the tab shows, when it looks like one: see
    /// [`CHALLENGES`]. The frame of a check counts while it is in view.
    pub fn check(&self) -> Option<&'static str> {
        let in_view = |&&(frame_element, frame, _): &&(BackendNodeId, u16, &str)| {
            self.nodes.iter().any(|node| {
                node.has(flag::CHALLENGE)
                    && node.backend == frame_element
                    && node.frame == frame
                    && node.place == Place::InView
            })
        };
        let framed = self.checks.iter().find(in_view);
        framed.map(|&(_, _, whose)| whose).or(self.page_check)
    }

    /// Whose bot check or block page the page itself is, by the title of its top document or
    /// by its words.
    fn page_check_of(&self, title: &str) -> Option<&'static str> {
        let title = title.trim();
        let short = self.nodes.len() <= SHORT_PAGE;
        let says = |words: &str| self.nodes.iter().any(|node| node.name.contains(words));
        CHALLENGES.iter().find_map(|&(whose, mark, _)| match mark {
            Mark::Title(known) if title == known => Some(whose),
            Mark::Text(words) if short && says(words) => Some(whose),
            _ => None,
        })
    }

    /// Where the DOM node `node` of the document `doc` is in the tree, if it is in it.
    pub fn index_of(&self, node: BackendNodeId, doc: u64) -> Option<usize> {
        let in_doc = |frame: u16| {
            let frame = self.frames.get(usize::from(frame));
            frame.is_some_and(|frame| frame.doc == doc)
        };
        let found = |at: &Node| at.backend == node && in_doc(at.frame);
        self.nodes.iter().position(found)
    }

    /// Says where every node is: `layouts` holds the layout of each frame's document, in the
    /// order of [`Tree::frames`], and `view` is the viewport in page coordinates.
    pub fn place(&mut self, layouts: &[Option<&DocLayout>], view: Rect) {
        // The clipper each clipped node was cut off by, as (frame, DOM node), and on which side.
        let mut clipped: Vec<(u32, BackendNodeId, usize)> = Vec::new();
        // Where the subtree of the last control that is not drawn ends.
        let mut undrawn_until = 0;
        for index in 0..self.nodes.len() {
            let node = &self.nodes[index];
            let inherited = match self.nodes.get(node.parent as usize) {
                Some(parent) => parent.place,
                None => Place::InView,
            };
            let layout = layouts.get(usize::from(node.frame)).copied().flatten();
            let dom_node = layout.and_then(|layout| layout.node(node.backend));
            let (rect, place) = match (layout, dom_node) {
                (Some(layout), Some(dom_node)) => {
                    // A label that only screen readers get is where its one-pixel box is: it
                    // says what the icon drawn there means.
                    let label = label_box(layout, dom_node).filter(|_| node.has(flag::TEXT));
                    let (rect, dom_node) = match label {
                        Some(label) => (label, layout.clipper(dom_node)),
                        None => (layout.rect(dom_node), dom_node),
                    };
                    if rect.is_some() && rect.has_area() {
                        let visible = rect.intersect(&layout.clip(dom_node));
                        if !visible.has_area() {
                            let (by, side) = clipped_by(layout, dom_node, rect);
                            if inherited != Place::Clipped {
                                clipped.push((u32::try_from(index).unwrap_or(NO_NODE), by, side));
                            }
                            (rect, Place::Clipped)
                        } else if visible.intersect(&view).has_area() {
                            (rect, Place::InView)
                        } else if visible.y1 <= view.y0 {
                            (rect, Place::Above)
                        } else if visible.y0 >= view.y1 {
                            (rect, Place::Below)
                        } else {
                            (rect, Place::Aside)
                        }
                    } else {
                        (rect, inherited)
                    }
                }
                _ => (Rect::NONE, inherited),
            };
            if node.has(flag::UNDRAWN) {
                undrawn_until = undrawn_until.max(node.end as usize);
            }
            let place = if index < undrawn_until {
                Place::Unknown
            } else {
                place
            };
            let node = &mut self.nodes[index];
            node.rect = rect;
            node.place = place;
            node.hidden = [0; 3];
        }
        for (index, by, side) in clipped {
            let holder = self.holder_of(index, by);
            if let Some(holder) = self.nodes.get_mut(holder as usize) {
                holder.hidden[side] = holder.hidden[side].saturating_add(1);
            }
        }
    }

    /// The node whose line counts what was clipped away from `index` by the element `by`: that
    /// element when it has a line, the frame when the frame's own edge clipped, else the
    /// parent.
    fn holder_of(&self, index: u32, by: BackendNodeId) -> u32 {
        let frame = self.nodes[index as usize].frame;
        let parent = self.nodes[index as usize].parent;
        let mut at = parent;
        while let Some(node) = self.nodes.get(at as usize) {
            let found = if by == 0 {
                node.role == "iframe"
            } else {
                node.frame == frame && node.backend == by
            };
            if found {
                return at;
            }
            at = node.parent;
        }
        parent
    }

    /// The box that says where a node is: its own, else that of the first thing inside it that
    /// has one, else, for a run of text, that of the element that holds it.
    pub fn boxed(&self, index: usize) -> Option<&Node> {
        let node = &self.nodes[index];
        let end = (node.end as usize).min(self.nodes.len());
        self.nodes[index..end]
            .iter()
            .find(|node| node.rect.is_some() && node.rect.has_area())
            .or_else(|| {
                let parent = self
                    .nodes
                    .get(node.parent as usize)
                    .filter(|_| node.has(flag::TEXT))?;
                (parent.rect.is_some() && parent.rect.has_area()).then_some(parent)
            })
    }

    /// Everything the page shows, in order, with single spaces in between: for finding a
    /// text that runs over more than one line of the outline.
    fn shown_text(&self) -> String {
        let mut out = String::new();
        for node in &self.nodes {
            for text in [Some(&*node.name), node.shown_value()]
                .into_iter()
                .flatten()
            {
                if text.is_empty() {
                    continue;
                }
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(text);
            }
        }
        out
    }

    /// The text under `index`, in order, with single spaces between the runs: what a person
    /// reads in that part of the page, cut at `max_chars`.
    pub fn text_under(&self, index: usize, max_chars: usize) -> String {
        let mut out = String::new();
        let end = (self.nodes[index].end as usize).min(self.nodes.len());
        for node in &self.nodes[index..end] {
            // A landmark's name is a label, not text of the page.
            if node.name.is_empty() || node.kind.is(Kind::LANDMARK | Kind::SCOPE) {
                continue;
            }
            let repeats = self.nodes.get(node.parent as usize).is_some_and(|parent| {
                parent.parent != NO_NODE && parent.name.contains(&*node.name)
            });
            if repeats && !std::ptr::eq(node, &raw const self.nodes[index]) {
                continue;
            }
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&node.name);
            if out.len() > max_chars.saturating_mul(4) {
                break;
            }
        }
        cut(&out, max_chars)
    }
}

/// The element that cut `node` off, as its DOM id (0 for the frame's own edge), and the side
/// the node is on: 0 above, 1 below, 2 beside.
fn clipped_by(layout: &DocLayout, node: u32, rect: Rect) -> (BackendNodeId, usize) {
    let mut clipper = layout.clipper(node);
    let nearest = clipper;
    let mut found = None;
    while clipper != NO_NODE {
        let outer = layout.rect(clipper);
        if outer.is_some() && !outer.intersect(&rect).has_area() {
            found = Some(clipper);
            break;
        }
        clipper = layout.clipper(clipper);
    }
    let by = found.or((nearest != NO_NODE).then_some(nearest));
    let outer = match by {
        Some(by) => layout.rect(by),
        None => layout.clip(node),
    };
    let side = if rect.y1 <= outer.y0 + 0.5 {
        0
    } else if rect.y0 >= outer.y1 - 0.5 {
        1
    } else {
        2
    };
    (by.and_then(|by| layout.backend(by)).unwrap_or(0), side)
}

#[cfg(test)]
mod tests {
    use super::{
        CHALLENGES, Mark, Needle, check_frame, is_generated, mark_parts, page_name, picture_name,
        spaced,
    };

    #[test]
    fn a_select_counts_options_across_groups_and_limits_the_whole_menu() {
        use super::{Answered, AxTree, FrameSource, MAX_OPTIONS, Rect, build, flag};
        use crate::find::{Query, search};
        use nb_api::tools::ExtractWhat;
        use serde_json::json;

        let options: Vec<_> = (0..MAX_OPTIONS).map(|i| format!("option{i}")).collect();
        let mut nodes = vec![
            json!({"nodeId":"root","childIds":["menu"]}),
            json!({"nodeId":"menu","role":{"value":"combobox"},"backendDOMNodeId":1,"childIds":["popup"]}),
            json!({"nodeId":"popup","role":{"value":"MenuListPopup"},"childIds":["first","group","last"]}),
            json!({"nodeId":"first","role":{"value":"option"},"name":{"value":"First"}}),
            json!({"nodeId":"group","role":{"value":"group"},"name":{"value":"Fruit"},"childIds":options}),
            json!({"nodeId":"last","role":{"value":"option"},"name":{"value":"Last"}}),
        ];
        for (index, id) in options.iter().enumerate() {
            nodes.push(json!({"nodeId":id,"role":{"value":"option"},"name":{"value":id},"backendDOMNodeId":index+2}));
        }
        let raw = json!({"nodes":nodes}).to_string();
        let ax: AxTree<'_> = serde_json::from_str(&raw).unwrap();
        let tree = build(
            &[FrameSource {
                id: "page".into(),
                doc: 1,
                ax: Some(&ax),
                dom: None,
                layout: None,
                children: Vec::new(),
                left_out: Vec::new(),
            }],
            Rect::new(0.0, 0.0, 800.0, 600.0),
            Answered::default(),
        );
        assert_eq!(usize::from(tree.nodes[0].options), MAX_OPTIONS + 2);
        let query = Query::new(&serde_json::from_value(json!({"role":"option"})).unwrap());
        let matches = search(&tree, None, &query, MAX_OPTIONS + 2);
        assert_eq!(matches.hits.len(), MAX_OPTIONS);
        for hit in matches.hits {
            assert_eq!(hit.target, 0);
            assert!(!tree.nodes[hit.node as usize].has(flag::REFABLE | flag::CONTROL));
        }
        let form =
            crate::extract::content(&tree, 0..tree.nodes.len(), ExtractWhat::Form, &mut |_| {
                nb_api::Ref(1)
            });
        assert_eq!(form.matches("- option ").count(), MAX_OPTIONS);
        assert!(form.contains("group \"Fruit\"") && form.contains("… 2 more options"));
        assert!(!form.contains("Last"));
    }

    /// A hint is a word an author chose, never the name of a file or an id a machine made.
    /// The cases are hints real pages gave.
    #[test]
    fn a_hint_is_a_word_and_never_a_file_name_or_a_generated_id() {
        for (address, name) in [
            ("/icons/heart.svg", Some("heart")),
            (
                "https://cdn.example/img/arrow-left.png?v=3",
                Some("arrow left"),
            ),
            (
                "/static/booking_category_pc.png",
                Some("booking category pc"),
            ),
            // Naver Map's tiles and pictures, Yes24's banner.
            ("https://map.example/tiles/25388.png", None),
            ("/upload/2578561_261124125345.jpg", None),
            ("/banner/GNB_2x_360x224_cgv.svg", None),
            ("/a/very_long_generated_name_of_a_picture.png", None),
            ("data:image/svg+xml,%3Csvg%3E%3C/svg%3E", None),
            ("/place/photo", None),
        ] {
            assert_eq!(picture_name(address).as_deref(), name, "{address}");
        }
        for (address, name) in [
            ("/place/1640249712/photo?from=map", Some("photo")),
            ("https://shop.example/cart/", Some("cart")),
            ("/place/1640249712", None),
            ("/files/report.pdf", None),
            ("javascript:void(0)", None),
        ] {
            assert_eq!(page_name(address).as_deref(), name, "{address}");
        }
        for (label, generated) in [
            ("ordCnt_199519618", true),
            ("input_search1796351625467", true),
            (":r1a:", true),
            ("_pcmap_list_scroll_container", false),
            ("stat_gb", false),
            ("search.tab1", false),
        ] {
            assert_eq!(is_generated(label), generated, "{label}");
        }
    }

    /// The parts a name is drawn in are marked in the name as it is, whatever white space the
    /// two have, and the name without the marks is the name.
    #[test]
    fn the_parts_of_a_name_are_marked_without_changing_what_it_says() {
        for (name, parts, marked) in [
            (
                "노들섬 복합문화공간",
                "노들섬 · 복합문화공간",
                "노들섬 · 복합문화공간",
            ),
            // The name has a space the text does not have, and the other way round.
            (
                "최적 19분 오전 11:54 도착 상세보기",
                "최적19분 · 오전 11:54 도착",
                "최적 19분 · 오전 11:54 도착 상세보기",
            ),
            (
                "사진 노들서가문화시설",
                "노들서가 · 문화시설",
                "사진 노들서가 · 문화시설",
            ),
            // The run begins where an earlier part of the name only looks like it.
            ("도보 도보 4분", "도보 · 4분", "도보 도보 · 4분"),
            // Not a run of the name: nothing changes.
            ("길찾기 열기", "출발 · 도착", "길찾기 열기"),
            ("노들섬", " · ", "노들섬"),
        ] {
            let mut shown = name.to_owned();
            mark_parts(&mut shown, parts);
            assert_eq!(shown, marked, "{name} / {parts}");
            let tight = |text: &str| -> String {
                text.chars()
                    .filter(|c| !c.is_whitespace() && *c != '·')
                    .collect()
            };
            assert_eq!(tight(&shown), tight(name), "{name} / {parts}");
        }
    }

    /// A text copied from a line with its marks is found in the name, which has none.
    #[test]
    fn a_text_is_found_with_or_without_the_marks_between_parts() {
        let name = "모래내 커피로스터스 역삼점 간편결제 주문 카페,디저트";
        for text in [
            "모래내 커피로스터스 역삼점 · 간편결제 · 주문 · 카페,디저트",
            "역삼점 · 간편결제",
            "역삼점 간편결제",
        ] {
            assert!(Needle::new(text).is_in(name), "{text}");
        }
        assert!(Needle::new("모래내 커피로스터스 역삼점 · 간편결제 · 주문 · 카페,디저트").is(name));
        // A site can itself use a middle dot in a status line. Preserve that spelling.
        let status = Needle::new("오전 · 이벤트 INPUT");
        assert_eq!(status.found_in("선택: 오전 · 이벤트 input"), Some(4));
        assert!(status.is("오전 · 이벤트 input"));
        assert!(status.is("오전 이벤트 input"));
        assert!(!status.is("오전 이벤트 input X"));
        // The mark alone is looked for as it is.
        assert!(Needle::new("·").is_in("가 · 나") && !Needle::new("·").is_in(name));
    }

    /// Which frames are a bot check, by the addresses real ones have, and which only belong
    /// to one that asks nobody anything.
    #[test]
    fn the_frame_of_a_bot_check_is_known_by_its_address() {
        for (address, whose) in [
            (
                "https://challenges.cloudflare.com/cdn-cgi/challenge-platform/h/g/turnstile/f/ov2/av0/rch/abc/0x4AAAA/light/fbE/new/normal?lang=auto",
                Some("Cloudflare"),
            ),
            (
                "https://www.google.com/recaptcha/api2/anchor?ar=1&k=6Lc&co=aHR0&hl=ko&size=normal&cb=x",
                Some("reCAPTCHA"),
            ),
            (
                "https://www.recaptcha.net/recaptcha/enterprise/anchor?ar=1&k=6Lc&size=normal",
                Some("reCAPTCHA"),
            ),
            (
                "https://www.google.com/recaptcha/api2/bframe?hl=ko&v=x&k=6Lc",
                Some("reCAPTCHA"),
            ),
            (
                "https://newassets.hcaptcha.com/captcha/v1/abc/static/hcaptcha.html#frame=checkbox&id=0x",
                Some("hCaptcha"),
            ),
            // The badge of a check nobody sees.
            (
                "https://www.google.com/recaptcha/api2/anchor?ar=1&k=6Lc&size=invisible&cb=x",
                None,
            ),
            (
                "https://newassets.hcaptcha.com/captcha/v1/abc/static/hcaptcha.html#frame=checkbox-invisible",
                None,
            ),
            ("https://www.youtube.com/embed/abc", None),
            ("about:blank", None),
        ] {
            assert_eq!(check_frame(address), whose, "{address}");
        }
        // Every row has a page of its own to show it.
        let mut pages: Vec<&str> = CHALLENGES.iter().map(|&(_, _, page)| page).collect();
        pages.sort_unstable();
        pages.dedup();
        assert_eq!(pages.len(), CHALLENGES.len());
        let titles = CHALLENGES
            .iter()
            .filter(|(_, mark, _)| matches!(mark, Mark::Title(_)))
            .count();
        assert_eq!(titles, 2);
    }

    #[test]
    fn a_name_takes_the_gaps_of_the_text_that_says_the_same() {
        // The name the browser made, the text read from the page, whether the name says the
        // text, and the name afterwards.
        let cases = [
            (
                "운영 중21:00에 운영 종료",
                "운영 중 21:00에 운영 종료",
                true,
                "운영 중 21:00에 운영 종료",
            ),
            // A part of the name: a picture's description stands before it.
            (
                "사진 노들서가문화시설",
                "노들서가 문화시설",
                true,
                "사진 노들서가 문화시설",
            ),
            (
                "노들섬복합문화공간 열기",
                "노들섬 복합문화공간",
                true,
                "노들섬 복합문화공간 열기",
            ),
            // The name has the gaps and the text does not: only the repetition goes.
            (
                "날씨 흐림 7° 기온",
                "날씨흐림 7°기온",
                true,
                "날씨 흐림 7° 기온",
            ),
            // A label that says something else than what the button shows.
            ("길찾기 열기", "출발 도착", false, "길찾기 열기"),
            ("노들섬", "", false, "노들섬"),
        ];
        for (name, text, says, after) in cases {
            let mut named = name.to_owned();
            assert_eq!(spaced(&mut named, text), says, "{name} / {text}");
            assert_eq!(named, after, "{name} / {text}");
        }
    }
}
