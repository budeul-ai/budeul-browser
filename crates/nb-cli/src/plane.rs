//! The control commands: state, control, live tokens, preflight, approvals, events, traces and
//! screenshots. They go to the control socket, or to `--tcp` with the control token. What they
//! print is written here from the daemon's types; every string that came from a page or a
//! person goes through `nb_api`'s `PageText` or `Quoted` (or a `Display` of `nb_api` that
//! does), so a page cannot write control characters or bidirectional marks to the terminal.

use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::{IsTerminal, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use nb_api::control::{
    ApprovalRequest, ControlRequest, ControlState, DaemonEvent, LiveTokenRequest,
    LiveTokenResponse, MAX_NOTE_CHARS, PreflightResponse, PreflightVerdict, StateResponse,
    TraceRecord, WaitingApprovals,
};
use nb_api::tools::{StepOutcome, StepStatus};
use nb_api::{CallId, Elapsed, PageText, Quoted, Utc};
use nb_cli::client::{Answer, StreamItem};
use nb_cli::reply::new_call_id;
use nb_cli::shape;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::args::{Approve, Control, Events, Global, LiveToken, Preflight, Screenshot, Trace};
use crate::{
    Exit, Failure, Socket, decode, desktop_endpoint, endpoint, print, put, refused, request,
};

/// The name a value of the daemon's types has on the wire, such as `sign_in`.
pub(crate) fn wire<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(name)) => name,
        _ => String::from("?"),
    }
}

/// A body built from the flags, read as the daemon's type `T` first, so that a bad value is
/// named without a position in a text the caller never wrote (`nb_cli::shape`).
fn shaped<T: DeserializeOwned>(body: Map<String, Value>) -> Result<Value, Failure> {
    let body = Value::Object(body);
    shape::typed::<T>(&body).map_err(|error| Failure::usage(error.to_string()))?;
    Ok(body)
}

/// Sends a control request and fails on any status but 200.
async fn ask(global: &Global, path: &str, body: Option<Value>) -> Result<Answer, Failure> {
    let answer = request(global, Socket::Control, path, body).await?;
    if answer.status.is_success() {
        Ok(answer)
    } else {
        Err(refused(&answer, path))
    }
}

/// Prints the body as it came (`--json`) or the text `render` makes of it.
fn show<T: serde::de::DeserializeOwned>(
    global: &Global,
    answer: &Answer,
    path: &str,
    render: impl FnOnce(&T) -> String,
) -> Result<(), Failure> {
    if global.json {
        return print(&String::from_utf8_lossy(&answer.body));
    }
    let value: T = decode(answer, path)?;
    print(&render(&value))
}

pub async fn state(global: &Global) -> Result<Exit, Failure> {
    let path = "/v1/state";
    let answer = ask(global, path, None).await?;
    show(global, &answer, path, render_state(global))?;
    Ok(Exit::Ok)
}

/// Change control or check and reclaim a local desktop handoff.
pub async fn control(global: &Global, control: Control) -> Result<Exit, Failure> {
    let action = control.action.as_str();
    if control.live_token.is_some() && action != "take" {
        return Err(Failure::usage("--live-token goes with take only"));
    }
    if action == "reclaim" {
        return reclaim(global, control).await;
    }
    if control.note.is_some() && action != "release" {
        return Err(Failure::usage("--note goes with release or reclaim only"));
    }
    let mut body = Map::new();
    put(&mut body, "by", control.by);
    put(&mut body, "note", control.note);
    put(&mut body, "live_token", control.live_token);
    let path = format!("/v1/control/{action}");
    let answer = ask(global, &path, Some(shaped::<ControlRequest>(body)?)).await?;
    show(global, &answer, &path, render_state(global))?;
    Ok(Exit::Ok)
}

#[derive(Deserialize)]
struct NativeControl {
    control: ControlState,
    generation: CallId,
    turn: u32,
}

#[derive(Deserialize)]
struct Ownership {
    control: ControlState,
}

/// A missing or malformed response cannot confirm ownership. In particular, a
/// timed out release may already have completed, so a retry is not safe.
fn desktop_reply<T: DeserializeOwned>(
    answer: Result<Answer, nb_cli::client::ClientError>,
    path: &str,
) -> Result<T, Failure> {
    let result = answer.map_err(Failure::from).and_then(|answer| {
        if answer.status != hyper::StatusCode::OK {
            return Err(refused(&answer, path));
        }
        serde_json::from_slice(&answer.body)
            .map_err(|_| Failure::unreachable(format!("invalid desktop control state from {path}")))
    });
    result.map_err(|Failure(exit, reason)| {
        Failure(
            exit,
            format!("{reason}. Check control in the selected desktop workspace before continuing."),
        )
    })
}

/// Never fall back to an unguarded release, even if a different daemon answers
/// at the same desktop socket between our read and the handoff.
async fn reclaim(global: &Global, control: Control) -> Result<Exit, Failure> {
    const NATIVE: &str = "/v1/desktop/native";
    const RELEASE: &str = "/v1/control/release";
    if global.socket.is_some() || global.run_dir.is_some() || global.tcp.is_some() {
        return Err(Failure::usage(
            "control reclaim requires a local desktop workspace. It cannot use --socket, \
             --run-dir, --tcp or their environment variables.",
        ));
    }
    if control.by.as_deref().is_some_and(|by| by != "agent") {
        return Err(Failure::usage("control reclaim always uses --by agent"));
    }
    if control
        .note
        .as_deref()
        .is_some_and(|note| note.trim().chars().count() > MAX_NOTE_CHARS)
    {
        return Err(Failure::usage(format!(
            "--note accepts at most {MAX_NOTE_CHARS} characters"
        )));
    }
    let desktop = desktop_endpoint(global, "control.sock").map_err(|Failure(exit, reason)| {
        Failure(
            exit,
            format!(
                "cannot select the desktop workspace: {reason}. Check --profile and --workspace."
            ),
        )
    })?;
    let current: NativeControl = desktop_reply(desktop.get(NATIVE).await, NATIVE)?;
    match current.control {
        ControlState::Agent => {}
        ControlState::Human => {
            if current.turn == 0 {
                return Err(Failure::unreachable(
                    "invalid desktop control turn for human",
                ));
            }
            let body = ControlRequest {
                by: Some("agent".to_owned()),
                note: control.note,
                live_token: None,
            };
            let answer = desktop
                .release_native(
                    &current.generation,
                    current.turn,
                    json!(body).to_string().into_bytes(),
                )
                .await;
            let state: Ownership = desktop_reply(answer, RELEASE)?;
            if state.control != ControlState::Agent {
                return Err(Failure(
                    Exit::ToolFailed,
                    format!(
                        "control changed to {}. Check the workspace before continuing.",
                        state.control
                    ),
                ));
            }
        }
        ControlState::HelpRequested => {
            return Err(Failure(
                Exit::ToolFailed,
                "help requested. Wait for the person to finish the handoff.".to_owned(),
            ));
        }
        ControlState::Paused => {
            return Err(Failure(
                Exit::ToolFailed,
                "the agent is paused. Wait for the user to resume it.".to_owned(),
            ));
        }
    }
    let reclaimed = current.control == ControlState::Human;
    if global.json {
        print(&json!({"control": "agent", "reclaimed": reclaimed}).to_string())?;
    } else if reclaimed {
        global.success(
            "Control returned to the agent. Run snapshot on the same tab before continuing.",
        )?;
    } else {
        global.success(
            "The agent already has control. Run snapshot on the same tab before continuing.",
        )?;
    }
    Ok(Exit::Ok)
}

fn render_state(global: &Global) -> fn(&StateResponse) -> String {
    if global.styled() {
        crate::output::state
    } else {
        state_text
    }
}

/// The state, one fact per line.
pub fn state_text(state: &StateResponse) -> String {
    let mut text = format!("control    {}", state.control);
    // Writing to a String cannot fail.
    if let Some(holder) = &state.holder {
        let _ = write!(text, ", held by {}", PageText(holder));
    }
    if let Some(token) = state.holder_live_token {
        let _ = write!(text, " (live token {})", token.0);
    }
    let _ = writeln!(text, " since {} UTC", Utc(state.since_ms));
    if let Some(help) = &state.help {
        let _ = writeln!(
            text,
            "help       {}: {} (asked {} UTC)",
            wire(&help.reason),
            Quoted(&help.message),
            Utc(help.requested_at_ms)
        );
    }
    let _ = writeln!(text, "browser    {}", state.browser);
    if state.tabs.is_empty() {
        text.push_str("tabs       none\n");
    }
    for (index, tab) in state.tabs.iter().enumerate() {
        let _ = writeln!(
            text,
            "{}{}{} {} · {}",
            if index == 0 {
                "tabs       "
            } else {
                "           "
            },
            tab.id,
            if tab.active { " (active)" } else { "" },
            Quoted(&tab.title),
            PageText(&tab.url)
        );
    }
    if let Some(span) = &state.last_human {
        let _ = writeln!(text, "last       {span}");
    }
    text
}

/// A new file only its owner may read, opened before the daemon is asked, so that a file that
/// cannot be written costs no token.
struct SecretFile {
    path: PathBuf,
    file: Option<File>,
}

impl SecretFile {
    fn create(path: &Path) -> Result<Self, Failure> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(|error| {
                Failure::usage(format!("cannot create {}: {error}", path.display()))
            })?;
        Ok(Self {
            path: path.to_owned(),
            file: Some(file),
        })
    }

    fn write(mut self, bytes: &[u8]) -> Result<(), Failure> {
        let mut file = self
            .file
            .take()
            .ok_or_else(|| Failure::usage("written twice"))?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|error| {
                let _ = std::fs::remove_file(&self.path);
                Failure::unreachable(format!("cannot write {}: {error}", self.path.display()))
            })
    }
}

impl Drop for SecretFile {
    /// A file that was never written (the daemon refused) is removed again.
    fn drop(&mut self) {
        if self.file.is_some() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Prints a token, or writes it to `out`: the answer's other fields go to stdout then (with
/// `--json`, the body without the token), else to stderr, so that stdout holds the token alone.
fn hand_over(
    global: &Global,
    answer: &Answer,
    token: &str,
    about: &str,
    out: Option<SecretFile>,
) -> Result<(), Failure> {
    let Some(out) = out else {
        if global.json {
            return print(&String::from_utf8_lossy(&answer.body));
        }
        eprintln!("{about}");
        return print(token);
    };
    let path = out.path.clone();
    out.write(format!("{token}\n").as_bytes())?;
    if global.json {
        let mut body: Value = serde_json::from_slice(&answer.body).unwrap_or(Value::Null);
        if let Some(fields) = body.as_object_mut() {
            fields.remove("token");
        }
        return print(&body.to_string());
    }
    print(&format!("{about} · the token is in {}", path.display()))
}

pub async fn live_token(global: &Global, live: LiveToken) -> Result<Exit, Failure> {
    if live.role == "revoke" {
        return revoke_live_token(global, live).await;
    }
    if live.id.is_some() {
        return Err(Failure::usage(
            "an id goes with revoke only; a new token takes viewer or controller and --label",
        ));
    }
    let Some(label) = live.label else {
        return Err(Failure::usage(
            "a new live token needs --label: who or what it is for",
        ));
    };
    let out = live
        .secret
        .out
        .as_deref()
        .map(SecretFile::create)
        .transpose()?;
    let mut body = Map::new();
    put(&mut body, "role", Some(live.role));
    put(&mut body, "label", Some(label));
    put(&mut body, "ttl_s", live.ttl);
    let path = "/v1/live-tokens";
    let answer = ask(global, path, Some(shaped::<LiveTokenRequest>(body)?)).await?;
    let token: LiveTokenResponse = decode(&answer, path)?;
    let about = format!(
        "live token {} · {} · {} · opens connections until {} UTC",
        token.id.0,
        wire(&token.role),
        Quoted(&token.label),
        Utc(token.expires_at_ms)
    );
    hand_over(global, &answer, &token.token, &about, out)?;
    Ok(Exit::Ok)
}

/// `live-token revoke ID`: `DELETE /v1/live-tokens/{id}`, then the state as `state` prints it.
async fn revoke_live_token(global: &Global, live: LiveToken) -> Result<Exit, Failure> {
    let Some(id) = live.id else {
        return Err(Failure::usage(
            "revoke needs the id of the live token, as live-token and state print it",
        ));
    };
    if live.label.is_some() || live.ttl.is_some() || live.secret.out.is_some() {
        return Err(Failure::usage(
            "revoke takes the id only: --label, --ttl and --out go with a new token",
        ));
    }
    let path = format!("/v1/live-tokens/{id}");
    let answer = endpoint(global, Socket::Control)?.delete(&path).await?;
    if !answer.status.is_success() {
        return Err(refused(&answer, &path));
    }
    show(global, &answer, &path, |state: &StateResponse| {
        format!("revoked live token {id}\n{}", render_state(global)(state))
    })?;
    Ok(Exit::Ok)
}

/// `approvals`: `GET /v1/approvals`, one line per approval that waits.
pub async fn approvals(global: &Global) -> Result<Exit, Failure> {
    let path = "/v1/approvals";
    let answer = ask(global, path, None).await?;
    show(global, &answer, path, |waiting: &WaitingApprovals| {
        let text = approvals_text(waiting);
        if global.styled() && !waiting.approvals.is_empty() {
            crate::output::records(&text)
        } else {
            text
        }
    })?;
    Ok(Exit::Ok)
}

/// One line per approval: its id, whether a person approved it, until when it waits, and the
/// facts as a result shows them.
pub fn approvals_text(waiting: &WaitingApprovals) -> String {
    if waiting.approvals.is_empty() {
        return String::from("no approval waits\n");
    }
    let mut text = String::new();
    for approval in &waiting.approvals {
        let id = approval
            .facts
            .facts
            .approval_id
            .map_or_else(|| String::from("?"), |id| id.to_string());
        let _ = writeln!(
            text,
            "{id} {} · asked {} UTC · waits until {} UTC · {}",
            if approval.approved {
                "approved, token not used yet"
            } else {
                "waiting"
            },
            Utc(approval.asked_at_ms),
            Utc(approval.expires_at_ms),
            approval.facts
        );
    }
    text
}

pub async fn approve(global: &Global, approve: Approve) -> Result<Exit, Failure> {
    if let Some(call_id) = &approve.call_id {
        CallId::try_from(call_id.clone()).map_err(Failure::usage)?;
    }
    let out = approve
        .secret
        .out
        .as_deref()
        .map(SecretFile::create)
        .transpose()?;
    let mut body = Map::new();
    put(&mut body, "approval_id", Some(approve.approval_id.clone()));
    put(&mut body, "approved_by", Some(approve.by.clone()));
    put(&mut body, "call_id", approve.call_id.clone());
    put(&mut body, "step", approve.step);
    let path = "/v1/approvals";
    let answer = ask(global, path, Some(shaped::<ApprovalRequest>(body)?)).await?;
    let token: nb_api::control::ApprovalResponse = decode(&answer, path)?;
    let mut about = format!(
        "approval {} by {}",
        PageText(&approve.approval_id),
        Quoted(&approve.by)
    );
    if let (Some(call_id), Some(step)) = (&approve.call_id, approve.step) {
        let _ = write!(about, " for step {step} of {call_id}");
    }
    let _ = write!(
        about,
        " · the token opens one step once, until {} UTC",
        Utc(token.expires_at_ms)
    );
    hand_over(global, &answer, &token.token, &about, out)?;
    Ok(Exit::Ok)
}

pub async fn preflight(global: &Global, preflight: Preflight) -> Result<Exit, Failure> {
    let mut stdin = std::io::stdin();
    let terminal = stdin.is_terminal();
    let mut arguments =
        crate::steps::arguments(&preflight.step, &mut stdin, terminal).map_err(Failure::usage)?;
    put(&mut arguments, "tab", preflight.tab);
    let arguments = Value::Object(arguments);
    shape::act(&arguments).map_err(|error| Failure::usage(error.to_string()))?;
    let call_id = match preflight.call_id {
        Some(id) => CallId::try_from(id),
        None => new_call_id("cli"),
    }
    .map_err(Failure::usage)?;
    let path = "/v1/preflight";
    let body = json!({"call_id": call_id, "arguments": arguments});
    let answer = ask(global, path, Some(body)).await?;
    show(global, &answer, path, |preflight| {
        let text = preflight_text(preflight);
        if global.styled() {
            crate::output::records(&text)
        } else {
            text
        }
    })?;
    Ok(Exit::Ok)
}

/// One line per step: its number, the verdict, the approval id to approve, the facts.
pub fn preflight_text(preflight: &PreflightResponse) -> String {
    let mut text = String::new();
    for step in &preflight.steps {
        let verdict = match step.verdict {
            PreflightVerdict::Allowed => "allowed",
            PreflightVerdict::ApprovalRequired => "approval_required",
            PreflightVerdict::Denied => "denied",
            PreflightVerdict::Unknown => "unknown",
        };
        let _ = write!(text, "{} {verdict}", step.facts.facts.step);
        if let Some(id) = step.facts.facts.approval_id {
            let _ = write!(text, " {id}");
        }
        let _ = write!(text, " · {}", step.facts);
        if let Some(why) = &step.why {
            let _ = write!(text, " · {}", PageText(why));
        }
        text.push('\n');
    }
    text
}

pub async fn events(global: &Global, events: Events) -> Result<Exit, Failure> {
    let path = "/v1/events";
    let endpoint = endpoint(global, Socket::Control)?;
    let mut stream = match endpoint.events().await? {
        Ok(stream) => stream,
        Err(answer) => return Err(refused(&answer, path)),
    };
    let deadline = events
        .timeout
        .map(|seconds| tokio::time::Instant::now() + Duration::from_secs(seconds));
    let mut seen = 0;
    loop {
        let next = match deadline {
            Some(deadline) => {
                if let Ok(next) = tokio::time::timeout_at(deadline, stream.next()).await {
                    next
                } else {
                    global.error("the time given with --timeout is up");
                    return Ok(Exit::ToolFailed);
                }
            }
            None => stream.next().await,
        };
        match next? {
            None => {
                return Err(Failure::unreachable(
                    "the daemon ended the event stream (it is stopping)",
                ));
            }
            Some(StreamItem::Comment(comment)) => {
                if comment == "subscribed" {
                    eprintln!("budeul-browser: subscribed to the events of {endpoint}");
                }
            }
            Some(StreamItem::Event { name, data }) => {
                print(&if global.json {
                    data
                } else {
                    let text = event_line(&name, &data);
                    if global.styled() {
                        crate::output::records(&text)
                    } else {
                        text
                    }
                })?;
                seen += 1;
                if events.count.is_some_and(|count| seen >= count)
                    || events.until.as_deref() == Some(name.as_str())
                {
                    return Ok(Exit::Ok);
                }
            }
        }
    }
}

/// An event as one line, its time of day (UTC) first. An event this build does not know is
/// shown by its type and its data, escaped.
pub fn event_line(name: &str, data: &str) -> String {
    let Ok(event) = serde_json::from_str::<DaemonEvent>(data) else {
        return format!("{} {}", PageText(name), PageText(data));
    };
    let at = |at_ms: u64| Utc(at_ms).time().to_string();
    match &event {
        DaemonEvent::HelpRequested {
            reason,
            message,
            at_ms,
        } => format!(
            "{} help_requested {}: {}",
            at(*at_ms),
            wire(reason),
            Quoted(message)
        ),
        DaemonEvent::ControlChanged {
            from,
            to,
            by,
            reason,
            at_ms,
        } => {
            let by = by
                .as_ref()
                .map_or_else(String::new, |by| format!(" by {}", PageText(by)));
            format!(
                "{} control_changed {} -> {}{by} ({})",
                at(*at_ms),
                state_word(*from),
                state_word(*to),
                wire(reason)
            )
        }
        DaemonEvent::ApprovalNeeded {
            call_id,
            facts,
            at_ms,
        } => {
            let id = facts
                .facts
                .approval_id
                .map_or_else(|| String::from("-"), |id| id.to_string());
            format!(
                "{} approval_needed {id} for step {} of {call_id}: {facts}",
                at(*at_ms),
                facts.facts.step
            )
        }
        DaemonEvent::BrowserRestarted { restarts, at_ms } => {
            format!("{} browser_restarted ({restarts} restarts)", at(*at_ms))
        }
        DaemonEvent::InputChanged {
            request_id,
            workspace,
            at_ms,
        } => format!(
            "{} input_changed {} in {workspace}",
            at(*at_ms),
            PageText(request_id)
        ),
        DaemonEvent::Lagged { missed, at_ms } => {
            format!("{} lagged: {missed} events were missed", at(*at_ms))
        }
    }
}

/// A state as one word, as the wire names it.
fn state_word(state: ControlState) -> String {
    wire(&state)
}

pub async fn trace(global: &Global, trace: Trace) -> Result<Exit, Failure> {
    let call_id = CallId::try_from(trace.call_id).map_err(Failure::usage)?;
    let files = [
        (nb_api::control::TRACE_BEFORE, trace.before.as_deref()),
        (nb_api::control::TRACE_AFTER, trace.after.as_deref()),
    ];
    let files = files
        .into_iter()
        .filter_map(|(name, path)| Some((name, SecretFile::create(path?))))
        .map(|(name, file)| file.map(|file| (name, file)))
        .collect::<Result<Vec<_>, _>>()?;
    let path = format!("/v1/trace/{call_id}");
    let answer = ask(global, &path, None).await?;
    let record: TraceRecord = decode(&answer, &path)?;
    if global.json {
        print(&String::from_utf8_lossy(&answer.body))?;
    } else {
        let text = trace_text(&record);
        if global.styled() {
            print(&crate::output::fields(&text))?;
        } else {
            print(&text)?;
        }
    }
    for (name, file) in files {
        if !record.screenshots.iter().any(|kept| kept == name) {
            return Err(Failure(
                Exit::ToolFailed,
                format!("the trace of {call_id} has no {name}"),
            ));
        }
        let picture_path = format!("{path}/{name}");
        let answer = ask(global, &picture_path, None).await?;
        file.write(&answer.body)?;
    }
    Ok(Exit::Ok)
}

/// A trace record: who, when, from where to where, each step as the act's result had it, the
/// error and the pictures kept.
pub fn trace_text(record: &TraceRecord) -> String {
    let mut text = format!("[trace] act {}", record.call_id);
    if let Some(caller) = &record.caller {
        let _ = write!(text, " by {}", PageText(caller));
    }
    let _ = writeln!(
        text,
        " · started {} UTC · took {}",
        Utc(record.started_at_ms),
        Elapsed(record.elapsed_ms)
    );
    let _ = writeln!(text, "from {}", PageText(&record.url_before));
    let _ = writeln!(text, "to   {}", PageText(&record.url_after));
    for (index, outcome) in record.steps.iter().enumerate() {
        let _ = writeln!(text, "{} {}", index + 1, step_line(outcome));
    }
    if let Some(error) = &record.error {
        let _ = writeln!(text, "error: {error}");
    }
    if let Some(snapshot) = &record.snapshot_id {
        let _ = writeln!(text, "snapshot {snapshot}");
    }
    let pictures: Vec<String> = record
        .screenshots
        .iter()
        .map(|name| PageText(name).to_string())
        .collect();
    let _ = writeln!(
        text,
        "pictures: {}",
        if pictures.is_empty() {
            String::from("none")
        } else {
            pictures.join(", ")
        }
    );
    text
}

/// A step as the act's text writes it: the step, how it went, its receipts.
fn step_line(outcome: &StepOutcome) -> String {
    let mut line = outcome.step.to_string();
    match (&outcome.status, &outcome.error) {
        (StepStatus::Failed, Some(error)) => {
            let _ = write!(line, " failed: {error}");
        }
        (StepStatus::Failed, None) => line.push_str(" failed"),
        (StepStatus::NotRun, _) => line.push_str(" not run"),
        (StepStatus::Ok, _) => line.push_str(" ok"),
    }
    for (index, receipt) in outcome.receipts.iter().enumerate() {
        line.push_str(if index == 0 { " -> " } else { "; " });
        let _ = write!(line, "{receipt}");
    }
    line
}

pub async fn screenshot(global: &Global, screenshot: Screenshot) -> Result<Exit, Failure> {
    let to_stdout = screenshot.out == Path::new("-");
    if to_stdout && std::io::stdout().is_terminal() {
        return Err(Failure::usage(
            "stdout is a terminal; give --out FILE, or send stdout to a file or a pipe",
        ));
    }
    let file = if to_stdout {
        None
    } else {
        Some(SecretFile::create(&screenshot.out)?)
    };
    let path = match &screenshot.tab {
        Some(tab) => {
            let tab: nb_api::TabId = serde_json::from_value(json!(tab))
                .map_err(|_| Failure::usage(format!("{tab} is not a tab id such as t2")))?;
            format!("/v1/screenshot?tab={tab}")
        }
        None => String::from("/v1/screenshot"),
    };
    let answer = ask(global, &path, None).await?;
    let Some(file) = file else {
        let mut out = std::io::stdout().lock();
        out.write_all(&answer.body)
            .and_then(|()| out.flush())
            .map_err(|error| Failure::unreachable(format!("cannot write the output: {error}")))?;
        return Ok(Exit::Ok);
    };
    file.write(&answer.body)?;
    if !global.json {
        print(&format!(
            "{} bytes of JPEG in {}",
            answer.body.len(),
            screenshot.out.display()
        ))?;
    }
    Ok(Exit::Ok)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_state_says_who_has_the_browser_with_page_strings_escaped() {
        let state: StateResponse = serde_json::from_value(json!({
            "control": "human", "since_ms": 1_796_360_590_250_u64, "holder": "김철수\u{1b}[2J",
            "holder_live_token": 3,
            "help": {"reason": "sign_in", "message": "로그인\n해 주세요", "requested_at_ms": 1_796_360_580_000_u64},
            "browser": "running",
            "tabs": [
                {"id": "t1", "url": "http://127.0.0.1:18080/", "title": "\u{202e}목록", "active": true},
                {"id": "t4", "url": "about:blank", "title": ""}
            ],
            "last_human": {"from_ms": 1_796_360_000_000_u64, "to_ms": 1_796_360_004_000_u64,
                "held": false, "ended": "resume"}
        }))
        .unwrap();
        assert_eq!(
            state_text(&state),
            "control    human, held by 김철수\\u{1b}[2J (live token 3) since 2026-12-04 05:03:10 UTC\n\
             help       sign_in: \"로그인 해 주세요\" (asked 2026-12-04 05:03:00 UTC)\n\
             browser    running\n\
             tabs       t1 (active) \"\\u{202e}목록\" · http://127.0.0.1:18080/\n\
             \x20          t4 \"\" · about:blank\n\
             last       [control] a person had paused the agent from 2026-12-04 04:53:20 to \
             04:53:24 UTC (4 s); every ref from before is gone\n"
        );
        let agent: StateResponse = serde_json::from_value(json!({
            "control": "agent", "since_ms": 0, "browser": "starting"
        }))
        .unwrap();
        assert_eq!(
            state_text(&agent),
            "control    agent since 1970-01-01 00:00:00 UTC\nbrowser    starting\ntabs       none\n"
        );
    }

    #[test]
    fn preflight_lines_name_the_verdict_and_the_id_to_approve() {
        let preflight: PreflightResponse = serde_json::from_value(json!({"steps": [
            {"step": 1, "origin": "http://127.0.0.1:18080", "url": "http://127.0.0.1:18080/guard/shop/checkout.html",
             "title": "주문/결제", "verdict": "allowed"},
            {"step": 2, "origin": "http://127.0.0.1:18080", "url": "http://127.0.0.1:18080/guard/shop/checkout.html",
             "title": "주문/결제", "target": {"role": "button", "name": "결제하기"},
             "category": "payment", "approval_id": "a77",
             "reason": "\"결제하기\" in the target's name (rule payment/final-ko)",
             "verdict": "approval_required"},
            {"step": 3, "origin": "http://127.0.0.1:18080", "url": "http://127.0.0.1:18080/",
             "title": "x", "verdict": "unknown", "why": "step 2 comes first and may change the page\u{7}"}
        ]}))
        .unwrap();
        assert_eq!(
            preflight_text(&preflight),
            "1 allowed · page \"주문/결제\" · http://127.0.0.1:18080\n\
             2 approval_required a77 · payment · button \"결제하기\" · page \"주문/결제\" · \
             http://127.0.0.1:18080 · because \"결제하기\" in the target's name (rule \
             payment/final-ko)\n\
             3 unknown · page \"x\" · http://127.0.0.1:18080 · step 2 comes first and may \
             change the page\\u{7}\n"
        );
    }

    #[test]
    fn events_are_one_line_each_and_unknown_ones_are_escaped() {
        let line = |event: Value| event_line(event["type"].as_str().unwrap(), &event.to_string());
        assert_eq!(
            line(
                json!({"type": "control_changed", "from": "help_requested", "to": "human",
                "by": "김철수\u{202e}", "reason": "take", "at_ms": 1_796_360_590_250_u64})
            ),
            "05:03:10 control_changed help_requested -> human by 김철수\\u{202e} (take)"
        );
        assert_eq!(
            line(
                json!({"type": "control_changed", "from": "human", "to": "agent",
                "reason": "idle", "at_ms": 1_796_360_590_250_u64})
            ),
            "05:03:10 control_changed human -> agent (idle)"
        );
        assert_eq!(
            line(json!({"type": "help_requested", "reason": "two_factor",
                "message": "코드를\n입력해 주세요", "at_ms": 1_796_360_590_250_u64})),
            "05:03:10 help_requested two_factor: \"코드를 입력해 주세요\""
        );
        assert_eq!(
            line(
                json!({"type": "approval_needed", "call_id": "c7", "at_ms": 1_796_360_590_250_u64,
                "facts": {"step": 2, "origin": "http://127.0.0.1:18080", "url": "http://127.0.0.1:18080/",
                    "title": "주문", "category": "payment", "approval_id": "a9"}})
            ),
            "05:03:10 approval_needed a9 for step 2 of c7: payment · page \"주문\" · \
             http://127.0.0.1:18080"
        );
        assert_eq!(
            line(
                json!({"type": "browser_restarted", "restarts": 2, "at_ms": 1_796_360_590_250_u64})
            ),
            "05:03:10 browser_restarted (2 restarts)"
        );
        assert_eq!(
            event_line("brand_new", "{\"say\":\"\u{1b}]0;x\u{7}\"}"),
            "brand_new {\"say\":\"\\u{1b}]0;x\\u{7}\"}"
        );
    }

    #[test]
    fn a_trace_reads_like_the_act_that_made_it() {
        let record: TraceRecord = serde_json::from_value(json!({
            "call_id": "cli-1", "caller": "cli", "started_at_ms": 1_796_360_590_250_u64,
            "elapsed_ms": 1_234, "url_before": "http://127.0.0.1:18080/guard/shop/checkout.html",
            "url_after": "http://127.0.0.1:18080/guard/shop/order-complete.html\u{202e}",
            "steps": [
                {"step": {"do": "click", "ref": "e9"}, "status": "ok", "receipts": [
                    {"type": "approved", "approval_id": "a7", "by": "김철수"},
                    {"type": "navigation", "url": "http://127.0.0.1:18080/guard/shop/order-complete.html", "within_document": false}
                ]},
                {"step": {"do": "click", "ref": "e10"}, "status": "failed",
                 "error": {"code": "stale_ref", "message": "e10 is \u{1b}gone"}},
                {"step": {"do": "back"}, "status": "not_run"}
            ],
            "snapshot_id": "s12", "screenshots": ["before.jpg", "after.jpg"]
        }))
        .unwrap();
        let text = trace_text(&record);
        assert_eq!(
            text,
            "[trace] act cli-1 by cli · started 2026-12-04 05:03:10 UTC · took 1 s\n\
             from http://127.0.0.1:18080/guard/shop/checkout.html\n\
             to   http://127.0.0.1:18080/guard/shop/order-complete.html\\u{202e}\n\
             1 click e9 ok -> approved by \"김철수\" (approval a7); navigation, new document \
             http://127.0.0.1:18080/guard/shop/order-complete.html\n\
             2 click e10 failed: stale_ref: e10 is \\u{1b}gone. The page changed since that ref \
             was issued; use the refs from the newest snapshot.\n\
             3 back not run\n\
             snapshot s12\n\
             pictures: before.jpg, after.jpg\n"
        );
    }
}
