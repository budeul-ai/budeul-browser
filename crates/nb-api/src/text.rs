//! Small helpers for the text results: numbers with thousands separators, counted nouns and
//! durations.

use std::fmt;

/// `9420` as `9,420`.
pub(crate) struct Thousands(pub(crate) u64);

impl fmt::Display for Thousands {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits = self.0.to_string();
        for (index, digit) in digits.chars().enumerate() {
            if index > 0 && (digits.len() - index).is_multiple_of(3) {
                f.write_str(",")?;
            }
            write!(f, "{digit}")?;
        }
        Ok(())
    }
}

/// `1 heading`, `14 headings`.
pub(crate) struct Counted(pub(crate) u64, pub(crate) &'static str);

impl fmt::Display for Counted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Counted(count, noun) = *self;
        let plural = if count == 1 { "" } else { "s" };
        write!(f, "{} {noun}{plural}", Thousands(count))
    }
}

/// Stands in for a token in `Debug` output: a type that holds a token writes this in its
/// place, so that no log line or error text can carry one.
#[derive(Clone, Copy)]
pub struct NotShown;

impl fmt::Debug for NotShown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<hidden>")
    }
}

/// Milliseconds in the coarsest unit that still says enough: `620 ms`, `14 s`, `3 min 12 s`.
pub struct Elapsed(pub u64);

impl fmt::Display for Elapsed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ms = self.0;
        match ms {
            0..1_000 => write!(f, "{ms} ms"),
            1_000..60_000 => write!(f, "{} s", ms / 1_000),
            _ => match (ms / 60_000, ms % 60_000 / 1_000) {
                (minutes, 0) => write!(f, "{minutes} min"),
                (minutes, seconds) => write!(f, "{minutes} min {seconds} s"),
            },
        }
    }
}

/// A moment, given in milliseconds since the Unix epoch, as `2026-12-04 05:03:10` in UTC.
/// The daemon has no time zone database, so it never writes local time.
pub struct Utc(pub u64);

impl Utc {
    /// The time of day alone: `05:03:10`.
    #[must_use]
    pub fn time(&self) -> impl fmt::Display {
        let seconds = self.0 / 1_000 % 86_400;
        TimeOfDay(seconds)
    }

    /// The days since the epoch, for telling whether two moments are on one day.
    #[must_use]
    pub fn day(&self) -> u64 {
        self.0 / 86_400_000
    }
}

struct TimeOfDay(u64);

impl fmt::Display for TimeOfDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.0;
        write!(
            f,
            "{:02}:{:02}:{:02}",
            seconds / 3_600,
            seconds % 3_600 / 60,
            seconds % 60
        )
    }
}

impl fmt::Display for Utc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The civil date of a day number, for the proleptic Gregorian calendar.
        let z = self.day() + 719_468;
        let era = z / 146_097;
        let day_of_era = z - era * 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 {
            shifted_month + 3
        } else {
            shifted_month - 9
        };
        let year = year_of_era + era * 400 + u64::from(month <= 2);
        write!(f, "{year:04}-{month:02}-{day:02} {}", self.time())
    }
}

/// How a character that came from a page is written into a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageChar {
    /// As it is.
    Plain,
    /// As one space: a line break, a tab, or anything else that ends a line or leaves a gap
    /// (VT, FF, U+0085, U+2028, U+2029).
    Space,
    /// As `\u{…}`: the other C0 and C1 controls and the controls that set the direction of
    /// text, which could drive a terminal or show a line in another order than it is written.
    Escaped,
}

/// The one rule for text a page chose (names, values, titles, dialog messages, addresses, file
/// names): it cannot start a line of a result, drive a terminal, or reorder what is around it.
#[must_use]
pub fn page_char(c: char) -> PageChar {
    match c {
        '\n' | '\r' | '\t' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => {
            PageChar::Space
        }
        c if c.is_control() => PageChar::Escaped,
        // ALM, LRM, RLM; LRE, RLE, PDF, LRO, RLO; LRI, RLI, FSI, PDI.
        '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
            PageChar::Escaped
        }
        _ => PageChar::Plain,
    }
}

/// Writes one character of page text by the rule of [`page_char`].
///
/// # Errors
///
/// Whatever the writer fails with.
pub fn write_page_char(out: &mut impl fmt::Write, c: char) -> fmt::Result {
    match page_char(c) {
        PageChar::Plain => out.write_char(c),
        PageChar::Space => out.write_char(' '),
        PageChar::Escaped => write!(out, "\\u{{{:x}}}", u32::from(c)),
    }
}

/// The text of a result as it leaves: line breaks stay, and whatever else the rule of
/// [`page_char`] does not let through is written by that rule. The writers of page text
/// ([`Quoted`], [`PageText`]) leave nothing for this to do; it is there for a path that
/// forgot one of them, so that a control character can reach no reader of a result.
pub(crate) fn guarded(text: String) -> String {
    let passes = |c: char| c == '\n' || page_char(c) == PageChar::Plain;
    if text.chars().all(passes) {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        if c == '\n' {
            out.push(c);
        } else {
            // Writing to a String cannot fail.
            let _ = write_page_char(&mut out, c);
        }
    }
    out
}

/// Text from a page outside quotes, such as an address: one line, by the rule of
/// [`page_char`].
pub struct PageText<'a>(pub &'a str);

impl fmt::Display for PageText<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.chars().try_for_each(|c| write_page_char(f, c))
    }
}

/// A string in double quotes, with quotes and backslashes inside it escaped and everything
/// else written by the rule of [`page_char`], so one value stays on one line and cannot end
/// its quotes.
pub struct Quoted<'a>(pub &'a str);

impl fmt::Display for Quoted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"")?;
        for c in self.0.chars() {
            match c {
                '"' => f.write_str("\\\"")?,
                '\\' => f.write_str("\\\\")?,
                c => write_page_char(f, c)?,
            }
        }
        f.write_str("\"")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_numbers_counts_and_durations() {
        assert_eq!(Thousands(0).to_string(), "0");
        assert_eq!(Thousands(999).to_string(), "999");
        assert_eq!(Thousands(9_420).to_string(), "9,420");
        assert_eq!(Thousands(31_412_000).to_string(), "31,412,000");
        assert_eq!(Counted(1, "link").to_string(), "1 link");
        assert_eq!(Counted(1_212, "link").to_string(), "1,212 links");
        assert_eq!(Elapsed(620).to_string(), "620 ms");
        assert_eq!(Elapsed(14_900).to_string(), "14 s");
        assert_eq!(Elapsed(192_000).to_string(), "3 min 12 s");
        assert_eq!(Elapsed(600_000).to_string(), "10 min");
        assert_eq!(Quoted("a \"b\"\nc").to_string(), "\"a \\\"b\\\" c\"");
    }

    #[test]
    fn writes_a_moment_in_utc() {
        assert_eq!(Utc(0).to_string(), "1970-01-01 00:00:00");
        assert_eq!(Utc(951_782_399_999).to_string(), "2000-02-28 23:59:59");
        assert_eq!(Utc(951_782_400_000).to_string(), "2000-02-29 00:00:00");
        assert_eq!(Utc(1_796_360_590_250).to_string(), "2026-12-04 05:03:10");
        assert_eq!(Utc(1_796_360_590_250).time().to_string(), "05:03:10");
        assert_eq!(Utc(4_102_444_799_000).to_string(), "2099-12-31 23:59:59");
    }

    /// Page text cannot start a line, drive a terminal or reorder a line, in quotes or out.
    #[test]
    fn page_text_stays_on_its_line_and_carries_no_controls() {
        // Everything some reader takes for a line break is a space.
        let breaks = "a\nb\rc\td\u{b}e\u{c}f\u{85}g\u{2028}h\u{2029}i";
        assert_eq!(Quoted(breaks).to_string(), "\"a b c d e f g h i\"");
        assert_eq!(PageText(breaks).to_string(), "a b c d e f g h i");
        // An escape sequence for a terminal, DEL, a C1 control, NUL.
        assert_eq!(
            Quoted("\u{1b}]8;;https://evil.example\u{7}Pay\u{7f}\u{9b}\0").to_string(),
            "\"\\u{1b}]8;;https://evil.example\\u{7}Pay\\u{7f}\\u{9b}\\u{0}\""
        );
        // The controls that set the direction of text.
        for c in "\u{61c}\u{200e}\u{200f}\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{2066}\u{2067}\u{2068}\u{2069}".chars() {
            assert_eq!(page_char(c), PageChar::Escaped, "{:x}", u32::from(c));
            let written = PageText(&c.to_string()).to_string();
            assert_eq!(written, format!("\\u{{{:x}}}", u32::from(c)));
        }
        // Every C0 and C1 control is one or the other; nothing of them passes as it is.
        for c in ('\0'..='\u{1f}').chain('\u{7f}'..='\u{9f}') {
            assert_ne!(page_char(c), PageChar::Plain, "{:x}", u32::from(c));
        }
        // Text people write stays as it is, joiners of emoji and of scripts included.
        let plain = "한강 공원 café 👩\u{200d}👧 \u{200c}";
        assert_eq!(PageText(plain).to_string(), plain);
    }

    #[test]
    fn a_result_keeps_its_lines_and_nothing_else_of_the_kind() {
        let lines = "[find] 1 match\n- button \"결제\" [ref=e1]\n".to_owned();
        assert_eq!(guarded(lines.clone()), lines);
        assert_eq!(
            guarded("a\u{1b}[2Jb\rc\u{202e}d\n\u{2028}e\n".to_owned()),
            "a\\u{1b}[2Jb c\\u{202e}d\n e\n"
        );
    }
}
