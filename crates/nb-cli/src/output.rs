//! Presentation only. The daemon, MCP and machine-readable stdout never see these styles.
use std::fmt::Write as _;
use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use clap::ColorChoice;
use clap::builder::styling::{AnsiColor, Style, Styles};
use nb_api::control::StateResponse;
use nb_api::{PageChar, PageText, Quoted, Utc, page_char};

use crate::args::Global;

pub const ACCENT: Style = AnsiColor::Cyan.on_default().bold();
pub const GOOD: Style = AnsiColor::Green.on_default();
pub const WARN: Style = AnsiColor::Yellow.on_default();
pub const BAD: Style = AnsiColor::Red.on_default().bold();
pub const DIM: Style = Style::new().dimmed();
pub const BOLD: Style = Style::new().bold();

pub fn styles() -> Styles {
    Styles::styled()
        .header(ACCENT)
        .usage(ACCENT)
        .literal(BOLD)
        .placeholder(AnsiColor::Cyan.on_default())
        .valid(GOOD)
        .invalid(WARN)
        .error(BAD)
}

fn enabled(choice: ColorChoice, tty: bool) -> bool {
    match choice {
        ColorChoice::Always => true,
        ColorChoice::Never => false,
        ColorChoice::Auto => {
            tty && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
                && std::env::var_os("TERM").is_none_or(|v| v != "dumb")
        }
    }
}

impl Global {
    pub fn styled(&self) -> bool {
        !self.json && enabled(self.color, io::stdout().is_terminal())
    }

    // Use for messages only, never data such as a workspace ID or token.
    pub fn success(&self, message: &str) -> Result<(), crate::Failure> {
        if self.styled() {
            crate::print(&format!("{GOOD}✓{GOOD:#} {}", PageText(message)))
        } else {
            crate::print(message)
        }
    }

    pub fn error(&self, message: &str) {
        if !self.json && enabled(self.color, io::stderr().is_terminal()) {
            eprintln!("{BAD}error{BAD:#}  {}", PageText(message));
        } else {
            eprintln!("budeul-browser: {message}");
        }
    }
}

/// Clap exits early on --help or a usage error, before a Global exists. Read
/// only the presentation flags here, never reparse a successful invocation.
pub fn parser_message(error: &clap::Error) -> ExitCode {
    let mut choice = ColorChoice::Auto;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--") => break,
            Some("--json") => {
                choice = ColorChoice::Never;
                break;
            }
            Some("--color") => {
                if let Some(value) = args.next().and_then(|v| v.to_str()?.parse().ok()) {
                    choice = value;
                }
            }
            Some(arg) => {
                if let Some(value) = arg.strip_prefix("--color=").and_then(|v| v.parse().ok()) {
                    choice = value;
                }
            }
            None => {}
        }
    }
    let render = |stream: &mut dyn Write, tty| {
        let message = error.render();
        let styled = enabled(choice, tty);
        // Clap interpolates unknown words into diagnostics. Its ANSI renderer
        // would also pass through escape sequences from those words. Start
        // from plain text for errors and apply only our own styling.
        if error.use_stderr()
            && error.kind() != clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        {
            let plain = message.to_string();
            for line in plain.lines() {
                if styled && let Some(detail) = line.strip_prefix("error:") {
                    writeln!(stream, "{BAD}error:{BAD:#}{}", PageText(detail))?;
                } else if styled && let Some(detail) = line.strip_prefix("Usage:") {
                    writeln!(stream, "{ACCENT}Usage:{ACCENT:#}{}", PageText(detail))?;
                } else {
                    writeln!(stream, "{}", PageText(line))?;
                }
            }
            return Ok(());
        }
        if styled {
            return write!(stream, "{}", message.ansi());
        }
        write!(stream, "{message}")
    };
    let result = if error.use_stderr() {
        render(&mut io::stderr().lock(), io::stderr().is_terminal())
    } else {
        render(&mut io::stdout().lock(), io::stdout().is_terminal())
    };
    if error.exit_code() != 0 {
        ExitCode::from(super::Exit::Usage as u8)
    } else if result.is_err() {
        ExitCode::from(super::Exit::Unreachable as u8)
    } else {
        ExitCode::SUCCESS
    }
}

/// Mark the fields the browser emitted. Do not interpret arbitrary ANSI or
/// markup in a page's title, a field, or a pasted value.
pub fn tool(text: &str, ok: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        let mut rest = body;
        if let Some((tag, after)) = body.split_once(']') {
            let style = match tag {
                "[act" | "[find" | "[extract" if !ok => Some(BAD),
                "[browser" | "[act" | "[find" | "[extract" => Some(ACCENT),
                "[events" | "[scope" | "[view" => Some(DIM),
                "[cut" | "[approval" | "[control" | "[help" | "[dialog" => Some(WARN),
                "[error" | "[blocked" => Some(BAD),
                _ => None,
            };
            if let Some(style) = style {
                let _ = write!(out, "{style}{tag}]{style:#}");
                rest = after;
            }
        }
        highlight_refs(&mut out, rest);
        if body.len() < line.len() {
            out.push('\n');
        }
    }
    out
}

fn highlight_refs(out: &mut String, line: &str) {
    let mut quoted = false;
    let mut escaped = false;
    let mut chars = line.char_indices();
    while let Some((i, ch)) = chars.next() {
        if escaped {
            escaped = false;
        } else if ch == '\\' && quoted {
            escaped = true;
        } else if ch == '"' {
            quoted = !quoted;
        } else if ch == '['
            && !quoted
            && let Some(digits) = chars.as_str().strip_prefix("ref=e")
        {
            let n = digits.bytes().take_while(u8::is_ascii_digit).count();
            if n > 0 && digits[n..].starts_with(']') {
                let end = i + "[ref=e".len() + n + 1;
                let _ = write!(out, "{GOOD}{}{GOOD:#}", &line[i..end]);
                // The marker contains ASCII characters only.
                chars.nth(end - i - 2);
                continue;
            }
        }
        if ch == '\t' || page_char(ch) == PageChar::Plain {
            out.push(ch);
        } else {
            let _ = write!(out, "{}", PageText(&line[i..i + ch.len_utf8()]));
        }
    }
}

/// Events, preflight and approvals start with a timestamp or ID followed
/// by a status. Keep every record on one line, including streamed events.
pub fn records(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, ' ');
        let id = parts.next().unwrap_or_default();
        let word = parts.next().unwrap_or_default();
        let tone = status(word.trim_end_matches([':', ',']));
        let _ = write!(out, "{ACCENT}{id}{ACCENT:#} {tone}{word}{tone:#}");
        if let Some(rest) = parts.next() {
            let _ = write!(out, " {rest}");
        }
        out.push('\n');
    }
    out
}

/// Labelled diagnostic fields have already been rendered by the CLI.
pub fn fields(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let (key, value) = line.split_at(
            line.find("  ")
                .or_else(|| line.find(' '))
                .unwrap_or(line.len()),
        );
        let tone = if key == "error:" { BAD } else { ACCENT };
        let _ = writeln!(out, "{tone}{}{tone:#}{}", PageText(key), PageText(value));
    }
    out
}

pub fn status(word: &str) -> Style {
    match word {
        "agent" | "ready" | "running" | "ok" | "allowed" | "approved" | "installed" => GOOD,
        "human" | "control_changed" => ACCENT,
        "help requested" | "help_requested" | "paused" | "approval_required"
        | "approval_needed" | "waiting" | "not installed" | "starting" | "restarting"
        | "unknown" | "lagged" | "browser_restarted" | "stopping" => WARN,
        "denied" | "error" | "conflict" | "not ready" | "failed" => BAD,
        _ => DIM,
    }
}

pub fn state(state: &StateResponse) -> String {
    let control = state.control;
    let tone = status(&control.to_string());
    let mut text = format!("{BOLD}Control{BOLD:#}   {tone}● {control}{tone:#}");
    if let Some(holder) = &state.holder {
        let _ = write!(text, "  {}", PageText(holder));
    }
    if let Some(id) = state.holder_live_token {
        let _ = write!(text, "  (live token {})", id.0);
    }
    let _ = writeln!(text, "  {DIM}since {} UTC{DIM:#}", Utc(state.since_ms));
    if let Some(help) = &state.help {
        let _ = writeln!(
            text,
            "{WARN}Help{WARN:#}      {}  {}  {DIM}asked {} UTC{DIM:#}",
            super::plane::wire(&help.reason),
            Quoted(&help.message),
            Utc(help.requested_at_ms)
        );
    }
    let browser = status(&state.browser.to_string());
    let _ = writeln!(
        text,
        "{BOLD}Browser{BOLD:#}   {browser}{}{browser:#}",
        state.browser
    );
    if let Some(port) = state.mcp_port {
        let _ = writeln!(text, "{BOLD}MCP{BOLD:#}       127.0.0.1:{port}");
    }
    if let Some(span) = &state.last_human {
        let _ = writeln!(text, "{BOLD}Last{BOLD:#}      {span}");
    }
    let _ = writeln!(
        text,
        "\n{BOLD}Tabs{BOLD:#}  {DIM}{}{DIM:#}",
        state.tabs.len()
    );
    for tab in &state.tabs {
        let (marker, style) = if tab.active {
            ("›", ACCENT)
        } else {
            (" ", DIM)
        };
        let active = if tab.active { " (active)" } else { "" };
        let title = match (&*tab.title, &*tab.url) {
            ("", "about:blank") => "New tab",
            ("", _) => "Untitled",
            (title, _) => title,
        };
        let _ = writeln!(
            text,
            "{style}{marker} {}{active}{style:#}  {}\n    {DIM}{}{DIM:#}",
            tab.id,
            Quoted(title),
            PageText(&tab.url)
        );
    }
    text
}

pub fn workspaces(target: &str, rows: &[serde_json::Value]) -> String {
    let mut out = format!(
        "{BOLD}Workspaces{BOLD:#}  {ACCENT}{target}{ACCENT:#}  {DIM}{}{DIM:#}\n",
        rows.len()
    );
    if rows.is_empty() {
        return out;
    }
    // Validated IDs are ASCII. Keep free-form multilingual names last so
    // that wide characters never displace the control and tab columns.
    let id = |row: &serde_json::Value| {
        PageText(row["workspace"].as_str().unwrap_or_default()).to_string()
    };
    let width = rows
        .iter()
        .map(|row| id(row).len())
        .max()
        .unwrap_or_default()
        .clamp(9, 40);
    let tabs = rows.iter().any(|r| r["tabs"].is_array());
    let ports = rows.iter().any(|r| r["mcp_port"].is_u64());
    let _ = write!(out, "\n{DIM}{:<width$}  {:<16}", "Workspace", "Control");
    if tabs {
        out.push_str("  Tabs");
    }
    if ports {
        out.push_str("    MCP");
    }
    let _ = writeln!(out, "  Name{DIM:#}");
    for row in rows {
        let workspace = id(row);
        let name = row["name"].as_str().unwrap_or_default();
        let error = row["error"].as_str();
        let control = match (error, row["control"].as_str()) {
            (Some(_), _) => "error",
            (_, Some("help_requested")) => "help requested",
            (_, Some(s)) => s,
            _ => "closed",
        };
        let tone = status(control);
        let marker = if control == "closed" { "○" } else { "●" };
        let control = PageText(control).to_string();
        let _ = write!(
            out,
            "{BOLD}{workspace:<width$}{BOLD:#}  {tone}{marker} {control:<14}{tone:#}"
        );
        if tabs {
            let count = row["tabs"]
                .as_array()
                .map_or_else(|| "–".to_owned(), |v| v.len().to_string());
            let _ = write!(out, "  {count:>4}");
        }
        if ports {
            let port = row["mcp_port"]
                .as_u64()
                .map_or_else(|| "–".to_owned(), |p| p.to_string());
            let _ = write!(out, "  {port:>5}");
        }
        let _ = writeln!(out, "  {}", PageText(name));
        if let Some(message) = error.or_else(|| row["help"].as_str()) {
            let _ = writeln!(out, "  {WARN}{}{WARN:#}", PageText(message));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn punctuation_is_kept_but_does_not_change_the_status_color() {
        let text =
            records("a4 approved, token not used yet\n12:36:44 lagged: 3 events were missed\n");
        assert!(text.contains(&format!("{GOOD}approved,{GOOD:#} token not used yet")));
        assert!(text.contains(&format!("{WARN}lagged:{WARN:#} 3 events were missed")));
    }

    #[test]
    fn workspace_columns_match_the_available_data() {
        let row = json!({"workspace":"w1","control":"human","name":"한글\u{202e}이름"});
        let mut shared = row.clone();
        shared["mcp_port"] = json!(7310);
        let server = workspaces("server", &[row.clone(), shared.clone()]);
        assert!(server.contains("MCP") && server.contains("7310"));
        assert!(!server.contains("Tabs") && !server.contains('\u{202e}'));
        let local = workspaces("work", &[json!({"workspace":"w2","tabs":[{},{}]})]);
        assert!(local.contains("Tabs") && local.contains("  2 "));
        assert!(!local.contains("MCP"));
        let unshared = workspaces("server", &[row]);
        assert!(!unshared.contains("MCP") && !unshared.contains("Tabs"));
    }
}
