//! The four settings of the input area. All of them, or none: half of them is a deployment that
//! believes it has something it does not.

use std::net::SocketAddr;
use std::path::PathBuf;

const LISTEN: &str = "BUDEUL_BROWSER_INPUT_LISTEN";
const URL: &str = "BUDEUL_BROWSER_INPUT_URL";
const PARENTS: &str = "BUDEUL_BROWSER_INPUT_PARENTS";
const RULES: &str = "BUDEUL_BROWSER_INPUT_RULES";
/// The apps that may hold the input area.
const MAX_PARENTS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub listen: SocketAddr,
    /// The origin people's browsers see the input area at.
    pub url: String,
    /// The origins whose pages may hold it.
    pub parents: Vec<String>,
    /// The operator's sign-in rules. The daemon reads them.
    pub rules: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{variable}: {problem}")]
pub struct SettingsError {
    pub variable: &'static str,
    pub problem: String,
}

impl Settings {
    /// Reads the settings through `get`, which returns a variable's value when it is set.
    /// `None` when none is: there is no input area.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, SettingsError> {
        let wrong = |variable, problem: String| SettingsError { variable, problem };
        let [listen, url, parents, rules] =
            [LISTEN, URL, PARENTS, RULES].map(|name| (name, get(name)));
        let (listen, url, parents, rules) = match (listen.1, url.1, parents.1, rules.1) {
            (None, None, None, None) => return Ok(None),
            (Some(listen), Some(url), Some(parents), Some(rules)) => (listen, url, parents, rules),
            (listen, url, parents, _) => {
                let missing = match (listen, url, parents) {
                    (None, ..) => LISTEN,
                    (_, None, _) => URL,
                    (_, _, None) => PARENTS,
                    _ => RULES,
                };
                return Err(wrong(
                    missing,
                    "is missing: the input area needs all four BUDEUL_BROWSER_INPUT_ settings"
                        .to_owned(),
                ));
            }
        };
        let listen = listen.trim().parse().map_err(|_| {
            wrong(
                LISTEN,
                format!("`{listen}` is not an address such as 0.0.0.0:7311"),
            )
        })?;
        let url = url.trim().to_owned();
        origin(&url).map_err(|problem| wrong(URL, problem))?;
        let parents: Vec<String> = parents
            .split(',')
            .map(str::trim)
            .filter(|parent| !parent.is_empty())
            .map(str::to_owned)
            .collect();
        if parents.is_empty() || parents.len() > MAX_PARENTS {
            return Err(wrong(
                PARENTS,
                format!("takes 1 to {MAX_PARENTS} origins, separated by commas"),
            ));
        }
        for parent in &parents {
            origin(parent).map_err(|problem| wrong(PARENTS, problem))?;
            if *parent == url {
                return Err(wrong(
                    PARENTS,
                    format!(
                        "{parent} is the input area itself; on one origin the app could read what is typed"
                    ),
                ));
            }
        }
        let rules = PathBuf::from(rules.trim());
        if !rules.is_absolute() {
            return Err(wrong(RULES, "is not an absolute path".to_owned()));
        }
        Ok(Some(Self {
            listen,
            url,
            parents,
            rules,
        }))
    }
}

/// An origin exactly as a browser writes it: `https://host[:port]`, or plain HTTP on this
/// machine for a test.
fn origin(text: &str) -> Result<(), String> {
    let problem = || {
        format!(
            "`{text}` is not an origin such as https://input.example.com (http:// only for localhost and 127.0.0.1)"
        )
    };
    let (host, tls) = match (text.strip_prefix("https://"), text.strip_prefix("http://")) {
        (Some(rest), _) => (rest, true),
        (_, Some(rest)) => (rest, false),
        _ => return Err(problem()),
    };
    let (name, port) = match host.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    let usual = if tls { "443" } else { "80" };
    let port_fits = port.is_none_or(|port| {
        port != usual
            && !port.starts_with('0')
            && port.parse::<u16>().is_ok()
            && port.bytes().all(|b| b.is_ascii_digit())
    });
    let name_fits = !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    if port_fits && name_fits && (tls || matches!(name, "localhost" | "127.0.0.1")) {
        Ok(())
    } else {
        Err(problem())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: [(&str, &str); 4] = [
        (LISTEN, "0.0.0.0:7311"),
        (URL, "https://input.example.com"),
        (PARENTS, "https://chat.example.com, http://localhost:5173"),
        (RULES, "/etc/budeul/signin.json"),
    ];

    fn read(change: &[(&str, Option<&str>)]) -> Result<Option<Settings>, SettingsError> {
        Settings::from_vars(|name| {
            change
                .iter()
                .find(|(changed, _)| *changed == name)
                .map_or_else(
                    || {
                        GOOD.iter()
                            .find(|(good, _)| *good == name)
                            .map(|(_, value)| *value)
                    },
                    |(_, value)| *value,
                )
                .map(str::to_owned)
        })
    }

    #[test]
    fn takes_all_four_or_none() {
        let settings = read(&[]).unwrap().unwrap();
        assert_eq!(
            settings.parents,
            ["https://chat.example.com", "http://localhost:5173"]
        );
        let none = [LISTEN, URL, PARENTS, RULES].map(|name| (name, None));
        assert_eq!(read(&none), Ok(None));
        for missing in [LISTEN, URL, PARENTS, RULES] {
            let refused = read(&[(missing, None)]).unwrap_err();
            assert_eq!(refused.variable, missing);
            assert!(refused.problem.contains("all four"), "{refused}");
        }
    }

    #[test]
    fn an_origin_is_what_a_browser_calls_one() {
        for bad in [
            "http://input.example.com",
            "https://input.example.com/",
            "https://input.example.com:443",
            "https://Input.example.com",
            "https://user@input.example.com",
            "https://*.example.com",
            "https://input.example.com:0800",
            "https://input.example.com'",
            "http://localhost:80",
            "input.example.com",
            "null",
        ] {
            assert_eq!(
                read(&[(URL, Some(bad))]).unwrap_err().variable,
                URL,
                "{bad}"
            );
            assert_eq!(
                read(&[(PARENTS, Some(bad))]).unwrap_err().variable,
                PARENTS,
                "{bad}"
            );
        }
        assert!(read(&[(URL, Some("http://127.0.0.1:7311"))]).is_ok());
        // One origin for both would give the app the input area's document.
        let same = read(&[(PARENTS, Some("https://input.example.com"))]).unwrap_err();
        assert!(same.problem.contains("itself"), "{same}");
    }
}
