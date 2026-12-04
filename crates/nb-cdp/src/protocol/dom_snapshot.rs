//! The `DOMSnapshot` domain: every node of a session's documents with its box, in one answer.
//!
//! The answer is column-shaped: one array per field, with strings as indexes into a shared
//! table. The types here keep the columns an outline needs, hold the lists of lists as one flat
//! array each, and borrow the strings from the answer.

use std::borrow::Cow;
use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};

use super::dom::BackendNodeId;

/// Captures the documents of the session's root frame and of its child frames in the same
/// process. Boxes are in the coordinates of each document, so they do not move with scrolling.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSnapshot<'a> {
    /// The computed styles to return per box, in this order.
    pub computed_styles: &'a [&'a str],
}

/// Decode an answer with [`Snapshot`]; it borrows from the answer, so it cannot be the
/// `Response` of a [`super::Command`].
impl CaptureSnapshot<'_> {
    pub const METHOD: &'static str = "DOMSnapshot.captureSnapshot";
}

#[derive(Debug, Deserialize)]
pub struct Snapshot<'a> {
    pub documents: Vec<Document>,
    /// What every string index of the documents points into.
    #[serde(borrow)]
    pub strings: Vec<Text<'a>>,
}

impl Snapshot<'_> {
    /// The string at `index`, or the empty string for the index -1 that means "none".
    #[must_use]
    pub fn string(&self, index: i32) -> &str {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.strings.get(index))
            .map_or("", |text| &text.0)
    }
}

/// A string of the table, borrowed unless it holds an escape.
#[derive(Debug, Deserialize)]
#[serde(transparent)]
pub struct Text<'a>(#[serde(borrow)] pub Cow<'a, str>);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    #[serde(rename = "documentURL")]
    pub document_url: i32,
    #[serde(rename = "baseURL")]
    pub base_url: i32,
    pub title: i32,
    pub frame_id: i32,
    pub nodes: Nodes,
    pub layout: Layout,
    #[serde(default)]
    pub scroll_offset_x: f64,
    #[serde(default)]
    pub scroll_offset_y: f64,
    #[serde(default)]
    pub content_width: f64,
    #[serde(default)]
    pub content_height: f64,
}

/// The DOM nodes of a document in document order, a parent before its children; shadow trees
/// and pseudo elements included.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Nodes {
    /// -1 for the document node.
    pub parent_index: Vec<i32>,
    /// 1 for an element, 3 for text.
    pub node_type: Vec<u8>,
    pub node_name: Vec<i32>,
    /// The text of a text node, as a string index.
    #[serde(default)]
    pub node_value: Vec<i32>,
    pub backend_node_id: Vec<BackendNodeId>,
    /// Per node: name, value, name, value, as string indexes.
    pub attributes: Lists,
    /// The current value of each `input`.
    #[serde(default)]
    pub input_value: RareStrings,
    /// The current value of each `textarea`.
    #[serde(default)]
    pub text_value: RareStrings,
    #[serde(default)]
    pub input_checked: RareFlags,
    #[serde(default)]
    pub option_selected: RareFlags,
    /// For a frame element in this process: the index of its document in the answer.
    #[serde(default)]
    pub content_document_index: RareIntegers,
    /// Nodes with a click listener of their own.
    #[serde(default)]
    pub is_clickable: RareFlags,
}

/// The boxes of the nodes that have one.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    /// The node each box belongs to.
    pub node_index: Vec<u32>,
    /// `x, y, width, height` in document coordinates.
    pub bounds: Vec<Bounds>,
    /// Per box: the computed styles that were asked for, as string indexes.
    pub styles: Lists,
}

#[derive(Debug, Default, Deserialize)]
pub struct RareStrings {
    pub index: Vec<u32>,
    pub value: Vec<i32>,
}

#[derive(Debug, Default, Deserialize)]
pub struct RareIntegers {
    pub index: Vec<u32>,
    pub value: Vec<i32>,
}

#[derive(Debug, Default, Deserialize)]
pub struct RareFlags {
    pub index: Vec<u32>,
}

/// A box; a field the answer left out is NaN.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds(pub [f32; 4]);

impl<'de> Deserialize<'de> for Bounds {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct BoundsVisitor;

        impl<'de> Visitor<'de> for BoundsVisitor {
            type Value = Bounds;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a box as four numbers")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut bounds = [f32::NAN; 4];
                let mut next = 0;
                while let Some(number) = seq.next_element::<f32>()? {
                    if let Some(slot) = bounds.get_mut(next) {
                        *slot = number;
                    }
                    next += 1;
                }
                Ok(Bounds(bounds))
            }
        }

        deserializer.deserialize_seq(BoundsVisitor)
    }
}

/// A list of lists of integers, held as one array.
#[derive(Debug, Default)]
pub struct Lists {
    items: Vec<i32>,
    /// Where each list ends in `items`.
    ends: Vec<u32>,
}

impl Lists {
    #[must_use]
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// Every list's items one after the other, and where each list ends in them: all there is
    /// to compare two answers by.
    #[must_use]
    pub fn flat(&self) -> (&[i32], &[u32]) {
        (&self.items, &self.ends)
    }

    /// The list at `index`, empty when there is none.
    #[must_use]
    pub fn get(&self, index: usize) -> &[i32] {
        let Some(&end) = self.ends.get(index) else {
            return &[];
        };
        let start = match index.checked_sub(1) {
            Some(previous) => self.ends[previous],
            None => 0,
        };
        &self.items[start as usize..end as usize]
    }
}

impl<'de> Deserialize<'de> for Lists {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Outer;

        impl<'de> Visitor<'de> for Outer {
            type Value = Lists;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a list of lists of integers")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut lists = Lists::default();
                if let Some(count) = seq.size_hint() {
                    lists.ends.reserve(count);
                }
                while seq.next_element_seed(Inner(&mut lists.items))?.is_some() {
                    let end = u32::try_from(lists.items.len())
                        .map_err(|_| serde::de::Error::custom("too many items"))?;
                    lists.ends.push(end);
                }
                Ok(lists)
            }
        }

        /// Appends one inner list to the shared array.
        struct Inner<'x>(&'x mut Vec<i32>);

        impl<'de> DeserializeSeed<'de> for Inner<'_> {
            type Value = ();

            fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
                deserializer.deserialize_seq(self)
            }
        }

        impl<'de> Visitor<'de> for Inner<'_> {
            type Value = ();

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a list of integers")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                while let Some(item) = seq.next_element::<i32>()? {
                    self.0.push(item);
                }
                Ok(())
            }
        }

        deserializer.deserialize_seq(Outer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_the_columns_and_skips_the_rest() {
        let json = r##"{"documents":[{"documentURL":0,"title":1,"baseURL":0,"contentLanguage":-1,
            "frameId":2,
            "nodes":{"parentIndex":[-1,0,1],"nodeType":[9,1,3],"nodeName":[3,4,5],
                "nodeValue":[-1,-1,6],"backendNodeId":[1,2,3],
                "attributes":[[],[7,8,9,10],[]],
                "inputValue":{"index":[1],"value":[6]},
                "inputChecked":{"index":[]},
                "isClickable":{"index":[1]},
                "contentDocumentIndex":{"index":[],"value":[]},
                "originURL":{"index":[],"value":[]}},
            "layout":{"nodeIndex":[0,1],"styles":[[],[11,11]],
                "bounds":[[0,0,1280,713],[20,8,71.5,20]],"text":[-1,-1],
                "stackingContexts":{"index":[0]}},
            "textBoxes":{"layoutIndex":[],"bounds":[],"start":[],"length":[]},
            "scrollOffsetX":0,"scrollOffsetY":100,"contentWidth":1265,"contentHeight":926}],
            "strings":["http://a.test/","제목 \"둘\"","F","#document","INPUT","#text","값",
                "type","password","autocomplete","off","visible"]}"##;
        let snapshot: Snapshot<'_> = serde_json::from_str(json).unwrap();
        let document = &snapshot.documents[0];
        assert_eq!(snapshot.string(document.title), "제목 \"둘\"");
        assert_eq!(snapshot.string(document.frame_id), "F");
        assert_eq!(snapshot.string(-1), "");
        assert_eq!(document.nodes.backend_node_id, [1, 2, 3]);
        assert_eq!(document.nodes.attributes.len(), 3);
        assert_eq!(document.nodes.attributes.get(0), [0i32; 0]);
        assert_eq!(document.nodes.attributes.get(1), [7, 8, 9, 10]);
        assert_eq!(document.nodes.attributes.get(5), [0i32; 0]);
        assert_eq!(document.nodes.input_value.index, [1]);
        assert_eq!(document.nodes.is_clickable.index, [1]);
        assert_eq!(document.nodes.option_selected.index, [0u32; 0]);
        assert_eq!(document.layout.bounds[1], Bounds([20.0, 8.0, 71.5, 20.0]));
        assert_eq!(document.layout.styles.get(1), [11, 11]);
        assert!((document.scroll_offset_y - 100.0).abs() < f64::EPSILON);
    }
}
