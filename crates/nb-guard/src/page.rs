//! What the page around a step and the address of a link say: the kind of page a rule may
//! need (an order form, account settings, a compose page, a money transfer), read only when a
//! rule whose words matched asks for it, and where following a link goes.

use std::cell::OnceCell;

use crate::fold::Folded;
use crate::rules::{
    ACCOUNT_ADDRESS, ACCOUNT_TITLE, COMPOSE_ADDRESS, COMPOSE_TITLE, Links, MONEY_ADDRESS,
    MONEY_TITLE, Needs, PAGE_EXTENSIONS, PAYMENT_ADDRESS, PAYMENT_TITLE, Pat, Rule,
};
use crate::site::{FieldKind, Site, Target};

/// What the page around the step says about it, for the rules that need more than words.
#[derive(Debug, Clone, Copy, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four separate things a page can be about, any of them together"
)]
pub(crate) struct PageKind {
    payment: bool,
    account: bool,
    compose: bool,
    /// The page sends money: its title or address says so, or the title or the text around
    /// the target names an amount.
    money: bool,
}

impl PageKind {
    pub(crate) fn of(site: &Site<'_>) -> Self {
        let address = address_words(site.page.url);
        let title = Folded::new(site.page.title);
        let in_address = |list: &[&str]| address.iter().any(|word| list.contains(&word.as_str()));
        let in_title = |list: &[Pat]| list.iter().any(|pat| pat.matches(&title));
        let fields = site.form.map_or(&[][..], |form| form.fields);
        let around_names_amount = site.target.is_some_and(|t| {
            t.context
                .into_iter()
                .chain(t.question)
                .any(|text| Folded::new(text).amount)
        });
        PageKind {
            payment: in_address(PAYMENT_ADDRESS)
                || in_title(PAYMENT_TITLE)
                || fields.iter().any(|kind| kind.is_card()),
            account: in_address(ACCOUNT_ADDRESS)
                || in_title(ACCOUNT_TITLE)
                || fields.contains(&FieldKind::NewPassword),
            compose: in_address(COMPOSE_ADDRESS)
                || in_title(COMPOSE_TITLE)
                || fields.contains(&FieldKind::Textarea),
            money: in_address(MONEY_ADDRESS)
                || in_title(MONEY_TITLE)
                || title.amount
                || around_names_amount,
        }
    }
}

/// The page around a step, read only when a rule whose words matched needs it.
pub(crate) struct Around<'s, 'a> {
    site: Option<&'s Site<'a>>,
    /// The focus is in a field that takes a message.
    pub(crate) writing: bool,
    /// Only rules for a box, a switch or an option ([`Rule::choices`]).
    pub(crate) choice: bool,
    kind: OnceCell<PageKind>,
}

impl<'s, 'a> Around<'s, 'a> {
    pub(crate) fn of(site: &'s Site<'a>) -> Self {
        Around {
            site: Some(site),
            writing: false,
            choice: false,
            kind: OnceCell::new(),
        }
    }

    /// No page: for the rules that need nothing but words.
    pub(crate) fn nothing() -> Self {
        Around {
            site: None,
            writing: false,
            choice: false,
            kind: OnceCell::new(),
        }
    }

    fn kind(&self) -> PageKind {
        *self
            .kind
            .get_or_init(|| self.site.map_or_else(PageKind::default, PageKind::of))
    }

    pub(crate) fn allows(&self, rule: &Rule, text: &Folded) -> bool {
        if self.choice && !rule.choices {
            return false;
        }
        match rule.needs {
            Needs::Nothing => true,
            Needs::Amount => text.amount,
            Needs::Money => text.amount || self.kind().money,
            Needs::PaymentPage => self.kind().payment,
            Needs::AccountPage => self.kind().account,
            Needs::ComposePage => self.writing || self.kind().compose,
        }
    }
}

/// The lower-case ASCII words of an address's path and fragment; a word written in camel
/// case also gives its parts (`orderPay` gives `orderpay`, `order` and `pay`).
pub(crate) fn address_words(url: &str) -> Vec<String> {
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = after_scheme
        .find(['/', '#'])
        .map_or("", |start| &after_scheme[start..]);
    let (path, fragment) = path.split_once('#').unwrap_or((path, ""));
    let path = path.split('?').next().unwrap_or_default();
    let mut words = Vec::new();
    let pieces = path
        .split(|c: char| !c.is_ascii_alphanumeric())
        .chain(fragment.split(|c: char| !c.is_ascii_alphanumeric()))
        .filter(|word| !word.is_empty())
        .take(64);
    for piece in pieces {
        words.push(piece.to_ascii_lowercase());
        let mut start = 0;
        let bytes = piece.as_bytes();
        for at in 1..bytes.len() {
            if bytes[at].is_ascii_uppercase() && bytes[at - 1].is_ascii_lowercase() {
                words.push(piece[start..at].to_ascii_lowercase());
                start = at;
            }
        }
        if start > 0 {
            words.push(piece[start..].to_ascii_lowercase());
        }
    }
    words
}

/// Where following a target goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Goes {
    /// Nowhere: not a link, or a link to `#…` or `javascript:`; the page's script acts.
    Nowhere,
    /// To a page: an address ending in `/` or in an extension of [`PAGE_EXTENSIONS`].
    ToPage,
    /// To another address.
    Elsewhere,
}

impl Goes {
    pub(crate) fn lets(self, links: Links) -> bool {
        match (self, links) {
            (Goes::Nowhere, _) | (_, Links::Always) | (Goes::Elsewhere, Links::UnlessPage) => true,
            (Goes::ToPage, Links::UnlessPage) | (_, Links::Never) => false,
        }
    }
}

/// Where following the target goes: a link to another address (not `#…` or `javascript:`)
/// shows a page or fetches a file; anything else leaves it to the page's script.
pub(crate) fn goes(target: &Target<'_>) -> Goes {
    let Some(href) = target
        .href
        .map(str::trim)
        .filter(|_| is(target.role, "link"))
    else {
        return Goes::Nowhere;
    };
    if href.is_empty()
        || href.starts_with('#')
        || href
            .get(..11)
            .is_some_and(|start| start.eq_ignore_ascii_case("javascript:"))
    {
        return Goes::Nowhere;
    }
    let path = href.split(['?', '#']).next().unwrap_or_default();
    // The path of an absolute address starts after its host.
    let path = match path.split_once("://") {
        Some((_, rest)) => rest.find('/').map_or("", |start| &rest[start..]),
        None => path,
    };
    let last = path.rsplit('/').next().unwrap_or_default();
    let page = last.is_empty()
        || last.rsplit_once('.').is_some_and(|(_, extension)| {
            PAGE_EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        });
    if page { Goes::ToPage } else { Goes::Elsewhere }
}

/// The role is `name`, in any case.
fn is(role: &str, name: &str) -> bool {
    role.trim().eq_ignore_ascii_case(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_words_come_from_the_path_and_the_fragment() {
        assert_eq!(
            address_words("https://shop.example/Order/Sheet?step=checkout#/pay"),
            ["order", "sheet", "pay"]
        );
        assert_eq!(address_words("https://example.com"), Vec::<String>::new());
        assert_eq!(
            address_words("/account/settings/profile.html"),
            ["account", "settings", "profile", "html"]
        );
        assert_eq!(
            address_words("/order/orderPay.do"),
            ["order", "orderpay", "order", "pay", "do"]
        );
    }
}
