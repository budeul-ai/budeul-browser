//! `budeul-browser`: the command line client of the browser daemon, for use inside the
//! container. The tools go to the agent socket, the control commands to the control socket, and
//! `--tcp` talks to the TCP listener with a bearer token instead. A tool's result is printed as
//! the daemon's `text`, optionally highlighted on a terminal. `--json` prints the whole answer.
//! `mcp` serves the same tools over MCP on stdio.

mod args;
mod completion;
mod management;
mod output;
mod plane;
mod plugin;
mod skill;
mod steps;
mod workspace;

use std::fmt::Write as _;
use std::io::{IsTerminal, Write};
use std::process::ExitCode;

use clap::Parser;
use hyper::StatusCode;
use nb_api::control::CancelResponse;
use nb_api::info::{BrowserStatus, HealthResponse, InfoResponse};
use nb_api::{CallId, Elapsed, ToolName};
use nb_cli::client::{Answer, ClientError, Endpoint, Token};
use nb_cli::reply::{Outcome, new_call_id, refusal};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::args::{Cli, Command, Global};

/// The process's exit code; see `budeul-browser --help`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Exit {
    Ok = 0,
    ToolFailed = 1,
    Usage = 2,
    Unreachable = 3,
}

/// Why a command stopped, as an exit code and a message for stderr.
pub(crate) struct Failure(Exit, String);

impl Failure {
    fn usage(message: impl Into<String>) -> Self {
        Self(Exit::Usage, message.into())
    }

    fn unreachable(message: impl Into<String>) -> Self {
        Self(Exit::Unreachable, message.into())
    }
}

impl From<ClientError> for Failure {
    /// A token or address that does not work is a bad flag (a request fails to build only
    /// from those); the rest is the connection.
    fn from(error: ClientError) -> Self {
        let exit = match error {
            ClientError::TokenFile { .. }
            | ClientError::EmptyToken { .. }
            | ClientError::Address { .. }
            | ClientError::Request { .. } => Exit::Usage,
            ClientError::Connect { .. }
            | ClientError::Http { .. }
            | ClientError::TimedOut { .. } => Exit::Unreachable,
        };
        Self(exit, error.to_string())
    }
}

/// The socket a command uses unless `--socket` or `--tcp` says otherwise.
#[derive(Clone, Copy)]
pub(crate) enum Socket {
    Agent,
    Control,
}

/// The text after `act --help`: the short forms of the steps.
fn act_help() -> String {
    let mut help = String::from("Steps in short form (one per call; use JSON for more):\n");
    for (_, form) in steps::FORMS {
        help.push_str("  ");
        help.push_str(form);
        help.push('\n');
    }
    help.push_str(
        "JSON: act '{\"do\":\"click\",\"ref\":\"e12\"}' '[...]', or a step array or a whole \
         argument object ({\"steps\": [...], \"until\": ...}) on stdin.",
    );
    help
}

fn main() -> ExitCode {
    if let Some(result) = completion::callback() {
        return if result.is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => return output::parser_message(&error),
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            cli.global
                .error(&format!("cannot start the async runtime: {error}"));
            return ExitCode::from(Exit::Unreachable as u8);
        }
    };
    let is_mcp = matches!(cli.command, Command::Mcp { .. });
    let exit = match runtime.block_on(run(&cli.global, cli.command)) {
        Ok(exit) => exit,
        Err(Failure(exit, message)) => {
            cli.global.error(&message);
            exit
        }
    };
    if is_mcp && exit == Exit::Unreachable {
        // serve has already joined the calls and the writer. When stdout breaks, Tokio's
        // blocking stdin read may still be waiting on a client that keeps its pipe open.
        runtime.shutdown_background();
    }
    ExitCode::from(exit as u8)
}

async fn run(global: &Global, command: Command) -> Result<Exit, Failure> {
    // clap validates conflicts within one level. A global selector before
    // the subcommand and a transport flag after it must fail just as early.
    if (global.workspace.is_some() || global.profile.is_some())
        && (global.socket.is_some() || global.tcp.is_some())
    {
        return Err(Failure::usage(
            "--workspace and --profile cannot select a target over --socket or --tcp",
        ));
    }
    if global.profile.is_some() && global.run_dir.is_some() {
        return Err(Failure::usage("--profile and --run-dir cannot be combined"));
    }
    match command {
        Command::Completion { shell } => {
            if global.json {
                return Err(Failure::usage(
                    "completion writes a shell script. Omit --json",
                ));
            }
            completion::register(&shell)
        }
        Command::Skill { command } => skill::run(command, global),
        Command::Plugin(command) => plugin::manage(global, command).await,
        // Legacy spelling for the two original public search packages.
        Command::Navermap(command) => plugin::call(global, "navermap", command).await,
        Command::Navershopping(command) => plugin::call(global, "navershopping", command).await,
        Command::Profile(command) => management::profile(global, command).await,
        Command::Workspace(command) => workspace::manage(global, command).await,
        Command::Snapshot(snapshot) => snapshot_tool(global, snapshot).await,
        Command::Act(act) => {
            let mut stdin = std::io::stdin();
            let terminal = stdin.is_terminal();
            let mut arguments =
                steps::arguments(&act.step, &mut stdin, terminal).map_err(Failure::usage)?;
            let mut until = Map::new();
            put(&mut until, "load", act.until_load.then_some(true));
            put(&mut until, "role", act.until_role);
            put(&mut until, "name", act.until_name);
            put(&mut until, "text", act.until_text);
            put(&mut until, "url", act.until_url);
            put(&mut until, "gone", act.until_gone);
            if !until.is_empty() {
                arguments.insert("until".to_owned(), Value::Object(until));
            }
            put(&mut arguments, "tab", act.tab);
            put(&mut arguments, "observe", act.observe);
            put(&mut arguments, "max_chars", act.max_chars);
            let approval = match act.approval_file {
                Some(path) => Some(approval_from(&path)?),
                None => act.approval,
            };
            put(&mut arguments, "approval", approval);
            tool(global, ToolName::Act, act.call.call_id, arguments, None).await
        }
        Command::Find(find) => {
            let mut arguments = Map::new();
            put(&mut arguments, "ref", find.scope);
            put(&mut arguments, "text", find.text);
            put(&mut arguments, "role", find.role);
            put(&mut arguments, "limit", find.limit);
            put(&mut arguments, "tab", find.tab);
            tool(global, ToolName::Find, find.call.call_id, arguments, None).await
        }
        Command::Extract(extract) => extract_tool(global, extract).await,
        Command::RequestHelp(help) => {
            let mut arguments = Map::new();
            put(&mut arguments, "reason", help.reason);
            put(&mut arguments, "message", help.message);
            put(&mut arguments, "request_id", help.status);
            tool(
                global,
                ToolName::RequestHelp,
                help.call.call_id,
                arguments,
                None,
            )
            .await
        }
        Command::State => plane::state(global).await,
        Command::Control(control) => plane::control(global, control).await,
        Command::LiveToken(live) => plane::live_token(global, live).await,
        Command::Preflight(preflight) => plane::preflight(global, preflight).await,
        Command::Approvals => plane::approvals(global).await,
        Command::Approve(approve) => plane::approve(global, approve).await,
        Command::Events(events) => plane::events(global, events).await,
        Command::Trace(trace) => plane::trace(global, trace).await,
        Command::Screenshot(screenshot) => plane::screenshot(global, screenshot).await,
        Command::Cancel { call_id } => cancel(global, call_id).await,
        Command::Info => info(global).await,
        Command::Health { ready } => health(global, ready).await,
        Command::Mcp { management: false } => mcp(global).await,
        Command::Mcp { management: true } => management::serve(global).await,
    }
}

/// The approval token in a file that holds it and nothing else, as `approve --out` writes it.
fn approval_from(path: &std::path::Path) -> Result<String, Failure> {
    let token = std::fs::read_to_string(path).map_err(|error| {
        Failure::usage(format!(
            "cannot read the approval file {}: {error}",
            path.display()
        ))
    })?;
    let token = token.trim();
    if token.is_empty() || token.contains(char::is_whitespace) {
        return Err(Failure::usage(format!(
            "the approval file {} does not hold one token",
            path.display()
        )));
    }
    Ok(token.to_owned())
}

/// Sets `key` when the flag was given; a flag overrides the same key of JSON input.
pub(crate) fn put(arguments: &mut Map<String, Value>, key: &str, value: Option<impl Into<Value>>) {
    if let Some(value) = value {
        arguments.insert(key.to_owned(), value.into());
    }
}

pub(crate) fn endpoint(global: &Global, socket: Socket) -> Result<Endpoint, Failure> {
    if let Some(address) = &global.tcp {
        let token = match &global.token_file {
            Some(path) => Some(Token::from_file(path)?),
            None => std::env::var("BUDEUL_BROWSER_TOKEN")
                .ok()
                .filter(|token| !token.trim().is_empty())
                .map(|token| Token::new(&token)),
        };
        return Ok(Endpoint::tcp(address, token)?);
    }
    if let Some(path) = &global.socket {
        return Ok(Endpoint::Unix(path.clone()));
    }
    let name = match socket {
        Socket::Agent => "agent.sock",
        Socket::Control => "control.sock",
    };
    if let (Some(dir), Some(id)) = (&global.run_dir, &global.workspace) {
        return workspace::server_socket(dir, id, name).map(Endpoint::Unix);
    }
    if global.profile.is_some() || global.workspace.is_some() {
        return desktop_endpoint(global, name);
    }
    let dir = match &global.run_dir {
        Some(dir) => dir.clone(),
        None => nb_cli::profiles::default_run_dir()
            .map_err(|error| Failure::usage(error.to_string()))?,
    };
    Ok(Endpoint::Unix(dir.join(name)))
}

/// Resolve a named desktop workspace, never the server fallback or an arbitrary socket.
fn desktop_endpoint(global: &Global, name: &str) -> Result<Endpoint, Failure> {
    let profile = global
        .profile
        .as_deref()
        .unwrap_or(nb_cli::profiles::DEFAULT);
    let id = global.workspace.clone().unwrap_or_default();
    nb_cli::profiles::Profile::existing(profile)
        .and_then(|profile| profile.workspace(&id))
        .and_then(|paths| paths.socket(name))
        .map(Endpoint::Unix)
        .map_err(|error| Failure::usage(error.to_string()))
}

async fn snapshot_tool(global: &Global, snapshot: args::Snapshot) -> Result<Exit, Failure> {
    let mut arguments = Map::new();
    if snapshot.visual {
        arguments.insert("visual".into(), json!(true));
    }
    put(&mut arguments, "tab", snapshot.tab);
    put(&mut arguments, "ref", snapshot.scope);
    put(&mut arguments, "mode", snapshot.mode);
    put(&mut arguments, "max_chars", snapshot.max_chars);
    put(&mut arguments, "snapshot_id", snapshot.continued);
    put(&mut arguments, "offset", snapshot.offset);
    tool(
        global,
        ToolName::Snapshot,
        snapshot.call.call_id,
        arguments,
        snapshot.save,
    )
    .await
}

async fn extract_tool(global: &Global, extract: args::Extract) -> Result<Exit, Failure> {
    let mut arguments = Map::new();
    if extract.file_id.is_some() && extract.save.is_none() && !global.json {
        return Err(Failure::usage(
            "use --save FILE or --json for the file contents",
        ));
    }
    put(&mut arguments, "file_id", extract.file_id);
    put(&mut arguments, "origin", extract.origin);
    put(&mut arguments, "cookie_name", extract.cookie_name);
    put(&mut arguments, "what", extract.what);
    put(&mut arguments, "ref", extract.scope);
    put(&mut arguments, "max_chars", extract.max_chars);
    put(&mut arguments, "offset", extract.offset);
    put(&mut arguments, "tab", extract.tab);
    tool(
        global,
        ToolName::Extract,
        extract.call.call_id,
        arguments,
        extract.save,
    )
    .await
}

async fn tool(
    global: &Global,
    tool: ToolName,
    call_id: Option<String>,
    arguments: Map<String, Value>,
    save: Option<std::path::PathBuf>,
) -> Result<Exit, Failure> {
    let endpoint = endpoint(global, Socket::Agent)?;
    let call_id = match call_id {
        Some(id) => CallId::try_from(id),
        None => new_call_id("cli"),
    }
    .map_err(Failure::usage)?;
    let arguments = Value::Object(arguments);
    // Checked here so that an error names the caller's steps, not a column of the request.
    nb_cli::shape::arguments(tool, &arguments)
        .map_err(|error| Failure::usage(error.to_string()))?;
    let answer = endpoint.call_tool(tool, call_id, "cli", arguments).await?;
    let path = format!("/v1/tools/{}", tool.as_str());
    let outcome = Outcome::of(&answer, &path);
    if global.json {
        print(&String::from_utf8_lossy(&answer.body))?;
    }
    match outcome {
        Outcome::Tool(reply) => {
            if let Some(path) = save
                && reply.ok
            {
                use base64::{Engine as _, engine::general_purpose::STANDARD};
                use nb_api::tools::Attachment;
                use std::os::unix::fs::OpenOptionsExt;
                let Some(
                    Attachment::File {
                        base64: encoded, ..
                    }
                    | Attachment::Image { base64: encoded },
                ) = reply.attachment
                else {
                    return Err(Failure::unreachable("missing attachment"));
                };
                let bytes = STANDARD
                    .decode(encoded)
                    .map_err(|_| Failure::unreachable("invalid attachment"))?;
                let mut output = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&path)
                    .map_err(|e| {
                        Failure::usage(format!("cannot create {}: {e}", path.display()))
                    })?;
                output
                    .write_all(&bytes)
                    .map_err(|e| Failure(Exit::ToolFailed, e.to_string()))?;
            }
            if global.styled() {
                print(&output::tool(&reply.text, reply.ok))?;
            } else if !global.json {
                print(&reply.text)?;
            }
            Ok(if reply.ok { Exit::Ok } else { Exit::ToolFailed })
        }
        Outcome::Invalid(message) => Err(Failure(Exit::Usage, message)),
        Outcome::Refused(message) => Err(Failure::unreachable(message)),
    }
}

/// Writes `text` to stdout as it is, ending it with a line break if it has none.
pub(crate) fn print(text: &str) -> Result<(), Failure> {
    let mut out = std::io::stdout().lock();
    out.write_all(text.as_bytes())
        .and_then(|()| {
            if text.ends_with('\n') {
                Ok(())
            } else {
                out.write_all(b"\n")
            }
        })
        .and_then(|()| out.flush())
        .map_err(|error| Failure::unreachable(format!("cannot write the output: {error}")))
}

/// Sends a call that answers at once: a POST of `body`, or a GET without one.
pub(crate) async fn request(
    global: &Global,
    socket: Socket,
    path: &str,
    body: Option<Value>,
) -> Result<Answer, Failure> {
    let endpoint = endpoint(global, socket)?;
    Ok(match body {
        Some(body) => endpoint.post(path, body.to_string().into_bytes()).await,
        None => endpoint.get(path).await,
    }?)
}

/// Prints the body as it came, for `--json`.
fn print_json(global: &Global, answer: &Answer) -> Result<(), Failure> {
    if global.json {
        print(&String::from_utf8_lossy(&answer.body))?;
    }
    Ok(())
}

/// The failure for an answer other than 200: 400 is a bad argument; 409 (the state does not
/// allow it) and a 404 with the daemon's error (no such approval or trace) say that the daemon
/// answered and it did not happen; anything else is a refusal.
pub(crate) fn refused(answer: &Answer, path: &str) -> Failure {
    let message = refusal(answer, path);
    let daemons_own = serde_json::from_slice::<nb_api::ErrorResponse>(&answer.body).is_ok();
    match answer.status {
        StatusCode::BAD_REQUEST => Failure::usage(message),
        StatusCode::CONFLICT => Failure(Exit::ToolFailed, message),
        StatusCode::NOT_FOUND if daemons_own => Failure(Exit::ToolFailed, message),
        _ => Failure::unreachable(message),
    }
}

pub(crate) fn decode<T: DeserializeOwned>(answer: &Answer, path: &str) -> Result<T, Failure> {
    serde_json::from_slice(&answer.body).map_err(|error| {
        Failure::unreachable(format!(
            "the daemon answered {path} with a body this client cannot read: {error}"
        ))
    })
}

async fn cancel(global: &Global, call_id: Option<String>) -> Result<Exit, Failure> {
    let path = "/v1/cancel";
    let body = match call_id {
        Some(id) => json!({ "call_id": id }),
        None => json!({}),
    };
    let answer = request(global, Socket::Control, path, Some(body)).await?;
    if !answer.status.is_success() {
        return Err(refused(&answer, path));
    }
    print_json(global, &answer)?;
    if !global.json {
        let cancelled: CancelResponse = decode(&answer, path)?;
        let ids: Vec<String> = cancelled
            .cancelled
            .iter()
            .map(ToString::to_string)
            .collect();
        print(&if ids.is_empty() {
            "nothing was running".to_owned()
        } else {
            format!("cancelled {}", ids.join(", "))
        })?;
    }
    Ok(Exit::Ok)
}

async fn info(global: &Global) -> Result<Exit, Failure> {
    let path = "/v1/info";
    let answer = request(global, Socket::Control, path, None).await?;
    if !answer.status.is_success() {
        return Err(refused(&answer, path));
    }
    print_json(global, &answer)?;
    if !global.json {
        let info: InfoResponse = decode(&answer, path)?;
        let text = info_text(&info);
        if global.styled() {
            print(&output::fields(&text))?;
        } else {
            print(&text)?;
        }
    }
    Ok(Exit::Ok)
}

fn info_text(info: &InfoResponse) -> String {
    let daemon = &info.daemon;
    let browser = &info.browser;
    let mut text = format!(
        "daemon     budeul-browserd {}, up {}\nbrowser    ",
        daemon.version,
        Elapsed(daemon.uptime_ms)
    );
    // Writing to a String cannot fail.
    if let Some(version) = &browser.version {
        let _ = write!(
            text,
            "{}, protocol {}, ",
            version.product, version.protocol_version
        );
    }
    let _ = write!(text, "{}", browser.status);
    if let Some(pid) = browser.pid {
        let _ = write!(text, ", pid {pid}");
    }
    if let Some(uptime_ms) = browser.uptime_ms {
        let _ = write!(text, ", up {}", Elapsed(uptime_ms));
    }
    let _ = write!(
        text,
        ", {} restarts\nscreen     {}\nlanguage   {}\ntime zone  {}\n",
        browser.restarts, info.screen, info.language, info.time_zone
    );
    text
}

/// `/healthz` answers whenever the daemon serves; `/readyz` only when the browser runs, else 503.
async fn health(global: &Global, ready: bool) -> Result<Exit, Failure> {
    let path = if ready { "/readyz" } else { "/healthz" };
    let answer = request(global, Socket::Agent, path, None).await?;
    let ok = match (ready, answer.status) {
        (_, StatusCode::OK) => true,
        (true, StatusCode::SERVICE_UNAVAILABLE) => false,
        _ => return Err(Failure::unreachable(refusal(&answer, path))),
    };
    let health: HealthResponse = decode(&answer, path)?;
    let running = health.browser == BrowserStatus::Running;
    if health.ok != ok || (ready && running != ok) {
        return Err(Failure::unreachable(format!(
            "inconsistent response to {path}: HTTP {}, ok {}, browser {}",
            answer.status, health.ok, health.browser
        )));
    }
    print_json(global, &answer)?;
    if !global.json {
        let word = match (ready, ok) {
            (false, _) => "ok",
            (true, true) => "ready",
            (true, false) => "not ready",
        };
        if global.styled() {
            let tone = output::status(word);
            let browser = output::status(&health.browser.to_string());
            print(&format!(
                "{tone}● {word}{tone:#}  browser {browser}{}{browser:#}",
                health.browser
            ))?;
        } else {
            print(&format!("{word}, browser {}", health.browser))?;
        }
    }
    Ok(if ok { Exit::Ok } else { Exit::ToolFailed })
}

async fn mcp(global: &Global) -> Result<Exit, Failure> {
    if global.tcp.is_some() {
        return Err(Failure::usage(
            "mcp talks to the agent socket only; leave out --tcp (or unset BUDEUL_BROWSER_TCP)",
        ));
    }
    let endpoint = endpoint(global, Socket::Agent)?;
    if (global.profile.is_some() || global.workspace.is_some())
        && let Endpoint::Unix(socket) = &endpoint
        && !socket.exists()
    {
        return Err(Failure::unreachable("the selected workspace is closed"));
    }
    let stdin = tokio::io::BufReader::new(tokio::io::stdin());
    nb_cli::mcp::serve(endpoint, stdin, tokio::io::stdout())
        .await
        .map_err(|error| Failure::unreachable(format!("mcp stopped: {error}")))?;
    Ok(Exit::Ok)
}
