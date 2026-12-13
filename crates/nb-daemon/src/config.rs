//! Settings, all from environment variables.
//!
//! | Variable | Default | Meaning |
//! | --- | --- | --- |
//! | `BUDEUL_BROWSER_DESKTOP` | off | Launch on the native desktop with private Unix sockets |
//! | `BUDEUL_BROWSER_DESKTOP_NATIVE` | off | On desktop, connect to the app's Chromium tabs over native.sock instead of launching a browser process |
//! | `BUDEUL_BROWSER_DESKTOP_MCP_PORT`, `BUDEUL_BROWSER_DESKTOP_MCP_TOKEN_FILE` | none | Supplied together by the desktop launcher for a session's loopback MCP endpoint |
//! | `BUDEUL_BROWSER_LISTEN` | `0.0.0.0:7310` | The TCP listener; every call but `/healthz` needs a token |
//! | `BUDEUL_BROWSER_AGENT_TOKEN`, `..._FILE` | none | Bearer token of the agent scope (the five tools) |
//! | `BUDEUL_BROWSER_CONTROL_TOKEN`, `..._FILE` | none | Bearer token of the control scope (everything) |
//! | `BUDEUL_BROWSER_RUN_DIR` | `/run/budeul-browser` | `agent.sock`, `control.sock`, the display's `vnc.sock` and its cookie `xauthority`; must belong to the daemon's user, which makes it 0755 |
//! | `BUDEUL_BROWSER_DATA_DIR` | `/data` | The volume: `profile/`, `downloads/`, `journal/` and `trace/`, each made 0700 |
//! | `BUDEUL_BROWSER_SCREEN` | `1280x800` | Display and window size |
//! | `BUDEUL_BROWSER_LANG` | `ko` | Chromium's interface language, which also sets `navigator.languages` |
//! | `TZ` | `Asia/Seoul` | The browser's time zone |
//! | `BUDEUL_BROWSER_CHROMIUM` | `/usr/lib/chromium/chromium` | The Chromium binary |
//! | `BUDEUL_BROWSER_ALLOW_LOOPBACK` | off | `1` lets `goto` and `tab new` open this container's own loopback (127.0.0.0/8, `::1`, `localhost`, `*.localhost`); private addresses are never opened |
//! | `BUDEUL_BROWSER_TAB_LIMIT` | `8` | The most tabs the agent may have open, 1 to 64 |
//! | `BUDEUL_BROWSER_STEP_TIMEOUT` | `10` | Seconds one `act` step may take, 1 to 120 |
//! | `BUDEUL_BROWSER_BATCH_TIMEOUT` | `30` | Seconds one `act` call may take, 1 to 120 |
//! | `BUDEUL_BROWSER_HELP_TIMEOUT` | `600` | Seconds a `request_help` waits for a person to take the browser, 1 to 86400 |
//! | `BUDEUL_BROWSER_CONTROL_IDLE` | `600` | Seconds a person who has the browser may send no input before it goes back to the agent, 1 to 86400 |
//! | `BUDEUL_BROWSER_TRACE` | `1` | `0` keeps no trace of what `act` did (records and pictures under `trace/`) |
//! | `BUDEUL_BROWSER_GUARD_PAYMENT`, `_PUBLISH`, `_DESTRUCTIVE`, `_ACCOUNT_CHANGE`, `_FILE_TRANSFER` | `ask` | What happens to a step of that category: `ask` a person, `allow`, or `deny` |
//! | `BUDEUL_BROWSER_GUARD_STRICT_ORIGINS` | none | Hosts, separated by commas, on which every step that changes something asks, whatever the category says |
//! | `BUDEUL_BROWSER_APPROVAL_TTL` | `300` | Seconds an approval token is good for, 1 to 3600 |
//! | `BUDEUL_BROWSER_DEV_CDP` | off | `1` serves `POST /v1/dev/cdp` (control scope): raw CDP, for development only |
//! | `BUDEUL_BROWSER_LOG` | `info` | Log filter, such as `info,nb_cdp=debug` |
//!
//! A token is at least 32 characters; give it directly or as a file (a Kubernetes Secret),
//! not both. Without a token the TCP listener answers only `/healthz`.
//!
//! The guard's settings are read and checked by `nb-guard` ([`GuardConfig`]); a value it
//! refuses stops the daemon like any other.

use std::fmt;
use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroU16;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nb_api::info::Screen;
use nb_guard::GuardConfig;

const DEFAULT_LISTEN: &str = "0.0.0.0:7310";
const DEFAULT_RUN_DIR: &str = "/run/budeul-browser";
const DEFAULT_DATA_DIR: &str = "/data";
const DEFAULT_SCREEN: Screen = Screen {
    width: 1280,
    height: 800,
};
const DEFAULT_LANGUAGE: &str = "ko";
const DEFAULT_TIME_ZONE: &str = "Asia/Seoul";
const DEFAULT_CHROMIUM: &str = "/usr/lib/chromium/chromium";
const MIN_TOKEN_LEN: usize = 32;
const MCP_PORT: &str = "BUDEUL_BROWSER_DESKTOP_MCP_PORT";
const MCP_FILE: &str = "BUDEUL_BROWSER_DESKTOP_MCP_TOKEN_FILE";
const NATIVE: &str = "BUDEUL_BROWSER_DESKTOP_NATIVE";
/// Replaced by `BUDEUL_BROWSER_ALLOW_LOOPBACK`.
const REMOVED_ALLOW_PRIVATE: &str = "BUDEUL_BROWSER_ALLOW_PRIVATE";
const DEFAULT_TAB_LIMIT: u64 = 8;
const MAX_TAB_LIMIT: u64 = 64;
const DEFAULT_STEP_TIMEOUT_S: u64 = 10;
const DEFAULT_BATCH_TIMEOUT_S: u64 = 30;
/// The longest a step or a call may be allowed to take.
const MAX_TIMEOUT_S: u64 = 120;
const DEFAULT_HELP_TIMEOUT_S: u64 = 600;
const DEFAULT_CONTROL_IDLE_S: u64 = 600;
/// The longest a person may be waited for, or may sit idle with the browser: a day.
const MAX_WAIT_FOR_PERSON_S: u64 = 86_400;

#[derive(Debug)]
pub struct Config {
    pub mode: Mode,
    pub run_dir: PathBuf,
    pub data_dir: PathBuf,
    pub tokens: Arc<Tokens>,
    pub screen: Screen,
    pub language: String,
    pub time_zone: String,
    pub engine: Engine,
    pub dev_cdp: bool,
    pub allow_loopback: bool,
    pub tab_limit: usize,
    pub step_timeout: Duration,
    pub batch_timeout: Duration,
    /// How long a `request_help` waits for a person to take the browser.
    pub help_timeout: Duration,
    /// How long a person who has the browser may send no input before it goes back.
    pub control_idle: Duration,
    /// Whether what `act` does is traced.
    pub trace: bool,
    pub guard: GuardConfig,
}

/// Exactly one process owns the Chromium tabs for a profile.
#[derive(Debug, PartialEq, Eq)]
pub enum Engine {
    Chromium(PathBuf),
    Native,
}

impl Engine {
    fn read(get: &impl Fn(&str) -> Option<String>, mode: Mode) -> Result<Self, ConfigError> {
        if switch(get, NATIVE, false)? {
            if !matches!(mode, Mode::Desktop(_)) {
                return Err(ConfigError::new(NATIVE, "requires desktop mode"));
            }
            return Ok(Self::Native);
        }
        let path = get("BUDEUL_BROWSER_CHROMIUM").unwrap_or_else(|| DEFAULT_CHROMIUM.to_owned());
        Ok(Self::Chromium(path.into()))
    }
}

/// Server sessions have a TCP listener and their own X display. Desktop
/// sessions may opt into a loopback-only MCP port with either rendering engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Container(SocketAddr),
    Desktop(Option<NonZeroU16>),
}

impl Mode {
    fn read(get: &impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let port = get(MCP_PORT);
        if switch(get, "BUDEUL_BROWSER_DESKTOP", false)? {
            let port = port
                .map(|port| {
                    port.parse()
                        .map_err(|_| ConfigError::new(MCP_PORT, "expected a port from 1 to 65535"))
                })
                .transpose()?;
            if port.is_some() != get(MCP_FILE).is_some() {
                return Err(ConfigError::new(
                    MCP_PORT,
                    "specify both the MCP port and the MCP token file",
                ));
            }
            return Ok(Self::Desktop(port));
        }
        if port.is_some() || get(MCP_FILE).is_some() {
            return Err(ConfigError::new(
                MCP_PORT,
                "desktop MCP settings require desktop mode",
            ));
        }
        let listen = get("BUDEUL_BROWSER_LISTEN").unwrap_or_else(|| DEFAULT_LISTEN.to_owned());
        listen.parse().map(Self::Container).map_err(|_| {
            ConfigError::new(
                "BUDEUL_BROWSER_LISTEN",
                format!("`{listen}` is not an address such as 0.0.0.0:7310"),
            )
        })
    }

    fn dir(
        self,
        name: &'static str,
        given: Option<String>,
        default: &str,
    ) -> Result<PathBuf, ConfigError> {
        match self {
            Self::Desktop(_) => given
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .ok_or_else(|| ConfigError::new(name, "desktop mode requires an absolute path")),
            Self::Container(_) => Ok(given.map_or_else(|| PathBuf::from(default), PathBuf::from)),
        }
    }

    pub fn address(self) -> Option<SocketAddr> {
        match self {
            Self::Container(addr) => Some(addr),
            Self::Desktop(port) => port.map(|p| SocketAddr::from((Ipv4Addr::LOCALHOST, p.get()))),
        }
    }
}

/// The bearer tokens of the TCP listener.
#[derive(Debug, Default)]
pub struct Tokens {
    pub agent: Option<Secret>,
    pub control: Option<Secret>,
}

/// A token. Its `Debug` form does not show it.
pub struct Secret(Box<[u8]>);

impl Secret {
    pub fn new(token: &str) -> Self {
        Self(token.as_bytes().into())
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{variable}: {problem}")]
pub struct ConfigError {
    variable: &'static str,
    problem: String,
}

impl ConfigError {
    fn new(variable: &'static str, problem: impl Into<String>) -> Self {
        Self {
            variable,
            problem: problem.into(),
        }
    }
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Reads the settings through `lookup`, which returns a variable's value if it is set.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let get = |name: &str| lookup(name).filter(|value| !value.trim().is_empty());
        let or = |name: &str, default: &str| get(name).unwrap_or_else(|| default.to_owned());

        let mode = Mode::read(&get)?;
        let dir = |name, default| mode.dir(name, get(name), default);
        let screen = match get("BUDEUL_BROWSER_SCREEN") {
            Some(screen) => screen
                .parse()
                .map_err(|problem| ConfigError::new("BUDEUL_BROWSER_SCREEN", problem))?,
            None => DEFAULT_SCREEN,
        };
        let language = or("BUDEUL_BROWSER_LANG", DEFAULT_LANGUAGE);
        if !is_language_tag(&language) {
            return Err(ConfigError::new(
                "BUDEUL_BROWSER_LANG",
                format!("`{language}` is not a language tag such as ko or en-US"),
            ));
        }
        let time_zone = or("TZ", DEFAULT_TIME_ZONE);
        if !time_zone
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'+' | b'-'))
        {
            return Err(ConfigError::new(
                "TZ",
                format!("`{time_zone}` is not a time zone name such as Asia/Seoul"),
            ));
        }
        let dev_cdp = switch(&get, "BUDEUL_BROWSER_DEV_CDP", false)?;
        let allow_loopback = switch(&get, "BUDEUL_BROWSER_ALLOW_LOOPBACK", false)?;
        // The setting this one replaced also opened private ranges, through which a container
        // reaches the machine it runs on. A deployment that still turns it on must not start
        // believing it has what it asked for.
        if get(REMOVED_ALLOW_PRIVATE).is_some_and(|value| !matches!(value.trim(), "0" | "false")) {
            return Err(ConfigError::new(
                REMOVED_ALLOW_PRIVATE,
                "is no longer read: BUDEUL_BROWSER_ALLOW_LOOPBACK=1 opens this container's own \
                 loopback, and no setting opens private addresses",
            ));
        }
        let tab_limit = number(
            &get,
            "BUDEUL_BROWSER_TAB_LIMIT",
            DEFAULT_TAB_LIMIT,
            MAX_TAB_LIMIT,
        )?;
        let step_timeout = number(
            &get,
            "BUDEUL_BROWSER_STEP_TIMEOUT",
            DEFAULT_STEP_TIMEOUT_S,
            MAX_TIMEOUT_S,
        )?;
        let batch_timeout = number(
            &get,
            "BUDEUL_BROWSER_BATCH_TIMEOUT",
            DEFAULT_BATCH_TIMEOUT_S,
            MAX_TIMEOUT_S,
        )?;
        let help_timeout = number(
            &get,
            "BUDEUL_BROWSER_HELP_TIMEOUT",
            DEFAULT_HELP_TIMEOUT_S,
            MAX_WAIT_FOR_PERSON_S,
        )?;
        let control_idle = number(
            &get,
            "BUDEUL_BROWSER_CONTROL_IDLE",
            DEFAULT_CONTROL_IDLE_S,
            MAX_WAIT_FOR_PERSON_S,
        )?;
        let trace = switch(&get, "BUDEUL_BROWSER_TRACE", true)?;
        let guard = GuardConfig::from_vars(&get)
            .map_err(|refused| ConfigError::new(refused.variable, refused.problem))?;
        let tokens = match mode {
            Mode::Container(_) => tokens(&get)?,
            // Server credentials never authorize a desktop session.
            Mode::Desktop(_) => Arc::new(Tokens {
                agent: get(MCP_FILE)
                    .map(|path| desktop_token(Path::new(&path)))
                    .transpose()?,
                control: None,
            }),
        };
        Ok(Self {
            mode,
            engine: Engine::read(&get, mode)?,
            run_dir: dir("BUDEUL_BROWSER_RUN_DIR", DEFAULT_RUN_DIR)?,
            data_dir: dir("BUDEUL_BROWSER_DATA_DIR", DEFAULT_DATA_DIR)?,
            tokens,
            screen,
            language,
            time_zone,
            dev_cdp,
            allow_loopback,
            tab_limit: usize::try_from(tab_limit).unwrap_or(usize::MAX),
            step_timeout: Duration::from_secs(step_timeout),
            batch_timeout: Duration::from_secs(batch_timeout),
            help_timeout: Duration::from_secs(help_timeout),
            control_idle: Duration::from_secs(control_idle),
            trace,
            guard,
        })
    }

    pub fn desktop(&self) -> bool {
        matches!(self.mode, Mode::Desktop(_))
    }

    pub fn native(&self) -> bool {
        matches!(self.engine, Engine::Native)
    }

    pub fn native_socket(&self) -> PathBuf {
        self.run_dir.join("native.sock")
    }

    pub fn agent_socket(&self) -> PathBuf {
        self.run_dir.join("agent.sock")
    }

    pub fn control_socket(&self) -> PathBuf {
        self.run_dir.join("control.sock")
    }

    /// The display's RFB socket, for the live view.
    pub fn vnc_socket(&self) -> PathBuf {
        self.run_dir.join("vnc.sock")
    }

    /// The X display's cookie, written at each start; see `display.rs`.
    pub fn x_authority(&self) -> PathBuf {
        self.run_dir.join("xauthority")
    }

    pub fn profile_dir(&self) -> PathBuf {
        self.data_dir.join("profile")
    }

    pub fn downloads_dir(&self) -> PathBuf {
        self.data_dir.join("downloads")
    }

    /// The call journal: what each `call_id` did, for a day.
    pub fn journal_dir(&self) -> PathBuf {
        self.data_dir.join("journal")
    }

    /// The trace: what each `act` did and two pictures of it, for a week.
    pub fn trace_dir(&self) -> PathBuf {
        self.data_dir.join("trace")
    }
}

/// A setting that is on or off; `default` when it is not set.
fn switch(
    get: &impl Fn(&str) -> Option<String>,
    variable: &'static str,
    default: bool,
) -> Result<bool, ConfigError> {
    match get(variable).as_deref() {
        None => Ok(default),
        Some("0" | "false") => Ok(false),
        Some("1" | "true") => Ok(true),
        Some(other) => Err(ConfigError::new(
            variable,
            format!("`{other}` is not 1 or 0"),
        )),
    }
}

/// A setting that is a number from 1 to `most`; `default` when it is not set.
fn number(
    get: &impl Fn(&str) -> Option<String>,
    variable: &'static str,
    default: u64,
    most: u64,
) -> Result<u64, ConfigError> {
    match get(variable) {
        None => Ok(default),
        Some(value) => match value.trim().parse::<u64>() {
            Ok(number) if (1..=most).contains(&number) => Ok(number),
            _ => Err(ConfigError::new(
                variable,
                format!("`{value}` is not a number from 1 to {most}"),
            )),
        },
    }
}

/// Validate the opened file, without leaking its path or contents into logs.
/// Reject symlinks and avoid blocking on named pipes even before checking the type.
fn desktop_token(path: &Path) -> Result<Secret, ConfigError> {
    const MAX_BYTES: u64 = 4096;
    let invalid = || {
        ConfigError::new(
            MCP_FILE,
            "use a private regular file owned by the current user",
        )
    };
    if !path.is_absolute() {
        return Err(ConfigError::new(MCP_FILE, "an absolute path is required"));
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| invalid())?;
    let meta = file.metadata().map_err(|_| invalid())?;
    if !meta.is_file()
        || meta.uid() != nix::unistd::Uid::effective().as_raw()
        || meta.mode() & 0o077 != 0
    {
        return Err(invalid());
    }
    let mut raw = String::new();
    file.take(MAX_BYTES + 1)
        .read_to_string(&mut raw)
        .map_err(|_| invalid())?;
    let token = raw.trim_end_matches(['\r', '\n']);
    if raw.len() as u64 > MAX_BYTES
        || token.len() < MIN_TOKEN_LEN
        || !token.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(ConfigError::new(
            MCP_FILE,
            "use a token of at least 32 visible ASCII characters without spaces in a file of at most 4096 bytes",
        ));
    }
    Ok(Secret::new(token))
}

/// The two tokens of the server TCP listener, which must differ.
fn tokens(get: &impl Fn(&str) -> Option<String>) -> Result<Arc<Tokens>, ConfigError> {
    let tokens = Tokens {
        agent: token(
            get,
            "BUDEUL_BROWSER_AGENT_TOKEN",
            "BUDEUL_BROWSER_AGENT_TOKEN_FILE",
        )?,
        control: token(
            get,
            "BUDEUL_BROWSER_CONTROL_TOKEN",
            "BUDEUL_BROWSER_CONTROL_TOKEN_FILE",
        )?,
    };
    if let (Some(agent), Some(control)) = (&tokens.agent, &tokens.control)
        && agent.bytes() == control.bytes()
    {
        return Err(ConfigError::new(
            "BUDEUL_BROWSER_AGENT_TOKEN",
            "must differ from the control token",
        ));
    }
    Ok(Arc::new(tokens))
}

/// A token from `variable` or from the file `file_variable` names.
fn token(
    get: &impl Fn(&str) -> Option<String>,
    variable: &'static str,
    file_variable: &'static str,
) -> Result<Option<Secret>, ConfigError> {
    let token = match (get(variable), get(file_variable)) {
        (None, None) => return Ok(None),
        (Some(_), Some(_)) => {
            return Err(ConfigError::new(
                variable,
                format!("set it or {file_variable}, not both"),
            ));
        }
        (Some(token), None) => token,
        (None, Some(path)) => std::fs::read_to_string(Path::new(&path)).map_err(|error| {
            ConfigError::new(file_variable, format!("cannot read {path}: {error}"))
        })?,
    };
    let token = token.trim();
    if token.len() < MIN_TOKEN_LEN || token.chars().any(char::is_whitespace) {
        return Err(ConfigError::new(
            variable,
            format!("a token is at least {MIN_TOKEN_LEN} characters with no spaces"),
        ));
    }
    Ok(Some(Secret::new(token)))
}

/// `ko`, `en-US`, `zh-Hant-TW`: a primary language of two or three letters and optional parts.
fn is_language_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let primary = parts.next().unwrap_or_default();
    (2..=3).contains(&primary.len())
        && primary.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.all(|part| {
            (2..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use nb_api::control::GuardCategory;

    use super::*;
    use crate::journal::tests::Scratch;

    const AGENT: &str = "agent-token-0123456789abcdef0123456789";
    const CONTROL: &str = "control-token-0123456789abcdef01234567";

    fn config(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Config::from_lookup(|name| vars.get(name).cloned())
    }

    fn problem(vars: &[(&str, &str)]) -> String {
        config(vars).unwrap_err().to_string()
    }

    #[test]
    fn desktop_sessions_need_explicit_paths_and_default_to_private_sockets() {
        for bad in ["", "relative"] {
            assert!(
                problem(&[
                    ("BUDEUL_BROWSER_DESKTOP", "1"),
                    ("BUDEUL_BROWSER_RUN_DIR", bad)
                ])
                .contains("absolute path")
            );
        }
        let settings = config(&[
            ("BUDEUL_BROWSER_DESKTOP", "1"),
            ("BUDEUL_BROWSER_RUN_DIR", "/tmp/native"),
            ("BUDEUL_BROWSER_DATA_DIR", "/tmp/native-profile"),
            ("BUDEUL_BROWSER_LISTEN", "cannot-enable-tcp"),
            ("BUDEUL_BROWSER_AGENT_TOKEN", AGENT),
            ("BUDEUL_BROWSER_CONTROL_TOKEN", CONTROL),
        ])
        .unwrap();
        assert_eq!(settings.mode, Mode::Desktop(None));
        assert!(!settings.native());
        assert_eq!(settings.mode.address(), None);
        assert!(settings.tokens.agent.is_none() && settings.tokens.control.is_none());
        assert_eq!(
            settings.profile_dir(),
            Path::new("/tmp/native-profile/profile")
        );
    }

    #[test]
    fn only_a_desktop_session_can_attach_to_the_app() {
        assert!(!config(&[]).unwrap().native());
        assert!(problem(&[(NATIVE, "1")]).contains("requires desktop mode"));
        assert!(problem(&[(NATIVE, "maybe")]).starts_with(NATIVE));
        let settings = config(&[
            ("BUDEUL_BROWSER_DESKTOP", "1"),
            ("BUDEUL_BROWSER_RUN_DIR", "/tmp/native"),
            ("BUDEUL_BROWSER_DATA_DIR", "/tmp/native-profile"),
            (NATIVE, "1"),
        ])
        .unwrap();
        assert!(settings.native() && settings.desktop());
        assert_eq!(
            settings.native_socket(),
            Path::new("/tmp/native/native.sock")
        );
        assert_eq!(settings.mode.address(), None);
    }

    #[test]
    fn desktop_mcp_cannot_bind_a_server_address_or_use_server_credentials() {
        let scratch = Scratch::new();
        let key = scratch.0.join("mcp-token");
        fs::write(&key, format!("{AGENT}\n")).unwrap();
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
        let settings = [
            ("BUDEUL_BROWSER_DESKTOP", "1"),
            ("BUDEUL_BROWSER_RUN_DIR", "/tmp/native"),
            ("BUDEUL_BROWSER_DATA_DIR", "/tmp/native-profile"),
            ("BUDEUL_BROWSER_LISTEN", "0.0.0.0:1234"),
            ("BUDEUL_BROWSER_CONTROL_TOKEN", CONTROL),
            ("BUDEUL_BROWSER_AGENT_TOKEN_FILE", "/not/a/token"),
            (MCP_PORT, "7310"),
            (MCP_FILE, key.to_str().unwrap()),
        ];
        let shared = config(&settings).unwrap();
        assert!(shared.desktop());
        let mut native = settings.to_vec();
        native.push((NATIVE, "1"));
        let native = config(&native).unwrap();
        assert!(native.native());
        assert_eq!(native.mode.address(), shared.mode.address());
        assert_eq!(
            shared.mode.address(),
            Some("127.0.0.1:7310".parse().unwrap())
        );
        assert_eq!(
            shared.tokens.agent.as_ref().unwrap().bytes(),
            AGENT.as_bytes()
        );
        assert!(shared.tokens.control.is_none());
        assert!(!format!("{shared:?}").contains(AGENT));
        assert!(problem(&settings[1..]).contains("require desktop mode"));
        assert!(problem(&settings[..7]).contains("specify both"));
        for port in ["", "0", "65536", "0.0.0.0:7310", "localhost:1"] {
            let mut invalid = settings;
            invalid[6] = (MCP_PORT, port);
            assert!(problem(&invalid).starts_with(MCP_PORT));
        }
    }

    #[test]
    fn desktop_mcp_requires_a_private_regular_file_and_redacts_errors() {
        let scratch = Scratch::new();
        let path = scratch.0.join("private-key");
        let link = scratch.0.join("symlink");
        let reject = |path: &Path| {
            let error = desktop_token(path).unwrap_err().to_string();
            assert!(error.starts_with(MCP_FILE));
            assert!(!error.contains(path.to_str().unwrap()) && !error.contains(AGENT));
        };
        reject(Path::new("relative-key"));
        reject(&scratch.0);
        reject(&path);
        fs::write(&path, AGENT).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        reject(&path);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&path, &link).unwrap();
        reject(&link);
        for invalid in [
            "short".to_owned(),
            format!("{AGENT} bad"),
            format!("{AGENT}\n{AGENT}"),
            "a".repeat(4097),
        ] {
            fs::write(&path, invalid).unwrap();
            reject(&path);
        }
    }

    #[test]
    fn defaults_fit_the_image() {
        let config = config(&[]).unwrap();
        assert_eq!(
            config.mode,
            Mode::Container("0.0.0.0:7310".parse().unwrap())
        );
        assert_eq!(
            config.agent_socket(),
            Path::new("/run/budeul-browser/agent.sock")
        );
        assert_eq!(
            config.control_socket(),
            Path::new("/run/budeul-browser/control.sock")
        );
        assert_eq!(config.profile_dir(), Path::new("/data/profile"));
        assert_eq!(config.screen, DEFAULT_SCREEN);
        assert_eq!(config.language, "ko");
        assert_eq!(config.time_zone, "Asia/Seoul");
        assert_eq!(
            config.engine,
            Engine::Chromium("/usr/lib/chromium/chromium".into())
        );
        assert!(!config.dev_cdp);
        assert!(!config.allow_loopback);
        assert_eq!(config.tab_limit, 8);
        assert_eq!(config.step_timeout, Duration::from_secs(10));
        assert_eq!(config.batch_timeout, Duration::from_secs(30));
        assert_eq!(config.journal_dir(), Path::new("/data/journal"));
        assert_eq!(config.trace_dir(), Path::new("/data/trace"));
        assert!(config.tokens.agent.is_none() && config.tokens.control.is_none());
        assert_eq!(config.help_timeout, Duration::from_secs(600));
        assert_eq!(config.control_idle, Duration::from_secs(600));
        assert!(config.trace);
        assert_eq!(config.guard, GuardConfig::default());
        assert_eq!(config.guard.approval_ttl(), Duration::from_secs(300));
    }

    #[test]
    fn reads_the_settings_for_people() {
        let config = config(&[
            ("BUDEUL_BROWSER_HELP_TIMEOUT", "1"),
            ("BUDEUL_BROWSER_CONTROL_IDLE", "86400"),
            ("BUDEUL_BROWSER_TRACE", "0"),
            ("BUDEUL_BROWSER_GUARD_PAYMENT", "deny"),
            ("BUDEUL_BROWSER_GUARD_FILE_TRANSFER", "allow"),
            ("BUDEUL_BROWSER_GUARD_STRICT_ORIGINS", "pay.example.com"),
            ("BUDEUL_BROWSER_APPROVAL_TTL", "1"),
        ])
        .unwrap();
        assert_eq!(config.help_timeout, Duration::from_secs(1));
        assert_eq!(config.control_idle, Duration::from_hours(24));
        assert!(!config.trace);
        let policy = |category| config.guard.policy(category);
        assert_eq!(policy(GuardCategory::Payment), nb_guard::Policy::Deny);
        assert_eq!(policy(GuardCategory::FileTransfer), nb_guard::Policy::Allow);
        assert_eq!(policy(GuardCategory::Publish), nb_guard::Policy::Ask);
        assert_eq!(config.guard.approval_ttl(), Duration::from_secs(1));
        assert!(
            config
                .guard
                .strict_hosts()
                .any(|host| host == "pay.example.com")
        );
        // What the guard refuses is refused here, by the variable's name.
        for (variable, value) in [
            ("BUDEUL_BROWSER_HELP_TIMEOUT", "0"),
            ("BUDEUL_BROWSER_CONTROL_IDLE", "86401"),
            ("BUDEUL_BROWSER_TRACE", "off"),
            ("BUDEUL_BROWSER_GUARD_PUBLISH", "maybe"),
            ("BUDEUL_BROWSER_APPROVAL_TTL", "3601"),
        ] {
            let said = problem(&[(variable, value)]);
            assert!(said.starts_with(&format!("{variable}:")), "{said}");
        }
    }

    #[test]
    fn reads_every_setting() {
        let config = config(&[
            ("BUDEUL_BROWSER_LISTEN", "127.0.0.1:9000"),
            ("BUDEUL_BROWSER_RUN_DIR", "/tmp/run"),
            ("BUDEUL_BROWSER_DATA_DIR", "/tmp/data"),
            ("BUDEUL_BROWSER_SCREEN", "1920x1080"),
            ("BUDEUL_BROWSER_LANG", "en-US"),
            ("TZ", "Etc/GMT+9"),
            ("BUDEUL_BROWSER_CHROMIUM", "/opt/chromium/chrome"),
            ("BUDEUL_BROWSER_DEV_CDP", "1"),
            ("BUDEUL_BROWSER_ALLOW_LOOPBACK", "1"),
            ("BUDEUL_BROWSER_TAB_LIMIT", "3"),
            ("BUDEUL_BROWSER_STEP_TIMEOUT", "5"),
            ("BUDEUL_BROWSER_BATCH_TIMEOUT", "120"),
            ("BUDEUL_BROWSER_AGENT_TOKEN", AGENT),
            ("BUDEUL_BROWSER_CONTROL_TOKEN", CONTROL),
        ])
        .unwrap();
        assert!(matches!(config.mode, Mode::Container(addr) if addr.port() == 9000));
        assert_eq!(config.vnc_socket(), Path::new("/tmp/run/vnc.sock"));
        assert_eq!(config.downloads_dir(), Path::new("/tmp/data/downloads"));
        assert_eq!(config.screen.to_string(), "1920x1080");
        assert_eq!(config.language, "en-US");
        assert_eq!(config.time_zone, "Etc/GMT+9");
        assert!(config.dev_cdp);
        assert!(config.allow_loopback);
        assert_eq!(config.tab_limit, 3);
        assert_eq!(config.step_timeout, Duration::from_secs(5));
        assert_eq!(config.batch_timeout, Duration::from_secs(120));
        assert_eq!(
            config.tokens.agent.as_ref().unwrap().bytes(),
            AGENT.as_bytes()
        );
        assert_eq!(
            config.tokens.control.as_ref().unwrap().bytes(),
            CONTROL.as_bytes()
        );
    }

    #[test]
    fn refuses_bad_values_and_names_the_variable() {
        assert!(
            problem(&[("BUDEUL_BROWSER_LISTEN", "7310")]).starts_with("BUDEUL_BROWSER_LISTEN:")
        );
        assert!(
            problem(&[("BUDEUL_BROWSER_SCREEN", "1280")]).starts_with("BUDEUL_BROWSER_SCREEN:")
        );
        assert!(
            problem(&[("BUDEUL_BROWSER_LANG", "korean language")])
                .starts_with("BUDEUL_BROWSER_LANG:")
        );
        assert!(problem(&[("TZ", "Asia/Seoul; rm")]).starts_with("TZ:"));
        assert!(
            problem(&[("BUDEUL_BROWSER_DEV_CDP", "yes")]).starts_with("BUDEUL_BROWSER_DEV_CDP:")
        );
        assert!(
            problem(&[("BUDEUL_BROWSER_ALLOW_LOOPBACK", "yes")])
                .starts_with("BUDEUL_BROWSER_ALLOW_LOOPBACK:")
        );
        // The setting that also opened private addresses is gone; turning it on is an error.
        assert!(
            problem(&[("BUDEUL_BROWSER_ALLOW_PRIVATE", "1")])
                .starts_with("BUDEUL_BROWSER_ALLOW_PRIVATE: is no longer read")
        );
        assert!(config(&[("BUDEUL_BROWSER_ALLOW_PRIVATE", "0")]).is_ok());
        assert!(
            problem(&[("BUDEUL_BROWSER_TAB_LIMIT", "0")]).starts_with("BUDEUL_BROWSER_TAB_LIMIT:")
        );
        assert!(
            problem(&[("BUDEUL_BROWSER_BATCH_TIMEOUT", "121")])
                .starts_with("BUDEUL_BROWSER_BATCH_TIMEOUT:")
        );
    }

    #[test]
    fn checks_tokens() {
        assert!(problem(&[("BUDEUL_BROWSER_AGENT_TOKEN", "short")]).contains("at least 32"));
        assert!(
            problem(&[(
                "BUDEUL_BROWSER_CONTROL_TOKEN",
                "has a space in it 0123456789abcdef"
            )])
            .contains("no spaces")
        );
        assert!(
            problem(&[
                ("BUDEUL_BROWSER_AGENT_TOKEN", AGENT),
                ("BUDEUL_BROWSER_CONTROL_TOKEN", AGENT)
            ])
            .contains("must differ")
        );
        assert!(
            problem(&[
                ("BUDEUL_BROWSER_AGENT_TOKEN", AGENT),
                ("BUDEUL_BROWSER_AGENT_TOKEN_FILE", "/x")
            ])
            .contains("not both")
        );
        assert!(
            problem(&[("BUDEUL_BROWSER_CONTROL_TOKEN_FILE", "/nonexistent/token")])
                .starts_with("BUDEUL_BROWSER_CONTROL_TOKEN_FILE: cannot read")
        );
    }

    #[test]
    fn reads_a_token_file_without_its_line_break() {
        let path = std::env::temp_dir().join(format!("nb-token-{}", std::process::id()));
        std::fs::write(&path, format!("{CONTROL}\n")).unwrap();
        let config = config(&[("BUDEUL_BROWSER_CONTROL_TOKEN_FILE", path.to_str().unwrap())]);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            config.unwrap().tokens.control.as_ref().unwrap().bytes(),
            CONTROL.as_bytes()
        );
    }

    #[test]
    fn empty_variables_count_as_unset() {
        let config = config(&[("BUDEUL_BROWSER_AGENT_TOKEN", ""), ("TZ", " ")]).unwrap();
        assert!(config.tokens.agent.is_none());
        assert_eq!(config.time_zone, "Asia/Seoul");
    }
}
