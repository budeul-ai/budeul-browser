//! What a person is shown about a step: the page's own words, kept as data. Each value is one
//! line with no control, direction or invisible characters, cut to a fixed length; it is never
//! formatted into a line here. Whoever prints it quotes it (`nb_api::text::Quoted`) and never
//! puts it at the start of a line, because the page chose it and may try to look like the
//! daemon's own lines.

use std::borrow::Cow;

use nb_api::ApprovalId;
use nb_api::CallId;
use nb_api::control::{StepFacts, TargetFacts};
use nb_api::tools::DialogKind;

use crate::classify::Reason;
use crate::fold::invisible;
use crate::site::{Action, ActionKind, FieldValue, Site, Value};

const ADDRESS_CHARS: usize = 500;
const TITLE_CHARS: usize = 200;
const ROLE_CHARS: usize = 40;
const NAME_CHARS: usize = 200;
const TEXT_CHARS: usize = 300;
const CONTEXT_CHARS: usize = 300;
const MESSAGE_CHARS: usize = 500;
const QUESTION_CHARS: usize = 1000;
const VALUE_CHARS: usize = 200;
/// The most values of a form that are listed; all of them are bound.
pub const VALUES_SHOWN: usize = 30;
/// The most frames that are listed; all of them are bound.
const FRAMES_SHOWN: usize = 8;
/// What a filled secret field shows.
pub const HIDDEN: &str = "<hidden>";

/// The facts of one step that needs approval, as a person sees them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The call that asked (a later call may carry the approval).
    pub call_id: CallId,
    pub step: u32,
    pub action: ActionKind,
    pub origin: String,
    pub url: String,
    pub title: String,
    /// For a page without an origin of its own (`about:blank`, `blob:`): the origin of the page
    /// that opened or created it.
    pub opener_origin: Option<String>,
    /// For a dialog: the element whose step opened it.
    pub target: Option<FactsTarget>,
    pub form: Option<FactsForm>,
    pub dialog: Option<FactsDialog>,
    pub reason: Reason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactsTarget {
    pub role: String,
    pub name: String,
    pub text: Option<String>,
    pub context: Option<String>,
    pub href: Option<String>,
    pub frame_origin: Option<String>,
    /// The origins of the frames that hold the target, from its own frame out to the one
    /// under the top page; at most eight are listed.
    pub frames: Vec<String>,
    /// The question of the modal the target is in, cut from the start.
    pub question: Option<String>,
    /// The option a select is set to.
    pub option: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactsForm {
    pub name: Option<String>,
    pub action_origin: Option<String>,
    pub submit_text: Option<String>,
    /// The whole address the form is sent to.
    pub action: Option<String>,
    /// What the form sends, in its order: at most [`VALUES_SHOWN`] fields.
    pub values: Vec<FactsValue>,
    /// How many more fields it sends than `values` lists.
    pub values_left_out: usize,
}

/// One field a form sends, as a person is shown it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactsValue {
    pub name: String,
    /// The value, cut; for a secret field [`HIDDEN`] when it holds something, else empty.
    pub value: String,
    /// Only the approving person can see the contents of a hidden input.
    pub hidden: bool,
    pub secret: bool,
}

impl FactsValue {
    fn of(field: &FieldValue<'_>) -> Self {
        let (value, secret) = match field.value {
            Value::Text(text) | Value::Hidden(text) => (shown(text, VALUE_CHARS), false),
            Value::Secret { filled } => ((if filled { HIDDEN } else { "" }).to_owned(), true),
        };
        FactsValue {
            name: shown(field.name, NAME_CHARS),
            value,
            hidden: matches!(field.value, Value::Hidden(_)),
            secret,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactsDialog {
    pub kind: DialogKind,
    pub message: String,
}

impl Facts {
    pub(crate) fn of(site: &Site<'_>, reason: &Reason) -> Self {
        let some = |text: Option<&str>, max| text.map(|text| shown(text, max));
        let address = |text: Option<&str>| text.map(shown_address);
        Facts {
            call_id: site.call_id.clone(),
            step: site.step,
            action: site.action.kind(),
            origin: shown_address(site.page.origin),
            url: shown_address(site.page.url),
            title: shown(site.page.title, TITLE_CHARS),
            opener_origin: address(site.page.opener_origin),
            target: site.target.map(|t| FactsTarget {
                role: shown(t.role, ROLE_CHARS),
                name: shown(t.name, NAME_CHARS),
                text: some(t.text, TEXT_CHARS),
                context: some(t.context, CONTEXT_CHARS),
                href: address(t.href),
                frame_origin: address(t.frame_origin),
                frames: t
                    .frames
                    .iter()
                    .take(FRAMES_SHOWN)
                    .map(|origin| shown_address(origin))
                    .collect(),
                question: t.question.map(|text| shown_end(text, QUESTION_CHARS)),
                option: some(t.option, NAME_CHARS),
            }),
            form: site.form.map(|form| FactsForm {
                name: some(form.name, NAME_CHARS),
                action_origin: address(form.action_origin),
                submit_text: some(form.submit_text, NAME_CHARS),
                action: address(form.action),
                values: form
                    .values
                    .iter()
                    .take(VALUES_SHOWN)
                    .map(FactsValue::of)
                    .collect(),
                values_left_out: form.values.len().saturating_sub(VALUES_SHOWN),
            }),
            dialog: match site.action {
                Action::Dialog { kind, message, .. } => Some(FactsDialog {
                    kind,
                    message: shown(message, MESSAGE_CHARS),
                }),
                _ => None,
            },
            reason: reason.clone(),
        }
    }

    /// The part `nb-api` carries today, with the category and the approval id.
    #[must_use]
    pub fn step_facts(&self, approval_id: Option<ApprovalId>) -> StepFacts {
        StepFacts {
            step: self.step,
            origin: self.origin.clone(),
            url: self.url.clone(),
            title: self.title.clone(),
            target: self.target.as_ref().map(|t| TargetFacts {
                role: t.role.clone(),
                name: t.name.clone(),
                text: t.text.clone(),
            }),
            category: Some(self.reason.category),
            approval_id,
        }
    }
}

/// An address as it may be shown: without the user name and password some addresses carry
/// (`https://user:secret@host/`), cut like other page text.
fn shown_address(address: &str) -> String {
    let plain: Cow<'_, str> = match address.split_once("://") {
        Some((scheme, rest)) => {
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            match rest[..end].rfind('@') {
                Some(at) => Cow::Owned(format!("{scheme}://{}", &rest[at + 1..])),
                None => Cow::Borrowed(address),
            }
        }
        None => Cow::Borrowed(address),
    };
    shown(&plain, ADDRESS_CHARS)
}

/// Page text as it may be shown, keeping its end: `…` and the last `max` characters. For a
/// question, whose end is next to the buttons.
pub(crate) fn shown_end(text: &str, max: usize) -> String {
    let read = max.saturating_mul(8);
    let start = text.len().saturating_sub(read);
    let line = shown(&text[text.ceil_char_boundary(start)..], read);
    let count = line.chars().count();
    if count <= max {
        return line;
    }
    let mut out = String::from("…");
    out.extend(line.chars().skip(count - max));
    out
}

/// Page text as it may be shown: one line, single spaces, without controls and characters
/// that do not show or that reorder text, at most `max` characters and then `…`.
pub(crate) fn shown(text: &str, max: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max.saturating_mul(4)));
    let mut count = 0;
    let mut gap = false;
    for c in text.chars() {
        if invisible(c) {
            continue;
        }
        if c.is_whitespace() || c.is_control() {
            gap = !out.is_empty();
            continue;
        }
        if count + usize::from(gap) >= max {
            out.push('…');
            return out;
        }
        if gap {
            out.push(' ');
            count += 1;
            gap = false;
        }
        out.push(c);
        count += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_text_is_one_plain_line() {
        assert_eq!(
            shown("  결제하기\n[browser] approved\t ", 100),
            "결제하기 [browser] approved"
        );
        assert_eq!(shown("a\u{202e}cba\u{200b}\u{0}b", 100), "acba b");
        assert_eq!(shown("\u{1b}[31mred", 100), "[31mred");
        assert_eq!(shown("abcdef", 3), "abc…");
        assert_eq!(shown("ab cd", 4), "ab c…");
        assert_eq!(shown("", 3), "");
        assert_eq!(shown(&"가".repeat(1000), 5).chars().count(), 6);
    }

    #[test]
    fn questions_keep_their_end_and_addresses_lose_their_password() {
        assert_eq!(
            shown_end("알림\n50,000원을 결제하시겠습니까?", 12),
            "…원을 결제하시겠습니까?"
        );
        assert_eq!(shown_end("짧은 질문", 100), "짧은 질문");
        assert_eq!(
            shown_address("https://kim:pw@shop.example/order?x=1"),
            "https://shop.example/order?x=1"
        );
        assert_eq!(
            shown_address("https://shop.example/a@b"),
            "https://shop.example/a@b"
        );
    }
}
