//! Percent decoding, `application/x-www-form-urlencoded` pairs and HTML escaping.

/// Decodes `a=1&b=%ED%95%9C+x` into pairs, in order. `+` is a space, percent escapes are bytes
/// of UTF-8 (invalid UTF-8 becomes U+FFFD), a key without `=` has the value `""`, and empty
/// pieces between `&` are skipped, as browsers do.
pub fn pairs(input: &[u8]) -> Vec<(String, String)> {
    input
        .split(|&b| b == b'&')
        .filter(|piece| !piece.is_empty())
        .map(|piece| match piece.iter().position(|&b| b == b'=') {
            Some(at) => (decode(&piece[..at], true), decode(&piece[at + 1..], true)),
            None => (decode(piece, true), String::new()),
        })
        .collect()
}

/// The value of the first pair named `name`.
pub fn first<'a>(pairs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// Percent-decodes `input`; with `plus`, `+` is a space. An escape that is not two hex digits
/// stays as it is, as in browsers.
pub fn decode(input: &[u8], plus: bool) -> String {
    let mut bytes = Vec::with_capacity(input.len());
    let mut rest = input;
    while let Some((&first, tail)) = rest.split_first() {
        rest = tail;
        match first {
            b'+' if plus => bytes.push(b' '),
            b'%' => {
                if let [high, low, after @ ..] = tail
                    && let (Some(high), Some(low)) = (hex(*high), hex(*low))
                {
                    bytes.push(high << 4 | low);
                    rest = after;
                } else {
                    bytes.push(b'%');
                }
            }
            other => bytes.push(other),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn hex(digit: u8) -> Option<u8> {
    char::from(digit)
        .to_digit(16)
        .and_then(|value| u8::try_from(value).ok())
}

/// Escapes `& < > " '` for HTML text and attribute values.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|&(key, value)| (key.to_owned(), value.to_owned()))
            .collect()
    }

    #[test]
    fn decodes_form_pairs_like_a_browser() {
        assert_eq!(
            pairs(b"name=%ED%99%8D%EA%B8%B8%EB%8F%99&interest=it&interest=food"),
            owned(&[("name", "홍길동"), ("interest", "it"), ("interest", "food")])
        );
        assert_eq!(
            pairs(b"a=1+2&&flag&b=&=x"),
            owned(&[("a", "1 2"), ("flag", ""), ("b", ""), ("", "x")])
        );
        assert_eq!(pairs(b"a=%zz%4"), owned(&[("a", "%zz%4")]));
        assert_eq!(pairs(b"bad=%FF%FE"), owned(&[("bad", "\u{FFFD}\u{FFFD}")]));
        assert_eq!(pairs(b"q=%2B+%26"), owned(&[("q", "+ &")]));
        assert_eq!(pairs(b""), owned(&[]));
        assert_eq!(first(&pairs(b"a=1&a=2"), "a"), Some("1"));
        assert_eq!(first(&pairs(b"a=1"), "b"), None);
    }

    #[test]
    fn plus_stays_in_paths() {
        assert_eq!(decode(b"/a+b%20c", false), "/a+b c");
    }

    #[test]
    fn escapes_the_five_characters() {
        assert_eq!(
            escape(r#"<a href="x">Tom & Jerry's</a>"#),
            "&lt;a href=&quot;x&quot;&gt;Tom &amp; Jerry&#39;s&lt;/a&gt;"
        );
    }
}
