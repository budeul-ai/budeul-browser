//! Where things are. `DOMSnapshot.captureSnapshot` gives every node's box in the coordinates of
//! its own document; this module turns them into page coordinates (those of the tab's top
//! document) and works out what clips each node: scroll containers and the frames around it.

use std::collections::HashMap;

use nb_cdp::protocol::dom::BackendNodeId;
use nb_cdp::protocol::dom_snapshot::{Document, Snapshot};

/// The computed styles a capture asks for, in the order [`DocLayout`] reads them.
pub(crate) const COMPUTED_STYLES: [&str; 9] = [
    "overflow-x",
    "overflow-y",
    "position",
    "cursor",
    "visibility",
    "-webkit-text-security",
    "opacity",
    "clip-path",
    "clip",
];
/// The columns of [`COMPUTED_STYLES`] that place a node, and the one that masks its text.
const PLACING_STYLES: usize = 4;
const VISIBILITY: usize = 4;
const TEXT_SECURITY: usize = 5;
const OPACITY: usize = 6;
const CLIP_PATH: usize = 7;
const CLIP: usize = 8;

/// A box with its corners, in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub const EVERYWHERE: Rect = Rect {
        x0: f32::NEG_INFINITY,
        y0: f32::NEG_INFINITY,
        x1: f32::INFINITY,
        y1: f32::INFINITY,
    };
    /// A node without a box.
    pub const NONE: Rect = Rect {
        x0: f32::NAN,
        y0: f32::NAN,
        x1: f32::NAN,
        y1: f32::NAN,
    };

    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Rect {
            x0: x,
            y0: y,
            x1: x + width,
            y1: y + height,
        }
    }

    pub fn is_some(&self) -> bool {
        !self.x0.is_nan()
    }

    /// Whether the box covers any area at all.
    pub fn has_area(&self) -> bool {
        self.x1 > self.x0 && self.y1 > self.y0
    }

    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    pub fn intersect(&self, other: &Rect) -> Rect {
        Rect {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        }
    }

    pub fn union(&self, other: &Rect) -> Rect {
        Rect {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    /// Whether `inner` reaches outside this box by more than a pixel.
    pub fn overflown_by(&self, inner: &Rect) -> bool {
        inner.x0 < self.x0 - 1.0
            || inner.y0 < self.y0 - 1.0
            || inner.x1 > self.x1 + 1.0
            || inner.y1 > self.y1 + 1.0
    }
}

/// No node: the value of [`DocLayout::clipper`] for a node nothing clips.
pub(crate) const NO_NODE: u32 = u32::MAX;

/// The node cuts off what overflows it.
pub(crate) const CLIPS: u8 = 1;
/// The node's overflow is `auto` or `scroll`: a person can scroll inside it.
pub(crate) const SCROLLS: u8 = 1 << 1;
/// Something inside reaches outside the node's box.
pub(crate) const OVERFLOWING: u8 = 1 << 2;
/// The node has a click listener of its own, or is a link, a label or a form control.
pub(crate) const CLICKABLE: u8 = 1 << 3;
/// The pointer becomes a hand over the node but not over its parent.
pub(crate) const POINTER: u8 = 1 << 4;
/// The page draws the node's text as dots (`-webkit-text-security`), as bank and card pages
/// do with a PIN field that is not `type=password`.
pub(crate) const MASKED: u8 = 1 << 5;
/// Text in this subtree cannot safely be used as a visible button label.
pub(crate) const HIDDEN_TEXT: u8 = 1 << 6;

/// Indexes into a snapshot's string table of the strings the layout and the outline look for.
/// `-1` where the snapshot does not hold the string.
#[derive(Debug)]
pub(crate) struct Keys {
    visible: i32,
    auto: i32,
    scroll: i32,
    fixed: i32,
    absolute: i32,
    relative: i32,
    sticky: i32,
    pointer: i32,
    none: i32,
    zero: i32,
    empty: i32,
    html: i32,
    body: i32,
    pub kind: i32,
    pub autocomplete: i32,
    pub href: i32,
    pub src: i32,
    pub alt: i32,
    pub title: i32,
    pub id: i32,
    pub class: i32,
    pub name: i32,
    pub placeholder: i32,
    pub multiple: i32,
}

impl Keys {
    pub fn find(snapshot: &Snapshot<'_>) -> Self {
        let mut keys = Keys {
            visible: -1,
            auto: -1,
            scroll: -1,
            fixed: -1,
            absolute: -1,
            relative: -1,
            sticky: -1,
            pointer: -1,
            none: -1,
            zero: -1,
            empty: -1,
            html: -1,
            body: -1,
            kind: -1,
            autocomplete: -1,
            href: -1,
            src: -1,
            alt: -1,
            title: -1,
            id: -1,
            class: -1,
            name: -1,
            placeholder: -1,
            multiple: -1,
        };
        for (index, text) in snapshot.strings.iter().enumerate() {
            let slot = match &*text.0 {
                "visible" => &mut keys.visible,
                "auto" => &mut keys.auto,
                "scroll" => &mut keys.scroll,
                "fixed" => &mut keys.fixed,
                "absolute" => &mut keys.absolute,
                "relative" => &mut keys.relative,
                "sticky" => &mut keys.sticky,
                "pointer" => &mut keys.pointer,
                "none" => &mut keys.none,
                "0" => &mut keys.zero,
                "" => &mut keys.empty,
                "HTML" => &mut keys.html,
                "BODY" => &mut keys.body,
                "type" => &mut keys.kind,
                "autocomplete" => &mut keys.autocomplete,
                "href" => &mut keys.href,
                "src" => &mut keys.src,
                "alt" => &mut keys.alt,
                "title" => &mut keys.title,
                "id" => &mut keys.id,
                "class" => &mut keys.class,
                "name" => &mut keys.name,
                "placeholder" => &mut keys.placeholder,
                "multiple" => &mut keys.multiple,
                _ => continue,
            };
            *slot = i32::try_from(index).unwrap_or(-1);
        }
        keys
    }
}

/// Where a document sits on the page.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Placement {
    /// Added to a document coordinate to get the page coordinate.
    pub dx: f32,
    pub dy: f32,
    /// The part of the page the document can show: everything for the top document, the
    /// visible part of the frame element for a child.
    pub clip: Rect,
}

impl Placement {
    pub const TOP: Placement = Placement {
        dx: 0.0,
        dy: 0.0,
        clip: Rect::EVERYWHERE,
    };
}

/// The boxes of one document's nodes, by the node's index in the snapshot.
#[derive(Debug)]
pub(crate) struct DocLayout {
    index: HashMap<BackendNodeId, u32>,
    backend: Vec<BackendNodeId>,
    /// In page coordinates; [`Rect::NONE`] for a node without a box.
    rect: Vec<Rect>,
    /// The part of the page the node's ancestors let it show.
    clip: Vec<Rect>,
    /// The nearest ancestor that clips the node, or [`NO_NODE`].
    clipper: Vec<u32>,
    flags: Vec<u8>,
    /// Frame elements and the index of the document inside each, for same-process frames.
    child_docs: Vec<(u32, u32)>,
    /// The size of the document's viewport: the window for the top document, the frame
    /// element's content box for a child.
    pub view_width: f32,
    pub view_height: f32,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub content_height: f32,
}

/// What a node passes down: the clip and clipper of its in-flow descendants, and those of its
/// absolutely positioned descendants, which skip clippers that are not positioned themselves.
#[derive(Clone, Copy)]
struct Context {
    flow: (Rect, u32),
    absolute: (Rect, u32),
}

impl DocLayout {
    #[expect(clippy::cast_possible_truncation, reason = "page coordinates fit f32")]
    #[expect(
        clippy::too_many_lines,
        reason = "one pass over the snapshot's columns, which share their cursors"
    )]
    pub fn compute(keys: &Keys, document: &Document, placement: Placement) -> Self {
        let nodes = &document.nodes;
        let count = nodes.backend_node_id.len();
        let mut layout = DocLayout {
            index: HashMap::with_capacity(count),
            backend: nodes.backend_node_id.clone(),
            rect: vec![Rect::NONE; count],
            clip: vec![Rect::EVERYWHERE; count],
            clipper: vec![NO_NODE; count],
            flags: vec![0; count],
            child_docs: Vec::new(),
            view_width: 0.0,
            view_height: 0.0,
            scroll_x: document.scroll_offset_x as f32,
            scroll_y: document.scroll_offset_y as f32,
            content_height: document.content_height as f32,
        };
        for (node, &backend) in nodes.backend_node_id.iter().enumerate() {
            layout.index.insert(backend, as_u32(node));
        }
        for (&node, &doc) in nodes
            .content_document_index
            .index
            .iter()
            .zip(&nodes.content_document_index.value)
        {
            if let Ok(doc) = u32::try_from(doc) {
                layout.child_docs.push((node, doc));
            }
        }
        for &node in &nodes.is_clickable.index {
            if let Some(flags) = layout.flags.get_mut(node as usize) {
                *flags |= CLICKABLE;
            }
        }

        // Styles by node: 0 static, 1 positioned, 2 absolute, 3 fixed; and the pointer.
        let mut position = vec![0u8; count];
        let mut pointer = vec![false; count];
        let rows = &document.layout;
        for (row, &node) in rows.node_index.iter().enumerate() {
            let node = node as usize;
            let (Some(bounds), true) = (rows.bounds.get(row), node < count) else {
                continue;
            };
            let [x, y, width, height] = bounds.0;
            if x.is_nan() || height.is_nan() {
                continue;
            }
            let rect = Rect::new(x + placement.dx, y + placement.dy, width, height);
            if node == 0 {
                layout.view_width = width;
                layout.view_height = height;
            }
            // A node split over several boxes, such as wrapped text, covers all of them.
            layout.rect[node] = if layout.rect[node].is_some() {
                layout.rect[node].union(&rect)
            } else {
                rect
            };
            let styles = rows.styles.get(row);
            let style = |column: usize| styles.get(column).copied().unwrap_or(-1);
            // Any value but `none`. A capture without the column masks nothing, nor does a
            // browser that answers with nothing for a style it does not know.
            let security = style(TEXT_SECURITY);
            if security >= 0 && security != keys.none && security != keys.empty {
                layout.flags[node] |= MASKED;
            }
            // A box can have area even when no glyph is painted. Be
            // conservative about clipping shapes we cannot reconstruct.
            if (style(VISIBILITY) >= 0 && style(VISIBILITY) != keys.visible)
                || (style(OPACITY) >= 0 && style(OPACITY) == keys.zero)
                || (style(CLIP_PATH) >= 0 && style(CLIP_PATH) != keys.none)
                || (style(CLIP) >= 0 && style(CLIP) != keys.auto)
                || (nodes.node_type.get(node) == Some(&3)
                    && (style(VISIBILITY) < 0 || security < 0))
            {
                layout.flags[node] |= HIDDEN_TEXT;
            }
            if styles.len() >= PLACING_STYLES {
                let tag = nodes.node_name.get(node).copied().unwrap_or(-1);
                let is_root = tag == keys.html || tag == keys.body;
                let clips = |overflow: i32| overflow != keys.visible && overflow >= 0;
                if !is_root && (clips(style(0)) || clips(style(1))) {
                    layout.flags[node] |= CLIPS;
                    let scrolls = |overflow: i32| overflow == keys.auto || overflow == keys.scroll;
                    if scrolls(style(0)) || scrolls(style(1)) {
                        layout.flags[node] |= SCROLLS;
                    }
                }
                position[node] = match style(2) {
                    kind if kind < 0 => 0,
                    kind if kind == keys.fixed => 3,
                    kind if kind == keys.absolute => 2,
                    kind if kind == keys.relative || kind == keys.sticky => 1,
                    _ => 0,
                };
                pointer[node] = style(3) == keys.pointer && keys.pointer >= 0;
            }
        }

        let top = Context {
            flow: (placement.clip, NO_NODE),
            absolute: (placement.clip, NO_NODE),
        };
        let mut contexts = vec![top; count];
        for node in 0..count {
            let parent = nodes
                .parent_index
                .get(node)
                .and_then(|&parent| usize::try_from(parent).ok())
                .filter(|&parent| parent < node);
            let inherited = parent.map_or(top, |parent| contexts[parent]);
            if parent.is_some_and(|p| layout.flags[p] & (HIDDEN_TEXT | MASKED) != 0) {
                layout.flags[node] |= HIDDEN_TEXT;
            }
            if let Some(parent) = parent
                && pointer[node]
                && !pointer[parent]
            {
                layout.flags[node] |= POINTER;
            }
            let (clip, clipper) = match position[node] {
                3 => top.flow,
                2 => inherited.absolute,
                _ => inherited.flow,
            };
            layout.clip[node] = clip;
            layout.clipper[node] = clipper;
            let rect = layout.rect[node];
            if rect.is_some()
                && let Some(outer) = layout.rect.get(clipper as usize)
                && outer.overflown_by(&rect)
            {
                layout.flags[clipper as usize] |= OVERFLOWING;
            }
            let own = if layout.flags[node] & CLIPS != 0 && rect.is_some() {
                (clip.intersect(&rect), as_u32(node))
            } else {
                (clip, clipper)
            };
            contexts[node] = Context {
                flow: own,
                absolute: if position[node] == 0 {
                    inherited.absolute
                } else {
                    own
                },
            };
        }
        layout
    }

    pub fn node(&self, backend: BackendNodeId) -> Option<u32> {
        self.index.get(&backend).copied()
    }

    pub fn backend(&self, node: u32) -> Option<BackendNodeId> {
        self.backend.get(node as usize).copied()
    }

    pub fn rect(&self, node: u32) -> Rect {
        self.rect.get(node as usize).copied().unwrap_or(Rect::NONE)
    }

    pub fn clip(&self, node: u32) -> Rect {
        self.clip
            .get(node as usize)
            .copied()
            .unwrap_or(Rect::EVERYWHERE)
    }

    pub fn clipper(&self, node: u32) -> u32 {
        self.clipper.get(node as usize).copied().unwrap_or(NO_NODE)
    }

    pub fn flags(&self, node: u32) -> u8 {
        self.flags.get(node as usize).copied().unwrap_or(0)
    }

    /// The frame element that holds document `doc` of the same snapshot.
    pub fn owner_of(&self, doc: u32) -> Option<u32> {
        self.child_docs
            .iter()
            .find(|&&(_, child)| child == doc)
            .map(|&(owner, _)| owner)
    }

    /// Where the document inside the frame element `owner` sits, given the size of that
    /// document's viewport and its scroll position. The frame's border is taken to be the same
    /// on both sides.
    pub fn placement_inside(&self, owner: u32, child: &Document) -> Option<Placement> {
        let frame = self.rect(owner);
        if !frame.is_some() {
            return None;
        }
        let (width, height) = child
            .layout
            .node_index
            .iter()
            .position(|&node| node == 0)
            .and_then(|row| child.layout.bounds.get(row))
            .map_or((frame.width(), frame.height()), |bounds| {
                (bounds.0[2], bounds.0[3])
            });
        let x = frame.x0 + ((frame.width() - width) / 2.0).max(0.0);
        let y = frame.y0 + ((frame.height() - height) / 2.0).max(0.0);
        #[expect(clippy::cast_possible_truncation, reason = "page coordinates fit f32")]
        let (scroll_x, scroll_y) = (child.scroll_offset_x as f32, child.scroll_offset_y as f32);
        Some(Placement {
            dx: x - scroll_x,
            dy: y - scroll_y,
            clip: self.clip(owner).intersect(&Rect::new(x, y, width, height)),
        })
    }
}

fn as_u32(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(NO_NODE)
}

/// Attribute values and form state of a document's nodes, read from the snapshot in place.
pub(crate) struct DomDoc<'s, 'a> {
    pub snapshot: &'s Snapshot<'a>,
    pub document: &'s Document,
    pub keys: &'s Keys,
}

impl<'s> DomDoc<'s, '_> {
    /// The value of the attribute whose name has the string index `name`.
    pub fn attribute(&self, node: u32, name: i32) -> Option<&'s str> {
        if name < 0 {
            return None;
        }
        self.document
            .nodes
            .attributes
            .get(node as usize)
            .as_chunks::<2>()
            .0
            .iter()
            .find(|pair| pair[0] == name)
            .map(|pair| self.snapshot.string(pair[1]))
    }

    /// The tag in upper case, such as `INPUT`.
    pub fn tag(&self, node: u32) -> &'s str {
        self.document
            .nodes
            .node_name
            .get(node as usize)
            .map_or("", |&name| self.snapshot.string(name))
    }

    /// The current value of an input or a text area.
    pub fn input_value(&self, node: u32) -> Option<&'s str> {
        let values = &self.document.nodes.input_value;
        let at = values.index.binary_search(&node).ok()?;
        values
            .value
            .get(at)
            .map(|&value| self.snapshot.string(value))
    }

    /// The nodes after `node` that are inside it, in document order.
    pub fn descendants(&self, node: u32) -> impl Iterator<Item = u32> + '_ {
        let parents = &self.document.nodes.parent_index;
        let first = node + 1;
        (first..as_u32(parents.len())).take_while(move |&other| {
            parents
                .get(other as usize)
                .and_then(|&parent| u32::try_from(parent).ok())
                .is_some_and(|parent| parent >= node)
        })
    }
}
