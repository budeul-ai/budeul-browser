//! Conditional guidance for the reader. These cues never authorize an input,
//! identify a trusted login origin or change the guard's decision.
use super::{DomDoc, Node, Place, Tree, flag};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FormHint {
    Secret,
    SignIn,
}

fn sign_in_label(name: &str) -> bool {
    if name.len() > 160 {
        return false;
    }
    let label = name.trim();
    if label.ends_with("로그인") || label.ends_with("로그인하기") {
        return true;
    }
    let label = label.to_ascii_lowercase();
    ["sign in", "log in", "login", "sign-in"]
        .iter()
        .any(|prefix| {
            label.strip_prefix(prefix).is_some_and(|rest| {
                rest.is_empty() || rest.starts_with(" with ") || rest.starts_with(" to ")
            })
        })
}

/// An actual submit control in a form. A link to a login screen, a menu
/// button and text describing somebody else's form are not submissions.
pub(super) fn sign_in_submit(dom: &DomDoc<'_, '_>, mut at: u32, name: &str) -> bool {
    if !sign_in_label(name) {
        return false;
    }
    let kind = dom.attribute(at, dom.keys.kind);
    match dom.tag(at) {
        "BUTTON" if kind.is_none_or(|s| s.eq_ignore_ascii_case("submit")) => {}
        "INPUT" if kind.is_some_and(|s| s.eq_ignore_ascii_case("submit")) => {}
        _ => return false,
    }
    for _ in 0..32 {
        let Some(parent) = dom
            .document
            .nodes
            .parent_index
            .get(at as usize)
            .and_then(|&index| u32::try_from(index).ok())
            .filter(|&index| index < at)
        else {
            break;
        };
        if dom.tag(parent) == "FORM" {
            return true;
        }
        at = parent;
    }
    false
}

impl Tree {
    /// Site operations treat only actual secret fields as a blocking cue.
    pub fn asks_for_a_secret(&self) -> bool {
        self.form_hint() == Some(FormHint::Secret)
    }

    pub fn form_hint(&self) -> Option<FormHint> {
        let in_chrome = |node: &Node| {
            let mut at = node.parent;
            while let Some(parent) = self.nodes.get(at as usize) {
                if matches!(
                    &*parent.role,
                    "banner" | "navigation" | "complementary" | "contentinfo"
                ) {
                    return true;
                }
                at = parent.parent;
            }
            false
        };
        let mut hint = None;
        for node in &self.nodes {
            if !node.has(flag::SECRET | flag::SIGN_IN_SUBMIT)
                || node.place != Place::InView
                || node.has(flag::DISABLED)
                || in_chrome(node)
            {
                continue;
            }
            if node.has(flag::SECRET) {
                return Some(FormHint::Secret);
            }
            hint = Some(FormHint::SignIn);
        }
        hint
    }
}

#[cfg(test)]
mod tests {
    use super::sign_in_label;

    #[test]
    fn distinguishes_account_actions_from_links_to_help_and_public_access() {
        for label in [
            "로그인",
            "기존 계정으로 로그인하기",
            "Sign in",
            "LOG IN with a passkey",
            "Login to portal",
        ] {
            assert!(sign_in_label(label), "{label}");
        }
        for label in [
            "로그인 도움말",
            "로그인 없이 계속",
            "Sign in help",
            "Browse without login",
            "Logout",
            "Register",
        ] {
            assert!(!sign_in_label(label), "{label}");
        }
    }
}
