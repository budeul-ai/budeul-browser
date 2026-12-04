//! Hosts in the form browsers compare them: ASCII, lower case, internationalised labels in
//! punycode (RFC 3492), no final dot.

use std::fmt;

/// Why a host from a setting was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostError(String);

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HostError {}

/// The longest host name DNS allows.
const MAX_HOST: usize = 253;
const MAX_LABEL: usize = 63;

/// The host of an origin or an address (`https://Pay.Example.com.:443/x` gives
/// `pay.example.com`), or a bare host. `None` for an opaque origin (`null`), a scheme without a
/// host (`about:blank`, `data:`) or anything that is not a valid host.
pub(crate) fn of_origin(origin: &str) -> Option<String> {
    let origin = origin.trim();
    if origin == "null" {
        return None;
    }
    let rest = match origin.split_once("://") {
        Some((scheme, rest)) if !scheme.is_empty() && !scheme.contains(['/', '?', '#']) => rest,
        Some(_) => return None,
        None if origin.contains(':') && !origin.starts_with('[') => {
            // `about:blank`, `data:...`, or `host:port`.
            let (host, port) = origin.rsplit_once(':')?;
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            return normalize(host).ok();
        }
        None => origin,
    };
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = if host_port.starts_with('[') {
        &host_port[..=host_port.find(']')?]
    } else {
        match host_port.rsplit_once(':') {
            Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => host,
            Some(_) => return None,
            None => host_port,
        }
    };
    normalize(host).ok()
}

/// A host in the form used for comparison. Unicode labels are folded the way browsers fold
/// them for the cases a person types (full-width letters and dots, upper case) and written in
/// punycode; other mappings of UTS 46 are not done, so such a host must be given as `xn--`.
pub(crate) fn normalize(raw: &str) -> Result<String, HostError> {
    let raw = raw.trim();
    if raw.starts_with('[') {
        return ipv6(raw);
    }
    let folded: String = raw
        .chars()
        .map(|c| match u32::from(c) {
            0x3002 | 0xff0e | 0xff61 => '.',
            code @ 0xff01..=0xff5e => char::from_u32(code - 0xfee0).unwrap_or(c),
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .collect();
    let host = folded.strip_suffix('.').unwrap_or(&folded);
    if host.is_empty() {
        return Err(HostError("the host is empty".to_owned()));
    }
    let mut labels = Vec::new();
    for label in host.split('.') {
        labels.push(ascii_label(label).ok_or_else(|| {
            HostError(format!(
                "`{}` is not a valid host name",
                host.escape_debug()
            ))
        })?);
    }
    let host = labels.join(".");
    if host.len() > MAX_HOST {
        return Err(HostError(format!(
            "a host name is at most {MAX_HOST} characters"
        )));
    }
    Ok(host)
}

fn ipv6(raw: &str) -> Result<String, HostError> {
    let inner = raw
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .filter(|inner| {
            !inner.is_empty()
                && inner
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
        })
        .ok_or_else(|| {
            HostError(format!(
                "`{}` is not an IPv6 address in brackets",
                raw.escape_debug()
            ))
        })?;
    Ok(format!("[{}]", inner.to_ascii_lowercase()))
}

/// One label in ASCII: letters, digits, `-` and `_` as they are, anything else in punycode.
fn ascii_label(label: &str) -> Option<String> {
    if label.is_empty() {
        return None;
    }
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let ascii = if label.is_ascii() {
        label.to_owned()
    } else {
        if label.chars().any(|c| c.is_ascii() && !plain(c))
            || label.chars().any(char::is_whitespace)
        {
            return None;
        }
        format!("xn--{}", punycode(&label.chars().collect::<Vec<_>>())?)
    };
    (ascii.chars().all(plain) && ascii.len() <= MAX_LABEL).then_some(ascii)
}

/// Does `entry` of a strict list cover `host`: the same host, or a subdomain of it. Both are
/// normalised; labels are compared whole, never as substrings.
pub(crate) fn covers(entry: &str, host: &str) -> bool {
    host == entry
        || (host.len() > entry.len()
            && host.ends_with(entry)
            && host.as_bytes()[host.len() - entry.len() - 1] == b'.'
            && !entry.starts_with('['))
}

/// RFC 3492 encoding of one label.
fn punycode(input: &[char]) -> Option<String> {
    const BASE: u32 = 36;
    const T_MIN: u32 = 1;
    const T_MAX: u32 = 26;
    const INITIAL_BIAS: u32 = 72;
    const INITIAL_POINT: u32 = 128;
    // 0 to 25 are `a` to `z`, 26 to 35 are `0` to `9`.
    let digit =
        |value: u32| char::from_digit(if value < 26 { value + 10 } else { value - 26 }, BASE);
    let mut output: String = input.iter().filter(|c| c.is_ascii()).collect();
    let basic = u32::try_from(output.len()).ok()?;
    if basic > 0 {
        output.push('-');
    }
    let total = u32::try_from(input.len()).ok()?;
    let mut handled = basic;
    let mut point = INITIAL_POINT;
    let mut delta: u32 = 0;
    let mut bias = INITIAL_BIAS;
    while handled < total {
        let next = input
            .iter()
            .map(|c| u32::from(*c))
            .filter(|c| *c >= point)
            .min()?;
        delta = delta.checked_add((next - point).checked_mul(handled + 1)?)?;
        point = next;
        for &code in input {
            let code = u32::from(code);
            if code < point {
                delta = delta.checked_add(1)?;
            }
            if code == point {
                let mut rest = delta;
                let mut level = BASE;
                loop {
                    let threshold = if level <= bias {
                        T_MIN
                    } else if level >= bias + T_MAX {
                        T_MAX
                    } else {
                        level - bias
                    };
                    if rest < threshold {
                        break;
                    }
                    output.push(digit(threshold + (rest - threshold) % (BASE - threshold))?);
                    rest = (rest - threshold) / (BASE - threshold);
                    level += BASE;
                }
                output.push(digit(rest)?);
                bias = adapt(delta, handled + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        delta = delta.checked_add(1)?;
        point = point.checked_add(1)?;
    }
    Some(output)
}

fn adapt(delta: u32, points: u32, first: bool) -> u32 {
    const BASE: u32 = 36;
    const T_MIN: u32 = 1;
    const T_MAX: u32 = 26;
    const SKEW: u32 = 38;
    const DAMP: u32 = 700;
    let mut delta = if first { delta / DAMP } else { delta / 2 };
    delta += delta / points;
    let mut k = 0;
    while delta > ((BASE - T_MIN) * T_MAX) / 2 {
        delta /= BASE - T_MIN;
        k += BASE;
    }
    k + (BASE - T_MIN + 1) * delta / (delta + SKEW)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn punycode_matches_known_labels() {
        for (unicode, ascii) in [
            ("bücher", "xn--bcher-kva"),
            ("münchen", "xn--mnchen-3ya"),
            ("españa", "xn--espaa-rta"),
            ("한국", "xn--3e0b707e"),
            ("결제", "xn--p89a133c"),
            ("도메인", "xn--hq1bm8jm9l"),
        ] {
            assert_eq!(normalize(unicode).as_deref(), Ok(ascii), "{unicode}");
        }
        assert_eq!(
            normalize("Bücher.Example.").as_deref(),
            Ok("xn--bcher-kva.example")
        );
    }

    #[test]
    fn hosts_are_folded_to_the_form_browsers_compare() {
        assert_eq!(
            normalize("STDPAY.Inicis.COM").as_deref(),
            Ok("stdpay.inicis.com")
        );
        assert_eq!(
            normalize("ｓｔｄｐａｙ。inicis．com").as_deref(),
            Ok("stdpay.inicis.com")
        );
        assert_eq!(normalize("[::1]").as_deref(), Ok("[::1]"));
        for bad in [
            "",
            ".",
            "a..b",
            "a b.com",
            "a/b",
            "exa mple.한국",
            "[zz]",
            "a@b",
        ] {
            assert!(normalize(bad).is_err(), "{bad}");
        }
        assert!(normalize(&"a".repeat(64)).is_err());
    }

    #[test]
    fn origins_and_addresses_give_their_host() {
        let host = |text: &str| of_origin(text);
        assert_eq!(
            host("https://pay.naver.com").as_deref(),
            Some("pay.naver.com")
        );
        assert_eq!(
            host("https://Pay.Naver.com.:443/order?x=1#y").as_deref(),
            Some("pay.naver.com")
        );
        assert_eq!(
            host("http://user:pw@127.0.0.1:18080/").as_deref(),
            Some("127.0.0.1")
        );
        assert_eq!(host("http://[::1]:18081").as_deref(), Some("[::1]"));
        assert_eq!(host("localhost:18081").as_deref(), Some("localhost"));
        assert_eq!(host("pay.example.com").as_deref(), Some("pay.example.com"));
        assert_eq!(host("null"), None);
        assert_eq!(host("about:blank"), None);
        assert_eq!(host("data:text/html,x"), None);
        assert_eq!(
            host("https://evil.com\\@stdpay.inicis.com").as_deref(),
            Some("evil.com")
        );
    }

    #[test]
    fn a_host_covers_itself_and_its_subdomains_only() {
        assert!(covers("stdpay.inicis.com", "stdpay.inicis.com"));
        assert!(covers("stdpay.inicis.com", "a.b.stdpay.inicis.com"));
        assert!(!covers("stdpay.inicis.com", "evilstdpay.inicis.com"));
        assert!(!covers(
            "stdpay.inicis.com",
            "stdpay.inicis.com.evil.example"
        ));
        assert!(!covers("stdpay.inicis.com", "inicis.com"));
        assert!(!covers("[::1]", "x.[::1]"));
    }
}
