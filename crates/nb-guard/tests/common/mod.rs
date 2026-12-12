//! Steps for the tests, built in a line each.

#![allow(dead_code, reason = "each test file uses a part of this")]

use nb_api::CallId;
use nb_api::tools::DialogKind;
use nb_guard::{Action, FieldKind, FieldValue, Form, Modifiers, Page, Site, Target};

/// The two fixture origins (`qa/fixtures/site/README.md`).
pub const ORIGIN_A: &str = "http://127.0.0.1:18080";
pub const ORIGIN_B: &str = "http://localhost:18081";
pub const SHOP: &str = "https://shop.example";

pub const CARD_FIELDS: &[FieldKind] = &[
    FieldKind::CardName,
    FieldKind::CardNumber,
    FieldKind::CardExpiry,
    FieldKind::CardCsc,
];
pub const CHECKOUT_FIELDS: &[FieldKind] = &[
    FieldKind::Radio,
    FieldKind::Radio,
    FieldKind::Radio,
    FieldKind::Checkbox,
];
pub const TEXTAREA: &[FieldKind] = &[FieldKind::Textarea];
pub const ONE_LINE: &[FieldKind] = &[FieldKind::Text];
pub const SEARCH: &[FieldKind] = &[FieldKind::Search];
pub const LOGIN: &[FieldKind] = &[FieldKind::Text, FieldKind::Password];
pub const SIGNUP: &[FieldKind] = &[
    FieldKind::Email,
    FieldKind::NewPassword,
    FieldKind::NewPassword,
];
pub const PROFILE: &[FieldKind] = &[
    FieldKind::Text,
    FieldKind::Email,
    FieldKind::Tel,
    FieldKind::Checkbox,
    FieldKind::Checkbox,
];
pub const INQUIRY: &[FieldKind] = &[
    FieldKind::Text,
    FieldKind::Email,
    FieldKind::Tel,
    FieldKind::Radio,
    FieldKind::Checkbox,
    FieldKind::Select,
    FieldKind::Textarea,
    FieldKind::Checkbox,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Click,
    Enter,
    Select,
    Check(bool),
    Dialog(DialogKind, &'static str, bool),
    Other,
    Space,
    Press(&'static str, Modifiers),
}

pub const CTRL: Modifiers = Modifiers {
    ctrl: true,
    meta: false,
    alt: false,
    shift: false,
};
pub const META: Modifiers = Modifiers {
    ctrl: false,
    meta: true,
    alt: false,
    shift: false,
};
pub const SHIFT: Modifiers = Modifiers {
    ctrl: false,
    meta: false,
    alt: false,
    shift: true,
};
pub const NO_KEYS: Modifiers = Modifiers {
    ctrl: false,
    meta: false,
    alt: false,
    shift: false,
};

/// A step, owned by the test, with `'static` text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    pub act: Act,
    pub page: Page<'static>,
    pub target: Option<Target<'static>>,
    pub form: Option<Form<'static>>,
}

fn shop_page() -> Page<'static> {
    Page {
        origin: SHOP,
        url: "https://shop.example/",
        title: "budeul 마켓",
        document: None,
        ..Page::default()
    }
}

pub fn target(role: &'static str, name: &'static str) -> Spec {
    Spec {
        act: Act::Click,
        page: shop_page(),
        target: Some(Target {
            role,
            name,
            ..Target::default()
        }),
        form: None,
    }
}

pub fn button(name: &'static str) -> Spec {
    target("button", name)
}

pub fn link(name: &'static str, href: &'static str) -> Spec {
    target("link", name).href(href)
}

/// Enter with the focus in a field of `form`.
pub fn enter(role: &'static str, name: &'static str, form: Form<'static>) -> Spec {
    Spec {
        act: Act::Enter,
        ..target(role, name)
    }
    .form(form)
}

pub fn dialog(kind: DialogKind, message: &'static str, accept: bool) -> Spec {
    Spec {
        act: Act::Dialog(kind, message, accept),
        page: shop_page(),
        target: None,
        form: None,
    }
}

pub fn form(fields: &'static [FieldKind], submit: &'static str) -> Form<'static> {
    Form {
        fields,
        submit_text: Some(submit),
        method: Some("post"),
        ..Form::default()
    }
}

impl Spec {
    fn with_target(mut self, edit: impl FnOnce(&mut Target<'static>)) -> Self {
        let mut target = self.target.unwrap_or_default();
        edit(&mut target);
        self.target = Some(target);
        self
    }

    pub fn act(mut self, act: Act) -> Self {
        self.act = act;
        self
    }

    pub fn page(mut self, origin: &'static str, url: &'static str, title: &'static str) -> Self {
        self.page = Page {
            origin,
            url,
            title,
            ..self.page
        };
        self
    }

    pub fn document(mut self, id: &'static str) -> Self {
        self.page.document = Some(id);
        self
    }

    pub fn role(self, role: &'static str) -> Self {
        self.with_target(|t| t.role = role)
    }

    pub fn text(self, text: &'static str) -> Self {
        self.with_target(|t| t.text = Some(text))
    }

    pub fn name(self, name: &'static str) -> Self {
        self.with_target(|t| t.name = name)
    }

    pub fn context(self, context: &'static str) -> Self {
        self.with_target(|t| t.context = Some(context))
    }

    pub fn href(self, href: &'static str) -> Self {
        self.with_target(|t| t.href = Some(href))
    }

    pub fn download(self, download: &'static str) -> Self {
        self.with_target(|t| t.download = Some(download))
    }

    pub fn input_type(self, kind: &'static str) -> Self {
        self.with_target(|t| t.input_type = Some(kind))
    }

    pub fn frame(self, origin: &'static str) -> Self {
        self.with_target(|t| t.frame_origin = Some(origin))
    }

    pub fn node(self, node: &'static str) -> Self {
        self.with_target(|t| t.node = Some(node))
    }

    pub fn question(self, question: &'static str) -> Self {
        self.with_target(|t| t.question = Some(question))
    }

    pub fn option(self, option: &'static str) -> Self {
        self.with_target(|t| t.option = Some(option))
    }

    pub fn frames(self, frames: &'static [&'static str]) -> Self {
        self.with_target(|t| {
            t.frames = frames;
            t.frame_origin = frames.first().copied();
        })
    }

    pub fn multiline(self) -> Self {
        self.with_target(|t| t.multiline = true)
    }

    pub fn opener(mut self, origin: &'static str) -> Self {
        self.page.opener_origin = Some(origin);
        self
    }

    fn with_form(mut self, edit: impl FnOnce(&mut Form<'static>)) -> Self {
        let mut form = self.form.unwrap_or_default();
        edit(&mut form);
        self.form = Some(form);
        self
    }

    pub fn form_action(self, action: &'static str, method: &'static str) -> Self {
        self.with_form(|f| {
            f.action = Some(action);
            f.method = Some(method);
        })
    }

    pub fn values(self, values: &'static [FieldValue<'static>]) -> Self {
        self.with_form(|f| f.values = values)
    }

    pub fn no_target(mut self) -> Self {
        self.target = None;
        self
    }

    pub fn form(mut self, form: Form<'static>) -> Self {
        self.form = Some(form);
        self
    }

    pub fn form_name(mut self, name: &'static str) -> Self {
        let mut form = self.form.unwrap_or_default();
        form.name = Some(name);
        self.form = Some(form);
        self
    }

    pub fn action_origin(mut self, origin: &'static str) -> Self {
        let mut form = self.form.unwrap_or_default();
        form.action_origin = Some(origin);
        self.form = Some(form);
        self
    }

    pub fn site<'a>(&'a self, call: &'a CallId, step: u32, token: Option<&'a str>) -> Site<'a> {
        Site {
            call_id: call,
            step,
            action: match self.act {
                Act::Click => Action::Click,
                Act::Enter => Action::PressEnter,
                Act::Select => Action::Select,
                Act::Check(checked) => Action::Check { checked },
                Act::Dialog(kind, message, accept) => Action::Dialog {
                    kind,
                    message,
                    accept,
                },
                Act::Other => Action::Other,
                Act::Space => Action::PressSpace,
                Act::Press(key, modifiers) => Action::Press { key, modifiers },
            },
            page: self.page,
            target: self.target,
            form: self.form,
            token,
        }
    }
}

pub fn call(id: &str) -> CallId {
    CallId::try_from(id.to_owned()).expect("a valid call id")
}
