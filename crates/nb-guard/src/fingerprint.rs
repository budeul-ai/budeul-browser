//! What an approval is bound to: the page, the action and the target, each compared whole.
//! Values are kept as keyed hashes (two `SipHash` keys drawn at start, 128 bits in all), so
//! that a long name costs no memory and a page cannot learn or aim at the hash.

use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::{BuildHasher, Hash};

use nb_api::control::GuardCategory;

use crate::site::{Action, ActionKind, FieldValue, Site, Value};

/// One part of what an approval is bound to; a `page_changed` names those that differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bound {
    Origin,
    Address,
    Document,
    Action,
    Category,
    Role,
    Name,
    Text,
    /// The link's address, its download attribute, or the control's type.
    Link,
    Context,
    /// The element itself (its node id).
    Element,
    Frame,
    Form,
    Dialog,
    /// What the form sends: its values, and how many secret fields are filled.
    Values,
    /// The option a select is set to.
    Choice,
}

impl Bound {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Bound::Origin => "origin",
            Bound::Address => "address",
            Bound::Document => "document",
            Bound::Action => "action",
            Bound::Category => "category",
            Bound::Role => "role",
            Bound::Name => "name",
            Bound::Text => "text",
            Bound::Link => "link",
            Bound::Context => "text around the target",
            Bound::Element => "element",
            Bound::Frame => "frame",
            Bound::Form => "form",
            Bound::Dialog => "dialog",
            Bound::Values => "values the form sends",
            Bound::Choice => "option chosen",
        }
    }
}

impl fmt::Display for Bound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The two keys of the hashes, drawn once per guard.
pub(crate) struct Keys {
    high: RandomState,
    low: RandomState,
}

impl Keys {
    pub(crate) fn new() -> Self {
        Keys {
            high: RandomState::new(),
            low: RandomState::new(),
        }
    }

    fn hash<T: Hash>(&self, value: T) -> u128 {
        (u128::from(self.high.hash_one(&value)) << 64) | u128::from(self.low.hash_one(&value))
    }
}

/// The page part, also what a follow-on approval of a dialog is bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PagePrint {
    origin: u128,
    url: u128,
    document: Option<u128>,
}

impl PagePrint {
    /// The same page: origin and address, and the document when the first one knew it.
    pub(crate) fn same(&self, now: &PagePrint) -> bool {
        self.origin == now.origin
            && self.url == now.url
            && optional_same(self.document, now.document)
    }
}

/// An optional value known at approval must be there and equal at use; one not known at
/// approval is not compared.
fn optional_same(then: Option<u128>, now: Option<u128>) -> bool {
    match (then, now) {
        (Some(then), Some(now)) => then == now,
        (Some(_), None) => false,
        (None, _) => true,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fingerprint {
    pub(crate) page: PagePrint,
    action: ActionKind,
    category: GuardCategory,
    role: u128,
    name: u128,
    text: u128,
    link: u128,
    context: u128,
    node: Option<u128>,
    frame: u128,
    form: u128,
    dialog: u128,
    values: u128,
    choice: u128,
}

impl Fingerprint {
    pub(crate) fn of(site: &Site<'_>, category: GuardCategory, keys: &Keys) -> Self {
        let target = site.target.unwrap_or_default();
        let dialog = match site.action {
            Action::Dialog { kind, message, .. } => Some((kind.to_string(), message)),
            _ => None,
        };
        let form = site.form.map(|form| {
            (
                form.name,
                form.action_origin,
                form.method,
                form.submit_text,
                form.action,
            )
        });
        let values = site.form.map_or(&[][..], |form| form.values);
        Fingerprint {
            page: PagePrint {
                origin: keys.hash(("origin", site.page.origin, site.page.opener_origin)),
                url: keys.hash(("url", site.page.url)),
                document: site.page.document.map(|id| keys.hash(("document", id))),
            },
            action: site.action.kind(),
            category,
            role: keys.hash(("role", site.target.map(|t| t.role))),
            name: keys.hash(("name", site.target.map(|t| t.name))),
            text: keys.hash(("text", target.text)),
            link: keys.hash(("link", target.href, target.download, target.input_type)),
            context: keys.hash(("context", target.context, target.question)),
            node: target.node.map(|node| keys.hash(("node", node))),
            frame: keys.hash(("frame", target.frame_origin, target.frames)),
            form: keys.hash(("form", form)),
            dialog: keys.hash(("dialog", dialog)),
            values: sent(values, keys),
            choice: keys.hash(("choice", target.option)),
        }
    }

    /// What differs between the approved step (`self`) and the step about to run.
    pub(crate) fn differences(&self, now: &Fingerprint) -> Vec<Bound> {
        let mut changed = Vec::new();
        let mut differs = |same: bool, bound: Bound| {
            if !same {
                changed.push(bound);
            }
        };
        differs(self.page.origin == now.page.origin, Bound::Origin);
        differs(self.page.url == now.page.url, Bound::Address);
        differs(
            optional_same(self.page.document, now.page.document),
            Bound::Document,
        );
        differs(self.action == now.action, Bound::Action);
        differs(self.category == now.category, Bound::Category);
        differs(self.role == now.role, Bound::Role);
        differs(self.name == now.name, Bound::Name);
        differs(self.text == now.text, Bound::Text);
        differs(self.link == now.link, Bound::Link);
        differs(self.context == now.context, Bound::Context);
        differs(optional_same(self.node, now.node), Bound::Element);
        differs(self.frame == now.frame, Bound::Frame);
        differs(self.form == now.form, Bound::Form);
        differs(self.dialog == now.dialog, Bound::Dialog);
        differs(self.values == now.values, Bound::Values);
        differs(self.choice == now.choice, Bound::Choice);
        changed
    }
}

/// What a form sends, as one hash: every value that is not secret with its field's name, in
/// order, and the number of secret fields that hold something (their text never comes here).
fn sent(values: &[FieldValue<'_>], keys: &Keys) -> u128 {
    // The pending approval also stores the original visibility of each value.
    // A change between visible and hidden must never reuse that approval.
    let open: Vec<_> = values
        .iter()
        .filter_map(|field| match field.value {
            Value::Text(text) => Some((field.name, text, false)),
            Value::Hidden(text) => Some((field.name, text, true)),
            Value::Secret { .. } => None,
        })
        .collect();
    let filled = values
        .iter()
        .filter(|field| field.value == Value::Secret { filled: true })
        .count();
    keys.hash(("values", open, filled))
}
