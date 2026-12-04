//! The `DOM` domain. Nodes are named by `backendNodeId`, which stays the same for a node as
//! long as its document lives and needs no `DOM.enable`.

use serde::{Deserialize, Serialize};

use super::runtime::{ExecutionContextId, RemoteObject};
use super::{Empty, protocol};

pub type BackendNodeId = i64;

/// A script handle for a node, in the world `execution_context_id`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveNode<'a> {
    pub backend_node_id: BackendNodeId,
    pub execution_context_id: ExecutionContextId,
    pub object_group: &'a str,
}

#[derive(Debug, Deserialize)]
pub struct ResolvedNode {
    pub object: RemoteObject,
}
protocol!(command ResolveNode<'_> = "DOM.resolveNode" => ResolvedNode);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrollIntoViewIfNeeded {
    pub backend_node_id: BackendNodeId,
}
protocol!(command ScrollIntoViewIfNeeded = "DOM.scrollIntoViewIfNeeded" => Empty);

/// The boxes of a node's content, relative to the viewport of the session's root frame.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GetContentQuads {
    pub backend_node_id: BackendNodeId,
}

#[derive(Debug, Deserialize)]
pub struct ContentQuads {
    /// Four corners each, as `x1, y1, x2, y2, x3, y3, x4, y4`.
    pub quads: Vec<[f64; 8]>,
}
protocol!(command GetContentQuads = "DOM.getContentQuads" => ContentQuads);

/// The node a click at a point would reach. The point is in the coordinates of the document
/// of the session's root frame, not of its viewport: a viewport point plus how far that
/// document is scrolled (seen on Chromium 156: on a page scrolled by 213 px, the node under
/// the viewport point (222, 629) was the answer for (222, 842)). A point outside the viewport
/// still has a node.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GetNodeForLocation {
    pub x: i32,
    pub y: i32,
    pub include_user_agent_shadow_dom: bool,
    /// `false` passes through elements with `pointer-events: none`, as a click does.
    pub ignore_pointer_events_none: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeForLocation {
    pub backend_node_id: BackendNodeId,
    /// The frame whose document the node is in.
    pub frame_id: String,
}
protocol!(command GetNodeForLocation = "DOM.getNodeForLocation" => NodeForLocation);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Focus {
    pub backend_node_id: BackendNodeId,
}
protocol!(command Focus = "DOM.focus" => Empty);

/// The `iframe` element that holds a frame, asked on the session of the frame's parent.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GetFrameOwner<'a> {
    pub frame_id: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameOwner {
    pub backend_node_id: BackendNodeId,
}
protocol!(command GetFrameOwner<'_> = "DOM.getFrameOwner" => FrameOwner);

/// A node with its shadow roots and, for a frame element, the frame it holds.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DescribeNode<'a> {
    pub object_id: &'a str,
}

#[derive(Debug, Deserialize)]
pub struct DescribedNode {
    pub node: Node,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub backend_node_id: BackendNodeId,
    /// For a frame element: the frame it holds.
    pub frame_id: Option<String>,
    #[serde(default)]
    pub shadow_roots: Vec<ShadowRoot>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadowRoot {
    pub backend_node_id: BackendNodeId,
    /// `open`, `closed`, or `user-agent` for the browser's own, as inside an `<input>`.
    #[serde(default)]
    pub shadow_root_type: String,
}
protocol!(command DescribeNode<'_> = "DOM.describeNode" => DescribedNode);
