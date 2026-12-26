//! Addresses: which ones `goto` and `tab new` may open (design §8.6), and the glob an `until`
//! matches an address against.
//!
//! The rule reads the address the way the browser will: it takes the host apart, brings it to
//! one form (lower case, percent escapes resolved, numbers as the IPv4 address they stand
//! for, other scripts as `xn--` labels), decides on that form, and hands the browser an
//! address written with it. So `2130706433`, `0x7f.1` and `0177.0.0.1` are all 127.0.0.1 here
//! as they are in the browser.
//!
//! Only http and https pass. This machine's own loopback is opened by a setting; private,
//! networks require explicit HTTPS grants. Link-local, shared and unspecified addresses stay blocked.
//!
//! The rule is asked twice. Before a `goto` or a `tab new`, of the address the step wrote:
//! names are not resolved then, so a name that resolves to a private address passes. And
//! after every document commits ([`refused`], [`refused_server`]), of its address and of the
//! address of the server that answered it: this is where a redirect, a link or a script of a
//! page, and a name that resolves inside, are caught. A document that is refused then has
//! been requested and may have run for a moment; the tab is sent to `about:blank` and
//! nothing of it is shown. Requests a page makes without showing them (images, `fetch`) are
//! out of reach of both: the network around the browser has to stop those. Intercepting the
//! requests of documents before they are sent (`Fetch.enable` for `Document`) would also
//! keep the request from being made; it costs a round trip per document and is not done here.

use std::net::{Ipv4Addr, Ipv6Addr};

use nb_api::{ApiError, ErrorCode};

/// Owner-approved HTTPS origins. Only the intersection with a named
/// authenticated workspace's plugin permissions is passed to a driver.
#[derive(Clone, Debug, Default)]
pub struct Intranet(std::collections::BTreeSet<String>);

impl std::str::FromStr for Intranet {
    type Err = &'static str;
    fn from_str(input: &str) -> Result<Self, Self::Err> {
        use url::{Host, Url};
        let bad = "expected distinct exact HTTPS intranet origins without credentials, wildcards or paths";
        let mut origins = Self::default();
        for origin in input.split(',').map(str::trim) {
            let u = Url::parse(origin).map_err(|_| bad)?;
            let permitted = match u.host() {
                Some(Host::Domain(domain)) => {
                    domain.contains('.')
                        && !domain.ends_with('.')
                        && !domain.contains('*')
                        && !matches!(domain, "host.containers.internal" | "host.docker.internal")
                        && read_host(domain)
                            .is_some_and(|(_, reach)| !matches!(reach, Reach::Loopback))
                }
                Some(Host::Ipv4(ip)) => ip.is_private(),
                Some(Host::Ipv6(ip)) => ip.is_unique_local(),
                None => false,
            };
            if !permitted
                || u.scheme() != "https"
                || u.origin().ascii_serialization() != origin
                || origin.len() > 256
                || origins.0.len() >= 64
                || !origins.0.insert(origin.to_owned())
            {
                return Err(bad);
            }
        }
        Ok(origins)
    }
}

impl Intranet {
    pub fn grant(&mut self, owner: &Self, declared: &[String]) {
        self.0.extend(
            declared
                .iter()
                .filter(|origin| owner.0.contains(*origin))
                .cloned(),
        );
    }

    fn allowed(&self, raw: &str) -> Option<url::Url> {
        if self.0.is_empty()
            || !raw.starts_with("https://")
            || raw.contains('\\')
            || raw.chars().any(char::is_control)
        {
            return None;
        }
        let url = url::Url::parse(raw).ok()?;
        (url.username().is_empty()
            && url.password().is_none()
            && self.0.contains(&url.origin().ascii_serialization()))
        .then_some(url)
    }

    pub(crate) fn check(&self, written: &str, allow_loopback: bool) -> Result<String, ApiError> {
        if let Some(url) = self.allowed(written) {
            return Ok(url.into());
        }
        check(written, allow_loopback)
    }

    pub(crate) fn refused(
        &self,
        url: &str,
        server: Option<&str>,
        allow_loopback: bool,
    ) -> Option<String> {
        if self.allowed(url).is_none() {
            return refused(url, allow_loopback)
                .or_else(|| refused_server(server?, allow_loopback));
        }
        let address = server?;
        if address.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_private())
            || address
                .trim_matches(['[', ']'])
                .parse::<Ipv6Addr>()
                .is_ok_and(|ip| ip.is_unique_local())
        {
            return None;
        }
        refused_server(address, false)
    }
}

/// The address a new tab shows when the step names none.
pub(crate) const BLANK: &str = "about:blank";

/// Names that only mean something inside a machine, a LAN or a cluster. They are refused like
/// the addresses they stand for: `host.containers.internal` is how a container reaches the
/// loopback of the machine it runs on.
const INSIDE_SUFFIXES: [&str; 6] = [
    ".local",
    ".localdomain",
    ".internal",
    ".svc",
    ".lan",
    ".home.arpa",
];

fn blocked(message: String) -> ApiError {
    ApiError::new(ErrorCode::BlockedUrl, message)
}

/// Where a host is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Public,
    /// This machine itself: opened when the daemon's setting says so.
    Loopback,
    /// Never opened; the words say what it is.
    Inside(&'static str),
}

/// The address to open for what a step wrote, or `blocked_url`. A bare host name such as
/// `naver.com/news` is read as `https://naver.com/news`. The result is written with the host
/// the rule decided on.
pub(crate) fn check(written: &str, allow_loopback: bool) -> Result<String, ApiError> {
    let written = written.trim_matches(|c: char| c.is_whitespace() || c.is_control());
    if written.eq_ignore_ascii_case(BLANK) {
        return Ok(BLANK.to_owned());
    }
    // A browser drops tabs and line breaks from inside an address; nobody writes them on purpose.
    if written.chars().any(char::is_control) {
        return Err(blocked(
            "the address has a control character in it".to_owned(),
        ));
    }
    let (scheme, after_slashes) = match scheme_of(written) {
        Some(scheme) => {
            let name = if scheme.eq_ignore_ascii_case("http") {
                "http"
            } else if scheme.eq_ignore_ascii_case("https") {
                "https"
            } else {
                return Err(blocked(format!(
                    "{scheme}: addresses are not opened, only http and https"
                )));
            };
            let Some(after_slashes) = written[scheme.len() + 1..].strip_prefix("//") else {
                return Err(blocked(format!(
                    "{written} is not a whole address such as https://example.com/"
                )));
            };
            (name, after_slashes)
        }
        None => ("https", written),
    };
    let end = after_slashes
        .find(['/', '?', '#', '\\'])
        .unwrap_or(after_slashes.len());
    let (authority, path) = after_slashes.split_at(end);
    // Everything up to the last `@` is a user name and password.
    let (user, host_port) = match authority.rfind('@') {
        Some(at) => authority.split_at(at + 1),
        None => ("", authority),
    };
    let (host, port) = split_port(host_port)
        .ok_or_else(|| blocked(format!("{written} has no host name a browser can read")))?;
    let (host, reach) = read_host(host)
        .ok_or_else(|| blocked(format!("{written} has no host name a browser can read")))?;
    match reach {
        Reach::Public => {}
        Reach::Loopback if allow_loopback => {}
        Reach::Loopback => {
            return Err(blocked(format!(
                "{host} is this machine's own address, which this browser does not open"
            )));
        }
        Reach::Inside(what) => {
            return Err(blocked(format!(
                "{host} is {what}, which this browser never opens"
            )));
        }
    }
    Ok(format!("{scheme}://{user}{host}{port}{path}"))
}

/// Why a document that committed at `url` is not shown, when it is not: the rule of [`check`]
/// for where its host is. Addresses that name no server (`about:`, `blob:`, `data:`, the
/// browser's own error page) pass.
pub(crate) fn refused(url: &str, allow_loopback: bool) -> Option<String> {
    let scheme = scheme_of(url)?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return None;
    }
    check(url, allow_loopback).err().map(|error| error.message)
}

/// The same for the address of the server that answered, as Chromium writes it: `10.0.0.5`,
/// `[fd00::1]`. This is what catches a name that resolves to an address inside.
pub(crate) fn refused_server(address: &str, allow_loopback: bool) -> Option<String> {
    let (host, reach) = read_host(address)?;
    match reach {
        Reach::Public => None,
        Reach::Loopback if allow_loopback => None,
        Reach::Loopback => Some(format!(
            "it was answered by {host}, this machine's own address, which this browser does \
             not open"
        )),
        Reach::Inside(what) => Some(format!(
            "it was answered by {host}, {what}, which this browser never opens"
        )),
    }
}

/// The scheme of an address, if it has one: `https` of `https://a/`, `javascript` of
/// `javascript:alert(1)`. `localhost:8080` and `example.com:8080/a` have none.
fn scheme_of(text: &str) -> Option<&str> {
    let (scheme, rest) = text.split_once(':')?;
    let named = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !named {
        return None;
    }
    // A port: digits up to the path or the end.
    let port = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let is_port = !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit());
    (!is_port || rest.starts_with("//")).then_some(scheme)
}

/// Splits `host:port` and `[v6]:port` into the host and the port with its colon.
fn split_port(host_port: &str) -> Option<(&str, &str)> {
    let (host, port) = if host_port.starts_with('[') {
        host_port.split_at(host_port.find(']')? + 1)
    } else {
        host_port.split_at(host_port.find(':').unwrap_or(host_port.len()))
    };
    let digits = port.strip_prefix(':').unwrap_or(port);
    let is_port = port.is_empty()
        || (port.starts_with(':')
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && (digits.is_empty() || digits.parse::<u16>().is_ok()));
    is_port.then_some((host, port))
}

/// The host in the one form the rule decides on, and where it is. `None` for what is no host.
fn read_host(written: &str) -> Option<(String, Reach)> {
    if let Some(bracketed) = written.strip_prefix('[') {
        let address: Ipv6Addr = bracketed.strip_suffix(']')?.parse().ok()?;
        return Some((format!("[{address}]"), reach_v6(address)));
    }
    let decoded = percent_decoded(written)?.to_lowercase();
    if decoded.is_empty() {
        return None;
    }
    let mut labels = Vec::new();
    for label in decoded.split('.') {
        if label.is_ascii() {
            let plain = label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
            if !plain {
                return None;
            }
            labels.push(label.to_owned());
        } else {
            // Written as the browser would send it to the name service. A label is never
            // folded to digits on the way, so no other script can spell an address.
            labels.push(format!("xn--{}", punycode(label)?));
        }
    }
    let host = labels.join(".");
    // One dot at the end is the root of the name service, not part of the name.
    let name = host.strip_suffix('.').unwrap_or(&host);
    if name.is_empty() || name.split('.').any(str::is_empty) {
        return None;
    }
    if ends_in_a_number(name) {
        let address = ipv4(name)?;
        return Some((address.to_string(), reach_v4(address)));
    }
    Some((host.clone(), reach_name(name)))
}

/// `%41` and the like resolved, as a browser does to a host before it reads it.
fn percent_decoded(text: &str) -> Option<String> {
    if !text.contains('%') {
        return Some(text.to_owned());
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    let decoded = String::from_utf8(out).ok()?;
    // An escape that hides a `%`, a `/` or an `@` is not a host name.
    (!decoded.contains(['%', '/', '\\', '@', ':', '?', '#', '[', ']'])
        && !decoded.chars().any(char::is_control))
    .then_some(decoded)
}

/// Whether a browser reads the host as an IPv4 address: its last label is a number.
fn ends_in_a_number(name: &str) -> bool {
    let last = name.rsplit('.').next().unwrap_or_default();
    let hex = last.strip_prefix("0x");
    !last.is_empty()
        && (last.bytes().all(|byte| byte.is_ascii_digit())
            || hex.is_some_and(|hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit())))
}

fn reach_name(name: &str) -> Reach {
    if name == "localhost" || name.ends_with(".localhost") {
        Reach::Loopback
    } else if INSIDE_SUFFIXES.iter().any(|suffix| name.ends_with(suffix)) {
        Reach::Inside("a name of a private network")
    } else if !name.contains('.') {
        Reach::Inside("a name without a domain, which only a private network knows")
    } else {
        Reach::Public
    }
}

fn reach_v4(address: Ipv4Addr) -> Reach {
    let [a, b, ..] = address.octets();
    if address.is_loopback() {
        Reach::Loopback
    } else if a == 0 {
        Reach::Inside("an unspecified address")
    } else if address.is_private() {
        Reach::Inside("a private address")
    } else if a == 100 && (64..128).contains(&b) {
        Reach::Inside("a shared (carrier-grade NAT) address")
    } else if address.is_link_local() {
        Reach::Inside("a link-local address")
    } else if a >= 224 {
        Reach::Inside("a multicast or reserved address")
    } else {
        Reach::Public
    }
}

fn reach_v6(address: Ipv6Addr) -> Reach {
    let segments = address.segments();
    if address.is_loopback() {
        return Reach::Loopback;
    }
    if address.is_unspecified() {
        return Reach::Inside("an unspecified address");
    }
    // The NAT64 prefix for use inside a network (RFC 8215): local by definition, and its
    // IPv4 address is not in the last four bytes (RFC 6052 puts it around byte 8).
    if segments[..3] == [0x64, 0xff9b, 1] {
        return Reach::Inside("a NAT64 address for use inside a network");
    }
    // An IPv4 address inside an IPv6 one: mapped (::ffff:a.b.c.d), the old compatible form
    // (::a.b.c.d) and the well-known NAT64 prefix (64:ff9b::a.b.c.d). Only a public one
    // passes; the loopback setting names 127.0.0.0/8 and ::1, not these.
    let low = Ipv4Addr::from((u32::from(segments[6]) << 16) | u32::from(segments[7]));
    let mapped = segments[..5] == [0; 5] && (segments[5] == 0xffff || segments[5] == 0);
    let nat64 = segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0];
    if mapped || nat64 {
        return match reach_v4(low) {
            Reach::Public => Reach::Public,
            _ => Reach::Inside("an IPv6 form of an address that is not public"),
        };
    }
    let first = segments[0];
    if first & 0xfe00 == 0xfc00 {
        Reach::Inside("a private (unique-local) address")
    } else if first & 0xffc0 == 0xfe80 {
        Reach::Inside("a link-local address")
    } else if first & 0xffc0 == 0xfec0 {
        Reach::Inside("a private (site-local) address")
    } else if first & 0xff00 == 0xff00 {
        Reach::Inside("a multicast address")
    } else {
        Reach::Public
    }
}

/// A host as the IPv4 address a browser takes it for: up to four numbers, each decimal, octal
/// (`0177`) or hexadecimal (`0x7f`), the last filling the remaining bytes, so `127.1`,
/// `2130706433` and `0x7f.0.0.1` are all 127.0.0.1.
fn ipv4(host: &str) -> Option<Ipv4Addr> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() > 4 {
        return None;
    }
    let mut numbers = Vec::with_capacity(parts.len());
    for part in &parts {
        let number = if let Some(hex) = part.strip_prefix("0x") {
            if hex.is_empty() {
                Some(0)
            } else {
                u64::from_str_radix(hex, 16).ok()
            }
        } else if part.len() > 1 && part.starts_with('0') {
            u64::from_str_radix(part, 8).ok()
        } else {
            part.parse::<u64>().ok()
        };
        numbers.push(number?);
    }
    let (last, firsts) = numbers.split_last()?;
    if firsts.iter().any(|&number| number > 255) {
        return None;
    }
    let room = 8 * (4 - u32::try_from(firsts.len()).ok()?);
    if *last >= 1u64 << room {
        return None;
    }
    let mut address: u64 = *last;
    for (index, number) in firsts.iter().enumerate() {
        address |= number << (8 * (3 - index));
    }
    u32::try_from(address).ok().map(Ipv4Addr::from)
}

/// A label with letters outside ASCII as the name service has it, without the `xn--` in
/// front (RFC 3492). `None` for a label too long to encode.
fn punycode(label: &str) -> Option<String> {
    const BASE: u32 = 36;
    const T_MIN: u32 = 1;
    const T_MAX: u32 = 26;
    let digit = |value: u32| -> Option<char> {
        let value = u8::try_from(value).ok()?;
        Some(char::from(if value < 26 {
            b'a' + value
        } else {
            b'0' + (value - 26)
        }))
    };
    let adapt = |delta: u32, points: u32, first: bool| -> u32 {
        let mut delta = if first { delta / 700 } else { delta / 2 };
        delta += delta / points;
        let mut k = 0;
        while delta > ((BASE - T_MIN) * T_MAX) / 2 {
            delta /= BASE - T_MIN;
            k += BASE;
        }
        k + ((BASE - T_MIN + 1) * delta) / (delta + 38)
    };
    let input: Vec<u32> = label.chars().map(u32::from).collect();
    let mut output: String = label.chars().filter(char::is_ascii).collect();
    let basic = u32::try_from(output.len()).ok()?;
    if basic > 0 {
        output.push('-');
    }
    let (mut n, mut delta, mut bias, mut handled) = (128_u32, 0_u32, 72_u32, basic);
    while usize::try_from(handled).ok()? < input.len() {
        let next = input.iter().copied().filter(|&c| c >= n).min()?;
        delta = delta.checked_add((next - n).checked_mul(handled + 1)?)?;
        n = next;
        for &c in &input {
            if c < n {
                delta = delta.checked_add(1)?;
            }
            if c == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = k.saturating_sub(bias).clamp(T_MIN, T_MAX);
                    if q < t {
                        break;
                    }
                    output.push(digit(t + (q - t) % (BASE - t))?);
                    q = (q - t) / (BASE - t);
                    k += BASE;
                }
                output.push(digit(q)?);
                bias = adapt(delta, handled + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        delta = delta.checked_add(1)?;
        n = n.checked_add(1)?;
    }
    Some(output)
}

/// The origin of an address, such as `https://pay.naver.com` or `http://127.0.0.1:18080`;
/// empty for an address without one.
#[must_use]
pub fn origin(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return String::new();
    };
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    format!("{scheme}://{host}")
}

/// The origin a document at `url` has of its own: for an `http` or `https` address its
/// origin, for a `blob:` address the origin written in it. Empty for a document that has
/// none and acts for whoever made it (`about:blank`, `about:srcdoc`, `data:`).
pub(crate) fn own_origin(url: &str) -> String {
    let inner = url.strip_prefix("blob:").unwrap_or(url);
    let scheme = inner.split_once("://").map_or("", |(scheme, _)| scheme);
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        origin(inner)
    } else {
        String::new()
    }
}

/// Whether `text` matches `glob` from end to end. `*` stands for any run of characters, a
/// slash included (`**` is the same); every other character stands for itself.
pub(crate) fn glob(glob: &str, text: &str) -> bool {
    let (glob, text) = (glob.as_bytes(), text.as_bytes());
    let (mut g, mut t) = (0, 0);
    // Where to go back to when a literal fails after a star: the star and the text it took.
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if g < glob.len() && glob[g] == b'*' {
            star = Some((g, t));
            g += 1;
        } else if g < glob.len() && glob[g] == text[t] {
            g += 1;
            t += 1;
        } else if let Some((at, taken)) = star {
            star = Some((at, taken + 1));
            g = at + 1;
            t = taken + 1;
        } else {
            return false;
        }
    }
    glob[g..].iter().all(|&byte| byte == b'*')
}

#[cfg(test)]
mod tests {
    #[test]
    fn intranet_needs_both_grants_and_never_allows_special_endpoints() {
        let owner: super::Intranet =
            "https://erp.company.internal:8443,https://10.2.3.4,https://sso.example"
                .parse()
                .expect("configured");
        let mut workspace = super::Intranet::default();
        let url = "https://erp.company.internal:8443/orders";
        assert!(workspace.check(url, false).is_err());
        workspace.grant(
            &owner,
            &[
                "https://erp.company.internal:8443".to_owned(),
                "https://other.internal".to_owned(),
            ],
        );
        assert!(workspace.check(url, false).is_ok());
        for server in ["10.1.2.3", "192.168.0.44", "172.23.156.10", "[fd01::9]"] {
            assert!(workspace.refused(url, Some(server), false).is_none());
            for other in [
                "https://sso.example",
                "https://erp.company.internal",
                "https://other.internal",
                "http://erp.company.internal:8443",
                "https://erp.company.internal.example:8443",
            ] {
                assert!(workspace.refused(other, Some(server), false).is_some());
            }
        }
        for address in [
            "169.254.169.254",
            "127.0.0.1",
            "100.64.0.1",
            "0.0.0.0",
            "[fe80::1]",
            "[::1]",
            "[::ffff:10.1.2.3]",
            "[ff01::2]",
        ] {
            assert!(
                workspace.refused(url, Some(address), false).is_some(),
                "{address}"
            );
        }
        for bad in [
            "https://*.example",
            "https://localhost",
            "https://127.1",
            "https://[::1]",
            "http://erp.example",
            "https://u@erp.example",
            "https://169.254.169.254",
            "https://host.containers.internal",
            "https://erp.example/path",
            "https://erp.example/",
            "https://0.0.0.0",
        ] {
            assert!(bad.parse::<super::Intranet>().is_err(), "{bad}");
        }
    }

    use super::*;

    #[test]
    fn opens_http_and_https_on_the_public_internet() {
        for (written, opened) in [
            ("https://www.naver.com/", "https://www.naver.com/"),
            ("HTTP://Example.COM/a?b#c", "http://example.com/a?b#c"),
            (
                "  https://m.search.naver.com/search.naver?query=한강  ",
                "https://m.search.naver.com/search.naver?query=한강",
            ),
            ("naver.com/news", "https://naver.com/news"),
            ("example.com:8443/a", "https://example.com:8443/a"),
            ("https://example.com.", "https://example.com."),
            (
                "https://user:pw@example.com/",
                "https://user:pw@example.com/",
            ),
            (
                "https://[2001:4860:4860::8888]/",
                "https://[2001:4860:4860::8888]/",
            ),
            ("https://[::ffff:8.8.8.8]/", "https://[::ffff:8.8.8.8]/"),
            ("http://8.8.8.8/", "http://8.8.8.8/"),
            ("http://172.32.0.1/", "http://172.32.0.1/"),
            ("http://100.128.0.1/", "http://100.128.0.1/"),
            ("http://1.2.3.4.5.example/", "http://1.2.3.4.5.example/"),
            ("http://%65xample.com/", "http://example.com/"),
            // Other scripts go to the browser as the name service has them.
            (
                "https://한국인터넷정보센터.한국/",
                "https://xn--3e0bx5euxnjje69i70af08bea817g.xn--3e0b707e/",
            ),
            ("https://Bücher.example/", "https://xn--bcher-kva.example/"),
            ("about:blank", "about:blank"),
            ("ABOUT:BLANK", "about:blank"),
        ] {
            for allow_loopback in [false, true] {
                assert_eq!(
                    check(written, allow_loopback).as_deref(),
                    Ok(opened),
                    "{written}"
                );
            }
        }
    }

    #[test]
    fn refuses_other_schemes_and_what_is_no_address_whatever_the_setting() {
        for written in [
            "file:///etc/passwd",
            "chrome://settings",
            "javascript:alert(1)",
            "data:text/html,hi",
            "view-source:https://example.com/",
            "about:config",
            "ftp://example.com/",
            "ws://example.com/",
            "https:example.com",
            "https:///nohost",
            "https://",
            "http://exa mple.com/",
            "http://example.com:99999/",
            "http://example.com:80:80/",
            "http://a..example.com/",
            "http://[::1/",
            "http://[fe80::1%25eth0]/",
            "http://exam\tple.com/",
            "http://public.example%2f.127.0.0.1/",
            "http://%zz.example/",
            // Ends in a number, and is no address.
            "http://1.2.3.4.5/",
            "http://256.1.1.1/",
            "http://example.0x7f/x/../",
            "http://09.1.1.1/",
        ] {
            for allow_loopback in [false, true] {
                let error = check(written, allow_loopback).unwrap_err();
                assert_eq!(error.code, ErrorCode::BlockedUrl, "{written}");
            }
        }
    }

    #[test]
    fn opens_this_machines_loopback_only_when_the_setting_says_so() {
        for (written, opened) in [
            (
                "http://127.0.0.1:18080/index.html",
                "http://127.0.0.1:18080/index.html",
            ),
            ("http://127.255.255.254/", "http://127.255.255.254/"),
            ("http://localhost:18081/", "http://localhost:18081/"),
            ("localhost:8080", "https://localhost:8080"),
            ("http://LOCALHOST/", "http://localhost/"),
            ("http://localhost./", "http://localhost./"),
            ("http://app.localhost/", "http://app.localhost/"),
            ("http://[::1]:18081/", "http://[::1]:18081/"),
            ("http://[0:0:0:0:0:0:0:1]/", "http://[::1]/"),
            // The same address in the other forms a browser reads.
            ("http://2130706433/", "http://127.0.0.1/"),
            ("http://127.1/", "http://127.0.0.1/"),
            ("http://0x7f.1/", "http://127.0.0.1/"),
            ("http://0x7f.0.0.1/", "http://127.0.0.1/"),
            ("http://0X7F000001/", "http://127.0.0.1/"),
            ("http://0177.0.0.1/", "http://127.0.0.1/"),
            ("http://017700000001/", "http://127.0.0.1/"),
            ("http://127.0.0.1./", "http://127.0.0.1/"),
            ("http://user@127.0.0.1/", "http://user@127.0.0.1/"),
            (
                "http://public.example@127.0.0.1:80/",
                "http://public.example@127.0.0.1:80/",
            ),
            ("http://a@b@127.0.0.1/", "http://a@b@127.0.0.1/"),
            ("http://%31%32%37.0.0.1/", "http://127.0.0.1/"),
            (
                "http://127.0.0.1\\@public.example/",
                "http://127.0.0.1\\@public.example/",
            ),
        ] {
            let error = check(written, false).unwrap_err();
            assert_eq!(error.code, ErrorCode::BlockedUrl, "{written}");
            assert_eq!(check(written, true).as_deref(), Ok(opened), "{written}");
        }
        assert_eq!(
            check("http://2130706433/", false).unwrap_err().message,
            "127.0.0.1 is this machine's own address, which this browser does not open"
        );
    }

    #[test]
    fn never_opens_private_addresses_and_names() {
        for written in [
            "http://10.1.2.3/",
            "http://172.16.0.1/",
            "http://172.31.255.255/",
            "http://192.168.0.10/",
            // How a container under podman reaches the loopback of the machine it runs on.
            "http://192.168.127.254:9222/json",
            "http://host.containers.internal:9222/json",
            "http://host.docker.internal/",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.64.0.1/",
            "http://100.127.255.255/",
            "http://0.0.0.0/",
            "http://0/",
            "http://0.1.2.3/",
            "http://224.0.0.1/",
            "http://255.255.255.255/",
            "http://[::]/",
            "http://[fd00::1]/",
            "http://[fc00::1]/",
            "http://[fe80::1]/",
            "http://[fec0::1]/",
            "http://[ff02::1]/",
            // IPv4 addresses inside IPv6 ones, the loopback included.
            "http://[::ffff:127.0.0.1]/",
            "http://[::ffff:7f00:1]/",
            "http://[::ffff:10.0.0.1]/",
            "http://[::ffff:192.168.127.254]/",
            "http://[::127.0.0.1]/",
            "http://[64:ff9b::10.0.0.1]/",
            "http://[64:ff9b::7f00:1]/",
            "http://[64:ff9b:1::a9fe:a9fe]/",
            // A public address in the last bytes does not make the local-use prefix public.
            "http://[64:ff9b:1:7f00:0:100:808:808]/",
            "http://[64:ff9b:1::808:808]/",
            // The other forms a browser reads as the same addresses.
            "http://3232268286/",
            "http://0xc0a87ffe/",
            "http://192.168.32766/",
            "http://0300.0250.0177.0376/",
            "http://0xa.1/",
            "http://10.1.2.3./",
            "http://user:pw@10.1.2.3/",
            "http://%31%30.1.2.3/",
            "HTTP://192.168.0.10/",
            "http://kubernetes/",
            "http://kubernetes.default.svc/",
            "http://Printer.LOCAL/",
            "http://db.internal./",
            "http://router.lan/",
            "http://nas.home.arpa/",
        ] {
            for allow_loopback in [false, true] {
                let error = check(written, allow_loopback).unwrap_err();
                assert_eq!(error.code, ErrorCode::BlockedUrl, "{written}");
                assert!(
                    error.message.ends_with("which this browser never opens"),
                    "{written}: {}",
                    error.message
                );
            }
        }
        assert_eq!(
            check("http://0xc0a87ffe/", true).unwrap_err().message,
            "192.168.127.254 is a private address, which this browser never opens"
        );
    }

    #[test]
    fn no_other_script_spells_an_address() {
        // A browser folds these digits and dots to ASCII. Here they stay names nothing answers
        // to, or are refused.
        for written in [
            "http://①②⑦.⓪.⓪.①/",
            "http://１２７.０.０.１/",
            "http://127。0。0。1/",
            "http://１０.1.2.3/",
        ] {
            match check(written, true) {
                Ok(opened) => {
                    let host = opened.trim_start_matches("http://").trim_end_matches('/');
                    assert!(
                        host.split('.').all(|label| label.starts_with("xn--")),
                        "{written} -> {opened}"
                    );
                }
                Err(error) => assert_eq!(error.code, ErrorCode::BlockedUrl, "{written}"),
            }
        }
    }

    #[test]
    fn writes_labels_of_other_scripts_as_the_name_service_has_them() {
        for (label, encoded) in [
            ("bücher", "bcher-kva"),
            ("münchen", "mnchen-3ya"),
            ("한국", "3e0b707e"),
            ("例え", "r8jz45g"),
            ("他们为什么不说中文", "ihqwcrb4cv8a8dqg056pqjye"),
            ("3年b組金八先生", "3b-ww4c5e180e575a65lsy2b"),
        ] {
            assert_eq!(punycode(label).as_deref(), Some(encoded), "{label}");
        }
    }

    #[test]
    fn a_star_stands_for_any_run_of_characters() {
        let url = "http://127.0.0.1:18080/nav/timer-done.html";
        for pattern in [
            "**/nav/timer-done.html",
            "*/nav/timer-done.html",
            "http://127.0.0.1:18080/nav/*",
            "*timer-done*",
            "*",
            url,
            "http://*:18080/*/timer-done.html",
        ] {
            assert!(glob(pattern, url), "{pattern}");
        }
        for pattern in [
            "**/nav/fetch-done.html",
            "http://127.0.0.1:18080/nav/",
            "nav/timer-done.html",
            "",
        ] {
            assert!(!glob(pattern, url), "{pattern}");
        }
        assert!(glob(
            "https://*.naver.com/*",
            "https://search.naver.com/search.naver?query=a/b"
        ));
        assert!(!glob("https://*.naver.com/*", "https://naver.com/"));
        // A question mark is the one of the address, not a wildcard.
        assert!(glob("*/echo?name=*", "http://a/echo?name=x"));
        assert!(!glob("*/echo?name=*", "http://a/echoXname=x"));
    }

    #[test]
    fn reads_the_origin_of_an_address() {
        assert_eq!(
            origin("https://pay.naver.com/order?a=1"),
            "https://pay.naver.com"
        );
        assert_eq!(origin("http://127.0.0.1:18080/"), "http://127.0.0.1:18080");
        assert_eq!(origin("about:blank"), "");
    }
}
