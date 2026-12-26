//! Some pages repeat one accessible name for a whole set of buttons and
//! exclude the actual, painted labels from the accessibility tree.

use super::{Builder, Gap, Kind, LABEL_BOX, Node, flag, hint_text, is_secret};
use crate::layout::{DocLayout, HIDDEN_TEXT, MASKED, NO_NODE, OVERFLOWING, SCROLLS};
use std::collections::HashMap;

/// Individual list items and cells are part of the same set of choices.
/// Never combine buttons from different lists, regions or frames.
fn area(nodes: &[Node], button: &Node) -> u32 {
    let mut at = button.parent;
    while let Some(parent) = nodes.get(at as usize) {
        if parent.frame != button.frame
            || parent.kind.is(Kind::SCOPE)
            || matches!(
                &*parent.role,
                "list" | "group" | "toolbar" | "menu" | "radiogroup"
            )
        {
            break;
        }
        at = parent.parent;
    }
    at
}

impl Builder<'_, '_> {
    /// Only inspect the DOM for repeated names. The hint is for display and
    /// search; the accessible name still identifies the ref and the action.
    pub(super) fn distinguish_buttons(&self, nodes: &mut [Node]) {
        let mut groups = HashMap::new();
        for (index, node) in nodes.iter().enumerate() {
            if node.kind.is(Kind::BUTTON)
                && node.has(flag::REFABLE)
                && !node.has(flag::UNDRAWN | flag::SECRET)
                && !node.name.is_empty()
                && node.backend != 0
            {
                let key = (node.frame, area(nodes, node), &*node.name);
                groups.entry(key).or_insert_with(Vec::new).push(index);
            }
        }
        let mut hints = Vec::new();
        for group in groups.into_values().filter(|group| group.len() > 1) {
            let start = hints.len();
            for index in group {
                if let Some(label) = self.button_text(&nodes[index]) {
                    hints.push((index, label));
                }
            }
            if hints[start..].windows(2).all(|pair| pair[0].1 == pair[1].1) {
                hints.truncate(start);
            }
        }
        for (index, label) in hints {
            nodes[index].hint = Some(label.into());
            nodes[index].flags |= flag::BUTTON_LABEL;
        }
    }

    fn button_text(&self, node: &Node) -> Option<String> {
        let frame = self.frames.get(usize::from(node.frame))?;
        let dom = frame.source.dom.as_ref()?;
        let layout = frame.source.layout?;
        let button = layout.node(node.backend)?;
        if frame.secrets.holders.contains_key(&node.backend)
            || is_secret(dom, Some(layout), button)
            || !layout.rect(button).has_area()
        {
            return None;
        }
        let mut text = String::new();
        let mut last = None;
        let nodes = &dom.document.nodes;
        for (count, child) in dom.descendants(button).enumerate() {
            // Never turn an embedded field's value or a second control into
            // a label. Bound the work even for a button around a whole page.
            if count >= 256
                || matches!(
                    dom.tag(child),
                    "INPUT" | "TEXTAREA" | "SELECT" | "BUTTON" | "IFRAME"
                )
                || is_secret(dom, Some(layout), child)
            {
                return None;
            }
            if nodes.node_type.get(child as usize) != Some(&3) || !painted(layout, button, child) {
                continue;
            }
            let run = dom.snapshot.string(*nodes.node_value.get(child as usize)?);
            let backend = layout.backend(child)?;
            if let Some(before) = last
                && self.gap(node.frame, before, backend) != Gap::None
            {
                text.push(' ');
            }
            text.push_str(run);
            last = Some(backend);
            if text.len() > 1024 {
                return None;
            }
        }
        let label = hint_text(&text);
        (!label.is_empty()).then_some(label)
    }
}

/// A text node must be drawn inside the button. Ignore the viewport of a
/// surrounding scroll area: scrolling can bring the whole button into view.
/// A one-pixel clip inside the button, in contrast, hides a screen-reader label.
fn painted(layout: &DocLayout, button: u32, text: u32) -> bool {
    let mut rect = layout.rect(text);
    if layout.flags(text) & (HIDDEN_TEXT | MASKED) != 0
        || !rect.has_area()
        || rect.height() <= LABEL_BOX
        || layout.rect(button).overflown_by(&rect)
    {
        return false;
    }
    let mut clipper = layout.clipper(text);
    while clipper != NO_NODE {
        let outer = layout.rect(clipper);
        // A horizontal strip can move its buttons with a transform instead of
        // native scrolling. Keep choices in the same visible row searchable
        // beyond the left and right edges. A clip inside the button still wins.
        let horizontal_row = layout.flags(clipper) & OVERFLOWING != 0
            && outer.width() >= layout.rect(button).width()
            && rect.y0 >= outer.y0
            && rect.y1 <= outer.y1;
        if outer.width() <= LABEL_BOX && outer.height() <= LABEL_BOX {
            return false;
        }
        if outer.overflown_by(&rect) {
            if clipper >= button
                || (layout.flags(clipper) & SCROLLS == 0 && !horizontal_row)
                || rect.width() > outer.width()
                || rect.height() > outer.height()
            {
                return false;
            }
            // An outer panel clips the strip's viewport, not the offscreen
            // position of an item before the strip has moved into place.
            rect = crate::layout::Rect::new(
                rect.x0.min(outer.x1 - rect.width()).max(outer.x0),
                rect.y0.min(outer.y1 - rect.height()).max(outer.y0),
                rect.width(),
                rect.height(),
            );
        }
        clipper = layout.clipper(clipper);
    }
    true
}

#[cfg(test)]
mod tests;
