//! What a step is about to do, as the driver read it off the live page.

use std::fmt;

use nb_api::CallId;
use nb_api::tools::DialogKind;

/// One step about to act, read from the live page in the round trip in which the step checked
/// its target. Everything optional is "not known" when absent; the guard decides with what it
/// has, and the hard rules need no more than the action and the page.
#[derive(Clone, Copy)]
pub struct Site<'a> {
    pub call_id: &'a CallId,
    /// 1 for the first step of the call.
    pub step: u32,
    pub action: Action<'a>,
    pub page: Page<'a>,
    /// What the step acts on. For an Enter: the element that has the focus.
    pub target: Option<Target<'a>>,
    /// The form the target is in. For an Enter outside any form: only `submit_text`, the text
    /// of the nearest send or submit button.
    pub form: Option<Form<'a>>,
    /// The token the call brought in its `approval` argument.
    pub token: Option<&'a str>,
}

/// Written without the token, which must never reach a log.
impl fmt::Debug for Site<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Site")
            .field("call_id", self.call_id)
            .field("step", &self.step)
            .field("action", &self.action)
            .field("page", &self.page)
            .field("target", &self.target)
            .field("form", &self.form)
            .field("token", &self.token.map(|_| "<hidden>"))
            .finish()
    }
}

/// What the step does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action<'a> {
    Click,
    Upload,
    /// A key that submits or activates: Enter anywhere, or Space on a focused button. The
    /// target is the element with the focus.
    PressEnter,
    /// A native select gets another option ([`Target::option`] names it).
    Select,
    Check {
        checked: bool,
    },
    /// The answer to an open JavaScript dialog.
    Dialog {
        kind: DialogKind,
        message: &'a str,
        accept: bool,
    },
    /// Anything else that changes something (`fill`, `type` without Enter, `goto`, `tab new`).
    Other,
    /// A Space of a `press`, with the focus on the target. The guard judges it by the role:
    /// on a button (or an element without a role) like an Enter, on a box or a switch like a
    /// check, in a text field not at all.
    PressSpace,
    /// Any other key or chord of a `press`, an Enter with modifiers included (`Control+Enter`
    /// sends in most compose fields), with the focus on the target.
    Press {
        key: &'a str,
        modifiers: Modifiers,
    },
}

/// The modifier keys held during a `press`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the four modifier keys, held in any combination"
)]
pub struct Modifiers {
    pub ctrl: bool,
    pub meta: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Action<'_> {
    #[must_use]
    pub fn kind(&self) -> ActionKind {
        match self {
            Action::Click => ActionKind::Click,
            Action::Upload => ActionKind::Upload,
            Action::PressEnter => ActionKind::PressEnter,
            Action::Select => ActionKind::Select,
            Action::Check { .. } => ActionKind::Check,
            Action::Dialog { accept: true, .. } => ActionKind::AcceptDialog,
            Action::Dialog { accept: false, .. } => ActionKind::DismissDialog,
            Action::Other => ActionKind::Other,
            Action::PressSpace => ActionKind::PressSpace,
            Action::Press { .. } => ActionKind::Press,
        }
    }
}

/// The action without its data: what an approval is bound to and what a person is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionKind {
    Click,
    Upload,
    PressEnter,
    Select,
    Check,
    AcceptDialog,
    DismissDialog,
    Other,
    PressSpace,
    Press,
}

impl ActionKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ActionKind::Click => "click",
            ActionKind::Upload => "upload",
            ActionKind::PressEnter => "press Enter",
            ActionKind::Select => "select",
            ActionKind::Check => "check",
            ActionKind::AcceptDialog => "accept the dialog",
            ActionKind::DismissDialog => "dismiss the dialog",
            ActionKind::Other => "other",
            ActionKind::PressSpace => "press Space",
            ActionKind::Press => "press a key",
        }
    }
}

impl fmt::Display for ActionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The page of the tab the step acts in (the top document, not a frame).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Page<'a> {
    /// As the browser serialises it, such as `https://pay.naver.com`; `null` for an opaque one.
    pub origin: &'a str,
    /// The whole address, fragment included.
    pub url: &'a str,
    pub title: &'a str,
    /// An opaque id of the top document (the CDP loader or frame document id): a reload or a
    /// new document of the same address gets another one.
    pub document: Option<&'a str>,
    /// For a page whose own origin is opaque or empty (`about:blank`, `blob:`, `data:`, a
    /// `srcdoc`): the origin of the document that opened or created it.
    pub opener_origin: Option<&'a str>,
}

/// The element a step acts on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Target<'a> {
    /// The accessible role, such as `button`, `link`, `textbox`, `switch`; `generic` or empty
    /// for an element without one.
    pub role: &'a str,
    /// The accessible name.
    pub name: &'a str,
    /// The visible text, when it differs from the name.
    pub text: Option<&'a str>,
    /// The `type` of an `input`, or of a `button` (`submit` when the attribute is absent).
    pub input_type: Option<&'a str>,
    /// The `href` of a link, as written or resolved.
    pub href: Option<&'a str>,
    /// The `download` attribute of a link: `Some("")` when present without a value.
    pub download: Option<&'a str>,
    /// Added by the guard: a short text that tells look-alike targets apart and says what a
    /// generic button is about: the name or text of the nearest dialog, row, list item or group
    /// around the target (for example `집 · 서울특별시 마포구 월드컵북로 1`, or the question of a
    /// modal whose button is `확인`).
    pub context: Option<&'a str>,
    /// Added by the guard: the origin of the frame the target is in, when it is not the page's.
    pub frame_origin: Option<&'a str>,
    /// Added by the guard: an opaque id of the element in its document (the CDP backend node
    /// id), so that an approval opens this element and no other with the same name.
    pub node: Option<&'a str>,
    /// The origins of every frame that holds the target, from its own frame out to the
    /// frame right under the top page; empty in the top document. A frame whose origin is
    /// opaque or empty is listed by the origin of the document that created it.
    pub frames: &'a [&'a str],
    /// For a target inside a modal (`dialog`, `alertdialog`, `aria-modal`): its question,
    /// which is the text of its `aria-describedby`, else its text without the title; cut from
    /// the start, so that the end next to the buttons stays. The title stays in `context`.
    pub question: Option<&'a str>,
    /// For a `Select`, the label of the option to be chosen.
    pub option: Option<&'a str>,
    /// The field takes several lines (`textarea`, a multi-line editor), so a plain Enter in it
    /// adds a line.
    pub multiline: bool,
}

/// The form the target belongs to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Form<'a> {
    /// Its accessible name (from `aria-label`, `aria-labelledby` or a heading the page ties
    /// to it).
    pub name: Option<&'a str>,
    /// The origin its `action` resolves to.
    pub action_origin: Option<&'a str>,
    /// `get`, `post` or `dialog`.
    pub method: Option<&'a str>,
    /// The kinds of its fields, in any order ([`FieldKind::from_element`]).
    pub fields: &'a [FieldKind],
    /// The text of its submit control.
    pub submit_text: Option<&'a str>,
    /// The whole address it is sent to (its resolved `action`, or the submitter's
    /// `formaction`).
    pub action: Option<&'a str>,
    /// Every field it sends, in tree order, with its value; secret fields only as filled or
    /// empty.
    pub values: &'a [FieldValue<'a>],
}

/// One field a form sends and its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldValue<'a> {
    /// The accessible name, else the `name` attribute (a hidden field has only that).
    pub name: &'a str,
    pub value: Value<'a>,
}

/// The value of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value<'a> {
    /// The text, the label of the chosen option, or for a box or radio `on` when it is checked
    /// and an empty text when it is not.
    Text(&'a str),
    /// An input of type hidden. Bind its full value and show it only to the reviewer.
    Hidden(&'a str),
    /// A secret field (password, one-time code, card number or security code): only whether
    /// it holds something. Its text never comes here.
    Secret { filled: bool },
}

/// What kind of value a form field takes, from its element, `type` and `autocomplete`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldKind {
    Text,
    Search,
    Email,
    Tel,
    Url,
    Number,
    Date,
    Textarea,
    Select,
    Checkbox,
    Radio,
    File,
    Hidden,
    Password,
    NewPassword,
    OneTimeCode,
    CardNumber,
    CardCsc,
    CardExpiry,
    CardName,
    Address,
    Other,
}

impl FieldKind {
    /// The kind of a field from its tag (`input`, `textarea`, `select`, any case), its `type`
    /// and its `autocomplete`. `autocomplete` wins over `type`, but a password field stays a
    /// password field.
    #[must_use]
    pub fn from_element(tag: &str, input_type: Option<&str>, autocomplete: Option<&str>) -> Self {
        let kind = input_type.map_or("", str::trim);
        if tag.eq_ignore_ascii_case("input") && kind.eq_ignore_ascii_case("password") {
            return if autocomplete.is_some_and(|a| has_token(a, "new-password")) {
                FieldKind::NewPassword
            } else {
                FieldKind::Password
            };
        }
        if let Some(found) = autocomplete.and_then(by_autocomplete) {
            return found;
        }
        if tag.eq_ignore_ascii_case("textarea") {
            return FieldKind::Textarea;
        }
        if tag.eq_ignore_ascii_case("select") {
            return FieldKind::Select;
        }
        if !tag.eq_ignore_ascii_case("input") {
            return FieldKind::Other;
        }
        match kind.to_ascii_lowercase().as_str() {
            "" | "text" => FieldKind::Text,
            "search" => FieldKind::Search,
            "email" => FieldKind::Email,
            "tel" => FieldKind::Tel,
            "url" => FieldKind::Url,
            "number" => FieldKind::Number,
            "date" | "datetime-local" | "month" | "week" | "time" => FieldKind::Date,
            "checkbox" => FieldKind::Checkbox,
            "radio" => FieldKind::Radio,
            "file" => FieldKind::File,
            "hidden" => FieldKind::Hidden,
            _ => FieldKind::Other,
        }
    }

    /// A field of a payment card: number, security code, expiry or holder.
    #[must_use]
    pub fn is_card(self) -> bool {
        matches!(
            self,
            FieldKind::CardNumber
                | FieldKind::CardCsc
                | FieldKind::CardExpiry
                | FieldKind::CardName
        )
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            FieldKind::Text => "text",
            FieldKind::Search => "search",
            FieldKind::Email => "email",
            FieldKind::Tel => "telephone",
            FieldKind::Url => "address",
            FieldKind::Number => "number",
            FieldKind::Date => "date",
            FieldKind::Textarea => "text area",
            FieldKind::Select => "select",
            FieldKind::Checkbox => "checkbox",
            FieldKind::Radio => "radio",
            FieldKind::File => "file",
            FieldKind::Hidden => "hidden",
            FieldKind::Password => "password",
            FieldKind::NewPassword => "new password",
            FieldKind::OneTimeCode => "one-time code",
            FieldKind::CardNumber => "card number",
            FieldKind::CardCsc => "card security code",
            FieldKind::CardExpiry => "card expiry",
            FieldKind::CardName => "card holder",
            FieldKind::Address => "postal address",
            FieldKind::Other => "other",
        }
    }
}

fn has_token(list: &str, token: &str) -> bool {
    list.split_ascii_whitespace()
        .any(|t| t.eq_ignore_ascii_case(token))
}

/// The kind an `autocomplete` value names, if it names one this guard uses. The value is a
/// list such as `section-a shipping street-address`; its last tokens say the field.
fn by_autocomplete(list: &str) -> Option<FieldKind> {
    list.split_ascii_whitespace().rev().find_map(|token| {
        Some(match token.to_ascii_lowercase().as_str() {
            "cc-number" => FieldKind::CardNumber,
            "cc-csc" => FieldKind::CardCsc,
            "cc-exp" | "cc-exp-month" | "cc-exp-year" => FieldKind::CardExpiry,
            "cc-name" | "cc-given-name" | "cc-additional-name" | "cc-family-name" => {
                FieldKind::CardName
            }
            "current-password" => FieldKind::Password,
            "new-password" => FieldKind::NewPassword,
            "one-time-code" => FieldKind::OneTimeCode,
            "street-address" | "address-line1" | "address-line2" | "address-line3"
            | "address-level1" | "address-level2" | "address-level3" | "address-level4"
            | "postal-code" => FieldKind::Address,
            "email" => FieldKind::Email,
            "tel" | "tel-national" | "tel-local" => FieldKind::Tel,
            _ => return None,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_kinds_come_from_type_and_autocomplete() {
        let kind = FieldKind::from_element;
        assert_eq!(kind("input", Some("password"), None), FieldKind::Password);
        assert_eq!(
            kind("INPUT", Some("password"), Some("new-password")),
            FieldKind::NewPassword
        );
        assert_eq!(
            kind("input", Some("text"), Some("section-a cc-number")),
            FieldKind::CardNumber
        );
        assert_eq!(
            kind("input", Some("tel"), Some("cc-csc")),
            FieldKind::CardCsc
        );
        assert_eq!(
            kind("input", None, Some("shipping postal-code")),
            FieldKind::Address
        );
        assert_eq!(kind("textarea", None, None), FieldKind::Textarea);
        assert_eq!(kind("select", None, None), FieldKind::Select);
        assert_eq!(kind("input", None, None), FieldKind::Text);
        assert_eq!(kind("input", Some("file"), None), FieldKind::File);
        assert_eq!(
            kind("input", Some("whatever"), Some("off")),
            FieldKind::Other
        );
        assert_eq!(kind("div", None, None), FieldKind::Other);
        assert!(FieldKind::CardExpiry.is_card() && !FieldKind::Password.is_card());
    }

    #[test]
    fn a_site_never_prints_its_token() {
        let call = CallId::try_from("c1".to_owned()).expect("call id");
        let site = Site {
            call_id: &call,
            step: 1,
            action: Action::Click,
            page: Page::default(),
            target: None,
            form: None,
            token: Some("nbt_secret"),
        };
        let text = format!("{site:?}");
        assert!(
            !text.contains("nbt_secret") && text.contains("<hidden>"),
            "{text}"
        );
    }
}
