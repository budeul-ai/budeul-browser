//! The `Accessibility` domain: the tree the browser gives to screen readers.
//!
//! The result types keep only what an outline needs and borrow their strings from the answer;
//! an answer can be several megabytes, most of it name sources that are skipped here.

use std::borrow::Cow;
use std::fmt;

use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};

use super::dom::BackendNodeId;

/// The whole tree of one document: of the frame `frame_id`, which must be a frame of this
/// session's process, or of the session's root frame.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GetFullAxTree<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_id: Option<&'a str>,
}

/// Decode an answer with [`AxTree`]; it borrows from the answer, so it cannot be the
/// `Response` of a [`super::Command`].
impl GetFullAxTree<'_> {
    pub const METHOD: &'static str = "Accessibility.getFullAXTree";
}

/// A node with its ancestors up to the root.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GetPartialAxTree {
    pub backend_node_id: BackendNodeId,
    pub fetch_relatives: bool,
}

impl GetPartialAxTree {
    pub const METHOD: &'static str = "Accessibility.getPartialAXTree";
}

#[derive(Debug, Deserialize)]
pub struct AxTree<'a> {
    /// Every node of the document, parents before their children.
    #[serde(borrow)]
    pub nodes: Vec<AxNode<'a>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxNode<'a> {
    pub node_id: &'a str,
    /// Not exposed to assistive technology; its children may still be.
    #[serde(default)]
    pub ignored: bool,
    #[serde(borrow)]
    pub role: Option<AxValue<'a>>,
    #[serde(borrow)]
    pub name: Option<AxValue<'a>>,
    #[serde(borrow)]
    pub value: Option<AxValue<'a>>,
    #[serde(borrow, default)]
    pub properties: Vec<AxProperty<'a>>,
    #[serde(borrow, default)]
    pub child_ids: Vec<&'a str>,
    #[serde(rename = "backendDOMNodeId")]
    pub backend_dom_node_id: Option<BackendNodeId>,
}

#[derive(Debug, Deserialize)]
pub struct AxProperty<'a> {
    /// `checked`, `disabled`, `level`, `labelledby` and others.
    pub name: &'a str,
    #[serde(borrow)]
    pub value: AxValue<'a>,
}

/// A value of the tree. Its sources, which say how a name was computed, are skipped.
#[derive(Debug, Default)]
pub struct AxValue<'a> {
    pub value: AxScalar<'a>,
    /// The nodes a relation such as `labelledby` points to.
    pub related: Vec<BackendNodeId>,
}

#[derive(Debug, Default, PartialEq)]
pub enum AxScalar<'a> {
    Text(Cow<'a, str>),
    Bool(bool),
    Number(f64),
    /// Absent, or a kind of value the outline does not use.
    #[default]
    Other,
}

impl AxValue<'_> {
    /// The value as text, when it is text.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match &self.value {
            AxScalar::Text(text) => Some(text),
            _ => None,
        }
    }

    /// Whether the value is `true`, as a boolean or as the token `true`.
    #[must_use]
    pub fn is_true(&self) -> bool {
        match &self.value {
            AxScalar::Bool(value) => *value,
            AxScalar::Text(text) => text == "true",
            _ => false,
        }
    }
}

impl<'de: 'a, 'a> Deserialize<'de> for AxValue<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ValueVisitor<'a>(std::marker::PhantomData<&'a ()>);

        impl<'de: 'a, 'a> Visitor<'de> for ValueVisitor<'a> {
            type Value = AxValue<'a>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an accessibility value")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = AxValue::default();
                while let Some(key) = map.next_key::<&str>()? {
                    match key {
                        "value" => out.value = map.next_value()?,
                        "relatedNodes" => {
                            let nodes: Vec<RelatedNode> = map.next_value()?;
                            out.related = nodes
                                .into_iter()
                                .filter_map(|node| node.backend_dom_node_id)
                                .collect();
                        }
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(out)
            }
        }

        deserializer.deserialize_map(ValueVisitor(std::marker::PhantomData))
    }
}

#[derive(Deserialize)]
struct RelatedNode {
    #[serde(rename = "backendDOMNodeId")]
    backend_dom_node_id: Option<BackendNodeId>,
}

impl<'de: 'a, 'a> Deserialize<'de> for AxScalar<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ScalarVisitor<'a>(std::marker::PhantomData<&'a ()>);

        impl<'de: 'a, 'a> Visitor<'de> for ScalarVisitor<'a> {
            type Value = AxScalar<'a>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any JSON value")
            }

            fn visit_borrowed_str<E>(self, text: &'de str) -> Result<Self::Value, E> {
                Ok(AxScalar::Text(Cow::Borrowed(text)))
            }

            fn visit_str<E>(self, text: &str) -> Result<Self::Value, E> {
                Ok(AxScalar::Text(Cow::Owned(text.to_owned())))
            }

            fn visit_string<E>(self, text: String) -> Result<Self::Value, E> {
                Ok(AxScalar::Text(Cow::Owned(text)))
            }

            fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
                Ok(AxScalar::Bool(value))
            }

            #[expect(clippy::cast_precision_loss, reason = "levels and positions are small")]
            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
                Ok(AxScalar::Number(value as f64))
            }

            #[expect(clippy::cast_precision_loss, reason = "levels and positions are small")]
            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
                Ok(AxScalar::Number(value as f64))
            }

            fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
                Ok(AxScalar::Number(value))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(AxScalar::Other)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(AxScalar::Other)
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(AxScalar::Other)
            }
        }

        deserializer.deserialize_any(ScalarVisitor(std::marker::PhantomData))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_a_node_and_skips_the_name_sources() {
        let json = r#"{"nodes":[{"nodeId":"2","ignored":false,
            "role":{"type":"role","value":"textbox"},
            "chromeRole":{"type":"internalRole","value":170},
            "name":{"type":"computedString","value":"이름 \"별명\"","sources":[
                {"type":"relatedElement","attribute":"aria-labelledby"},
                {"type":"relatedElement","value":{"type":"computedString","value":"이름"},
                 "nativeSource":"labelfor","nativeSourceValue":{"type":"nodeList",
                 "relatedNodes":[{"backendDOMNodeId":32,"text":"이름"}]}}]},
            "value":{"type":"string","value":"홍길동"},
            "properties":[
                {"name":"invalid","value":{"type":"token","value":"false"}},
                {"name":"focusable","value":{"type":"booleanOrUndefined","value":true}},
                {"name":"level","value":{"type":"integer","value":2}},
                {"name":"labelledby","value":{"type":"nodeList",
                    "relatedNodes":[{"backendDOMNodeId":32,"text":"이름"}]}}],
            "parentId":"31","childIds":["33","-1000000002"],"backendDOMNodeId":2,
            "frameId":"F"},
            {"nodeId":"35","ignored":true,"ignoredReasons":[{"name":"uninteresting",
             "value":{"type":"boolean","value":true}}],"role":{"type":"role","value":"none"}}]}"#;
        let tree: AxTree<'_> = serde_json::from_str(json).unwrap();
        let node = &tree.nodes[0];
        assert_eq!(node.node_id, "2");
        assert_eq!(node.role.as_ref().unwrap().text(), Some("textbox"));
        assert_eq!(node.name.as_ref().unwrap().text(), Some("이름 \"별명\""));
        assert_eq!(node.value.as_ref().unwrap().text(), Some("홍길동"));
        assert_eq!(node.child_ids, ["33", "-1000000002"]);
        assert_eq!(node.backend_dom_node_id, Some(2));
        let property = |name: &str| {
            node.properties
                .iter()
                .find(|property| property.name == name)
                .map(|property| &property.value)
                .unwrap()
        };
        assert!(!property("invalid").is_true());
        assert!(property("focusable").is_true());
        assert_eq!(property("level").value, AxScalar::Number(2.0));
        assert_eq!(property("labelledby").related, [32]);
        assert!(tree.nodes[1].ignored);
        assert!(tree.nodes[1].name.is_none());
    }
}
