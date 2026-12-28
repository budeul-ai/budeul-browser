//! Settings, all from environment variables.
//!
//! | Variable | Default | Meaning |
//! | --- | --- | --- |
//! | `BUDEUL_BROWSER_DESKTOP` | off | Launch on the native desktop with private Unix sockets |
//! | `BUDEUL_BROWSER_DESKTOP_NATIVE` | off | On desktop, connect to the app's Chromium tabs over native.sock instead of launching a browser process |
//! | `BUDEUL_BROWSER_DESKTOP_WORKSPACE` | `default` | The initial workspace of a native app profile, also the sole target of its initial MCP settings |
//! | `BUDEUL_BROWSER_DESKTOP_MCP_PORT`, `BUDEUL_BROWSER_DESKTOP_MCP_TOKEN_FILE` | none | Supplied together by the desktop launcher for a session's loopback MCP endpoint |
//! | `BUDEUL_BROWSER_MULTI_WORKSPACE` | off | Manage isolated workspaces on a shared server Chromium, without whole-display live access |
//! | `BUDEUL_BROWSER_PROFILE_KIND` | `regular` | `public_search` isolates the visitor profile |
//! | `BUDEUL_BROWSER_INTRANET_ORIGINS` | empty | Exact HTTPS origins for explicitly granted authenticated plugins |
//! | `BUDEUL_BROWSER_SITE_TOOLS` | none | Launcher-provided tools for the first named desktop workspace |
//! | `BUDEUL_BROWSER_LISTEN` | `0.0.0.0:7310` | The TCP listener; every call but `/healthz` needs a token |
//! | `BUDEUL_BROWSER_AGENT_TOKEN`, `..._FILE` | none | Bearer token for this workspace’s allowed tools |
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
//! | `BUDEUL_BROWSER_BATCH_TIMEOUT` | `30` | Explicit call limit, 1 to 120 seconds. Unset: 36/48s for 3/4 places with both prices and directions |
//! | `BUDEUL_BROWSER_HELP_TIMEOUT` | `600` | Seconds a `request_help` waits for a person to take the browser, 1 to 86400 |
//! | `BUDEUL_BROWSER_CONTROL_IDLE` | `600` | Seconds a person who has the browser may send no input before it goes back to the agent, 1 to 86400 |
//! | `BUDEUL_BROWSER_TRACE` | `1` | `0` keeps no trace of what `act` did (records and pictures under `trace/`) |
//! | `BUDEUL_BROWSER_GUARD_PAYMENT`, `_PUBLISH`, `_DESTRUCTIVE`, `_ACCOUNT_CHANGE`, `_FILE_TRANSFER` | `ask` | What happens to a step of that category: `ask` a person, `allow`, or `deny` |
//! | `BUDEUL_BROWSER_GUARD_STRICT_ORIGINS` | none | Hosts, separated by commas, on which every step that changes something asks, whatever the category says |
//! | `BUDEUL_BROWSER_APPROVAL_TTL` | `300` | Seconds an approval token is good for, 1 to 3600 |
//! | `BUDEUL_BROWSER_INPUT_LISTEN`, `_URL`, `_PARENTS`, `_RULES` | none | The input area of the conversation, on a multi-workspace server: its listener, the origin people see it at, the origins of the apps that hold it, and the file of sign-in rules. All four or none |
//! | `BUDEUL_BROWSER_DEV_CDP` | off | `1` serves `POST /v1/dev/cdp` (control scope): raw CDP, for development only |
//! | `BUDEUL_BROWSER_LOG` | `info` | Log filter, such as `info,nb_cdp=debug` |
//!
//! A token is at least 32 characters; give it directly or as a file (a Kubernetes Secret),
//! not both. Without a token the TCP listener answers only `/healthz`.
//!
//! The guard's settings are read and checked by `nb-guard` ([`GuardConfig`]); a value it
//! refuses stops the daemon like any other.

use std::fmt;
use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroU16;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nb_api::info::Screen;
use nb_api::workspace::WorkspaceId;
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
const WORKSPACE: &str = "BUDEUL_BROWSER_DESKTOP_WORKSPACE";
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
    pub policy: ToolPolicy,
    pub run_dir: PathBuf,
    pub data_dir: PathBuf,
    pub tokens: Arc<Tokens>,
    workspace: WorkspaceId,
    /// Named workspaces retain only the parent paths. They must never retain
    /// another workspace's credentials or build paths relative to each other.
    profile_roots: Option<ProfileRoots>,
    pub screen: Screen,
    pub language: String,
    pub time_zone: String,
    pub engine: Engine,
    pub dev_cdp: bool,
    pub allow_loopback: bool,
    intranet: nb_driver::Intranet,
    /// Shared by all workspaces backed by this profile's cookie jar.
    pub cookie_edits: Arc<tokio::sync::Mutex<()>>,
    pub tab_limit: usize,
    pub step_timeout: Duration,
    batch_limit: Option<Duration>,
    /// How long a `request_help` waits for a person to take the browser.
    pub help_timeout: Duration,
    /// How long a person who has the browser may send no input before it goes back.
    pub control_idle: Duration,
    /// Whether what `act` does is traced.
    pub trace: bool,
    pub guard: GuardConfig,
    /// The input area of the profile. A named workspace's settings do not have it.
    pub input: Option<nb_input::Settings>,
}

#[derive(Debug)]
struct ProfileRoots {
    data: PathBuf,
    run: PathBuf,
}

/// Exactly one process owns the Chromium tabs for a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    SharedServer(SocketAddr),
    Desktop(Option<NonZeroU16>),
}

impl Mode {
    fn read(get: &impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let port = get(MCP_PORT);
        let multi = switch(get, "BUDEUL_BROWSER_MULTI_WORKSPACE", false)?;
        if switch(get, "BUDEUL_BROWSER_DESKTOP", false)? {
            if multi {
                return Err(ConfigError::new(
                    "BUDEUL_BROWSER_MULTI_WORKSPACE",
                    "requires server mode",
                ));
            }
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
        listen
            .parse()
            .map(if multi {
                Self::SharedServer
            } else {
                Self::Container
            })
            .map_err(|_| {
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
            Self::Container(_) | Self::SharedServer(_) => {
                Ok(given.map_or_else(|| PathBuf::from(default), PathBuf::from))
            }
        }
    }

    pub fn address(self) -> Option<SocketAddr> {
        match self {
            Self::Container(addr) | Self::SharedServer(addr) => Some(addr),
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

#[derive(Debug)]
pub struct ToolPolicy {
    pub public_search: bool,
    pub site_tools: Option<nb_api::site::SiteTools>,
    pub intranet: nb_driver::Intranet,
    // A name cannot be taken over by a later installation, even with identical bytes.
    grants: std::collections::HashMap<nb_api::ToolName, (nb_api::site::Site, String)>,
}
impl ToolPolicy {
    fn read(
        lookup: &impl Fn(&str) -> Option<String>,
        mode: Mode,
        engine: &Engine,
        workspace: &WorkspaceId,
        dev_cdp: bool,
    ) -> Result<Self, ConfigError> {
        if matches!(mode, Mode::SharedServer(_)) && dev_cdp {
            return Err(ConfigError::new(
                "BUDEUL_BROWSER_MULTI_WORKSPACE",
                "requires server mode without raw developer CDP access",
            ));
        }
        let kind = "BUDEUL_BROWSER_PROFILE_KIND";
        let public_search = match lookup(kind).as_deref() {
            None | Some("regular") => false,
            Some("public_search") => true,
            _ => return Err(ConfigError::new(kind, "expected regular or public_search")),
        };
        let key = "BUDEUL_BROWSER_SITE_TOOLS";
        let site_tools = lookup(key)
            .map(|v| {
                v.parse::<nb_api::site::SiteTools>()
                    .map_err(|e| ConfigError::new(key, e))
            })
            .transpose()?;

        if public_search
            && (dev_cdp
                || !(matches!(mode, Mode::SharedServer(_))
                    || matches!(engine, Engine::Native) && !workspace.is_default()))
            || public_search && !workspace.is_default() && site_tools.is_none()
            || site_tools.is_some()
                && (dev_cdp || workspace.is_default() || !matches!(engine, Engine::Native))
        {
            return Err(ConfigError::new(
                kind,
                "plugin tools require a named workspace, an explicit policy and no development CDP",
            ));
        }
        Ok(Self {
            public_search,
            site_tools,
            grants: std::collections::HashMap::new(),
            intranet: nb_driver::Intranet::default(),
        })
    }
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        // A malformed explicit target must not silently select the default.
        if matches!(
            std::env::var(WORKSPACE),
            Err(std::env::VarError::NotUnicode(_))
        ) {
            return Err(ConfigError::new(WORKSPACE, "invalid workspace id"));
        }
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
        let time_zone = time_zone(or("TZ", DEFAULT_TIME_ZONE))?;
        let dev_cdp = switch(&get, "BUDEUL_BROWSER_DEV_CDP", false)?;
        let intranet_key = "BUDEUL_BROWSER_INTRANET_ORIGINS";
        let intranet = get(intranet_key)
            .map(|value| value.parse::<nb_driver::Intranet>())
            .transpose()
            .map_err(|error| ConfigError::new(intranet_key, error))?
            .unwrap_or_default();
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
        let engine = Engine::read(&get, mode)?;
        let workspace = workspace_id(&engine, lookup(WORKSPACE))?;
        let policy = ToolPolicy::read(&lookup, mode, &engine, &workspace, dev_cdp)?;
        let trace = trace && !policy.public_search;
        let input = input_area(&get, mode, allow_loopback, &guard)?;
        Ok(Self {
            mode,
            policy,
            workspace,
            profile_roots: None,
            engine,
            run_dir: dir("BUDEUL_BROWSER_RUN_DIR", DEFAULT_RUN_DIR)?,
            data_dir: dir("BUDEUL_BROWSER_DATA_DIR", DEFAULT_DATA_DIR)?,
            tokens: match mode {
                Mode::Container(_) | Mode::SharedServer(_) => tokens(&get)?,
                Mode::Desktop(_) => desktop_tokens(get(MCP_FILE).as_deref().map(Path::new))?,
            },
            screen,
            language,
            time_zone,
            dev_cdp,
            allow_loopback,
            intranet,
            cookie_edits: Arc::default(),
            tab_limit: usize::try_from(tab_limit).unwrap_or(usize::MAX),
            step_timeout: Duration::from_secs(step_timeout),
            batch_limit: get("BUDEUL_BROWSER_BATCH_TIMEOUT")
                .map(|_| Duration::from_secs(batch_timeout)),
            help_timeout: Duration::from_secs(help_timeout),
            control_idle: Duration::from_secs(control_idle),
            trace,
            guard,
            input,
        })
    }

    pub fn batch_timeout(&self) -> Duration {
        self.batch_limit
            .unwrap_or(Duration::from_secs(DEFAULT_BATCH_TIMEOUT_S))
    }

    /// Each verified destination adds a menu transition and a walking itinerary.
    /// An operator's explicit limit is always a hard cap, even at the default value.
    pub fn plugin_timeout(&self, invocation: &nb_plugin::Invocation) -> Duration {
        if self.batch_limit.is_none()
            && let nb_plugin::Invocation::Search(nb_api::site::Input::Visit(request)) = invocation
            && request.menu
            && request.walk_from.is_some()
        {
            return match request.ids.len() {
                3 => Duration::from_secs(36),
                4 => Duration::from_secs(48),
                _ => self.batch_timeout(),
            };
        }
        self.batch_timeout()
    }

    pub fn plugins(&self) -> nb_plugin::Store {
        let root = self.profile_roots().0;
        let base = if self.desktop() {
            root.parent().and_then(Path::parent).unwrap_or(root)
        } else {
            root
        };
        nb_plugin::Store::new(base.join("plugins"), self.allow_loopback)
    }
    pub fn grant_plugins(&mut self) -> Result<(), &'static str> {
        let store = self.plugins();
        let selected = if let Some(tools) = &self.policy.site_tools {
            if self.workspace.is_default() || self.dev_cdp {
                return Err(
                    "explicit plugin selection requires a named workspace without development CDP",
                );
            }
            if tools.names().len() > 64 {
                return Err("select at most 64 plugin tools");
            }
            if self.policy.public_search && tools.names().is_empty() {
                return Err("public workspaces require an explicit public tool");
            }
            store
                .resolve(tools.names())
                .map(|(name, held)| held.map(|p| (name, p)))
                .collect::<Result<Vec<_>, _>>()?
        } else {
            if self.policy.public_search {
                return if self.workspace.is_default() {
                    Ok(())
                } else {
                    Err("public workspaces require --plugins or --tools")
                };
            }
            if self.dev_cdp {
                return Ok(());
            }
            let Ok(enabled) = store.active_tools() else {
                tracing::warn!("cannot read plugin inventory, opening without plugin grants");
                return Ok(());
            };
            if enabled.is_empty() {
                return Ok(());
            }
            self.policy.site_tools = Some(
                nb_api::site::SiteTools::try_from(
                    enabled.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
                )
                .map_err(|_| "conflicting plugin tool names")?,
            );
            enabled
        };
        for (tool, held) in selected {
            let id = held.manifest.id();
            if self.policy.public_search && !held.manifest.public() {
                return Err("an authenticated plugin requires a regular profile");
            }
            if matches!(held.manifest, nb_plugin::Manifest::Search(_))
                && tool.detail()
                && !self
                    .policy
                    .site_tools
                    .as_ref()
                    .is_some_and(|s| s.names().contains(&id.action(false)))
            {
                return Err("detail requires the matching search tool");
            }
            if !held.manifest.public()
                && let nb_plugin::Manifest::Workflow(w) = &held.manifest
            {
                self.policy
                    .intranet
                    .grant(&self.intranet, &w.permissions.origins);
            }
            self.policy
                .grants
                .insert(tool, (id, held.installation.clone()));
        }
        Ok(())
    }

    pub fn allowed(&self, tool: nb_api::ToolName) -> bool {
        if tool.is_plugin() {
            self.policy.grants.contains_key(&tool)
        } else {
            !self.policy.public_search
        }
    }

    pub fn permitted(&self, tool: nb_api::ToolName, held: &nb_plugin::Pinned) -> bool {
        self.policy
            .grants
            .get(&tool)
            .is_some_and(|(id, installation)| {
                *id == held.manifest.id()
                    && *installation == held.installation
                    && (!self.policy.public_search || held.manifest.public())
                    && (!matches!(held.manifest, nb_plugin::Manifest::Search(_))
                        || !tool.detail()
                        || self.allowed(id.action(false)))
            })
    }

    fn visible<T>(
        &self,
        render: impl Fn(nb_api::ToolName, &nb_plugin::Pinned) -> Option<T>,
    ) -> Option<Vec<T>> {
        if !self.policy.public_search && self.policy.site_tools.is_none() {
            return None;
        }
        let names = self
            .policy
            .site_tools
            .as_ref()
            .map_or(&[][..], nb_api::site::SiteTools::names);
        let store = self.plugins();
        Some(
            store
                .resolve(names)
                .filter_map(|(tool, pin)| {
                    let held = pin.ok()?;
                    if self.permitted(tool, &held) {
                        render(tool, &held)
                    } else {
                        None
                    }
                })
                .collect(),
        )
    }

    pub fn available(&self) -> Option<Vec<nb_api::ToolName>> {
        self.visible(|tool, _| Some(tool))
    }

    pub fn plugin_catalog(&self) -> Option<nb_api::mcp::PluginCatalog> {
        Some(nb_api::mcp::PluginCatalog {
            public: self.policy.public_search,
            tools: self.visible(|tool, p| p.manifest.spec(tool))?,
        })
    }

    pub fn desktop(&self) -> bool {
        matches!(self.mode, Mode::Desktop(_))
    }

    pub fn native(&self) -> bool {
        matches!(self.engine, Engine::Native)
    }

    pub fn multi_server(&self) -> bool {
        matches!(self.mode, Mode::SharedServer(_))
    }

    /// Multiple runtimes share one profile daemon only in these two modes.
    pub fn managed(&self) -> bool {
        self.native() || self.multi_server()
    }

    pub fn dedicated_mcp(&self) -> bool {
        self.desktop() || (self.multi_server() && !self.workspace.is_default())
    }

    pub fn listen(&self) -> Option<SocketAddr> {
        if self.dedicated_mcp() && self.tokens.agent.is_none() {
            None
        } else {
            self.mode.address()
        }
    }

    pub fn mcp_port(&self) -> Option<u16> {
        self.listen()
            .filter(|_| self.dedicated_mcp())
            .map(|addr| addr.port())
    }

    pub fn initial_workspace(&self) -> &WorkspaceId {
        &self.workspace
    }

    pub fn profile_roots(&self) -> (&Path, &Path) {
        match &self.profile_roots {
            Some(roots) => (&roots.data, &roots.run),
            None => (&self.data_dir, &self.run_dir),
        }
    }

    /// The launcher names profile roots so both profile leases are acquired
    /// there. Only after that do we scope the first session, keeping its MCP
    /// port and token on that session alone.
    pub fn into_initial_workspace(mut self) -> Self {
        if !self.workspace.is_default() && self.profile_roots.is_none() {
            let data = self.workspace.data_dir(&self.data_dir);
            let run = self.workspace.run_dir(&self.run_dir);
            self.profile_roots = Some(ProfileRoots {
                data: std::mem::replace(&mut self.data_dir, data),
                run: std::mem::replace(&mut self.run_dir, run),
            });
        }
        self
    }

    /// Copy the profile's operating policy, never its listener or credentials.
    pub fn workspace(
        &self,
        id: &WorkspaceId,
        sharing: Option<(NonZeroU16, &Path)>,
    ) -> io::Result<Self> {
        if !self.managed() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "workspaces require the native desktop or multi-workspace server",
            ));
        }
        let (port, file) = sharing.unzip();
        let (data, run) = self.profile_roots();
        Ok(Self {
            mode: match self.mode {
                Mode::Desktop(_) => Mode::Desktop(port),
                Mode::SharedServer(mut addr) => {
                    if let Some(port) = port {
                        addr.set_port(port.get());
                    }
                    Mode::SharedServer(addr)
                }
                Mode::Container(_) => unreachable!("only managed profiles create workspaces"),
            },
            policy: ToolPolicy {
                public_search: self.policy.public_search,
                site_tools: None,
                grants: std::collections::HashMap::new(),
                intranet: nb_driver::Intranet::default(),
            },
            engine: self.engine.clone(),
            workspace: id.clone(),
            profile_roots: None,
            data_dir: data.to_owned(),
            run_dir: run.to_owned(),
            tokens: desktop_tokens(file)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?,
            screen: self.screen,
            language: self.language.clone(),
            time_zone: self.time_zone.clone(),
            dev_cdp: self.dev_cdp,
            allow_loopback: self.allow_loopback,
            intranet: self.intranet.clone(),
            cookie_edits: Arc::clone(&self.cookie_edits),
            tab_limit: self.tab_limit,
            step_timeout: self.step_timeout,
            batch_limit: self.batch_limit,
            help_timeout: self.help_timeout,
            control_idle: self.control_idle,
            trace: self.trace,
            guard: self.guard.clone(),
            input: None,
        }
        .into_initial_workspace())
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

fn workspace_id(engine: &Engine, value: Option<String>) -> Result<WorkspaceId, ConfigError> {
    match value {
        None => Ok(WorkspaceId::default()),
        Some(_) if !matches!(engine, Engine::Native) => {
            Err(ConfigError::new(WORKSPACE, "requires the native desktop"))
        }
        Some(value) => value
            .parse()
            .map_err(|error| ConfigError::new(WORKSPACE, error)),
    }
}

/// Server credentials never authorize a desktop workspace.
fn desktop_tokens(file: Option<&Path>) -> Result<Arc<Tokens>, ConfigError> {
    Ok(Arc::new(Tokens {
        agent: file.map(desktop_token).transpose()?,
        control: None,
    }))
}

/// The profile manager handles opens for all active workspaces. Never open
/// a device or wait for a FIFO writer, and keep paths and secrets out of errors.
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
    let private = |meta: &std::fs::Metadata| {
        meta.is_file()
            && meta.uid() == nix::unistd::Uid::effective().as_raw()
            && meta.mode() & 0o477 == 0o400 // owner can read, group and others have no access
            && (1..=MAX_BYTES).contains(&meta.len())
    };
    let before = std::fs::symlink_metadata(path).map_err(|_| invalid())?;
    if !private(&before) {
        return Err(invalid());
    }
    // Check again on the descriptor. A file may have been replaced since
    // the metadata read, including by a symlink, FIFO or another token.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK | nix::libc::O_NOCTTY)
        .open(path)
        .map_err(|_| invalid())?;
    let meta = file.metadata().map_err(|_| invalid())?;
    if !private(&meta) || (meta.dev(), meta.ino()) != (before.dev(), before.ino()) {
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

fn time_zone(name: String) -> Result<String, ConfigError> {
    let known = |b| matches!(b, b'/' | b'_' | b'+' | b'-');
    if name.bytes().all(|b| b.is_ascii_alphanumeric() || known(b)) {
        return Ok(name);
    }
    let problem = format!("`{name}` is not a time zone name such as Asia/Seoul");
    Err(ConfigError::new("TZ", problem))
}

/// The input area's settings, with rules that can be read. Only a multi-workspace server has one.
fn input_area(
    get: &impl Fn(&str) -> Option<String>,
    mode: Mode,
    loopback: bool,
    guard: &GuardConfig,
) -> Result<Option<nb_input::Settings>, ConfigError> {
    let settings = nb_input::Settings::from_vars(get)
        .map_err(|refused| ConfigError::new(refused.variable, refused.problem))?;
    let Some(settings) = settings else {
        return Ok(None);
    };
    if !matches!(mode, Mode::SharedServer(_)) {
        return Err(ConfigError::new(
            "BUDEUL_BROWSER_INPUT_LISTEN",
            "needs BUDEUL_BROWSER_MULTI_WORKSPACE=1: elsewhere a person signs in at the browser \
             itself",
        ));
    }
    crate::input::read_rules(&settings.rules, loopback, guard)
        .map_err(|problem| ConfigError::new("BUDEUL_BROWSER_INPUT_RULES", problem))?;
    Ok(Some(settings))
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
    fn a_shared_server_has_private_workspace_sockets_and_no_raw_cdp() {
        let multi = ("BUDEUL_BROWSER_MULTI_WORKSPACE", "1");
        let base = config(&[
            multi,
            ("BUDEUL_BROWSER_LISTEN", "127.0.0.1:7340"),
            ("BUDEUL_BROWSER_AGENT_TOKEN", AGENT),
        ])
        .unwrap();
        assert!(base.managed() && base.multi_server() && !base.dedicated_mcp());
        assert_eq!(base.listen().unwrap().port(), 7340);
        let id = "trip".parse().unwrap();
        let child = base.workspace(&id, None).unwrap();
        assert!(child.multi_server() && child.dedicated_mcp());
        assert_eq!(child.initial_workspace(), &id);
        assert!(child.listen().is_none());
        assert!(child.tokens.agent.is_none() && child.tokens.control.is_none());
        assert!(problem(&[multi, ("BUDEUL_BROWSER_DEV_CDP", "1")]).contains("MULTI_WORKSPACE"));
        assert!(problem(&[multi, ("BUDEUL_BROWSER_DESKTOP", "1")]).contains("MULTI_WORKSPACE"));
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
    fn explicit_workspace_requires_a_valid_native_target() {
        assert!(problem(&[(WORKSPACE, "default")]).starts_with(WORKSPACE));
        let mut vars = vec![
            ("BUDEUL_BROWSER_DESKTOP", "1"),
            ("BUDEUL_BROWSER_RUN_DIR", "/tmp/native"),
            ("BUDEUL_BROWSER_DATA_DIR", "/tmp/profile"),
        ];
        let external = config(&vars).unwrap();
        let id: WorkspaceId = "chat".parse().unwrap();
        assert!(external.workspace(&id, None).is_err());
        assert!(config(&[]).unwrap().workspace(&id, None).is_err());
        vars.push((WORKSPACE, "chat"));
        assert!(problem(&vars).starts_with(WORKSPACE));
        vars.pop();
        vars.push((NATIVE, "1"));
        assert!(config(&vars).unwrap().initial_workspace().is_default());
        for bad in [
            "",
            " ",
            " chat",
            "profile/chat",
            "..",
            "/tmp",
            "Thread",
            "대화",
        ] {
            vars.push((WORKSPACE, bad));
            assert!(problem(&vars).starts_with(WORKSPACE));
            vars.pop();
        }
    }

    #[test]
    fn workspace_settings_share_policy_but_not_credentials_or_state_paths() {
        let scratch = Scratch::new();
        let key = scratch.0.join("key");
        fs::write(&key, AGENT).unwrap();
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
        let root = config(&[
            ("BUDEUL_BROWSER_DESKTOP", "1"),
            ("BUDEUL_BROWSER_DATA_DIR", "/tmp/data"),
            ("BUDEUL_BROWSER_RUN_DIR", "/tmp/run"),
            ("BUDEUL_BROWSER_GUARD_PAYMENT", "deny"),
            ("BUDEUL_BROWSER_TRACE", "0"),
            ("BUDEUL_BROWSER_TAB_LIMIT", "31"),
            (NATIVE, "1"),
            (WORKSPACE, "alpha"),
            (MCP_PORT, "7311"),
            (MCP_FILE, key.to_str().unwrap()),
        ])
        .unwrap();
        let startup_credentials = Arc::downgrade(&root.tokens);
        assert_eq!(root.initial_workspace().as_str(), "alpha");
        assert_eq!(root.data_dir, Path::new("/tmp/data"));
        assert_eq!(root.run_dir, Path::new("/tmp/run"));
        let template = root.workspace(&WorkspaceId::default(), None).unwrap();
        assert!(template.initial_workspace().is_default());
        assert_eq!(template.data_dir, root.data_dir);
        assert_eq!(template.run_dir, root.run_dir);
        assert_eq!(template.mode.address(), None);
        assert!(template.tokens.agent.is_none() && template.tokens.control.is_none());

        let first = root.into_initial_workspace().into_initial_workspace();
        assert_eq!(first.mode.address().unwrap().port(), 7311);
        assert_eq!(
            first.tokens.agent.as_ref().unwrap().bytes(),
            AGENT.as_bytes()
        );
        assert_eq!(first.data_dir, Path::new("/tmp/data/workspaces/alpha"));
        assert_eq!(first.run_dir, Path::new("/tmp/run/ws/alpha"));

        let beta = "beta".parse().unwrap();
        let port = NonZeroU16::new(7312).unwrap();
        let sharing = Some((port, key.as_path()));
        fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(template.workspace(&beta, sharing).is_err());
        let other = "different-agent-key-0123456789abcdef0123";
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&key, other).unwrap();
        let second = first.workspace(&beta, sharing).unwrap();
        assert_eq!(second.initial_workspace(), &beta);
        assert_eq!(second.data_dir, Path::new("/tmp/data/workspaces/beta"));
        assert_eq!(second.run_dir, Path::new("/tmp/run/ws/beta"));
        assert_eq!(second.mode.address().unwrap().port(), 7312);
        assert_eq!(
            second.tokens.agent.as_ref().unwrap().bytes(),
            other.as_bytes()
        );
        assert!(second.tokens.control.is_none());
        assert_eq!(first.guard, second.guard);
        assert!(Arc::ptr_eq(&first.cookie_edits, &second.cookie_edits));
        assert!(Arc::ptr_eq(&template.cookie_edits, &second.cookie_edits));
        assert_eq!(second.tab_limit, 31);
        assert!(!second.trace);
        drop(first);
        assert!(startup_credentials.upgrade().is_none());
        let reopened = second.workspace(&beta, None).unwrap();
        assert_eq!(reopened.mode.address(), None);
        assert!(reopened.tokens.agent.is_none());
        assert_eq!(reopened.data_dir, second.data_dir);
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
        reject(Path::new("/dev/null"));
        reject(&scratch.0);
        reject(&path);
        fs::write(&path, AGENT).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o200)).unwrap();
        reject(&path);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
        assert_eq!(desktop_token(&path).unwrap().bytes(), AGENT.as_bytes());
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
    fn workspace_mcp_rejects_a_fifo_without_waiting_for_a_writer() {
        let scratch = Scratch::new();
        let fifo = scratch.0.join("private-token-pipe");
        nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRUSR).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            tx.send(desktop_token(&fifo).is_err()).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_secs(2)).unwrap());
        reader.join().unwrap();
    }

    #[test]
    fn comparison_budget_is_scoped_and_respects_explicit_caps() {
        let cfg = config(&[]).unwrap();
        for (count, menu, seconds) in [
            (1, true, 30),
            (2, true, 30),
            (3, true, 36),
            (4, true, 48),
            (4, false, 30),
        ] {
            let ids = &["place_one", "place_two", "place_three", "place_four"][..count];
            let call = nb_plugin::Invocation::Search(
                nb_api::site::Visit::parse(
                    &serde_json::json!({"item_ids":ids,"menu":menu,"walk_from":"station"}),
                )
                .unwrap(),
            );
            assert_eq!(cfg.plugin_timeout(&call), Duration::from_secs(seconds));
            for cap in [3, 30, 60] {
                let custom = config(&[("BUDEUL_BROWSER_BATCH_TIMEOUT", &cap.to_string())]).unwrap();
                assert_eq!(custom.plugin_timeout(&call), Duration::from_secs(cap));
            }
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
        assert_eq!(config.batch_timeout(), Duration::from_secs(30));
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
        assert_eq!(config.batch_timeout(), Duration::from_secs(120));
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
