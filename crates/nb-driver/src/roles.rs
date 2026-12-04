//! Roles as the outline writes them, and what each kind of role means for the outline.

use std::borrow::Cow;

/// Chromium's role name as the outline writes it: ARIA names as they are, Chromium's own names
/// (`RootWebArea`, `LabelText`) in lower case and in plain words.
#[expect(
    clippy::match_same_arms,
    reason = "a table with one line per name Chromium writes"
)]
pub(crate) fn outline_role(ax: &str) -> Cow<'static, str> {
    Cow::Borrowed(match ax {
        "RootWebArea" => "document",
        "Iframe" | "IframePresentational" => "iframe",
        "image" | "img" => "img",
        "LabelText" => "label",
        "Legend" => "legend",
        "LayoutTableRow" => "row",
        "LayoutTableCell" => "cell",
        "DescriptionList" => "descriptionlist",
        "DescriptionListTerm" => "term",
        "DescriptionListDetail" => "definition",
        "DisclosureTriangle" => "button",
        "Details" => "details",
        "Figcaption" => "figcaption",
        "Canvas" => "canvas",
        "Video" => "video",
        "Audio" => "audio",
        "EmbeddedObject" | "PluginObject" => "embed",
        "SvgRoot" => "graphic",
        "ColorWell" => "colorpicker",
        "Date" => "date",
        "DateTime" => "datetime",
        "InputTime" => "timefield",
        "TextFieldWithComboBox" => "combobox",
        "button" => "button",
        "link" => "link",
        "textbox" => "textbox",
        "searchbox" => "searchbox",
        "combobox" => "combobox",
        "listbox" => "listbox",
        "option" => "option",
        "checkbox" => "checkbox",
        "radio" => "radio",
        "switch" => "switch",
        "slider" => "slider",
        "spinbutton" => "spinbutton",
        "tab" => "tab",
        "tablist" => "tablist",
        "tabpanel" => "tabpanel",
        "menu" => "menu",
        "menubar" => "menubar",
        "menuitem" => "menuitem",
        "menuitemcheckbox" => "menuitemcheckbox",
        "menuitemradio" => "menuitemradio",
        "tree" => "tree",
        "treeitem" => "treeitem",
        "heading" => "heading",
        "paragraph" => "paragraph",
        "list" => "list",
        "listitem" => "listitem",
        "table" => "table",
        "grid" => "grid",
        "treegrid" => "treegrid",
        "row" => "row",
        "cell" => "cell",
        "gridcell" => "gridcell",
        "columnheader" => "columnheader",
        "rowheader" => "rowheader",
        "caption" => "caption",
        "main" => "main",
        "navigation" => "navigation",
        "banner" => "banner",
        "contentinfo" => "contentinfo",
        "complementary" => "complementary",
        "region" => "region",
        "search" => "search",
        "form" => "form",
        "article" => "article",
        "dialog" => "dialog",
        "alertdialog" => "alertdialog",
        "alert" => "alert",
        "status" => "status",
        "group" => "group",
        "radiogroup" => "radiogroup",
        "toolbar" => "toolbar",
        "separator" | "splitter" => "separator",
        "progressbar" => "progressbar",
        "meter" => "meter",
        "tooltip" => "tooltip",
        "figure" => "figure",
        "blockquote" => "blockquote",
        "generic" => "generic",
        "document" => "document",
        "application" => "application",
        "feed" => "feed",
        "note" => "note",
        "log" => "log",
        "timer" => "timer",
        "marquee" => "marquee",
        "math" => "math",
        "scrollbar" => "scrollbar",
        "definition" => "definition",
        "term" => "term",
        other => return Cow::Owned(other.to_lowercase()),
    })
}

/// Chromium roles that only format a run of text: their text joins the text around them.
pub(crate) fn is_inline(ax: &str) -> bool {
    matches!(
        ax,
        "strong"
            | "emphasis"
            | "code"
            | "mark"
            | "time"
            | "subscript"
            | "superscript"
            | "insertion"
            | "deletion"
            | "Abbr"
            | "Ruby"
            | "RubyAnnotation"
    )
}

/// Chromium roles that only group: without a name and without a reason to keep them, their
/// children move up one level.
pub(crate) fn is_wrapper(ax: &str) -> bool {
    matches!(
        ax,
        "generic"
            | "none"
            | "presentation"
            | "Section"
            | "sectionheader"
            | "sectionfooter"
            | "SectionHeader"
            | "SectionFooter"
            | "rowgroup"
            | "Legend"
            | "Pre"
            | "MenuListPopup"
    )
}

/// Outline roles that only hold other things: without a name, a ref or anything inside, a node
/// of such a role is not written.
pub(crate) fn says_nothing_when_empty(role: &str) -> bool {
    matches!(role, "group" | "list" | "listitem" | "paragraph")
}

/// What a role means for the outline, by its outline name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kind(u16);

impl Kind {
    /// A person acts on it: it gets a ref.
    pub const INTERACTIVE: u16 = 1;
    /// A form control with a value or a state.
    pub const FIELD: u16 = 1 << 1;
    /// A field a person types into.
    pub const TEXT_FIELD: u16 = 1 << 2;
    pub const LANDMARK: u16 = 1 << 3;
    /// Something `extract` can be scoped to: it gets a ref.
    pub const SCOPE: u16 = 1 << 4;
    /// Says where a control is, in `interactive` mode.
    pub const CONTEXT: u16 = 1 << 5;
    /// Its children are not written: the line says all there is.
    pub const ATOMIC: u16 = 1 << 6;
    /// A lone text child is not written into its name slot.
    pub const NO_FOLD: u16 = 1 << 7;
    /// Without a name and with one child, the child takes its place.
    pub const UNWRAPS: u16 = 1 << 8;
    pub const HEADING: u16 = 1 << 9;
    pub const LINK: u16 = 1 << 10;
    pub const BUTTON: u16 = 1 << 11;
    pub const FORM: u16 = 1 << 12;

    pub fn of(role: &str) -> Kind {
        use Kind as K;
        Kind(match role {
            "button" => K::INTERACTIVE | K::BUTTON,
            "link" => K::INTERACTIVE | K::LINK,
            "textbox" | "searchbox" | "spinbutton" | "date" | "datetime" | "timefield" => {
                K::INTERACTIVE | K::FIELD | K::TEXT_FIELD | K::ATOMIC
            }
            "combobox" => K::INTERACTIVE | K::FIELD | K::TEXT_FIELD,
            "listbox" => K::INTERACTIVE | K::FIELD | K::CONTEXT | K::NO_FOLD,
            "checkbox" | "radio" | "switch" | "slider" | "colorpicker" => {
                K::INTERACTIVE | K::FIELD | K::ATOMIC
            }
            "option" | "tab" | "menuitem" | "menuitemcheckbox" | "menuitemradio" | "treeitem" => {
                K::INTERACTIVE
            }
            "heading" => K::HEADING,
            "main" | "navigation" | "banner" | "contentinfo" | "complementary" | "region"
            | "search" => K::LANDMARK | K::SCOPE | K::CONTEXT | K::NO_FOLD,
            "form" => K::LANDMARK | K::SCOPE | K::CONTEXT | K::NO_FOLD | K::FORM,
            "article" | "table" | "grid" | "treegrid" | "dialog" | "alertdialog" | "iframe"
            | "tabpanel" | "feed" | "figure" => K::SCOPE | K::CONTEXT | K::NO_FOLD,
            "radiogroup" | "toolbar" | "tablist" | "menu" | "menubar" | "row" | "tree"
            | "details" => K::CONTEXT | K::NO_FOLD,
            "group" => K::CONTEXT | K::NO_FOLD | K::UNWRAPS,
            "listitem" => K::CONTEXT | K::UNWRAPS,
            "paragraph" | "generic" | "cell" | "gridcell" => K::UNWRAPS,
            "list" | "descriptionlist" | "document" => K::NO_FOLD,
            "img" | "separator" | "progressbar" | "meter" | "scrollbar" | "canvas" | "video"
            | "audio" | "embed" | "graphic" => K::ATOMIC,
            _ => 0,
        })
    }

    pub fn is(self, what: u16) -> bool {
        self.0 & what != 0
    }
}

/// Whether a ref of role `from` may be rebound to an element of role `to`: the same role, or
/// both in one of the three sets of roles that sites swap for each other.
pub(crate) fn compatible(from: &str, to: &str) -> bool {
    const SETS: [&[&str]; 3] = [
        &["textbox", "searchbox", "combobox", "spinbutton"],
        &["button", "link", "menuitem"],
        &["checkbox", "switch", "radio"],
    ];
    from == to
        || SETS
            .iter()
            .any(|set| set.contains(&from) && set.contains(&to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_chromiums_own_roles_in_plain_words() {
        assert_eq!(outline_role("RootWebArea"), "document");
        assert_eq!(outline_role("Iframe"), "iframe");
        assert_eq!(outline_role("button"), "button");
        assert_eq!(outline_role("MathMLFraction"), "mathmlfraction");
        assert!(matches!(outline_role("link"), Cow::Borrowed(_)));
    }

    #[test]
    fn rebinding_takes_the_same_role_or_a_role_of_the_same_set() {
        assert!(compatible("searchbox", "combobox"));
        assert!(compatible("button", "link"));
        assert!(compatible("radio", "switch"));
        assert!(compatible("heading", "heading"));
        assert!(!compatible("button", "textbox"));
        assert!(!compatible("heading", "paragraph"));
    }
}
