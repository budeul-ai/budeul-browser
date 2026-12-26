//! Bounded context for an interactive view. Use only already-visible,
//! sanitized leaf text. No completion inference and no new action refs.

use crate::tree::{Node, Place, flag};

fn plain(node: &Node, index: usize) -> bool {
    node.place == Place::InView
        && node.end as usize == index + 1
        && !node.has(flag::REFABLE | flag::CONTROL | flag::SECRET | flag::EDITABLE | flag::UNDRAWN)
        && node.hint.is_none()
        && node.value.is_none()
        && !node.said().is_empty()
        && node.said().chars().take(121).count() <= 120
}

fn message(node: &Node) -> bool {
    matches!(&*node.role, "paragraph" | "status" | "alert")
}

/// One line following the active button, or following the group of
/// choices containing it. Never walk across a scope or frame boundary.
pub(super) fn following(nodes: &[Node], start: usize, focus: usize, marked: &mut [bool]) {
    let button = &nodes[focus];
    let group = (button.parent as usize)
        .checked_sub(start)
        .and_then(|i| nodes.get(i))
        .filter(|node| node.frame == button.frame && matches!(&*node.role, "group" | "radiogroup"));
    for owner in std::iter::once(button).chain(group) {
        let next = owner.end as usize;
        if let Some(line) = nodes.get(next - start)
            && line.parent == owner.parent
            && line.frame == owner.frame
            && message(line)
            && plain(line, next)
        {
            marked[next - start] = true;
            return;
        }
    }
}

/// A receipt can be a heading and a few paragraphs with no controls.
/// Show the visible set together or omit it, rather than silently dropping
/// the line that qualifies a short result.
pub(super) fn read_only(nodes: &[Node], start: usize, marked: &mut [bool]) {
    let mut lines = [0; 5];
    let mut n = 0;
    let mut budget = 320;
    let mut has_message = false;
    for (i, node) in nodes.iter().enumerate() {
        if node.has(flag::SECRET | flag::EDITABLE | flag::CONTROL)
            || node.frame != nodes[0].frame
            || node.role == "iframe"
        {
            return;
        }
        if !message(node) && node.role != "heading" {
            // An unstructured or labelled fragment might qualify the
            // message. Never turn it into a partial confirmation.
            if !node.said().is_empty() || node.value.is_some() || node.hint.is_some() {
                return;
            }
            continue;
        }
        if n == lines.len() || !plain(node, start + i) {
            return;
        }
        let chars = node.said().chars().count();
        if chars > budget {
            return;
        }
        budget -= chars;
        lines[n] = i;
        n += 1;
        has_message |= message(node);
    }
    if has_message {
        for &index in &lines[..n] {
            marked[index] = true;
        }
    }
}
