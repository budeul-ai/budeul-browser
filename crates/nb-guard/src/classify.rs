//! Which category a step falls in, and why: the strict-origin hard rule first, then the words
//! of the target, the form and the dialog, then the form's fields and the link's address.

use std::fmt;

use nb_api::control::GuardCategory;
use nb_api::tools::DialogKind;

use crate::config::GuardConfig;
use crate::fold::{Folded, readings};
use crate::page::{Around, Goes, address_words, goes};
use crate::rules::{
    CONFIRM_WORDS, DOWNLOAD_EXTENSIONS, LABELS, MESSAGES, PAYMENT_ADDRESS, Pat, Rule, Scope,
    governs,
};
use crate::site::{Action, FieldKind, Form, Modifiers, Site, Target};
use crate::strict::StrictHosts;

/// Why a step falls in a category: for the person who is asked, for the trace and for tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub category: GuardCategory,
    /// The rule that matched, such as `payment/final-ko` or `strict/page-origin`.
    pub rule: &'static str,
    /// Where the matched words were.
    pub source: Source,
    /// The words of the rule that matched (as the rule writes them, not as the page did), or
    /// the strict host, or the file extension.
    pub matched: String,
    /// A hard rule: approval is needed even when the category's policy is `allow`.
    pub hard: bool,
}

impl Reason {
    fn new(category: GuardCategory, rule: &'static str, source: Source, matched: &str) -> Self {
        Reason {
            category,
            rule,
            source,
            matched: matched.to_owned(),
            hard: false,
        }
    }

    fn strict(rule: &'static str, source: Source, host: String) -> Self {
        Reason {
            category: GuardCategory::Payment,
            rule,
            source,
            matched: host,
            hard: true,
        }
    }
}

/// `payment: "결제하기" in the target's name (rule payment/final-ko)`.
impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.hard {
            write!(
                f,
                "{}: {} is on the strict list ({}, rule {})",
                self.category, self.matched, self.source, self.rule
            )
        } else {
            write!(
                f,
                "{}: \"{}\" in {} (rule {})",
                self.category, self.matched, self.source, self.rule
            )
        }
    }
}

/// Where the words that decided came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    TargetName,
    TargetText,
    TargetContext,
    /// The question of the modal the target is in.
    ModalQuestion,
    /// The option a select is set to.
    TargetOption,
    FormSubmit,
    FormName,
    FormFields,
    FormAction,
    DialogMessage,
    LinkAddress,
    LinkDownload,
    PageOrigin,
    FrameOrigin,
    /// The origin of the page that opened or created this one.
    OpenerOrigin,
}

impl Source {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Source::TargetName => "the target's name",
            Source::TargetText => "the target's text",
            Source::TargetContext => "the text around the target",
            Source::ModalQuestion => "the question of the dialog around the target",
            Source::TargetOption => "the option chosen",
            Source::FormSubmit => "the form's submit control",
            Source::FormName => "the form's name",
            Source::FormFields => "the form's fields",
            Source::FormAction => "the address the form is sent to",
            Source::DialogMessage => "the dialog's message",
            Source::LinkAddress => "the link's address",
            Source::LinkDownload => "the link's download attribute",
            Source::PageOrigin => "the page's origin",
            Source::FrameOrigin => "the frame's origin",
            Source::OpenerOrigin => "the origin of the page that opened this one",
        }
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The category of a step and why, or `None` when it needs nobody's approval whatever the
/// policy. The policy is not applied here.
#[must_use]
pub fn classify(site: &Site<'_>, config: &GuardConfig) -> Option<Reason> {
    // A step that changes nothing a person could be asked about costs no more than this.
    if site.action == Action::Other {
        return None;
    }
    strict_rule(site, config.strict()).or_else(|| by_words(site))
}

/// The ids of the rules that come from the text around a generic button.
pub(crate) fn confirm_in_context(category: GuardCategory) -> &'static str {
    match category {
        GuardCategory::Payment => "payment/confirm-in-context",
        GuardCategory::Publish => "publish/confirm-in-context",
        GuardCategory::Destructive => "destructive/confirm-in-context",
        GuardCategory::AccountChange => "account/confirm-in-context",
        GuardCategory::FileTransfer => "file/confirm-in-context",
    }
}

/// How a role takes a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoleKind {
    /// Does something when clicked: a button, a link, a menu item.
    Acts,
    /// Picks or toggles a value.
    Chooses,
    /// Takes text.
    Field,
    /// Anything else, an element without a role included: it may be a button made of a `div`.
    Unknown,
}

fn role_kind(role: &str) -> RoleKind {
    match role.trim().to_ascii_lowercase().as_str() {
        "button" | "link" | "menuitem" | "menuitemcheckbox" | "menuitemradio" => RoleKind::Acts,
        "checkbox" | "radio" | "switch" | "option" | "tab" | "treeitem" | "slider"
        | "spinbutton" | "scrollbar" | "listbox" | "menubar" | "tablist" | "radiogroup" => {
            RoleKind::Chooses
        }
        "textbox" | "searchbox" | "combobox" | "textarea" => RoleKind::Field,
        _ => RoleKind::Unknown,
    }
}

fn is(role: &str, name: &str) -> bool {
    role.trim().eq_ignore_ascii_case(name)
}

/// The key of a `press` that is Enter.
fn is_enter(key: &str) -> bool {
    ["enter", "return", "numpadenter"]
        .iter()
        .any(|name| key.trim().eq_ignore_ascii_case(name))
}

fn is_space(key: &str) -> bool {
    key == " " || key.trim().eq_ignore_ascii_case("space")
}

/// Hard rule 2 of design §7.2: on a strict origin every click on what is not a text field or
/// a choice, every Enter and every accepted dialog that asks something. The origins are the
/// page's, the opener's of a page without its own, and every frame's from the target's up.
fn strict_rule(site: &Site<'_>, strict: &StrictHosts) -> Option<Reason> {
    if !strict_applies(site) {
        return None;
    }
    let page = site.page;
    if let Some(host) = strict.covering(page.origin) {
        return Some(Reason::strict(
            "strict/page-origin",
            Source::PageOrigin,
            host,
        ));
    }
    if let Some(host) = page
        .opener_origin
        .and_then(|origin| strict.covering(origin))
    {
        return Some(Reason::strict(
            "strict/opener-origin",
            Source::OpenerOrigin,
            host,
        ));
    }
    let target = site.target.unwrap_or_default();
    let frames = target
        .frame_origin
        .into_iter()
        .chain(target.frames.iter().copied());
    if let Some(host) = frames
        .into_iter()
        .find_map(|origin| strict.covering(origin))
    {
        return Some(Reason::strict(
            "strict/frame-origin",
            Source::FrameOrigin,
            host,
        ));
    }
    let form = site.form?;
    if !submits(site) {
        return None;
    }
    let host = form
        .action_origin
        .into_iter()
        .chain(form.action)
        .find_map(|address| strict.covering(address))?;
    Some(Reason::strict(
        "strict/form-action",
        Source::FormAction,
        host,
    ))
}

/// Whether the strict rule looks at the step at all.
fn strict_applies(site: &Site<'_>) -> bool {
    let role = site.target.map(|t| role_kind(t.role));
    match site.action {
        Action::Click => role.is_none_or(|kind| matches!(kind, RoleKind::Acts | RoleKind::Unknown)),
        Action::Upload | Action::PressEnter => true,
        // On the page itself a Space scrolls; in a field it is a character.
        Action::PressSpace => role.is_some_and(|kind| kind != RoleKind::Field),
        Action::Press { key, modifiers } => !moves_or_edits(key, modifiers, role),
        // An alert asks nothing: accepting it and dismissing it are the same.
        Action::Dialog { kind, accept, .. } => accept && kind != DialogKind::Alert,
        Action::Select | Action::Check { .. } | Action::Other => false,
    }
}

/// A key that only moves the focus or the view (Tab, Escape, the arrows, Page Up and Down,
/// Home, End), or edits the text of a field (a character, Space, Backspace, Delete), held
/// without Control, Meta or Alt.
fn moves_or_edits(key: &str, modifiers: Modifiers, role: Option<RoleKind>) -> bool {
    if modifiers.ctrl || modifiers.meta || modifiers.alt {
        return false;
    }
    let named = |names: &[&str]| {
        names
            .iter()
            .any(|name| key.trim().eq_ignore_ascii_case(name))
    };
    let moves = named(&[
        "tab",
        "escape",
        "esc",
        "arrowup",
        "arrowdown",
        "arrowleft",
        "arrowright",
        "up",
        "down",
        "left",
        "right",
        "pageup",
        "pagedown",
        "home",
        "end",
    ]);
    let edits = role == Some(RoleKind::Field)
        && (key.chars().count() == 1 || is_space(key) || named(&["backspace", "delete"]));
    moves || edits
}

/// Does the step send its form: Enter in it, or a click (or a Space) on one of its submit
/// controls.
fn submits(site: &Site<'_>) -> bool {
    if site.form.is_none() {
        return false;
    }
    let enter = match site.action {
        Action::PressEnter => true,
        Action::Press { key, .. } => is_enter(key),
        Action::Click | Action::PressSpace => false,
        _ => return false,
    };
    site.target.is_none_or(|t| {
        if enter && role_kind(t.role) != RoleKind::Acts {
            return true;
        }
        let kind = t.input_type.map_or("", str::trim);
        !is(t.role, "link")
            && matches!(role_kind(t.role), RoleKind::Acts | RoleKind::Unknown)
            && (kind.is_empty()
                || kind.eq_ignore_ascii_case("submit")
                || kind.eq_ignore_ascii_case("image"))
    })
}

/// The first rule of `rules` that a sentence of `text` matches: the order of the rules decides,
/// not the order of the sentences.
fn first_rule(
    rules: &'static [Rule],
    text: &str,
    source: Source,
    around: &Around<'_, '_>,
    goes: Goes,
) -> Option<Reason> {
    let sentences: Vec<Folded> = readings(text).collect();
    rules.iter().find_map(|rule| {
        if !goes.lets(rule.links) {
            return None;
        }
        sentences.iter().find_map(|folded| {
            let pat = matching(rule, folded)?;
            around
                .allows(rule, folded)
                .then(|| Reason::new(rule.category, rule.id, source, pat.text()))
        })
    })
}

/// The pattern of `rule` that `folded` matches where no veto word cancels it.
fn matching(rule: &Rule, folded: &Folded) -> Option<Pat> {
    let pat = *rule.pats.iter().find(|pat| pat.matches(folded))?;
    let vetoes: Vec<Pat> = rule
        .veto
        .iter()
        .flat_map(|list| list.iter())
        .copied()
        .filter(|veto| veto.matches(folded))
        .collect();
    if vetoes.is_empty() {
        return Some(pat);
    }
    if rule.scope == Scope::Sentence {
        return None;
    }
    let veto_spans: Vec<(Pat, Vec<std::ops::Range<usize>>)> = vetoes
        .into_iter()
        .map(|veto| (veto, veto.spans(folded)))
        .collect();
    rule.pats.iter().copied().find(|pat| {
        pat.spans(folded).iter().any(|matched| {
            !veto_spans
                .iter()
                .any(|(veto, spans)| spans.iter().any(|at| governs(*veto, at, matched)))
        })
    })
}

fn by_words(site: &Site<'_>) -> Option<Reason> {
    match site.action {
        Action::Upload => Some(Reason::new(
            GuardCategory::FileTransfer,
            "file/upload",
            Source::TargetOption,
            "upload",
        )),
        Action::Click => click(site, &site.target?),
        Action::Check { .. } | Action::Select => choose(site, &site.target?),
        Action::PressEnter => enter(site, false),
        Action::PressSpace => space(site),
        Action::Press { key, modifiers } => {
            if is_enter(key) {
                // Control or Command with Enter sends what a field holds, even in a field of
                // several lines; Shift or Alt with it is an Enter.
                enter(site, modifiers.ctrl || modifiers.meta)
            } else if is_space(key) && !(modifiers.ctrl || modifiers.meta || modifiers.alt) {
                space(site)
            } else {
                None
            }
        }
        Action::Dialog {
            kind,
            message,
            accept,
        } => (accept && kind != DialogKind::Alert)
            .then(|| {
                first_rule(
                    MESSAGES,
                    message,
                    Source::DialogMessage,
                    &Around::nothing(),
                    Goes::Nowhere,
                )
            })
            .flatten(),
        Action::Other => None,
    }
}

fn click(site: &Site<'_>, target: &Target<'_>) -> Option<Reason> {
    match role_kind(target.role) {
        RoleKind::Field => None,
        RoleKind::Chooses => choose(site, target),
        RoleKind::Acts | RoleKind::Unknown => activate(site, target, &Around::of(site)),
    }
}

/// A button, a link or an element without a role is activated: by its words, or, when it is
/// a submit control without words of its own, by its form's.
fn activate(site: &Site<'_>, target: &Target<'_>, around: &Around<'_, '_>) -> Option<Reason> {
    // A file field only opens the file chooser; nothing leaves until a file is chosen.
    if target
        .input_type
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("file"))
    {
        return None;
    }
    let goes = goes(target);
    first_rule(LABELS, target.name, Source::TargetName, around, goes)
        .or_else(|| {
            let text = target.text?;
            first_rule(LABELS, text, Source::TargetText, around, goes)
        })
        .or_else(|| submitter(site, target, around))
        .or_else(|| submits(site).then(|| by_fields(site.form?)).flatten())
        .or_else(|| in_context(site, target))
        .or_else(|| download(target))
}

/// A submit control that says nothing itself (an image input without `alt`, a button with
/// only an icon) does what its form's submit control says.
fn submitter(site: &Site<'_>, target: &Target<'_>, around: &Around<'_, '_>) -> Option<Reason> {
    let words = |text: &str| text.chars().any(char::is_alphanumeric);
    if words(target.name) || target.text.is_some_and(words) || !submits(site) {
        return None;
    }
    let text = site.form?.submit_text?;
    first_rule(LABELS, text, Source::FormSubmit, around, Goes::Nowhere)
}

/// A box ticked, a switch turned or an option chosen. A switch acts at once and is judged like
/// a button. A box or an option is judged by its label, its option and the question around it,
/// with the rules whose words act by themselves, unless it is in a form whose submit control
/// sends it later. A radio button only picks one of several things and is not judged.
fn choose(site: &Site<'_>, target: &Target<'_>) -> Option<Reason> {
    if is(target.role, "switch") {
        return activate(site, target, &Around::of(site));
    }
    let picks_one = [
        "radio",
        "menuitemradio",
        "tab",
        "treeitem",
        "slider",
        "spinbutton",
    ]
    .iter()
    .any(|role| is(target.role, role));
    if picks_one || site.form.is_some_and(waits_for_submit) {
        return None;
    }
    let mut around = Around::of(site);
    around.choice = true;
    first_rule(
        LABELS,
        target.name,
        Source::TargetName,
        &around,
        Goes::Nowhere,
    )
    .or_else(|| {
        let option = target.option.filter(|_| site.action == Action::Select)?;
        first_rule(LABELS, option, Source::TargetOption, &around, Goes::Nowhere)
    })
    .or_else(|| {
        let text = target.text?;
        first_rule(LABELS, text, Source::TargetText, &around, Goes::Nowhere)
    })
    .or_else(|| in_context(site, target))
}

/// A form element (the driver gives a method, an action or both only for one) with a submit
/// control: what is set in it is sent when that control is.
fn waits_for_submit(form: Form<'_>) -> bool {
    form.submit_text.is_some()
        && (form.method.is_some() || form.action.is_some() || form.action_origin.is_some())
}

/// A Space with the focus on the target: on a button or an element without a role it
/// activates like a click, on a box or a switch it toggles, on a link it scrolls, in a field
/// it is a character.
fn space(site: &Site<'_>) -> Option<Reason> {
    let target = site.target?;
    match role_kind(target.role) {
        RoleKind::Acts if is(target.role, "link") => None,
        RoleKind::Acts | RoleKind::Unknown => activate(site, &target, &Around::of(site)),
        RoleKind::Chooses => choose(site, &target),
        RoleKind::Field => None,
    }
}

/// An Enter: on a button or link it is a click; in a field it sends the form, classified by
/// the form's submit control (or, outside a form, the nearest send button), then by its
/// fields and the address it goes to. A plain Enter in a field of several lines adds a line;
/// with `chord` (Control or Command held) it sends.
fn enter(site: &Site<'_>, chord: bool) -> Option<Reason> {
    let mut around = Around::of(site);
    if let Some(target) = site.target {
        let kind = role_kind(target.role);
        if kind == RoleKind::Acts || (kind == RoleKind::Unknown && site.form.is_none()) {
            return activate(site, &target, &around);
        }
        if target.multiline && !chord {
            return None;
        }
        around.writing = target.multiline || field_for_writing(&target);
    }
    let form = site.form?;
    form.submit_text
        .and_then(|text| first_rule(LABELS, text, Source::FormSubmit, &around, Goes::Nowhere))
        .or_else(|| by_fields(form))
        .or_else(|| {
            let says_yes = form.submit_text.is_none_or(only_says_yes);
            let name = form.name.filter(|_| says_yes)?;
            message_in(name, Source::FormName)
        })
        .or_else(|| sent_to_pay(form))
}

/// A form posted to an address that says it pays or orders (`/order/pay`, `/checkout`): what
/// Enter sends when the default button does not say (a coupon button first in tree order, or no
/// submit control at all, the payment going through a script).
fn sent_to_pay(form: Form<'_>) -> Option<Reason> {
    if !form
        .method
        .is_some_and(|method| method.trim().eq_ignore_ascii_case("post"))
    {
        return None;
    }
    let words = address_words(form.action?);
    let word = PAYMENT_ADDRESS
        .iter()
        .find(|word| words.iter().any(|w| w == *word))?;
    Some(Reason::new(
        GuardCategory::Payment,
        "payment/form-action",
        Source::FormAction,
        word,
    ))
}

/// A field whose name says it holds a message, a comment or a reply.
fn field_for_writing(target: &Target<'_>) -> bool {
    const WRITING: &[Pat] = &[
        Pat::Has("댓글"),
        Pat::Has("답글"),
        Pat::Has("메시지"),
        Pat::Has("채팅"),
        Pat::Has("comment"),
        Pat::Has("message"),
        Pat::Has("reply"),
        Pat::Has("chat"),
    ];
    let name = Folded::new(target.name);
    WRITING.iter().any(|pat| pat.matches(&name))
}

/// What a form's fields say when it is sent: a card is a payment, a new password changes the
/// account.
fn by_fields(form: Form<'_>) -> Option<Reason> {
    if let Some(card) = form.fields.iter().find(|kind| kind.is_card()) {
        return Some(Reason::new(
            GuardCategory::Payment,
            "payment/card-form",
            Source::FormFields,
            card.as_str(),
        ));
    }
    form.fields.contains(&FieldKind::NewPassword).then(|| {
        Reason::new(
            GuardCategory::AccountChange,
            "account/new-password",
            Source::FormFields,
            FieldKind::NewPassword.as_str(),
        )
    })
}

fn only_says_yes(text: &str) -> bool {
    readings(text).any(|folded| CONFIRM_WORDS.iter().any(|pat| pat.matches(&folded)))
}

/// A button that only says yes (`확인`, `OK`) does what the text around it asks: the question
/// of the modal it is in, else the text around it (a modal's title), else its form's name.
fn in_context(site: &Site<'_>, target: &Target<'_>) -> Option<Reason> {
    if !only_says_yes(target.name) && !target.text.is_some_and(only_says_yes) {
        return None;
    }
    target
        .question
        .and_then(|question| message_in(question, Source::ModalQuestion))
        .or_else(|| {
            target
                .context
                .and_then(|context| message_in(context, Source::TargetContext))
        })
        .or_else(|| message_in(site.form?.name?, Source::FormName))
}

fn message_in(text: &str, source: Source) -> Option<Reason> {
    let found = first_rule(MESSAGES, text, source, &Around::nothing(), Goes::Nowhere)?;
    Some(Reason {
        rule: confirm_in_context(found.category),
        ..found
    })
}

/// A link that downloads: it has a `download` attribute, or its address ends in the
/// extension of a file that is saved rather than shown.
fn download(target: &Target<'_>) -> Option<Reason> {
    if !is(target.role, "link") {
        return None;
    }
    if target.download.is_some() {
        return Some(Reason::new(
            GuardCategory::FileTransfer,
            "file/download-attribute",
            Source::LinkDownload,
            "download",
        ));
    }
    let href = target.href?;
    let path = href.split(['?', '#']).next().unwrap_or_default();
    let last = path.rsplit('/').next().unwrap_or_default();
    let (_, extension) = last.rsplit_once('.')?;
    let extension = extension.to_ascii_lowercase();
    let known = DOWNLOAD_EXTENSIONS
        .iter()
        .find(|known| **known == extension)?;
    Some(Reason::new(
        GuardCategory::FileTransfer,
        "file/download-address",
        Source::LinkAddress,
        known,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_read_as_one_line() {
        let reason = Reason::new(
            GuardCategory::Payment,
            "payment/final-ko",
            Source::TargetName,
            "결제하기",
        );
        assert_eq!(
            reason.to_string(),
            "payment: \"결제하기\" in the target's name (rule payment/final-ko)"
        );
        let strict = Reason::strict(
            "strict/page-origin",
            Source::PageOrigin,
            "stdpay.inicis.com".to_owned(),
        );
        assert_eq!(
            strict.to_string(),
            "payment: stdpay.inicis.com is on the strict list (the page's origin, rule strict/page-origin)"
        );
    }
}
