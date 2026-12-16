//! The guard's settings: a policy per category, hosts added to the strict list, and how long
//! an approval token lives, built from the environment variables named by the constants of
//! [`GuardConfig`] (design §8.5).

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use nb_api::control::GuardCategory;

use crate::host;
use crate::strict::{BUILT_IN, StrictHosts};

/// What happens to a step of a category.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Policy {
    /// A person approves each step.
    #[default]
    Ask,
    /// Steps go ahead without asking, except on a strict origin.
    Allow,
    /// Steps are refused (`denied_by_policy`), on a strict origin too.
    Deny,
}

impl Policy {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Policy::Ask => "ask",
            Policy::Allow => "allow",
            Policy::Deny => "deny",
        }
    }
}

impl fmt::Display for Policy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Policy {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim().to_ascii_lowercase().as_str() {
            "ask" => Ok(Policy::Ask),
            "allow" => Ok(Policy::Allow),
            "deny" => Ok(Policy::Deny),
            _ => Err(format!(
                "`{}` is not ask, allow or deny",
                text.escape_debug()
            )),
        }
    }
}

/// A setting that could not be read; it names the variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub variable: &'static str,
    pub problem: String,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.variable, self.problem)
    }
}

impl std::error::Error for ConfigError {}

/// The guard's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardConfig {
    /// In the order of [`GuardCategory::ALL`].
    policies: [Policy; 5],
    strict: StrictHosts,
    approval_ttl: Duration,
}

impl Default for GuardConfig {
    fn default() -> Self {
        GuardConfig {
            policies: [Policy::Ask; 5],
            strict: StrictHosts::default(),
            approval_ttl: Self::DEFAULT_APPROVAL_TTL,
        }
    }
}

impl GuardConfig {
    pub const PAYMENT: &'static str = "BUDEUL_BROWSER_GUARD_PAYMENT";
    pub const PUBLISH: &'static str = "BUDEUL_BROWSER_GUARD_PUBLISH";
    pub const DESTRUCTIVE: &'static str = "BUDEUL_BROWSER_GUARD_DESTRUCTIVE";
    pub const ACCOUNT_CHANGE: &'static str = "BUDEUL_BROWSER_GUARD_ACCOUNT_CHANGE";
    pub const FILE_TRANSFER: &'static str = "BUDEUL_BROWSER_GUARD_FILE_TRANSFER";
    pub const STRICT_ORIGINS: &'static str = "BUDEUL_BROWSER_GUARD_STRICT_ORIGINS";
    pub const APPROVAL_TTL: &'static str = "BUDEUL_BROWSER_APPROVAL_TTL";
    /// Every variable this reads.
    pub const VARIABLES: [&'static str; 7] = [
        Self::PAYMENT,
        Self::PUBLISH,
        Self::DESTRUCTIVE,
        Self::ACCOUNT_CHANGE,
        Self::FILE_TRANSFER,
        Self::STRICT_ORIGINS,
        Self::APPROVAL_TTL,
    ];
    pub const DEFAULT_APPROVAL_TTL: Duration = Duration::from_secs(300);
    /// The longest an approval token may live: it opens one step, soon after a person said yes.
    pub const MAX_APPROVAL_TTL: Duration = Duration::from_secs(3_600);
    /// The most hosts `BUDEUL_BROWSER_GUARD_STRICT_ORIGINS` may add.
    pub const MAX_STRICT_HOSTS: usize = 256;

    /// The variable that sets the policy of a category.
    #[must_use]
    pub fn variable(category: GuardCategory) -> &'static str {
        match category {
            GuardCategory::Payment => Self::PAYMENT,
            GuardCategory::Publish => Self::PUBLISH,
            GuardCategory::Destructive => Self::DESTRUCTIVE,
            GuardCategory::AccountChange => Self::ACCOUNT_CHANGE,
            GuardCategory::FileTransfer => Self::FILE_TRANSFER,
        }
    }

    /// From the process environment. A variable that is unset or empty takes its default.
    pub fn from_env() -> Result<Self, ConfigError> {
        let mut values = Vec::with_capacity(Self::VARIABLES.len());
        for variable in Self::VARIABLES {
            match std::env::var(variable) {
                Ok(value) => values.push((variable, value)),
                Err(std::env::VarError::NotPresent) => {}
                Err(std::env::VarError::NotUnicode(_)) => {
                    return Err(ConfigError {
                        variable,
                        problem: "the value is not UTF-8".to_owned(),
                    });
                }
            }
        }
        Self::from_vars(|name| {
            values
                .iter()
                .find(|(variable, _)| *variable == name)
                .map(|(_, value)| value.clone())
        })
    }

    /// From any source of settings: `get` gives the value of a variable, `None` when unset.
    pub fn from_vars(mut get: impl FnMut(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let mut config = GuardConfig::default();
        let mut value = |variable: &'static str| get(variable).filter(|v| !v.trim().is_empty());
        for category in GuardCategory::ALL {
            let variable = Self::variable(category);
            if let Some(text) = value(variable) {
                let policy = text
                    .parse()
                    .map_err(|problem| ConfigError { variable, problem })?;
                config.set_policy(category, policy);
            }
        }
        if let Some(text) = value(Self::STRICT_ORIGINS) {
            config.strict = StrictHosts::with_extra(strict_hosts(&text)?);
        }
        if let Some(text) = value(Self::APPROVAL_TTL) {
            config.approval_ttl = approval_ttl(&text)?;
        }
        Ok(config)
    }

    #[must_use]
    pub fn policy(&self, category: GuardCategory) -> Policy {
        self.policies[index(category)]
    }

    pub fn set_policy(&mut self, category: GuardCategory, policy: Policy) {
        self.policies[index(category)] = policy;
    }

    #[must_use]
    pub fn with_policy(mut self, category: GuardCategory, policy: Policy) -> Self {
        self.set_policy(category, policy);
        self
    }

    /// Adds hosts to the strict list, as the setting does (`localhost`, `pay.example.com`).
    pub fn with_strict_hosts(mut self, hosts: &str) -> Result<Self, ConfigError> {
        let mut extra = self.strict.extra().to_vec();
        extra.extend(strict_hosts(hosts)?);
        self.strict = StrictHosts::with_extra(extra);
        Ok(self)
    }

    #[must_use]
    pub fn with_approval_ttl(mut self, ttl: Duration) -> Self {
        self.approval_ttl = ttl.clamp(Duration::from_secs(1), Self::MAX_APPROVAL_TTL);
        self
    }

    #[must_use]
    pub fn approval_ttl(&self) -> Duration {
        self.approval_ttl
    }

    /// Every host of the strict list in use: the built-in ones, then those the setting added.
    pub fn strict_hosts(&self) -> impl Iterator<Item = &str> {
        BUILT_IN
            .iter()
            .map(|listed| listed.host)
            .chain(self.strict.extra().iter().map(String::as_str))
    }

    /// Is `host`, as an address has it, on the strict list in use?
    #[must_use]
    pub fn is_strict_host(&self, host: &str) -> bool {
        self.strict.covering(&format!("https://{host}")).is_some()
    }

    pub(crate) fn strict(&self) -> &StrictHosts {
        &self.strict
    }
}

fn index(category: GuardCategory) -> usize {
    match category {
        GuardCategory::Payment => 0,
        GuardCategory::Publish => 1,
        GuardCategory::Destructive => 2,
        GuardCategory::AccountChange => 3,
        GuardCategory::FileTransfer => 4,
    }
}

/// Hosts separated by commas. Each may come with a scheme, a port or a leading `*.`; only the
/// host is kept, and it covers its subdomains whatever the port.
fn strict_hosts(text: &str) -> Result<Vec<String>, ConfigError> {
    let variable = GuardConfig::STRICT_ORIGINS;
    let mut hosts: Vec<String> = Vec::new();
    for item in text
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
    {
        let bare = item
            .split_once("://")
            .map_or(item, |(_, rest)| rest.strip_suffix('/').unwrap_or(rest));
        let bare = bare.strip_prefix("*.").unwrap_or(bare);
        let bare = bare.strip_prefix('.').unwrap_or(bare);
        if bare.contains(['/', '?', '#', '@', '\\', '*']) {
            return Err(ConfigError {
                variable,
                problem: format!(
                    "`{}` is not a host: give hosts only, separated by commas",
                    item.escape_debug()
                ),
            });
        }
        let host = host::of_origin(bare)
            .filter(|_| !bare.is_empty())
            .ok_or_else(|| host::normalize(bare).err())
            .map_err(|error| ConfigError {
                variable,
                problem: match error {
                    Some(error) => error.to_string(),
                    None => format!("`{}` is not a host", item.escape_debug()),
                },
            })?;
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    if hosts.len() > GuardConfig::MAX_STRICT_HOSTS {
        return Err(ConfigError {
            variable,
            problem: format!("at most {} hosts", GuardConfig::MAX_STRICT_HOSTS),
        });
    }
    Ok(hosts)
}

fn approval_ttl(text: &str) -> Result<Duration, ConfigError> {
    let max = GuardConfig::MAX_APPROVAL_TTL.as_secs();
    text.trim()
        .parse::<u64>()
        .ok()
        .filter(|seconds| (1..=max).contains(seconds))
        .map(Duration::from_secs)
        .ok_or_else(|| ConfigError {
            variable: GuardConfig::APPROVAL_TTL,
            problem: format!(
                "`{}` is not a number of seconds from 1 to {max}",
                text.escape_debug()
            ),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(vars: &[(&str, &str)]) -> Result<GuardConfig, ConfigError> {
        GuardConfig::from_vars(|name| {
            vars.iter()
                .find(|(variable, _)| *variable == name)
                .map(|(_, value)| (*value).to_owned())
        })
    }

    #[test]
    fn defaults_ask_everything_with_a_five_minute_token() {
        let config = config(&[]).expect("defaults");
        for category in GuardCategory::ALL {
            assert_eq!(config.policy(category), Policy::Ask);
        }
        assert_eq!(config.approval_ttl(), Duration::from_secs(300));
        assert_eq!(config.strict_hosts().count(), BUILT_IN.len());
    }

    #[test]
    fn settings_are_read_and_empty_ones_take_the_default() {
        let config = config(&[
            ("BUDEUL_BROWSER_GUARD_PAYMENT", " Deny "),
            ("BUDEUL_BROWSER_GUARD_PUBLISH", "allow"),
            ("BUDEUL_BROWSER_GUARD_DESTRUCTIVE", ""),
            ("BUDEUL_BROWSER_GUARD_FILE_TRANSFER", "ASK"),
            (
                "BUDEUL_BROWSER_GUARD_STRICT_ORIGINS",
                "localhost, https://Pay.Example.COM:8443/, *.bank.test,,결제.한국",
            ),
            ("BUDEUL_BROWSER_APPROVAL_TTL", "60"),
        ])
        .expect("settings");
        assert_eq!(config.policy(GuardCategory::Payment), Policy::Deny);
        assert_eq!(config.policy(GuardCategory::Publish), Policy::Allow);
        assert_eq!(config.policy(GuardCategory::Destructive), Policy::Ask);
        assert_eq!(config.policy(GuardCategory::FileTransfer), Policy::Ask);
        let extra: Vec<&str> = config.strict_hosts().skip(BUILT_IN.len()).collect();
        assert_eq!(
            extra,
            [
                "localhost",
                "pay.example.com",
                "bank.test",
                "xn--p89a133c.xn--3e0b707e"
            ]
        );
        assert_eq!(config.approval_ttl(), Duration::from_secs(60));
    }

    #[test]
    fn bad_values_name_their_variable() {
        for (variable, value, problem) in [
            (
                "BUDEUL_BROWSER_GUARD_PAYMENT",
                "maybe",
                "is not ask, allow or deny",
            ),
            (
                "BUDEUL_BROWSER_GUARD_ACCOUNT_CHANGE",
                "yes",
                "is not ask, allow or deny",
            ),
            (
                "BUDEUL_BROWSER_GUARD_STRICT_ORIGINS",
                "pay.example.com/checkout",
                "not a host",
            ),
            (
                "BUDEUL_BROWSER_GUARD_STRICT_ORIGINS",
                "a b.com",
                "not a valid host",
            ),
            (
                "BUDEUL_BROWSER_GUARD_STRICT_ORIGINS",
                "user@pay.example.com",
                "not a host",
            ),
            ("BUDEUL_BROWSER_APPROVAL_TTL", "0", "from 1 to 3600"),
            ("BUDEUL_BROWSER_APPROVAL_TTL", "3601", "from 1 to 3600"),
            ("BUDEUL_BROWSER_APPROVAL_TTL", "5m", "from 1 to 3600"),
        ] {
            let error = config(&[(variable, value)]).expect_err(value);
            assert_eq!(error.variable, variable);
            let text = error.to_string();
            assert!(
                text.starts_with(variable) && text.contains(problem),
                "{text}"
            );
        }
    }

    #[test]
    fn too_many_strict_hosts_are_refused() {
        let many: Vec<String> = (0..=GuardConfig::MAX_STRICT_HOSTS)
            .map(|n| format!("h{n}.example"))
            .collect();
        let error = config(&[("BUDEUL_BROWSER_GUARD_STRICT_ORIGINS", &many.join(","))])
            .expect_err("too many");
        assert!(error.problem.contains("at most"), "{error}");
    }
}
