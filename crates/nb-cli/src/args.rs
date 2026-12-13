//! The command line. The exact flags are listed in the repository's AGENTS.md.

use std::num::NonZeroU16;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use nb_api::workspace::WorkspaceId;

#[derive(Parser)]
#[command(
    name = "budeul-browser",
    version,
    about = "Drive a budeul Browser desktop profile or server",
    after_help = "Exit codes: 0 ok; 1 the daemon answered and it did not happen: the tool ran and \
                  failed (ok: false), health --ready says not ready, the control state does not \
                  allow the call (HTTP 409), the approval or trace asked for is not there (HTTP \
                  404), or events ran into --timeout; 2 bad flags or arguments, also when the \
                  daemon refuses them (HTTP 400); 3 the daemon could not be reached, refused \
                  the call or answered something unreadable. For skill, 1 means a missing or \
                  conflicting installation or a local file error.\n\nThe control commands (state, \
                  control, live-token, preflight, approvals, approve, events, trace, screenshot, \
                  cancel, info) use control.sock, or --tcp with the control token. The desktop \
                  command control reclaim only uses the selected workspace's control.sock."
)]
pub struct Cli {
    #[command(flatten)]
    pub global: Global,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Args)]
pub struct Global {
    /// Connect to this named desktop profile, independent of window focus.
    #[arg(long, global = true, env = "BUDEUL_BROWSER_PROFILE", conflicts_with_all = ["run_dir", "socket", "tcp"])]
    pub profile: Option<String>,
    /// Workspace under --profile or --run-dir. Omit for the default workspace.
    #[arg(long, global = true, env = "BUDEUL_BROWSER_WORKSPACE", conflicts_with_all = ["socket", "tcp"])]
    pub workspace: Option<WorkspaceId>,
    /// The daemon's Unix socket. Default: agent.sock in the run directory for the tools and
    /// health, control.sock for the control commands.
    #[arg(
        long,
        global = true,
        env = "BUDEUL_BROWSER_SOCKET",
        value_name = "PATH"
    )]
    pub socket: Option<PathBuf>,
    /// The directory of the daemon's sockets.
    #[arg(
        long,
        global = true,
        env = "BUDEUL_BROWSER_RUN_DIR",
        value_name = "DIR"
    )]
    pub run_dir: Option<PathBuf>,
    /// Talk to the daemon over TCP instead, such as 127.0.0.1:17310. The bearer token comes
    /// from --token-file or the `BUDEUL_BROWSER_TOKEN` variable; its scope decides what works.
    #[arg(
        long,
        global = true,
        env = "BUDEUL_BROWSER_TCP",
        value_name = "HOST:PORT"
    )]
    pub tcp: Option<String>,
    /// A file that holds the bearer token for --tcp and nothing else.
    #[arg(
        long,
        global = true,
        env = "BUDEUL_BROWSER_TOKEN_FILE",
        value_name = "PATH"
    )]
    pub token_file: Option<PathBuf>,
    /// Print structured JSON instead of the text summary.
    #[arg(long, global = true)]
    pub json: bool,
}

#[derive(Subcommand)]
pub enum Command {
    /// Print the bundled agent guide or manage the local Codex and Claude Code skill.
    #[command(
        after_help = "Examples:\n  budeul-browser skill install\n  budeul-browser skill status --target codex\n  budeul-browser skill\n  budeul-browser skill uninstall --target claude"
    )]
    Skill {
        #[command(subcommand)]
        command: Option<SkillCommand>,
    },
    /// Manage workspaces in a desktop profile or via the owner socket under --run-dir.
    #[command(subcommand)]
    Workspace(WorkspaceCommand),
    /// Read the open page as an outline with refs; by default what is in view.
    Snapshot(Snapshot),
    /// Do steps in the browser and read the page that results.
    #[command(after_help = super::act_help())]
    Act(Act),
    /// Search the whole page, out of view and in frames, by text and/or role.
    Find(Find),
    /// Read text, links, a table or a form's fields without acting.
    Extract(Extract),
    /// Hand the browser to a person, for example to sign in, and wait until it comes back.
    /// No time limit here: the daemon ends the wait (`BUDEUL_BROWSER_HELP_TIMEOUT`).
    #[command(name = "request-help", visible_alias = "request_help")]
    RequestHelp(RequestHelp),
    /// Show who has the browser, the help request, the tabs and the last time a person had it.
    State,
    /// Take or return browser control, reclaim it on desktop, or pause or resume the agent.
    Control(Control),
    /// Make a token for the live view. It is printed on stdout unless --out names a file.
    #[command(name = "live-token")]
    LiveToken(LiveToken),
    /// Say which steps of an act would need a person's approval, without doing anything.
    #[command(after_help = super::act_help())]
    Preflight(Preflight),
    /// List the approvals that wait for a person: their ids, what each step would do, until
    /// when it waits, and whether a person approved it already.
    Approvals,
    /// Approve a step that waits for a person. The token is printed on stdout unless --out
    /// names a file; it goes into `act --approval-file` (or `--approval`).
    Approve(Approve),
    /// Follow the daemon's events, one line each: help requests, control changes, approvals
    /// that wait, browser restarts.
    Events(Events),
    /// Show what an act did, from the trace, and save its pictures.
    Trace(Trace),
    /// Save a JPEG of the page in the active tab (or --tab), without the browser's own bars.
    Screenshot(Screenshot),
    /// Cancel a running call, or every running call (control socket).
    Cancel {
        /// The call to cancel. Default: whatever runs.
        call_id: Option<String>,
    },
    /// Show the daemon and browser versions, the screen, the language and the time zone
    /// (control socket).
    Info,
    /// Check that the daemon answers, and say whether the browser runs.
    Health {
        /// Ask /readyz instead: succeeds only when Chromium is attached and running.
        #[arg(long)]
        ready: bool,
    },
    /// Serve the five tools over MCP on stdin and stdout, through the agent socket.
    Mcp,
}

#[derive(Subcommand)]
pub enum SkillCommand {
    /// Install SKILL.md without overwriting custom files or modifying shell or MCP settings.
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
    #[arg(long, value_name = "FILE")]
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
    #[arg(long, value_name = "FILE")]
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
    /// What to read. Default: text.
    #[arg(value_parser = ["text", "links", "table", "form"])]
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
    #[arg(value_parser = ["sign_in", "two_factor", "captcha", "payment_auth", "other"])]
    pub reason: String,
    /// What the person should do.
    pub message: String,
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
    #[arg(long, value_name = "FILE")]
    pub before: Option<PathBuf>,
    /// Save the picture taken after the act to this new file.
    #[arg(long, value_name = "FILE")]
    pub after: Option<PathBuf>,
}

#[derive(Args)]
pub struct Screenshot {
    /// The tab, such as t2. Default: the active tab.
    #[arg(long)]
    pub tab: Option<String>,
    /// The new file to write the JPEG to; `-` writes it to stdout unless that is a terminal.
    #[arg(long, value_name = "FILE")]
    pub out: PathBuf,
}
