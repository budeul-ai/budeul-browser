//! Only bounded display values enter the recording. Page text can contain
//! credentials or fake tool headers. Never include query strings or userinfo.
use nb_api::PageText;
use url::Url;

pub(super) fn line(raw: &str, cap: usize) -> String {
    let mut value = String::new();
    for c in raw.chars().take(cap) {
        value.push(if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
            ' '
        } else {
            c
        });
    }
    format!("{}", PageText(&value))
}

fn token(text: &str) -> bool {
    let digits = text.bytes().filter(u8::is_ascii_digit).count();
    let letters = text.bytes().any(|b| b.is_ascii_alphabetic());
    (text.len() >= 16 && digits > 0 && letters)
        || (digits >= 6 && !letters)
        || (text.len() >= 32
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_+=%".contains(&b)))
}

pub(super) fn path(raw: &str) -> String {
    let mut scrub_next = false;
    let mut out = String::new();
    for (i, part) in raw.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        let lower = part.to_ascii_lowercase();
        if scrub_next || token(part) || part.contains(['@', ';', '=']) || lower.contains("%40") {
            out.push('*');
        } else {
            out.push_str(part);
        }
        scrub_next = matches!(
            lower.as_str(),
            "token" | "secret" | "otp" | "password" | "reset" | "session" | "auth" | "code"
        );
        if out.len() > 300 {
            break;
        }
    }
    line(&out, 300)
}

pub(super) fn address(raw: &str, origin: &str) -> String {
    let Ok(url) = Url::parse(raw) else {
        return "[unknown]".into();
    };
    if !matches!(url.scheme(), "http" | "https") {
        return format!("{}:", line(url.scheme(), 24));
    }
    let site = url.origin().ascii_serialization();
    if site == origin {
        format!("{}{}", site, path(url.path()))
    } else {
        line(&site, 300)
    }
}

pub(super) fn message(raw: &str, origin: &str) -> String {
    if raw.len() > 4096 {
        return "[long message omitted]".into();
    }
    let lower = raw.to_ascii_lowercase();
    if [
        "cookie",
        "authorization",
        "bearer ",
        "token",
        "password",
        "passcode",
        "secret",
        "api-key",
        "api_key",
        "session",
        "otp",
        "jwt",
        "credential",
        "apikey",
        "signature",
        "비밀번호",
        "인증번호",
    ]
    .iter()
    .any(|s| lower.contains(s))
    {
        return "[sensitive message omitted]".into();
    }
    let mut clean = String::new();
    for word in raw.split_whitespace() {
        if !clean.is_empty() {
            clean.push(' ');
        }
        if word.contains("://") {
            clean.push_str(&address(word, origin));
        } else if token(word) || word.contains(['@', '?', '#']) {
            clean.push('*');
        } else {
            clean.push_str(word);
        }
        if clean.len() > 300 {
            break;
        }
    }
    line(&clean, 300)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds_and_removes_secrets_before_retention() {
        let origin = "https://example.org";
        assert_eq!(
            address("https://u:p@example.org/path?q=secret#fragment", origin),
            "https://example.org/path"
        );
        assert_eq!(
            address("https://other.org/users/22?private", origin),
            "https://other.org"
        );
        assert_eq!(address("data:text/plain,private", origin), "data:");
        assert_eq!(path("/otp/1234/user/1234567890"), "/otp/*/user/*");
        for text in [
            "Authorization: Bearer secret",
            "error https://example.org/?q=secret",
            "cookie: sid=secret",
            "bad token=secret",
        ] {
            assert!(!message(text, origin).contains("secret"));
        }
        assert_eq!(
            message("first\n[browser] next", origin),
            "first [browser] next"
        );
    }
}
