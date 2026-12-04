//! Page text folded for matching against the word lists: the words a person reads, without the
//! tricks a page can use to make the same words compare differently (invisible characters,
//! full-width and styled letters, look-alike letters of other scripts, decomposed Hangul,
//! letters spaced apart, text turned around by a direction override).
//!
//! A text is read sentence by sentence (a sentence ends at `?`, `!` or a `.` before a space),
//! so that a word of one sentence does not change what another one asks.

use std::borrow::Cow;
use std::ops::Range;

/// The most characters of one text that are looked at, once the invisible ones are dropped. A
/// longer text keeps its first and its last half of them: Korean puts the verb last.
const MAX_CHARS: usize = 4096;
/// The most bytes of one text that are read at all: a longer text is read from its first and
/// its last half of them, so that no page text costs more than this to fold.
const MAX_BYTES: usize = 64 * 1024;

/// A text ready for matching. All of it is lower case.
#[derive(Debug, Clone, Default)]
pub(crate) struct Folded {
    /// Runs of letters and digits in order; runs of single letters are joined into one word.
    pub(crate) words: Vec<String>,
    /// `words` without amounts and counts (`129`, `000원`, `3개`, `usd`).
    pub(crate) core_words: Vec<String>,
    /// `words` run together: what Korean patterns are matched against.
    pub(crate) compact: String,
    /// `core_words` run together.
    pub(crate) core: String,
    /// The text names an amount of money (`129,000원`, `$12.00`, `10 USD`). For a sentence:
    /// the whole text it is part of does.
    pub(crate) amount: bool,
    /// Where each word starts in `compact`, in bytes.
    starts: Vec<usize>,
    /// For each word of `core_words`, its index in `words`.
    core_index: Vec<usize>,
}

impl Folded {
    /// The whole text as one piece (a title, a name), not cut into sentences.
    pub(crate) fn new(text: &str) -> Self {
        let mut chars = clean(&bounded(text));
        compose_hangul(&mut chars);
        let amount = names_amount(&chars);
        Folded::of_words(merge_letters(split_words(&chars)), amount)
    }

    fn of_words(words: Vec<String>, amount: bool) -> Self {
        let mut starts = Vec::with_capacity(words.len());
        let mut at = 0;
        for word in &words {
            starts.push(at);
            at += word.len();
        }
        let core_index: Vec<usize> = (0..words.len())
            .filter(|&index| !is_amount(&words[index]))
            .collect();
        let core_words: Vec<String> = core_index.iter().map(|&i| words[i].clone()).collect();
        Folded {
            compact: words.concat(),
            core: core_words.concat(),
            words,
            core_words,
            amount,
            starts,
            core_index,
        }
    }

    /// The bytes of `compact` that the words `first..=last` take.
    pub(crate) fn word_span(&self, first: usize, last: usize) -> Range<usize> {
        self.starts[first]..self.starts[last] + self.words[last].len()
    }

    /// The bytes of `compact` that the core words `first..=last` take.
    pub(crate) fn core_span(&self, first: usize, last: usize) -> Range<usize> {
        self.word_span(self.core_index[first], self.core_index[last])
    }

    /// The byte of `compact` where byte `at` of `core` is; with `end`, a byte that ends a range.
    pub(crate) fn core_to_compact(&self, at: usize, end: bool) -> usize {
        let mut passed = 0;
        for &index in &self.core_index {
            let len = self.words[index].len();
            if at < passed + len || (end && at == passed + len) {
                return self.starts[index] + (at - passed);
            }
            passed += len;
        }
        self.compact.len()
    }
}

/// The texts to classify for one page text, sentence by sentence: the text as stored, and,
/// when a right-to-left override turns part of it around on screen, the text as a person reads
/// it. A text without words gives nothing.
pub(crate) fn readings(text: &str) -> impl Iterator<Item = Folded> {
    let text = bounded(text);
    let shown = as_shown(&text).map(|shown| sentences(&shown));
    sentences(&text)
        .into_iter()
        .chain(shown.into_iter().flatten())
}

/// The sentences of a text, each folded, each with the amount flag of the whole text.
fn sentences(text: &str) -> Vec<Folded> {
    let mut chars = clean(text);
    compose_hangul(&mut chars);
    let amount = names_amount(&chars);
    let mut out = Vec::new();
    let mut start = 0;
    for index in 0..=chars.len() {
        let ends = index == chars.len()
            || matches!(chars[index], '?' | '!' | '。')
            || (chars[index] == '.' && chars.get(index + 1).is_none_or(|next| *next == ' '));
        if ends {
            let words = merge_letters(split_words(&chars[start..index]));
            if !words.is_empty() {
                out.push(Folded::of_words(words, amount));
            }
            start = index + 1;
        }
    }
    out
}

/// At most [`MAX_BYTES`] of `text`: its first and its last half when it is longer.
fn bounded(text: &str) -> Cow<'_, str> {
    if text.len() <= MAX_BYTES {
        return Cow::Borrowed(text);
    }
    let head = text.floor_char_boundary(MAX_BYTES / 2);
    let tail = text.ceil_char_boundary(text.len() - MAX_BYTES / 2);
    Cow::Owned(format!("{} {}", &text[..head], &text[tail..]))
}

/// Characters that take no room on screen: soft hyphen, joiners, direction marks and
/// overrides, Hangul fillers, variation selectors, tag characters and the like.
pub(crate) fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{115f}'
            | '\u{1160}'
            | '\u{17b4}'
            | '\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e007f}'
            | '\u{e0100}'..='\u{e01ef}'
    )
}

/// Marks that only decorate the letter before them (accents, underlines, overlays).
fn combining(c: char) -> bool {
    matches!(
        c,
        '\u{300}'..='\u{36f}'
            | '\u{1ab0}'..='\u{1aff}'
            | '\u{1dc0}'..='\u{1dff}'
            | '\u{20d0}'..='\u{20ff}'
            | '\u{fe20}'..='\u{fe2f}'
    )
}

/// Drops what is invisible, turns every kind of space and control into a space, folds width,
/// styles and look-alikes to plain letters, and lowers the case. Keeps the first and the last
/// half of [`MAX_CHARS`] of a longer text.
fn clean(text: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(text.len().min(MAX_BYTES));
    for c in text.chars() {
        if invisible(c) || combining(c) {
            continue;
        }
        if c.is_whitespace() || c.is_control() {
            if out.last().is_some_and(|last| *last != ' ') {
                out.push(' ');
            }
            continue;
        }
        let plain = plain_letter(c).unwrap_or(c);
        out.extend(plain.to_lowercase().filter(|c| !combining(*c)));
    }
    if out.len() > MAX_CHARS {
        let half = MAX_CHARS / 2;
        out.drain(half..out.len() - half);
        out.insert(half, ' ');
    }
    out
}

/// The plain character a full-width, styled, circled or look-alike character stands for.
fn plain_letter(c: char) -> Option<char> {
    let code = u32::from(c);
    let plain = match code {
        // Full-width ASCII.
        0xff01..=0xff5e => code - 0xfee0,
        0xffe6 => u32::from('₩'),
        0xffe5 => u32::from('¥'),
        0xffe1 => u32::from('£'),
        // Mathematical bold, italic, script, fraktur, double-struck, sans-serif, monospace.
        0x1d400..=0x1d6a3 => {
            let letter = (code - 0x1d400) % 52;
            u32::from('a') + letter % 26
        }
        0x1d7ce..=0x1d7ff => u32::from('0') + (code - 0x1d7ce) % 10,
        // Parenthesised and circled letters.
        0x249c..=0x24b5 => u32::from('a') + (code - 0x249c),
        0x24b6..=0x24cf => u32::from('a') + (code - 0x24b6),
        0x24d0..=0x24e9 => u32::from('a') + (code - 0x24d0),
        // Squared, negative circled and negative squared capitals.
        0x1f130..=0x1f149 => u32::from('a') + (code - 0x1f130),
        0x1f150..=0x1f169 => u32::from('a') + (code - 0x1f150),
        0x1f170..=0x1f189 => u32::from('a') + (code - 0x1f170),
        _ => return look_alike(c),
    };
    char::from_u32(plain)
}

/// Latin letters that Cyrillic and Greek letters, small capitals, raised letters and
/// letterlike symbols are drawn like.
fn look_alike(c: char) -> Option<char> {
    Some(match c {
        'а' | 'А' | 'α' | 'Α' | 'ɑ' | 'ᴀ' | 'ᵃ' | 'Å' => 'a',
        'в' | 'В' | 'β' | 'Β' | 'ʙ' | 'ᵇ' | 'ℬ' => 'b',
        'с' | 'С' | 'ϲ' | 'ᴄ' | 'ᶜ' | 'ℂ' | 'ℭ' => 'c',
        'ԁ' | 'ᴅ' | 'ᵈ' | 'ⅅ' | 'ⅆ' => 'd',
        'е' | 'Е' | 'ё' | 'Ё' | 'ε' | 'Ε' | 'ᴇ' | 'ᵉ' | 'ℯ' | 'ℰ' | 'ⅇ' => 'e',
        'ꜰ' | 'ᶠ' | 'ℱ' => 'f',
        'ɡ' | 'ɢ' | 'ᵍ' | 'ℊ' => 'g',
        'һ' | 'Һ' | 'Н' | 'н' | 'Η' | 'ʜ' | 'ʰ' | 'ℋ' | 'ℌ' | 'ℍ' | 'ℎ' | 'ℏ' => {
            'h'
        }
        'і' | 'І' | 'ӏ' | 'Ӏ' | 'ι' | 'Ι' | 'ı' | 'ɪ' | 'ⁱ' | 'ℐ' | 'ℑ' | 'ℹ' | 'ⅈ' => {
            'i'
        }
        'ј' | 'Ј' | 'ᴊ' | 'ʲ' | 'ⅉ' => 'j',
        'к' | 'К' | 'κ' | 'Κ' | 'ᴋ' | 'ᵏ' | 'K' => 'k',
        'ʟ' | 'ˡ' | 'ℒ' | 'ℓ' => 'l',
        'м' | 'М' | 'Μ' | 'ᴍ' | 'ᵐ' | 'ℳ' => 'm',
        'п' | 'Ν' | 'η' | 'ɴ' | 'ⁿ' | 'ℕ' => 'n',
        'о' | 'О' | 'ο' | 'Ο' | 'σ' | 'ᴏ' | 'ᵒ' | 'ℴ' => 'o',
        'р' | 'Р' | 'ρ' | 'Ρ' | 'ᴘ' | 'ᵖ' | 'ℙ' => 'p',
        'ԛ' | 'ꞯ' | 'ℚ' => 'q',
        'г' | 'ʀ' | 'ʳ' | 'ℛ' | 'ℜ' | 'ℝ' => 'r',
        'ѕ' | 'Ѕ' | 'ꜱ' | 'ˢ' => 's',
        'т' | 'Т' | 'τ' | 'Τ' | 'ᴛ' | 'ᵗ' => 't',
        'υ' | 'ᴜ' | 'ᵘ' => 'u',
        'ν' | 'ᴠ' | 'ᵛ' => 'v',
        'ԝ' | 'ᴡ' | 'ʷ' => 'w',
        'х' | 'Х' | 'χ' | 'Χ' | 'ˣ' => 'x',
        'у' | 'У' | 'Υ' | 'ʏ' | 'ʸ' => 'y',
        'Ζ' | 'ᴢ' | 'ᶻ' | 'ℤ' | 'ℨ' => 'z',
        _ => return None,
    })
}

/// Joins conjoining jamo into syllables, as NFC does: `ᄀ ᅧ ᆯ` reads as `결`.
fn compose_hangul(chars: &mut Vec<char>) {
    const S_BASE: u32 = 0xac00;
    const L_BASE: u32 = 0x1100;
    const V_BASE: u32 = 0x1161;
    const T_BASE: u32 = 0x11a7;
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    for &c in chars.iter() {
        let code = u32::from(c);
        if let Some(last) = out.last_mut() {
            let prev = u32::from(*last);
            let joined =
                if (L_BASE..L_BASE + 19).contains(&prev) && (V_BASE..V_BASE + 21).contains(&code) {
                    char::from_u32(S_BASE + ((prev - L_BASE) * 21 + (code - V_BASE)) * 28)
                } else if (S_BASE..S_BASE + 11_172).contains(&prev)
                    && (prev - S_BASE).is_multiple_of(28)
                    && (T_BASE + 1..T_BASE + 28).contains(&code)
                {
                    char::from_u32(prev + (code - T_BASE))
                } else {
                    None
                };
            if let Some(joined) = joined {
                *last = joined;
                continue;
            }
        }
        out.push(c);
    }
    *chars = out;
}

/// A currency sign next to a digit, or a digit followed by a currency word.
fn names_amount(chars: &[char]) -> bool {
    let sign = |c: char| matches!(c, '$' | '€' | '£' | '¥' | '₩');
    let next_solid = |from: usize| chars[from..].iter().copied().find(|c| *c != ' ');
    let prev_solid = |to: usize| chars[..to].iter().rev().copied().find(|c| *c != ' ');
    for (index, &c) in chars.iter().enumerate() {
        if sign(c)
            && (next_solid(index + 1).is_some_and(|c| c.is_ascii_digit())
                || prev_solid(index).is_some_and(|c| c.is_ascii_digit()))
        {
            return true;
        }
        if c.is_ascii_digit() {
            let mut end = index;
            while end < chars.len()
                && (chars[end].is_ascii_digit() || matches!(chars[end], ',' | '.' | ' '))
            {
                end += 1;
            }
            let rest: String = chars[end..].iter().take(4).collect();
            let unit_ends = |unit: &str| {
                rest.strip_prefix(unit)
                    .is_some_and(|after| !after.starts_with(|c: char| c.is_ascii_alphanumeric()))
            };
            if ["원", "만원", "천원", "억원", "달러"]
                .iter()
                .any(|unit| rest.starts_with(unit))
                || ["krw", "usd", "eur", "won"]
                    .iter()
                    .any(|unit| unit_ends(unit))
            {
                return true;
            }
        }
    }
    false
}

fn split_words(chars: &[char]) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    for &c in chars {
        if c.is_alphanumeric() {
            word.push(c);
        } else if !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// `p a y n o w` reads as one word: two or more single letters in a row are joined.
fn merge_letters(words: Vec<String>) -> Vec<String> {
    let single = |word: &String| word.chars().count() == 1;
    let mut out = Vec::with_capacity(words.len());
    let mut run: Vec<String> = Vec::new();
    for word in words {
        if single(&word) {
            run.push(word);
            continue;
        }
        flush(&mut run, &mut out);
        out.push(word);
    }
    flush(&mut run, &mut out);
    out
}

fn flush(run: &mut Vec<String>, out: &mut Vec<String>) {
    match run.len() {
        0 => {}
        1 => out.append(run),
        _ => {
            out.push(run.concat());
            run.clear();
        }
    }
}

/// A word that is only an amount, a count or a currency: it does not change what a button
/// does (`129,000원 결제` acts as `결제`).
fn is_amount(word: &str) -> bool {
    const UNITS: [&str; 12] = [
        "", "원", "만원", "천원", "억원", "달러", "개", "건", "명", "회", "개월", "점",
    ];
    const CURRENCIES: [&str; 7] = ["원", "krw", "usd", "eur", "won", "달러", "만원"];
    let digits = word.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0 && UNITS.contains(&&word[digits..])) || CURRENCIES.contains(&word)
}

/// The text as a person reads it when a right-to-left override (U+202E) turns the letters
/// after it around: `\u{202e}기하제결` shows as `결제하기`. `None` when there is no override.
fn as_shown(text: &str) -> Option<String> {
    if !text.contains('\u{202e}') {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut turned: Vec<char> = Vec::new();
    let mut inside = false;
    for c in text.chars() {
        match c {
            '\u{202e}' => {
                out.extend(turned.drain(..).rev());
                inside = true;
            }
            // PDF, PDI, LRO, LRE and a line end close the override.
            '\u{202c}' | '\u{2069}' | '\u{202d}' | '\u{202a}' | '\n' if inside => {
                out.extend(turned.drain(..).rev());
                inside = false;
            }
            c if inside => turned.push(c),
            c => out.push(c),
        }
    }
    out.extend(turned.drain(..).rev());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compact(text: &str) -> String {
        Folded::new(text).compact
    }

    #[test]
    fn invisible_characters_and_spacing_do_not_change_the_words() {
        assert_eq!(compact("결\u{200b}제\u{2060}하\u{feff}기"), "결제하기");
        assert_eq!(compact("결 제 하 기"), "결제하기");
        assert_eq!(compact("결\u{3164}제하기"), "결제하기");
        assert_eq!(Folded::new("P a y  n o w").words, ["paynow"]);
        assert_eq!(Folded::new("Pay\u{a0}now").words, ["pay", "now"]);
        assert_eq!(Folded::new("I agree").words, ["i", "agree"]);
    }

    #[test]
    fn styled_and_look_alike_letters_read_as_plain_ones() {
        assert_eq!(compact("ＰＡＹ ＮＯＷ"), "paynow");
        assert_eq!(compact("𝐏𝐚𝐲 𝐧𝐨𝐰"), "paynow");
        assert_eq!(compact("𝙿𝚊𝚢"), "pay");
        assert_eq!(compact("Ⓟⓐⓨ"), "pay");
        // Cyrillic Р, а, у; Greek ο.
        assert_eq!(compact("Ра\u{443} n\u{3bf}w"), "paynow");
        assert_eq!(compact("Pa\u{332}y"), "pay");
        assert_eq!(compact("İ"), "i");
        // Small capitals, letterlike symbols with double-struck letters, raised letters, and
        // squared and parenthesised ones.
        assert_eq!(compact("ᴘᴀʏ ɴᴏᴡ"), "paynow");
        assert_eq!(compact("ℙ𝕒𝕪 𝕟𝕠𝕨"), "paynow");
        assert_eq!(compact("ᴘʟᴀᴄᴇ ᴏʀᴅᴇʀ"), "placeorder");
        assert_eq!(compact("ᵖᵃʸ ⁿᵒʷ"), "paynow");
        assert_eq!(compact("🄿🄰🅈 ⒫⒜⒴"), "paypay");
        assert_eq!(compact("ℂ𝕙𝕖𝕔𝕜𝕠𝕦𝕥"), "checkout");
    }

    #[test]
    fn decomposed_hangul_is_composed() {
        // 결 = ᄀ ᅧ ᆯ, 제 = ᄌ ᅦ.
        let decomposed = "\u{1100}\u{1167}\u{11af}\u{110c}\u{1166}하기";
        assert_eq!(compact(decomposed), "결제하기");
    }

    #[test]
    fn amounts_are_found_and_left_out_of_the_core() {
        let folded = Folded::new("129,000원 결제하기");
        assert!(folded.amount);
        assert_eq!(folded.core, "결제하기");
        assert!(Folded::new("Pay $12.00").amount);
        assert_eq!(Folded::new("Pay $12.00").core_words, ["pay"]);
        assert!(Folded::new("10 USD").amount);
        assert!(!Folded::new("10 wonderful days").amount);
        assert!(!Folded::new("2단계 인증").amount);
        assert_eq!(Folded::new("2단계 인증").core, "2단계인증");
        assert!(!Folded::new("3 items").amount);
    }

    #[test]
    fn a_direction_override_is_read_as_shown() {
        let shown: Vec<String> = readings("\u{202e}기하제결").map(|f| f.compact).collect();
        assert_eq!(shown, ["기하제결", "결제하기"]);
        assert_eq!(
            as_shown("주문 \u{202e}기하제결\u{202c} 끝").as_deref(),
            Some("주문 결제하기 끝")
        );
        assert_eq!(as_shown("plain"), None);
    }

    #[test]
    fn long_texts_keep_their_start_and_their_end() {
        let padded = format!("{}결제하기", "\u{200b}".repeat(100_000));
        assert_eq!(compact(&padded), "결제하기");
        // A name longer than the limit still ends in its verb.
        let long = format!("상품 {} 결제하기", "가".repeat(MAX_CHARS));
        let folded = Folded::new(&long);
        assert!(folded.compact.starts_with("상품") && folded.compact.ends_with("결제하기"));
        assert!(folded.compact.chars().count() <= MAX_CHARS);
        let huge = format!("주문 {} 결제하기", "가 ".repeat(1_000_000));
        assert!(Folded::new(&huge).core.ends_with("결제하기"));
    }

    #[test]
    fn a_text_is_read_sentence_by_sentence() {
        let read: Vec<String> = readings("주문을 취소할 수 없습니다. 결제하시겠습니까? 예!")
            .map(|f| f.compact)
            .collect();
        assert_eq!(read, ["주문을취소할수없습니다", "결제하시겠습니까", "예"]);
        // A point inside an amount or a word ends nothing.
        let read: Vec<String> = readings("Pay $12.00 now.").map(|f| f.compact).collect();
        assert_eq!(read, ["pay1200now"]);
        // Every sentence knows that the text names an amount.
        assert!(readings("50,000원입니다. 구매하기").all(|f| f.amount));
        assert_eq!(readings(" . ? ").count(), 0);
    }

    #[test]
    fn spans_map_core_bytes_to_compact_bytes() {
        let folded = Folded::new("129,000원 결제 하기");
        assert_eq!(folded.compact, "129000원결제하기");
        assert_eq!(folded.core, "결제하기");
        let start = folded.core_to_compact(0, false);
        let end = folded.core_to_compact(folded.core.len(), true);
        assert_eq!(&folded.compact[start..end], "결제하기");
        assert_eq!(&folded.compact[folded.core_span(0, 0)], "결제");
        assert_eq!(&folded.compact[folded.word_span(0, 2)], "129000원결제");
    }
}
