//! Keys: what `press` names and what `type` sends, as the events of a US keyboard.

use std::borrow::Cow;

use nb_api::ApiError;
use nb_cdp::protocol::input::{DispatchKeyEvent, ImeSetComposition, KeyEventType};

pub(crate) const ALT: u8 = 1;
pub(crate) const CONTROL: u8 = 2;
pub(crate) const META: u8 = 4;
pub(crate) const SHIFT: u8 = 8;

/// One key as `Input.dispatchKeyEvent` wants it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_field_names,
    reason = "`key` is the DOM's name for the field"
)]
pub(crate) struct Key {
    /// The DOM `key`: `Enter`, `a`, `A`.
    pub key: Cow<'static, str>,
    /// The DOM `code`: `Enter`, `KeyA`.
    pub code: Cow<'static, str>,
    /// The Windows virtual key code, which is also the DOM `keyCode`.
    pub vk: u32,
    /// What the key puts into a field. Enter has one for the browser's sake (`\r`).
    pub text: Option<Cow<'static, str>>,
    /// The key writes a character.
    pub prints: bool,
}

const fn named(key: &'static str, code: &'static str, vk: u32) -> Key {
    Key {
        key: Cow::Borrowed(key),
        code: Cow::Borrowed(code),
        vk,
        text: None,
        prints: false,
    }
}

pub(crate) const DELETE: Key = named("Delete", "Delete", 46);

/// What a keyboard reports for any key while an input method has the keys, and what a
/// phone's keyboard reports for nearly every key: `Process` with key code 229 and no `code`.
/// Text that is not typed key by key goes in between the press and the release of this one.
pub(crate) static COMPOSING: Key = named("Process", "", 229);

impl Key {
    /// Its press and its release, with the modifiers held.
    pub(crate) fn events(&self, modifiers: u8) -> (DispatchKeyEvent<'_>, DispatchKeyEvent<'_>) {
        let event = |kind, text| DispatchKeyEvent {
            kind,
            modifiers,
            key: &self.key,
            code: &self.code,
            windows_virtual_key_code: self.vk,
            text,
        };
        let down = match self.text.as_deref() {
            Some(text) => event(KeyEventType::KeyDown, Some(text)),
            None => event(KeyEventType::RawKeyDown, None),
        };
        (down, event(KeyEventType::KeyUp, None))
    }
}

const ENTER: Key = Key {
    key: Cow::Borrowed("Enter"),
    code: Cow::Borrowed("Enter"),
    vk: 13,
    text: Some(Cow::Borrowed("\r")),
    prints: false,
};

/// The keys with a name: what a step may write (lower case), the DOM `key`, the DOM `code`,
/// the virtual key code.
const NAMED: [(&str, &str, &str, u32); 44] = [
    ("tab", "Tab", "Tab", 9),
    ("escape", "Escape", "Escape", 27),
    ("esc", "Escape", "Escape", 27),
    ("backspace", "Backspace", "Backspace", 8),
    ("delete", "Delete", "Delete", 46),
    ("del", "Delete", "Delete", 46),
    ("insert", "Insert", "Insert", 45),
    ("arrowup", "ArrowUp", "ArrowUp", 38),
    ("up", "ArrowUp", "ArrowUp", 38),
    ("arrowdown", "ArrowDown", "ArrowDown", 40),
    ("down", "ArrowDown", "ArrowDown", 40),
    ("arrowleft", "ArrowLeft", "ArrowLeft", 37),
    ("left", "ArrowLeft", "ArrowLeft", 37),
    ("arrowright", "ArrowRight", "ArrowRight", 39),
    ("right", "ArrowRight", "ArrowRight", 39),
    ("home", "Home", "Home", 36),
    ("end", "End", "End", 35),
    ("pageup", "PageUp", "PageUp", 33),
    ("pgup", "PageUp", "PageUp", 33),
    ("pagedown", "PageDown", "PageDown", 34),
    ("pgdn", "PageDown", "PageDown", 34),
    ("f1", "F1", "F1", 112),
    ("f2", "F2", "F2", 113),
    ("f3", "F3", "F3", 114),
    ("f4", "F4", "F4", 115),
    ("f5", "F5", "F5", 116),
    ("f6", "F6", "F6", 117),
    ("f7", "F7", "F7", 118),
    ("f8", "F8", "F8", 119),
    ("f9", "F9", "F9", 120),
    ("f10", "F10", "F10", 121),
    ("f11", "F11", "F11", 122),
    ("f12", "F12", "F12", 123),
    ("shift", "Shift", "ShiftLeft", 16),
    ("control", "Control", "ControlLeft", 17),
    ("ctrl", "Control", "ControlLeft", 17),
    ("alt", "Alt", "AltLeft", 18),
    ("option", "Alt", "AltLeft", 18),
    ("meta", "Meta", "MetaLeft", 91),
    ("cmd", "Meta", "MetaLeft", 91),
    ("command", "Meta", "MetaLeft", 91),
    ("capslock", "CapsLock", "CapsLock", 20),
    ("contextmenu", "ContextMenu", "ContextMenu", 93),
    ("menu", "ContextMenu", "ContextMenu", 93),
];

/// The keys of the punctuation row by row: the character, the one Shift makes of it, the DOM
/// `code`, the virtual key code.
const PUNCTUATION: [(char, char, &str, u32); 11] = [
    ('`', '~', "Backquote", 192),
    ('-', '_', "Minus", 189),
    ('=', '+', "Equal", 187),
    ('[', '{', "BracketLeft", 219),
    (']', '}', "BracketRight", 221),
    ('\\', '|', "Backslash", 220),
    (';', ':', "Semicolon", 186),
    ('\'', '"', "Quote", 222),
    (',', '<', "Comma", 188),
    ('.', '>', "Period", 190),
    ('/', '?', "Slash", 191),
];
/// What Shift makes of the digits 0 to 9.
const SHIFTED_DIGITS: [char; 10] = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];

/// The key that writes `c` on a US keyboard, and whether it takes Shift. `None` for a
/// character that keyboard has no key for.
fn key_of(c: char) -> Option<(Key, bool)> {
    let printing = |code: Cow<'static, str>, vk: u32| Key {
        key: Cow::Owned(c.to_string()),
        code,
        vk,
        text: Some(Cow::Owned(c.to_string())),
        prints: true,
    };
    if c == ' ' {
        return Some((printing(Cow::Borrowed("Space"), 32), false));
    }
    if c.is_ascii_alphabetic() {
        let upper = c.to_ascii_uppercase();
        return Some((
            printing(Cow::Owned(format!("Key{upper}")), u32::from(upper)),
            c.is_ascii_uppercase(),
        ));
    }
    if c.is_ascii_digit() {
        return Some((
            printing(Cow::Owned(format!("Digit{c}")), u32::from(c)),
            false,
        ));
    }
    if let Some(digit) = SHIFTED_DIGITS.iter().position(|&shifted| shifted == c) {
        let vk = 48 + u32::try_from(digit).ok()?;
        return Some((printing(Cow::Owned(format!("Digit{digit}")), vk), true));
    }
    PUNCTUATION.iter().find_map(|&(plain, shifted, code, vk)| {
        (c == plain || c == shifted).then(|| (printing(Cow::Borrowed(code), vk), c == shifted))
    })
}

fn modifier(name: &str) -> Option<u8> {
    Some(match name.to_ascii_lowercase().as_str() {
        "alt" | "option" => ALT,
        "control" | "ctrl" => CONTROL,
        "meta" | "cmd" | "command" => META,
        "shift" => SHIFT,
        _ => return None,
    })
}

fn unknown(written: &str, what: &str) -> ApiError {
    ApiError::invalid_argument(format!(
        "press does not know {what} in `{written}`; write a key such as Enter, Tab, Escape, \
         ArrowDown or a, alone or after modifiers as in Control+a"
    ))
}

/// What a `press` step names: the modifiers held and the key. `Control+Shift+A`, `Enter`,
/// `a`, `+`.
pub(crate) fn chord(written: &str) -> Result<(u8, Key), ApiError> {
    // The plus key itself is written as the last character.
    let (held, name) = if written == "+" {
        ("", "+")
    } else if let Some(held) = written.strip_suffix("++") {
        (held, "+")
    } else {
        written.rsplit_once('+').unwrap_or(("", written))
    };
    let mut modifiers = 0;
    if !held.is_empty() {
        for part in held.split('+') {
            modifiers |= modifier(part.trim()).ok_or_else(|| unknown(written, "the modifier"))?;
        }
    }
    let name = if name == " " { name } else { name.trim() };
    let lower = name.to_ascii_lowercase();
    let by_name = match lower.as_str() {
        "enter" | "return" => Some(ENTER),
        "space" | "spacebar" => key_of(' ').map(|(key, _)| key),
        _ => NAMED
            .iter()
            .find(|(written, ..)| *written == lower)
            .map(|&(_, key, code, vk)| named(key, code, vk)),
    };
    let mut key = if let Some(key) = by_name {
        key
    } else {
        let mut chars = name.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return Err(unknown(written, "the key"));
        };
        // Shift held makes a capital of a letter, as on the keyboard.
        let c = if modifiers & SHIFT != 0 {
            c.to_ascii_uppercase()
        } else {
            c
        };
        let (key, shifted) = key_of(c).ok_or_else(|| unknown(written, "the key"))?;
        if shifted {
            modifiers |= SHIFT;
        }
        key
    };
    // With Control, Alt or Meta held a key is a command, not a character.
    if modifiers & (ALT | CONTROL | META) != 0 && key.prints {
        key.text = None;
        key.prints = false;
    }
    Ok((modifiers, key))
}

/// Whether pressing the key puts text into the field with the focus: a character, or a paste.
pub(crate) fn writes(modifiers: u8, key: &Key) -> bool {
    let command = modifiers & (CONTROL | META) != 0 && modifiers & ALT == 0;
    let paste = (command && key.key.eq_ignore_ascii_case("v"))
        || (modifiers == SHIFT && key.key == "Insert");
    key.prints || paste
}

/// A part of a text to type.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Piece<'t> {
    /// A character the keyboard has a key for, with the modifiers it takes; or Enter for a
    /// line break.
    Key(u8, Key),
    /// A run of other text, which goes in the way an input method commits it.
    Text(&'t str),
}

/// A text as what typing it sends: a key press for each character a US keyboard has and for
/// each line break, and the runs in between as text.
pub(crate) fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    // Where the text not yet handed out begins.
    let mut run = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        // The `\r` of a `\r\n` is dropped: the `\n` that follows is the line break.
        let dropped = c == '\r' && chars.peek().is_some_and(|&(_, next)| next == '\n');
        let key = match c {
            _ if dropped => None,
            '\n' | '\r' => Some((ENTER, false)),
            c if c.is_ascii() => key_of(c),
            _ => None,
        };
        if key.is_none() && !dropped {
            continue;
        }
        if run < at {
            pieces.push(Piece::Text(&text[run..at]));
        }
        run = at + c.len_utf8();
        if let Some((key, shifted)) = key {
            pieces.push(Piece::Key(if shifted { SHIFT } else { 0 }, key));
        }
    }
    if run < text.len() {
        pieces.push(Piece::Text(&text[run..]));
    }
    pieces
}

/// What comes before the commit of a text that people compose, so that the page gets the
/// composition events too. `None` for any other text.
pub(crate) fn composition(text: &str) -> Option<ImeSetComposition<'_>> {
    let end = i32::try_from(text.encode_utf16().count()).unwrap_or(i32::MAX);
    composed(text).then_some(ImeSetComposition {
        text,
        selection_start: end,
        selection_end: end,
    })
}

/// Whether the text has characters people enter through an input method that composes them:
/// Hangul, kana, Han. Pages for those languages often act on the composition events.
fn composed(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            u32::from(c),
            0x1100..=0x11ff | 0x3040..=0x30ff | 0x3130..=0x318f | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xa960..=0xa97f | 0xac00..=0xd7ff
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_keys_and_chords() {
        let (modifiers, key) = chord("Enter").unwrap();
        assert_eq!(
            (
                modifiers,
                &*key.key,
                &*key.code,
                key.vk,
                key.text.as_deref()
            ),
            (0, "Enter", "Enter", 13, Some("\r"))
        );
        assert!(!key.prints);
        for (written, key, code, vk) in [
            ("escape", "Escape", "Escape", 27),
            ("Esc", "Escape", "Escape", 27),
            ("ArrowDown", "ArrowDown", "ArrowDown", 40),
            ("down", "ArrowDown", "ArrowDown", 40),
            ("PageUp", "PageUp", "PageUp", 33),
            ("F5", "F5", "F5", 116),
            ("Tab", "Tab", "Tab", 9),
            ("Backspace", "Backspace", "Backspace", 8),
        ] {
            let (modifiers, read) = chord(written).unwrap();
            assert_eq!(
                (
                    modifiers,
                    &*read.key,
                    &*read.code,
                    read.vk,
                    read.text.as_deref()
                ),
                (0, key, code, vk, None),
                "{written}"
            );
        }
        // A character is the key that writes it; a capital or a sign on a digit takes Shift.
        let (modifiers, key) = chord("a").unwrap();
        assert_eq!(
            (
                modifiers,
                &*key.key,
                &*key.code,
                key.vk,
                key.text.as_deref()
            ),
            (0, "a", "KeyA", 65, Some("a"))
        );
        let (modifiers, key) = chord("A").unwrap();
        assert_eq!(
            (
                modifiers,
                &*key.key,
                &*key.code,
                key.vk,
                key.text.as_deref()
            ),
            (SHIFT, "A", "KeyA", 65, Some("A"))
        );
        let (modifiers, key) = chord("%").unwrap();
        assert_eq!(
            (modifiers, &*key.key, &*key.code, key.vk),
            (SHIFT, "%", "Digit5", 53)
        );
        let (modifiers, key) = chord("Space").unwrap();
        assert_eq!(
            (
                modifiers,
                &*key.key,
                &*key.code,
                key.vk,
                key.text.as_deref()
            ),
            (0, " ", "Space", 32, Some(" "))
        );
        let (modifiers, key) = chord("+").unwrap();
        assert_eq!((modifiers, &*key.key, &*key.code), (SHIFT, "+", "Equal"));

        // With Control, Alt or Meta the key is a command and writes nothing.
        let (modifiers, key) = chord("Control+a").unwrap();
        assert_eq!(
            (
                modifiers,
                &*key.key,
                key.vk,
                key.text.as_deref(),
                key.prints
            ),
            (CONTROL, "a", 65, None, false)
        );
        let (modifiers, key) = chord("ctrl+shift+ArrowLeft").unwrap();
        assert_eq!((modifiers, &*key.key), (CONTROL | SHIFT, "ArrowLeft"));
        let (modifiers, key) = chord("Meta++").unwrap();
        assert_eq!((modifiers, &*key.key), (META | SHIFT, "+"));
        let (modifiers, key) = chord("Shift+Tab").unwrap();
        assert_eq!((modifiers, &*key.key), (SHIFT, "Tab"));
        let (modifiers, key) = chord("Shift+a").unwrap();
        assert_eq!(
            (modifiers, &*key.key, key.text.as_deref()),
            (SHIFT, "A", Some("A"))
        );
    }

    #[test]
    fn refuses_what_is_no_key() {
        for written in [
            "",
            "Entr",
            "Hyper+a",
            "Control+",
            "ab",
            "가",
            "Control+Enter+a+b",
        ] {
            let error = chord(written).unwrap_err();
            assert_eq!(error.code, nb_api::ErrorCode::InvalidArgument, "{written}");
            assert!(error.message.contains("Control+a"), "{}", error.message);
        }
    }

    #[test]
    fn knows_which_presses_write_into_a_field() {
        let writes_text = |written: &str| {
            let (modifiers, key) = chord(written).unwrap();
            writes(modifiers, &key)
        };
        for written in [
            "a",
            "A",
            "5",
            "Space",
            "Shift+a",
            "Control+v",
            "Control+V",
            "Meta+v",
            "Shift+Insert",
        ] {
            assert!(writes_text(written), "{written}");
        }
        for written in [
            "Enter",
            "Tab",
            "Backspace",
            "Delete",
            "ArrowDown",
            "Control+a",
            "Control+c",
            "Escape",
            "Insert",
        ] {
            assert!(!writes_text(written), "{written}");
        }
    }

    #[test]
    fn splits_a_text_into_keys_and_runs_for_the_input_method() {
        let typed = pieces("Hi 서울!\r\n둘");
        let shown: Vec<String> = typed
            .iter()
            .map(|piece| match piece {
                Piece::Key(modifiers, key) => format!("{modifiers}:{}", key.key),
                Piece::Text(text) => format!("text:{text}"),
            })
            .collect();
        assert_eq!(
            shown,
            [
                "8:H",
                "0:i",
                "0: ",
                "text:서울",
                "8:!",
                "0:Enter",
                "text:둘"
            ]
        );
        assert_eq!(pieces(""), Vec::new());
        assert_eq!(pieces("한강"), [Piece::Text("한강")]);
        // A tab is text: in a field a person pastes it, the key would move the focus.
        assert_eq!(pieces("\t"), [Piece::Text("\t")]);
    }

    #[test]
    fn knows_the_scripts_an_input_method_composes() {
        for text in ["홍길동", "ㅎ", "かな", "カナ", "漢字", "abc 한"] {
            assert!(composed(text), "{text}");
        }
        for text in ["", "abc", "Ünïcode", "123-456", "привет"] {
            assert!(!composed(text), "{text}");
        }
    }
}
