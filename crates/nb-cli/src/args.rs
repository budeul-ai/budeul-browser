//! The command tree shared by execution, help, and shell completion.

use std::num::NonZeroU16;
use std::path::PathBuf;

use clap::{Args, ColorChoice, Parser, Subcommand, ValueHint};
use nb_api::workspace::WorkspaceId;

#[derive(Parser)]
#[command(
    name = "budeul-browser",
    bin_name = "budeul-browser",
    version,
    about = "Drive a budeul Browser workspace from the terminal",
    styles = crate::output::styles(),
    max_term_width = 96,
    after_help = "Examples:
  budeul-browser snapshot
  budeul-browser act click e7
  budeul-browser --profile work workspace list
  budeul-browser completion zsh

Exit codes:
  0  Success
  1  Action failed, not ready, timeout, or skill not installed
  2  Invalid arguments
  3  Connection, response, or I/O error

Use 'budeul-browser skill' for the agent guide."
)]
pub struct Cli {
    #[command(flatten)]
    pub global: Global,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Args)]
pub struct Global {
    /// Terminal styling. Auto uses a TTY unless `NO_COLOR` is set or `TERM` is dumb.
    #[arg(long, global = true, value_enum, default_value_t = ColorChoice::Auto, help_heading = "Output")]
    pub color: ColorChoice,
    /// Desktop profile, independent of window focus.
    #[arg(long, global = true, hide_env_values = true, help_heading = "Target", env = "BUDEUL_BROWSER_PROFILE", conflicts_with_all = ["run_dir", "socket", "tcp"])]
    pub profile: Option<String>,
    /// Workspace ID under --profile or --run-dir.
    #[arg(long, global = true, hide_env_values = true, help_heading = "Target", env = "BUDEUL_BROWSER_WORKSPACE", conflicts_with_all = ["socket", "tcp"])]
    pub workspace: Option<WorkspaceId>,
    /// Override agent.sock (tools, health) or control.sock (management).
    #[arg(
        long,
        global = true,
        hide_env_values = true,
        help_heading = "Connection",
        env = "BUDEUL_BROWSER_SOCKET",
        value_name = "PATH"
    )]
    pub socket: Option<PathBuf>,
    /// The directory of the daemon's sockets.
    #[arg(
        long,
        global = true,
        hide_env_values = true,
        help_heading = "Connection",
        env = "BUDEUL_BROWSER_RUN_DIR",
        value_hint = ValueHint::DirPath,
        value_name = "DIR"
    )]
    pub run_dir: Option<PathBuf>,
    /// Connect over TCP with --token-file or `BUDEUL_BROWSER_TOKEN`.
    #[arg(
        long,
        global = true,
        hide_env_values = true,
        help_heading = "Connection",
        env = "BUDEUL_BROWSER_TCP",
        value_name = "HOST:PORT"
    )]
    pub tcp: Option<String>,
    /// File containing the bearer token for --tcp.
    #[arg(
        long,
        global = true,
        hide_env_values = true,
        help_heading = "Connection",
        env = "BUDEUL_BROWSER_TOKEN_FILE",
        value_hint = ValueHint::FilePath,
        value_name = "PATH"
    )]
    pub token_file: Option<PathBuf>,
    /// Print structured JSON instead of the text summary.
    #[arg(long, global = true, help_heading = "Output")]
    pub json: bool,
}

#[derive(Subcommand)]
pub enum Command {
    /// Generate a Bash, Zsh, or Fish completion script.
    #[command(
        visible_alias = "completions",
        after_help = r#"Load in the current shell:
  Bash  eval "$(budeul-browser completion bash)"
  Zsh   source <(budeul-browser completion zsh)  (after compinit)
  Fish  budeul-browser completion fish | source"#
    )]
    Completion {
        /// Shell that will load the generated script.
        #[arg(value_parser = crate::completion::SHELLS)]
        shell: String,
    },
    /// Read the agent guide or manage the Codex and Claude Code skill.
    #[command(
        after_help = "Examples:\n  budeul-browser skill install\n  budeul-browser skill status --target codex\n  budeul-browser skill\n  budeul-browser skill uninstall --target claude"
    )]
    Skill {
        #[command(subcommand)]
        command: Option<SkillCommand>,
    },
    /// List desktop profiles or delete a closed one.
    #[command(subcommand)]
    Profile(ProfileCommand),
    /// List, create, open, close or delete workspaces.
    #[command(subcommand)]
    Workspace(WorkspaceCommand),
    /// Install, inspect, update or run a site plugin. Only the owner can manage packages.
    #[command(subcommand, visible_alias = "plugins")]
    Plugin(PluginCommand),
    /// Search Naver Map or compare verified places, menus and walking routes.
    #[command(subcommand)]
    Navermap(MapCommand),
    /// Search public Naver Shopping results or inspect one verified seller and product.
    #[command(subcommand)]
    Navershopping(SiteCommand),
    /// Read the visible page as an outline with element references.
    Snapshot(Snapshot),
    /// Run browser steps and read the resulting page.
    #[command(after_help = super::act_help())]
    Act(Act),
    /// Find elements by text or role, including inside frames.
    Find(Find),
    /// Read page content, downloads or tab diagnostics.
    Extract(Extract),
    /// Ask a person for help and wait for control to return.
    ///
    /// No time limit here: the daemon ends the wait (`BUDEUL_BROWSER_HELP_TIMEOUT`).
    #[command(name = "request-help", visible_alias = "request_help")]
    RequestHelp(RequestHelp),
    /// Show control, tabs, and pending help.
    State,
    /// Take, return, or reclaim control. Pause or resume the agent.
    Control(Control),
    /// Issue or revoke a live view token.
    ///
    /// Tokens go to stdout unless --out names a file.
    #[command(name = "live-token")]
    LiveToken(LiveToken),
    /// Check which steps require approval without executing them.
    #[command(after_help = super::act_help())]
    Preflight(Preflight),
    /// List pending approvals and their expiration times.
    Approvals,
    /// Approve a pending step and issue a token.
    ///
    /// Use --out FILE to save the token for act --approval-file. Otherwise it goes to stdout.
    Approve(Approve),
    /// Follow control changes, approvals, and browser events.
    Events(Events),
    /// Inspect a recorded action and save its screenshots.
    Trace(Trace),
    /// Save the current page as a JPEG.
    Screenshot(Screenshot),
    /// Cancel a running call, or every running call (control socket).
    Cancel {
        /// The call to cancel. Default: whatever runs.
        call_id: Option<String>,
    },
    /// Show versions, uptime, display, and locale.
    Info,
    /// Check the daemon and browser readiness.
    Health {
        /// Ask /readyz instead: succeeds only when Chromium is attached and running.
        #[arg(long)]
        ready: bool,
    },
    /// Serve workspace tools over stdio MCP, or start a separate owner connection.
    Mcp {
        /// Owner only. Expose listing and deletion for one --profile or --run-dir.
        #[arg(long)]
        management: bool,
    },
}

#[derive(Args)]
pub struct DeleteOptions {
    /// Delete immediately. Without --yes or --confirm, only preview the selection.
    #[arg(long, conflicts_with = "confirm")]
    pub yes: bool,
    /// Delete only if the selection still matches an earlier preview.
    #[arg(long, value_name = "PREVIEW")]
    pub confirm: Option<String>,
}

#[derive(Subcommand)]
pub enum ProfileCommand {
    /// List local desktop profile IDs.
    List,
    /// Delete a stopped profile, including sign-ins and every workspace.
    Delete {
        id: WorkspaceId,
        #[command(flatten)]
        options: DeleteOptions,
    },
}

#[derive(Subcommand)]
pub enum SkillCommand {
    /// Install or update the bundled SKILL.md. Preserve custom files, links, shell and MCP settings.
    Install(SkillOptions),
    /// Check selected installations without writing files. Exits 1 if any are missing or differ.
    Status(SkillOptions),
    /// Remove only an unchanged copy of this skill, keeping other files.
    Uninstall(SkillOptions),
}

#[derive(Args)]
pub struct SkillOptions {
    /// Install location under HOME. Codex uses .agents/skills, Claude Code uses .claude/skills.
    #[arg(long, value_enum, default_value_t = SkillTarget::All)]
    pub target: SkillTarget,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum SkillTarget {
    All,
    Codex,
    Claude,
}

#[derive(Subcommand)]
pub enum WorkspaceCommand {
    #[command(flatten)]
    Lifecycle(WorkspaceOp),
    /// Delete one closed named workspace. Retain shared sign-ins.
    Delete {
        id: WorkspaceId,
        #[command(flatten)]
        options: DeleteOptions,
    },
    /// Delete all closed named workspaces in this profile. Keep open and default workspaces.
    DeleteClosed {
        #[command(flatten)]
        options: DeleteOptions,
    },
}

#[derive(Subcommand)]
pub enum WorkspaceOp {
    /// List this profile's registered workspaces, including those closed.
    List,
    /// Print this thread's workspace id, registering it once if necessary.
    Ensure {
        /// External conversation identifier, unique within this profile.
        #[arg(long, allow_hyphen_values = true)]
        thread_id: String,
        /// Used only when a workspace is first registered.
        #[arg(long, allow_hyphen_values = true)]
        name: Option<String>,
    },
    /// Register a new workspace without starting a browser.
    Create {
        id: WorkspaceId,
        /// Display label. Defaults to the id.
        #[arg(long, allow_hyphen_values = true)]
        name: Option<String>,
        /// External conversation identifier, unique within this profile.
        #[arg(long, allow_hyphen_values = true)]
        thread_id: Option<String>,
    },
    /// Open or resume a workspace. Desktop sessions require the app to be running.
    Open {
        id: WorkspaceId,
        /// Limit this named workspace to these plugins. New regular workspaces use all enabled plugins by default.
        #[arg(long, value_delimiter = ',', conflicts_with = "tools")]
        plugins: Vec<nb_api::site::Site>,
        /// Limit plugin tools to this list, or use none for only the built-in tools.
        #[arg(long)]
        tools: Option<nb_api::site::SiteTools>,
        /// Serve this workspace's authenticated MCP endpoint on 127.0.0.1.
        #[arg(long, requires = "mcp_token_file")]
        mcp_port: Option<NonZeroU16>,
        /// Absolute path to the workspace's private agent token file on the daemon host.
        #[arg(long, requires = "mcp_port")]
        mcp_token_file: Option<PathBuf>,
    },
    /// Close just this workspace and its MCP endpoint, retaining the catalog entry.
    Close { id: WorkspaceId },
}

/// Where a command that is given a secret writes it: a new file only its owner reads.
#[derive(Args)]
pub struct SecretOut {
    /// Write the token to this new file (mode 0600) instead of stdout; the file must not
    /// exist.
    #[arg(long, value_hint = ValueHint::FilePath, value_name = "FILE")]
    pub out: Option<PathBuf>,
}

/// What every tool call takes.
#[derive(Args)]
pub struct Call {
    /// The call's id; the same id returns the first result instead of acting again. Default:
    /// a new one.
    #[arg(long, value_name = "ID")]
    pub call_id: Option<String>,
}

#[derive(Args)]
pub struct Snapshot {
    /// Request a JPEG and a screen ID for act pointer.
    #[arg(long, conflicts_with_all=["continued","scope"])]
    pub visual: bool,
    /// Write the JPEG to a new file.
    #[arg(long, requires = "visual")]
    pub save: Option<PathBuf>,
    /// The tab, such as t2. Default: the active tab.
    #[arg(long)]
    pub tab: Option<String>,
    /// Read this element and its descendants.
    #[arg(long = "ref", value_name = "REF", conflicts_with = "continued")]
    pub scope: Option<String>,
    #[arg(long, value_parser = ["viewport", "full", "interactive"])]
    pub mode: Option<String>,
    #[arg(long, value_name = "N")]
    pub max_chars: Option<u32>,
    /// Continue a cut result, such as s41, instead of taking a new snapshot.
    #[arg(long = "snapshot-id", value_name = "ID")]
    pub continued: Option<String>,
    #[arg(long, value_name = "N")]
    pub offset: Option<u32>,
    #[command(flatten)]
    pub call: Call,
}

#[derive(Args)]
pub struct Act {
    #[arg(long)]
    pub tab: Option<String>,
    /// Read right after goto or tab new loads. Later updates may be missing.
    #[arg(long)]
    pub until_load: bool,
    /// Wait for one enabled control of this role and exact accessible name.
    #[arg(long, value_name = "ROLE", requires = "until_name")]
    pub until_role: Option<String>,
    /// Exact accessible name for --until-role.
    #[arg(long, value_name = "NAME", requires = "until_role")]
    pub until_name: Option<String>,
    /// After the steps, also wait for this text.
    #[arg(long, value_name = "TEXT")]
    pub until_text: Option<String>,
    /// After the steps, also wait until the address matches this glob.
    #[arg(long, value_name = "GLOB")]
    pub until_url: Option<String>,
    /// After the steps, also wait until this element is gone.
    #[arg(long, value_name = "REF")]
    pub until_gone: Option<String>,
    #[arg(long, value_parser = ["viewport", "full", "interactive", "none"])]
    pub observe: Option<String>,
    #[arg(long, value_name = "N")]
    pub max_chars: Option<u32>,
    /// The token a person gave for the guarded step of this call (see approve). Anyone on the
    /// machine can see a command line; --approval-file keeps it out.
    #[arg(long, value_name = "TOKEN", conflicts_with = "approval_file")]
    pub approval: Option<String>,
    /// A file that holds the approval token, as `approve --out` writes it.
    #[arg(long, value_hint = ValueHint::FilePath, value_name = "FILE")]
    pub approval_file: Option<PathBuf>,
    #[command(flatten)]
    pub call: Call,
    /// One step in short form, JSON steps, or `-` for JSON on stdin. Put flags before it.
    #[arg(
        trailing_var_arg = true,
        allow_hyphen_values = true,
        value_name = "STEP"
    )]
    pub step: Vec<String>,
}

#[derive(Args)]
pub struct Find {
    /// Search only this element and its descendants.
    #[arg(long = "ref", value_name = "REF")]
    pub scope: Option<String>,
    /// Text the element's name or visible text contains.
    pub text: Option<String>,
    /// An ARIA role such as button, link or textbox.
    #[arg(long)]
    pub role: Option<String>,
    #[arg(long, value_name = "N")]
    pub limit: Option<u32>,
    #[arg(long)]
    pub tab: Option<String>,
    #[command(flatten)]
    pub call: Call,
}

#[derive(Args)]
pub struct Extract {
    /// A single non-secret preference, only with cookies and its exact origin.
    #[arg(long, requires = "origin")]
    pub cookie_name: Option<String>,
    /// The tab origin, including a non-default port.
    #[arg(long, requires = "cookie_name")]
    pub origin: Option<String>,
    /// With downloads, fetch this workspace file ID.
    #[arg(long)]
    pub file_id: Option<String>,
    /// Save the returned bytes without replacing a file.
    #[arg(long, requires = "file_id")]
    pub save: Option<PathBuf>,
    /// What to read. Default: text.
    #[arg(value_parser = ["text", "links", "table", "form","downloads","requests","console","cookies","performance"])]
    pub what: Option<String>,
    /// The element to read. Default: the page's main content.
    #[arg(long = "ref", value_name = "REF")]
    pub scope: Option<String>,
    #[arg(long, value_name = "N")]
    pub max_chars: Option<u32>,
    #[arg(long, value_name = "N")]
    pub offset: Option<u32>,
    #[arg(long)]
    pub tab: Option<String>,
    #[command(flatten)]
    pub call: Call,
}

#[derive(Args)]
pub struct RequestHelp {
    #[arg(value_parser = ["sign_in", "two_factor", "captcha", "payment_auth", "other"],
        required_unless_present = "status")]
    pub reason: Option<String>,
    /// What the person should do.
    #[arg(required_unless_present = "status")]
    pub message: Option<String>,
    /// Wait for the request that answered `pending`, instead of starting one.
    #[arg(long, value_name = "REQUEST_ID", conflicts_with_all = ["reason", "message"])]
    pub status: Option<String>,
    #[command(flatten)]
    pub call: Call,
}

#[derive(Args)]
pub struct Control {
    /// Use reclaim only when the user asks the agent to continue after direct control.
    /// It uses the local desktop profile and workspace (both default to "default").
    #[arg(value_parser = ["take", "release", "reclaim", "pause", "resume"])]
    pub action: String,
    /// Who changes control. Defaults to "a person". Reclaim always uses "agent".
    #[arg(long, value_name = "NAME")]
    pub by: Option<String>,
    /// With release or reclaim, a handoff note for the agent (up to 500 characters).
    #[arg(long, value_name = "TEXT")]
    pub note: Option<String>,
    /// With take: the id of the controller live token whose connection gets the input.
    #[arg(long, value_name = "ID")]
    pub live_token: Option<u64>,
}

#[derive(Args)]
pub struct LiveToken {
    /// A viewer only watches; a controller may also take the browser and send input. `revoke
    /// ID` ends the live token with that id instead: its connections close, and if its person
    /// holds the browser, it goes back to the agent.
    #[arg(value_parser = ["viewer", "controller", "revoke"])]
    pub role: String,
    /// With revoke: the id of the live token, as `live-token` and the state print it.
    #[arg(value_name = "ID")]
    pub id: Option<u64>,
    /// Who or what the token is for, as the state and the events will name the person.
    /// Needed for a new token.
    #[arg(long, value_name = "NAME")]
    pub label: Option<String>,
    /// How long the token may open new connections, 1 to 3600 s. Default: the daemon's.
    #[arg(long, value_name = "SECONDS")]
    pub ttl: Option<u32>,
    #[command(flatten)]
    pub secret: SecretOut,
}

#[derive(Args)]
pub struct Preflight {
    #[arg(long)]
    pub tab: Option<String>,
    /// The call id the act will be sent under. Default: a new one.
    #[arg(long, value_name = "ID")]
    pub call_id: Option<String>,
    /// The act's steps, as act takes them.
    #[arg(
        trailing_var_arg = true,
        allow_hyphen_values = true,
        value_name = "STEP"
    )]
    pub step: Vec<String>,
}

#[derive(Args)]
pub struct Approve {
    /// The id the act's result names, such as a143911029903735.
    #[arg(value_name = "APPROVAL_ID")]
    pub approval_id: String,
    /// Who approves; the step's receipt says "approved by NAME".
    #[arg(long, value_name = "NAME")]
    pub by: String,
    /// Make the token work only for this call; needs --step.
    #[arg(long, value_name = "ID", requires = "step")]
    pub call_id: Option<String>,
    /// Make the token work only for this step (1 is the first) of --call-id.
    #[arg(long, value_name = "N", requires = "call_id")]
    pub step: Option<u32>,
    #[command(flatten)]
    pub secret: SecretOut,
}

#[derive(Args)]
pub struct Events {
    /// Stop after N events.
    #[arg(long, value_name = "N")]
    pub count: Option<u64>,
    /// Stop after the first event of this type, such as `control_changed`.
    #[arg(long, value_name = "TYPE")]
    pub until: Option<String>,
    /// Stop after this many seconds and exit 1, unless --count or --until stopped it first.
    #[arg(long, value_name = "SECONDS")]
    pub timeout: Option<u64>,
}

#[derive(Args)]
pub struct Trace {
    /// The act's call id.
    #[arg(value_name = "CALL_ID")]
    pub call_id: String,
    /// Save the picture taken before the act to this new file.
    #[arg(long, value_hint = ValueHint::FilePath, value_name = "FILE")]
    pub before: Option<PathBuf>,
    /// Save the picture taken after the act to this new file.
    #[arg(long, value_hint = ValueHint::FilePath, value_name = "FILE")]
    pub after: Option<PathBuf>,
}

#[derive(Args)]
pub struct Screenshot {
    /// The tab, such as t2. Default: the active tab.
    #[arg(long)]
    pub tab: Option<String>,
    /// The new file to write the JPEG to; `-` writes it to stdout unless that is a terminal.
    #[arg(long, value_hint = ValueHint::FilePath, value_name = "FILE")]
    pub out: PathBuf,
}

#[derive(Args)]
pub struct SiteSearch {
    pub query: String,
    #[arg(long,default_value_t=5,value_parser=clap::value_parser!(u8).range(1..=10))]
    pub limit: u8,
    #[command(flatten)]
    pub call: Call,
}

#[derive(Subcommand)]
pub enum MapCommand {
    /// Search once and return verified places.
    Search {
        #[command(flatten)]
        search: SiteSearch,
        /// Exact displayed category (requires a Map package with list expansion).
        #[arg(long)]
        category: Option<String>,
    },
    /// Read one place or compare up to four IDs from this workspace's latest search.
    Detail {
        #[arg(num_args=1..=4,required=true,value_name="ITEM_ID")]
        ids: Vec<String>,
        /// Read up to six verified menu prices in KRW per place.
        #[arg(long)]
        menu: bool,
        /// Number of verified prices per place for Map API 3 (default 6).
        #[arg(long,requires="menu",value_parser=clap::value_parser!(u8).range(1..=6))]
        menu_limit: Option<u8>,
        /// Read the recommended walking route from this named place.
        #[arg(long, value_name = "PLACE")]
        walk_from: Option<String>,
        #[command(flatten)]
        call: Call,
    },
}

#[derive(Subcommand)]
pub enum SiteCommand {
    /// Search the public site once. Only confirmed rows are returned.
    Search(SiteSearch),
    /// Read a candidate returned by the same workspace.
    Detail {
        item_id: String,
        #[command(flatten)]
        call: Call,
    },
}

#[derive(Subcommand)]
pub enum PluginCommand {
    /// Install an official name, a Git URL, `github:OWNER/REPO[/DIR]` or a local directory.
    Install {
        source: String,
        /// Directory containing plugin.json inside the repository.
        #[arg(long)]
        package: Option<String>,
        /// Git ref, branch, tag or full commit (default HEAD).
        #[arg(long = "ref")]
        revision: Option<String>,
        /// Approve only the exact package digest printed by the scope review.
        #[arg(long, value_name = "SHA256")]
        approve_scope: Option<String>,
    },
    /// Show granted plugin tools in this workspace. Give a name to read its input schema.
    Tools { name: Option<String> },
    /// Call a qualified plugin tool with a JSON object in the selected workspace.
    Run {
        /// MCP tool name, e.g. `acme_erp_search_orders`, or a plugin ID followed by ACTION.
        name: String,
        action: Option<String>,
        /// JSON object. Use '-' to read it from stdin.
        #[arg(long, default_value = "{}")]
        args: String,
        #[command(flatten)]
        call: Call,
    },
    /// Remove the package and revoke its grants.
    Uninstall { site: nb_api::site::Site },
    /// Refresh from the installed Git ref, directory or signed registry.
    Update {
        site: nb_api::site::Site,
        /// Approve only the exact package digest printed by the scope review.
        #[arg(long, value_name = "SHA256")]
        approve_scope: Option<String>,
    },
    /// Restore the previous compatible, unrevoked release.
    Rollback {
        site: nb_api::site::Site,
        /// Approve only the exact package digest printed by the scope review.
        #[arg(long, value_name = "SHA256")]
        approve_scope: Option<String>,
    },
    /// Stop a plugin immediately on this installation.
    Disable { site: nb_api::site::Site },
    /// Re-enable an installed version after checking current policy.
    Enable { site: nb_api::site::Site },
    /// Show the active version, digest and availability.
    #[command(visible_alias = "inspect")]
    Describe { site: nb_api::site::Site },
    /// List the installed plugins.
    List,
    /// Fetch signed metadata only.
    Refresh,
    /// Pin the initial offline root for an operator-managed registry.
    Registry {
        #[arg(long)]
        source: String,
        #[arg(long)]
        root: PathBuf,
    },
    /// Create one validated JSON file from a local package for offline installation.
    Pack {
        file: PathBuf,
        /// New output file. An existing path is never overwritten.
        #[arg(long)]
        out: PathBuf,
    },
    /// Validate a local manifest or package directory without installing it.
    Check { file: PathBuf },
}
