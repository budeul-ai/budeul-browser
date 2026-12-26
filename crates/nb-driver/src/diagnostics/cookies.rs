//! A single current-site cookie at a time. Let Chromium handle the cookie
//! jar, including host-only vs Domain flags. Never decode stored values.
use std::borrow::Cow;
use std::fmt::Write as _;

use nb_api::tools::{CookieEdit, CookieOp, ExtractArgs, SameSite, Step};
use nb_api::{ApiError, ErrorCode, TabId};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{Page, error, redact, unavailable};
use crate::act::{Run, Stepped};

#[derive(Deserialize)]
struct Jar {
    cookies: Vec<Cookie>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cookie {
    name: String,
    domain: String,
    path: String,
    expires: f64,
    size: u32,
    http_only: bool,
    secure: bool,
    session: bool,
    same_site: Option<String>,
    partition_key: Option<serde::de::IgnoredAny>,
    partition_key_opaque: Option<bool>,
}

impl Cookie {
    fn partitioned(&self) -> bool {
        self.partition_key.is_some() || self.partition_key_opaque == Some(true)
    }
}

async fn get(page: &Page, url: &Url) -> Result<Vec<Cookie>, ApiError> {
    let reply = page
        .cdp
        .call_raw(
            Some(&page.session),
            "Network.getCookies",
            &json!({"urls":[url.as_str()]}),
        )
        .await
        .map_err(|_| unavailable())?;
    let jar: Jar = reply.decode().map_err(|_| unavailable())?;
    Ok(jar.cookies)
}

fn is_preference(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if [
        "session",
        "password",
        "auth",
        "csrf",
        "token",
        "secret",
        "jwt",
        "access",
        "credential",
        "key",
        "sid",
        "login",
    ]
    .iter()
    .any(|s| lower.contains(s))
    {
        return false;
    }
    lower.split(['-', '_', '.']).any(|k| {
        matches!(
            k,
            "theme"
                | "lang"
                | "language"
                | "locale"
                | "layout"
                | "display"
                | "density"
                | "contrast"
                | "currency"
                | "timezone"
                | "color"
                | "scheme"
                | "mode"
                | "view"
                | "variant"
                | "experiment"
                | "preference"
                | "prefs"
                | "consent"
        )
    })
}

async fn preference(page: &Page, name: &str, jar: &[Cookie]) -> Result<String, ApiError> {
    if jar.is_empty() {
        return Ok("- no matching cookie on this page\n".to_owned());
    }
    let [cookie] = jar else {
        return Err(error(
            ErrorCode::InvalidArgument,
            "a single matching cookie is required for preference inspection",
        ));
    };
    let hidden = || {
        error(
            ErrorCode::DeniedByPolicy,
            "only a simple, page-readable, non-secret preference can be inspected",
        )
    };
    if !is_preference(name) || cookie.http_only || cookie.partitioned() {
        return Err(hidden());
    }
    let script = crate::script::Script {
        world: "budeul-preference",
        source: include_str!("preference.js"),
        await_promise: false,
    };
    let reply = script
        .call(
            &page.cdp,
            &page.session,
            &page.frame,
            name,
            json!(page.url.origin().ascii_serialization()),
        )
        .await
        .map_err(|_| unavailable())?;
    if reply.exception_details.is_some() {
        return Err(hidden());
    }
    let raw = reply.result.value.ok_or_else(hidden)?;
    let value: String = serde_json::from_str(raw.get()).map_err(|_| hidden())?;
    Ok(format!(
        "- {} preference value={}\n",
        redact::line(name, 256),
        nb_api::Quoted(&value)
    ))
}

pub(super) async fn list(page: &Page, args: &ExtractArgs) -> Result<String, ApiError> {
    if args
        .origin
        .as_ref()
        .is_some_and(|expected| expected != &page.url.origin().ascii_serialization())
    {
        return Err(error(
            ErrorCode::DeniedByPolicy,
            "cookie origin differs from the current tab",
        ));
    }
    let mut jar = get(page, &page.url).await?;
    if let Some(name) = args.cookie_name.as_deref() {
        jar.retain(|c| c.name == name);
        return preference(page, name, &jar).await;
    }
    jar.sort_by(|a, b| (&a.domain, &a.path, &a.name).cmp(&(&b.domain, &b.path, &b.name)));
    let mut out = format!(
        "- {} cookies applicable to {} · shared profile · values omitted\n\
         - To verify one non-secret preference, pass cookie_name and the exact origin above.\n",
        jar.len(),
        page.url.origin().ascii_serialization()
    );
    for c in jar {
        let expires = if c.session {
            "session".to_owned()
        } else {
            format!("{:.0}", c.expires)
        };
        let _ = writeln!(
            out,
            "- {} domain={} path={} expires={} secure={} httpOnly={} sameSite={} size={}B partitioned={}",
            redact::line(&c.name, 256),
            redact::line(&c.domain, 255),
            redact::path(&c.path),
            expires,
            c.secure,
            c.http_only,
            c.same_site.as_deref().unwrap_or("unspecified"),
            c.size,
            c.partitioned()
        );
    }
    Ok(out)
}

/// CDP prefixes cookies shared by a parent domain with a dot. Preserve the
/// host-only/domain distinction for the current host and use the same key
/// for lookup, writing and confirmation.
fn domain_key(host: &str, domain: &str) -> Result<String, ApiError> {
    let lower = domain.to_ascii_lowercase();
    let bare = lower.strip_prefix('.').unwrap_or(&lower);
    if host == bare {
        return Ok(lower);
    }
    if !bare.is_empty()
        && !bare.starts_with('.')
        && host.parse::<std::net::IpAddr>().is_err()
        && host.strip_suffix(bare).is_some_and(|s| s.ends_with('.'))
    {
        return Ok(format!(".{bare}"));
    }
    Err(error(
        ErrorCode::DeniedByPolicy,
        "cookie domain is outside this site",
    ))
}

fn scope<'a>(page: &Page, change: &'a CookieEdit) -> Result<(Url, Cow<'a, CookieEdit>), ApiError> {
    if page.url.origin().ascii_serialization() != change.origin {
        return Err(error(
            ErrorCode::DeniedByPolicy,
            "cookie origin differs from the current tab",
        ));
    }
    let mut url = page.url.clone();
    let mut edit = Cow::Borrowed(change);
    if let Some(domain) = &change.domain {
        let key = domain_key(url.host_str().ok_or_else(unavailable)?, domain)?;
        if key != *domain {
            edit.to_mut().domain = Some(key);
        }
    }
    if let Some(path) = &change.path {
        url.set_path(path);
        if url.path() != path {
            return Err(error(
                ErrorCode::InvalidArgument,
                "use a canonical encoded cookie path",
            ));
        }
    }
    Ok((url, edit))
}

fn selected<'a>(jar: &'a [Cookie], edit: &CookieEdit) -> Result<Option<&'a Cookie>, ApiError> {
    let mut matches = jar.iter().filter(|c| {
        c.name == edit.name
            && edit
                .domain
                .as_ref()
                .is_none_or(|domain| domain == &c.domain)
            && edit.path.as_ref().is_none_or(|path| path == &c.path)
    });
    let first = matches.next();
    if matches.next().is_some() {
        return Err(error(
            ErrorCode::InvalidArgument,
            "multiple cookies match; specify the exact domain and path",
        ));
    }
    if first.is_some_and(Cookie::partitioned) {
        return Err(error(
            ErrorCode::DeniedByPolicy,
            "cannot edit a partitioned cookie without an unambiguous partition",
        ));
    }
    Ok(first)
}

fn setting(url: &Url, edit: &CookieEdit, prior: Option<&Cookie>) -> Result<Value, ApiError> {
    let path = edit
        .path
        .as_deref()
        .or_else(|| prior.map(|c| c.path.as_str()))
        .unwrap_or("/");
    let domain = edit
        .domain
        .as_deref()
        .or_else(|| prior.map(|c| c.domain.as_str()));
    let secure = edit
        .secure
        .unwrap_or_else(|| prior.map_or(url.scheme() == "https", |c| c.secure));
    let http_only = edit
        .http_only
        .unwrap_or_else(|| prior.is_some_and(|c| c.http_only));
    let same_site = edit
        .same_site
        .map(|choice| match choice {
            SameSite::Strict => "Strict",
            SameSite::None => "None",
            SameSite::Lax => "Lax",
        })
        .or_else(|| prior.and_then(|c| c.same_site.as_deref()));
    if prior.is_some_and(|c| (c.http_only && !http_only) || (c.secure && !secure)) {
        return Err(error(
            ErrorCode::DeniedByPolicy,
            "cannot weaken an existing Secure or HttpOnly flag",
        ));
    }
    if same_site == Some("None") && !secure {
        return Err(error(
            ErrorCode::InvalidArgument,
            "SameSite=None requires Secure",
        ));
    }
    let mut params = json!({"url":url.as_str(),"name":edit.name,"path":path,
        "value":edit.value,"httpOnly":http_only,"secure":secure});
    if let Some(domain) = domain
        && Some(domain) != url.host_str()
    {
        params["domain"] = json!(domain);
    }
    if let Some(same) = same_site {
        params["sameSite"] = json!(same);
    }
    if let Some(age) = edit.max_age_s {
        params["expires"] = json!(super::now_ms() / 1000.0 + f64::from(age));
    } else if let Some(c) = prior.filter(|c| !c.session) {
        params["expires"] = json!(c.expires);
    }
    Ok(params)
}

impl Run<'_> {
    pub(crate) async fn edit_cookie(
        &self,
        tab: TabId,
        number: usize,
        step: &Step,
        edit: &CookieEdit,
    ) -> Stepped {
        let page = Page::read(self.inner, tab)?;
        let (url, canonical) = scope(&page, edit)?;
        let edit = canonical.as_ref();
        self.guard(Some(tab), number, step, None)?;
        // Two sessions share the jar. In particular CDP reports success even
        // for the *second* delete of the same cookie. Hold the profile gate
        // from the first read through verification, not across a guard or view.
        let _edit = tokio::select! {
            biased;
            () = self.cancel.cancelled() => return Err(self.cancel.error().into()),
            () = tokio::time::sleep_until(self.deadline) => return Err(error(
                ErrorCode::Busy, "another cookie edit is in progress; this edit did not run"
            ).into()),
            gate = self.options().cookie_edits.lock() => gate,
        };
        self.still_ours()?;
        page.check(self.inner, self.cancel)?;
        let jar = tokio::select! {
            biased;
            () = self.cancel.cancelled() => return Err(self.cancel.error().into()),
            () = tokio::time::sleep_until(self.deadline) =>
                return Err(error(ErrorCode::Timeout, "cookie lookup timed out").into()),
            result = get(&page, &url) => result?,
        };
        let prior = selected(&jar, edit)?;
        let (method, params) = match edit.op {
            CookieOp::Delete => {
                let c = prior.ok_or_else(|| {
                    error(
                        ErrorCode::NotFound,
                        "no matching cookie at this domain and path",
                    )
                })?;
                (
                    "Network.deleteCookies",
                    json!({"name":c.name,"url":url.as_str(),"domain":c.domain,"path":c.path}),
                )
            }
            CookieOp::Set => ("Network.setCookie", setting(&url, edit, prior)?),
        };
        self.still_ours()?;
        page.check(self.inner, self.cancel)?;
        if tokio::time::Instant::now() >= self.deadline {
            return Err(error(ErrorCode::Timeout, "cookie edit timed out before writing").into());
        }
        let sent = self
            .page_call(tab, page.cdp.call_raw(Some(&page.session), method, &params))
            .await;
        let reply = match sent {
            Ok(reply) => reply,
            Err(crate::act::Halt::Cdp(_)) => {
                return Err(error(
                    ErrorCode::InvalidArgument,
                    "Chromium rejected the cookie attributes",
                )
                .into());
            }
            Err(halt) => return Err(self.halted(tab, halt).into()),
        };
        if edit.op == CookieOp::Set && !reply.decode::<Value>().is_ok_and(|v| v["success"] == true)
        {
            return Err(error(ErrorCode::InvalidArgument, "cookie was not accepted").into());
        }
        // The protocol can acknowledge a deletion that matched no cookie.
        // Confirm the exact scope, without ever deserializing a stored value.
        self.still_ours()?;
        page.check(self.inner, self.cancel)?;
        let verified = tokio::time::timeout_at(self.deadline, get(&page, &url))
            .await
            .map_err(|_| {
                error(
                    ErrorCode::Timeout,
                    "cookie result is unconfirmed; inspect cookies before retrying",
                )
            })??;
        page.check(self.inner, self.cancel)?;
        let domain = params["domain"]
            .as_str()
            .or_else(|| url.host_str())
            .ok_or_else(unavailable)?;
        let path = params["path"].as_str().ok_or_else(unavailable)?;
        let exists = verified.iter().any(|c| {
            c.name == edit.name && !c.partitioned() && c.domain == domain && c.path == path
        });
        if exists != (edit.op == CookieOp::Set) {
            return Err(error(
                ErrorCode::PageChanged,
                "cookie result is unconfirmed; inspect cookies before retrying",
            )
            .into());
        }
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_is_label_bound_and_normalized_before_a_change() {
        for (raw, canonical) in [
            ("store.example.org", "store.example.org"),
            (".STORE.EXAMPLE.ORG", ".store.example.org"),
            ("example.org", ".example.org"),
            (".example.org", ".example.org"),
        ] {
            assert_eq!(domain_key("store.example.org", raw).unwrap(), canonical);
        }
        for bad in [
            "ample.org",
            "..example.org",
            "www.example.org",
            "site.test",
            "",
        ] {
            assert!(domain_key("store.example.org", bad).is_err(), "{bad}");
        }
        assert!(domain_key("127.0.0.1", "0.0.1").is_err());
    }

    #[test]
    fn a_preference_name_alone_does_not_authorize_an_authentication_value() {
        for name in [
            "session_theme",
            "auth_locale",
            "jwt_view",
            "login.mode",
            "secret-variant",
            "token_color",
            "user_id",
        ] {
            assert!(!is_preference(name), "{name}");
        }
        assert!(is_preference("app_theme"));
    }
}
