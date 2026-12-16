//! The login rules an operator registers: at which address a site asks for a name and a
//! password, a code, or an approval on a phone, and which elements of that page take them.
//!
//! Nothing a page, a model or a site plugin says adds to them. A rule names elements, not
//! the shape of a form: real sites keep their fields outside the form, show one of two
//! buttons, or draw everything from script.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::address;

/// The largest rules file that is read.
const MAX_RULES_BYTES: usize = 256 * 1024;
const MAX_SITES: usize = 200;
const MAX_CANDIDATES: usize = 8;
const MAX_TEXT: usize = 200;

/// The registered sites, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    sites: Vec<Site>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    sites: Vec<Site>,
}

/// One site as the rules file writes it, and as the page script reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    /// What a person is shown as the site's name.
    pub name: String,
    pub login: Login,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<Code>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approve: Option<Approve>,
    /// Elements that say the site wants to see a person, such as its picture check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub person_check: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Login {
    pub origin: String,
    pub path: String,
    pub username: Vec<Candidate>,
    pub password: Vec<Candidate>,
    pub submit: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Code {
    pub origin: String,
    pub path: String,
    /// One of these is seen on the page, for a site that keeps the address of its login.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shows: Vec<Candidate>,
    pub field: Vec<Candidate>,
    pub digits: Digits,
    /// Left out for a site that sends the code with its last digit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub submit: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approve {
    pub origin: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shows: Vec<Candidate>,
}

/// How many digits a code has: `6`, or `[4, 8]` for a range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "DigitsWire")]
pub struct Digits {
    pub min: u8,
    pub max: u8,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum DigitsWire {
    Exactly(u8),
    Range([u8; 2]),
}

impl From<DigitsWire> for Digits {
    fn from(wire: DigitsWire) -> Self {
        match wire {
            DigitsWire::Exactly(n) => Self { min: n, max: n },
            DigitsWire::Range([min, max]) => Self { min, max },
        }
    }
}

/// One way to name an element: its `id`, its `name`, or its role and the words it bears.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    /// With `role`: the whole label, gaps aside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Textbox,
    Button,
    Heading,
}

/// Why a rules file is not used. The text names the place in the file and never a value a
/// person typed, since the file holds none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesError(String);

impl std::fmt::Display for RulesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RulesError {}

fn wrong(text: impl Into<String>) -> RulesError {
    RulesError(text.into())
}

/// What the daemon's own settings say about the sites.
pub struct Limits<'a> {
    /// Whether `http://127.0.0.1` and `http://localhost` may be registered: the same switch
    /// that lets the browser open them.
    pub loopback: bool,
    /// Whether a host is on the strict list of the approval guard.
    pub strict: &'a dyn Fn(&str) -> bool,
}

impl Rules {
    /// Reads and checks a whole file. One wrong entry refuses the file: a rule that is
    /// silently left out would look like a site that was never registered.
    pub fn parse(text: &str, limits: &Limits<'_>) -> Result<Self, RulesError> {
        if text.len() > MAX_RULES_BYTES {
            return Err(wrong(format!("the file is over {MAX_RULES_BYTES} bytes")));
        }
        let file: File = serde_json::from_str(text).map_err(|error| wrong(error.to_string()))?;
        if file.version != 1 {
            return Err(wrong("version is 1"));
        }
        if file.sites.is_empty() || file.sites.len() > MAX_SITES {
            return Err(wrong(format!("sites lists 1 to {MAX_SITES} sites")));
        }
        let mut addresses = BTreeSet::new();
        for (index, site) in file.sites.iter().enumerate() {
            let at = format!("sites[{index}]");
            site.check(&at, limits)?;
            if !addresses.insert((site.login.origin.clone(), trimmed(&site.login.path))) {
                return Err(wrong(format!(
                    "{at}.login: another site has the same address"
                )));
            }
        }
        Ok(Self { sites: file.sites })
    }

    /// The site whose login, code or approval page is at `url`.
    pub(crate) fn at(&self, url: &str) -> Option<&Site> {
        let origin = address::own_origin(url);
        if origin.is_empty() {
            return None;
        }
        let path = path_of(url);
        self.sites.iter().find(|site| {
            site.pages()
                .any(|(known, at)| known == origin && trimmed(at) == trimmed(path))
        })
    }
}

impl Site {
    fn pages(&self) -> impl Iterator<Item = (&str, &str)> {
        let login = (self.login.origin.as_str(), self.login.path.as_str());
        let code = self.code.as_ref();
        let approve = self.approve.as_ref();
        std::iter::once(login)
            .chain(code.map(|page| (page.origin.as_str(), page.path.as_str())))
            .chain(approve.map(|page| (page.origin.as_str(), page.path.as_str())))
    }

    fn check(&self, at: &str, limits: &Limits<'_>) -> Result<(), RulesError> {
        if self.name.trim().is_empty() || self.name.chars().count() > 60 {
            return Err(wrong(format!("{at}.name has 1 to 60 characters")));
        }
        for (origin, path) in self.pages() {
            check_address(at, origin, path, limits)?;
        }
        let login = &self.login;
        candidates(&format!("{at}.login.username"), &login.username, 1)?;
        candidates(&format!("{at}.login.password"), &login.password, 1)?;
        candidates(&format!("{at}.login.submit"), &login.submit, 1)?;
        candidates(&format!("{at}.person_check"), &self.person_check, 0)?;
        let place = |origin: &str, path: &str| (origin.to_owned(), trimmed(path));
        let mut taken = vec![place(&login.origin, &login.path)];
        if let Some(code) = &self.code {
            candidates(&format!("{at}.code.shows"), &code.shows, 0)?;
            candidates(&format!("{at}.code.field"), &code.field, 1)?;
            candidates(&format!("{at}.code.submit"), &code.submit, 0)?;
            let Digits { min, max } = code.digits;
            if !(4 <= min && min <= max && max <= 10) {
                return Err(wrong(format!("{at}.code.digits is between 4 and 10")));
            }
            taken.push(place(&code.origin, &code.path));
        }
        if let Some(approve) = &self.approve {
            candidates(&format!("{at}.approve.shows"), &approve.shows, 0)?;
            if approve.shows.is_empty() && taken.contains(&place(&approve.origin, &approve.path)) {
                return Err(wrong(format!(
                    "{at}.approve shares its address with another page and needs shows"
                )));
            }
        }
        Ok(())
    }
}

fn check_address(
    at: &str,
    origin: &str,
    path: &str,
    limits: &Limits<'_>,
) -> Result<(), RulesError> {
    if address::origin(origin) != origin || origin.contains('@') || origin != origin.to_lowercase()
    {
        return Err(wrong(format!(
            "{at}: {origin} is no origin such as https://example.com"
        )));
    }
    let (scheme, host) = origin.split_once("://").unwrap_or_default();
    let host = host.rsplit_once(':').map_or(host, |(name, _)| name);
    let loopback = scheme == "http" && matches!(host, "127.0.0.1" | "localhost");
    if !(scheme == "https" || (loopback && limits.loopback)) {
        return Err(wrong(format!("{at}: {origin} is not https")));
    }
    if address::check(origin, limits.loopback).is_err() {
        return Err(wrong(format!(
            "{at}: {origin} is an address this browser does not open"
        )));
    }
    if (limits.strict)(host) {
        return Err(wrong(format!("{at}: {origin} is on the strict list")));
    }
    if !path.starts_with('/') || path.contains(['?', '#']) || path.len() > MAX_TEXT {
        return Err(wrong(format!(
            "{at}: a path begins with / and has no query or fragment"
        )));
    }
    Ok(())
}

fn candidates(at: &str, list: &[Candidate], least: usize) -> Result<(), RulesError> {
    if list.len() < least || list.len() > MAX_CANDIDATES {
        return Err(wrong(format!(
            "{at} has {least} to {MAX_CANDIDATES} entries"
        )));
    }
    for candidate in list {
        let texts = [&candidate.id, &candidate.name, &candidate.label];
        if texts
            .into_iter()
            .flatten()
            .any(|text| text.trim().is_empty() || text.chars().count() > MAX_TEXT)
        {
            return Err(wrong(format!(
                "{at}: a text has 1 to {MAX_TEXT} characters"
            )));
        }
        let named = usize::from(candidate.id.is_some()) + usize::from(candidate.name.is_some());
        let roled = candidate.role.is_some() && candidate.label.is_some();
        let half = candidate.role.is_some() != candidate.label.is_some();
        if half || named + usize::from(roled) != 1 {
            return Err(wrong(format!(
                "{at}: an entry has an id, a name, or a role with a label"
            )));
        }
    }
    Ok(())
}

/// A path without the slash some servers add to its end.
fn trimmed(path: &str) -> String {
    path.trim_end_matches('/').to_owned()
}

fn path_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or("", |(_, rest)| rest);
    let path = rest.find(['/', '?', '#']).map_or("", |at| &rest[at..]);
    let path = &path[..path.find(['?', '#']).unwrap_or(path.len())];
    if path.is_empty() { "/" } else { path }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn naver() -> Value {
        json!({
            "name": "네이버",
            "login": {
                "origin": "https://nid.naver.com",
                "path": "/nidlogin.login",
                "username": [{"id": "id"}],
                "password": [{"id": "pw"}],
                "submit": [{"id": "loginBtn_column"}, {"id": "loginBtn_row"}],
            },
        })
    }

    fn parse(sites: &Value) -> Result<Rules, RulesError> {
        let limits = Limits {
            loopback: false,
            strict: &|host| host == "pay.example.com",
        };
        Rules::parse(&json!({"version": 1, "sites": sites}).to_string(), &limits)
    }

    fn problem(change: impl FnOnce(&mut Value)) -> String {
        let mut site = naver();
        change(&mut site);
        parse(&json!([site])).unwrap_err().to_string()
    }

    #[test]
    fn finds_a_site_by_the_exact_address_of_one_of_its_pages() {
        let mut site = naver();
        site["code"] = json!({
            "origin": "https://nid.naver.com", "path": "/otp", "digits": [6, 8],
            "field": [{"name": "otp"}],
        });
        let rules = parse(&json!([site])).unwrap();
        let name = |url| rules.at(url).map(|site| site.name.as_str());
        assert_eq!(
            name("https://nid.naver.com/nidlogin.login?mode=form#x"),
            Some("네이버")
        );
        assert_eq!(
            name("https://nid.naver.com/nidlogin.login/"),
            Some("네이버")
        );
        assert_eq!(name("https://nid.naver.com/otp"), Some("네이버"));
        for other in [
            "https://nid.naver.com/",
            "https://nid.naver.com/nidlogin.login.evil",
            "https://nid.naver.com.evil.example/nidlogin.login",
            "https://nid.naver.com@evil.example/nidlogin.login",
            "http://nid.naver.com/nidlogin.login",
            "https://nid.naver.com:8443/nidlogin.login",
            "about:blank",
        ] {
            assert_eq!(name(other), None, "{other}");
        }
    }

    #[test]
    fn takes_the_rules_files_of_this_repository() {
        let file = |text: &str| {
            let sites = serde_json::from_str::<Value>(text).unwrap()["sites"].clone();
            parse(&sites).unwrap().sites.len()
        };
        let real = include_str!("../../../../qa/secure-input/rules/sites.json");
        let example = include_str!("../../../../deploy/k8s/agents/a1/input/signin.json");
        assert_eq!((file(real), file(example)), (3, 1));
    }

    #[test]
    fn refuses_a_whole_file_for_one_wrong_entry() {
        assert!(
            problem(|site| site["login"]["origin"] = json!("http://nid.naver.com"))
                .contains("is not https")
        );
        assert!(
            problem(|site| site["login"]["origin"] = json!("https://nid.naver.com/"))
                .contains("no origin")
        );
        assert!(
            problem(|site| site["login"]["origin"] = json!("https://pay.example.com"))
                .contains("strict list")
        );
        assert!(
            problem(|site| site["login"]["origin"] = json!("https://10.0.0.8"))
                .contains("does not open")
        );
        assert!(problem(|site| site["login"]["path"] = json!("login")).contains("begins with /"));
        assert!(problem(|site| site["login"]["password"] = json!([])).contains("login.password"));
        assert!(
            problem(|site| site["login"]["submit"] = json!([{"role": "button"}]))
                .contains("a role with a label")
        );
        assert!(
            problem(|site| site["login"]["submit"] = json!([{"id": "a", "name": "b"}]))
                .contains("an id, a name")
        );
        assert!(problem(|site| site["selector"] = json!("#pw")).contains("unknown field"));
        assert!(
            parse(&json!([naver(), naver()]))
                .unwrap_err()
                .to_string()
                .contains("same address")
        );
        assert!(parse(&json!([])).is_err());
    }

    #[test]
    fn a_code_has_a_length_and_an_approval_is_told_from_the_login() {
        let code = |digits: Value| {
            problem(move |site| {
                site["code"] = json!({
                    "origin": "https://nid.naver.com", "path": "/otp", "digits": digits,
                    "field": [{"name": "otp"}],
                });
            })
        };
        assert!(code(json!(3)).contains("between 4 and 10"));
        assert!(code(json!([8, 6])).contains("between 4 and 10"));
        let shared = json!({"origin": "https://nid.naver.com", "path": "/nidlogin.login"});
        assert!(problem(|site| site["approve"] = shared.clone()).contains("needs shows"));
        let mut site = naver();
        site["approve"] = shared;
        site["approve"]["shows"] = json!([{"role": "heading", "label": "2단계 인증"}]);
        assert!(parse(&json!([site])).is_ok());
    }

    #[test]
    fn loopback_is_for_a_browser_that_may_open_it() {
        let with = |origin: &str, loopback| {
            let mut site = naver();
            site["login"]["origin"] = json!(origin);
            Rules::parse(
                &json!({"version": 1, "sites": [site]}).to_string(),
                &Limits {
                    loopback,
                    strict: &|_| false,
                },
            )
            .is_ok()
        };
        assert!(with("http://127.0.0.1:18080", true));
        assert!(!with("http://127.0.0.1:18080", false));
        assert!(!with("http://localhost.example", true), "another machine");
    }
}
