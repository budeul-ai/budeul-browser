//! Run the installed entry point with real pipes and terminal descriptors.
use std::fs::File;
use std::io::Read;
use std::process::{Command, Stdio};

use nix::pty::openpty;

const CLI: &str = env!("CARGO_BIN_EXE_budeul-browser");

fn command(args: &[&str]) -> Command {
    let mut c = Command::new(CLI);
    c.env_clear()
        .env("TERM", "xterm-256color")
        .args(args)
        .stdin(Stdio::null());
    c
}

/// Drain the PTY before waiting. Even a compact help page can fill the macOS buffer.
fn terminal(args: &[&str], environment: &[(&str, &str)], stderr: bool) -> (i32, String) {
    let pair = openpty(None, None).expect("a pseudo-terminal");
    let mut master = File::from(pair.master);
    let mut child = {
        let mut c = command(args);
        c.stdout(Stdio::null()).stderr(Stdio::null());
        for &(k, v) in environment {
            c.env(k, v);
        }
        if stderr {
            c.stderr(Stdio::from(pair.slave));
        } else {
            c.stdout(Stdio::from(pair.slave));
        }
        c.spawn().expect("CLI runs")
    };
    let mut bytes = Vec::new();
    // Linux reports a closed slave as EIO, macOS as EOF.
    if let Err(e) = master.read_to_end(&mut bytes) {
        assert_eq!(e.raw_os_error(), Some(nix::libc::EIO), "{e}");
    }
    (
        child.wait().expect("CLI exits").code().expect("exit code"),
        String::from_utf8(bytes).expect("UTF-8 terminal output"),
    )
}

#[test]
fn help_and_errors_obey_the_actual_terminal_and_overrides() {
    for (environment, styled) in [
        (vec![], true),
        (vec![("NO_COLOR", "1")], false),
        (vec![("NO_COLOR", "")], true),
        (vec![("TERM", "dumb")], false),
    ] {
        let (code, help) = terminal(&["skill", "--help"], &environment, false);
        assert_eq!(code, 0);
        assert_eq!(help.contains("\x1b["), styled, "{help}");
        let (code, message) = terminal(&["--profile", "../oops", "state"], &environment, true);
        assert_eq!(code, 2);
        assert_eq!(message.contains("\x1b["), styled, "{message}");
    }
    assert!(
        !terminal(&["--color=never", "act", "--help"], &[], false)
            .1
            .contains('\x1b')
    );
    let help = command(&["--color", "always", "--help"])
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(help.status.success() && help.stdout.contains(&0x1b));
    let plain = command(&["--help"]).output().unwrap();
    assert!(plain.status.success() && !plain.stdout.contains(&0x1b));
    let error = command(&["--color=always", "unknown-command"])
        .output()
        .unwrap();
    assert_eq!(error.status.code(), Some(2));
    assert!(error.stdout.is_empty() && error.stderr.contains(&0x1b));
}

#[test]
fn unknown_arguments_cannot_inject_terminal_controls() {
    for choice in ["always", "never"] {
        let result = command(&["--color", choice, "bad\x1b[2J\u{202e}word"])
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
        let message = String::from_utf8(result.stderr).unwrap();
        assert!(!message.contains("\x1b[2J") && !message.contains('\u{202e}'));
        assert_eq!(message.contains("\x1b["), choice == "always");
    }
}

#[test]
fn registration_is_plain_and_does_not_embed_values_from_the_environment() {
    for shell in ["bash", "zsh", "fish"] {
        let out = command(&["--color", "always", "completion", shell])
            .env("BUDEUL_BROWSER_PROFILE", "private-profile")
            .env("BUDEUL_BROWSER_TOKEN", "private-token")
            .env("BUDEUL_BROWSER_TOKEN_FILE", "/private-token-file")
            .output()
            .unwrap();
        assert!(out.status.success());
        let script = String::from_utf8(out.stdout).unwrap();
        assert!(script.contains("budeul-browser") && script.contains("BUDEUL_BROWSER_COMPLETE"));
        assert!(!script.contains("private-") && !script.contains('\x1b'));
        assert_eq!(
            script.as_bytes(),
            command(&["completions", shell]).output().unwrap().stdout
        );
    }
    for args in [
        &["completion", "unknown"][..],
        &["--json", "completion", "zsh"],
    ] {
        let out = command(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(out.stdout, [] as [u8; 0]);
    }
}

#[test]
fn shell_callbacks_complete_nested_commands_flags_and_step_words_without_execution() {
    for (words, want) in [
        ("wo", "workspace"),
        ("--pro", "--profile"),
        ("workspace en", "ensure"),
        ("--profile state workspace cl", "close"),
        ("skill install --target cla", "claude"),
        ("snapshot --mode i", "interactive"),
        ("find --role tex", "textbox"),
        ("find --role=but", "--role=button"),
        ("act --observe fu", "full"),
        ("act --tab t1 cl", "click"),
        ("act --tab t3 tab f", "focus"),
        ("act --until-text tab fi", "fill"),
        ("act --until-role but", "button"),
        ("act --until-lo", "--until-load"),
        ("find --re", "--ref"),
        ("preflight scroll bo", "bottom"),
        ("act scroll bottom i", "in"),
        ("act scroll e12 i", "in"),
        ("preflight scroll by -320 i", "in"),
        ("act scroll by ", ""),
        ("act scroll by 100 in ", ""),
        ("act scroll by xyz i", ""),
        ("act wait g", "gone"),
        ("act dialog a", "accept"),
        ("act diagnostics rel", "reload_no_cache"),
        ("act diagnostics reload_s", "reload_slow"),
        ("act diagnostics start_", "start_verbose"),
        ("extract cook", "cookies"),
        ("extract req", "requests"),
        ("control rec", "reclaim"),
        ("--color=al", "--color=always"),
        ("completion z", "zsh"),
        ("act fill e1 --co", ""),
        ("act click ", ""),
        ("act --approval ", ""),
    ] {
        let words = words.split(' ').collect::<Vec<_>>();
        for shell in ["bash", "zsh", "fish"] {
            let out = command(&["--", "budeul-browser"])
                .args(&words)
                .env("BUDEUL_BROWSER_COMPLETE", shell)
                .env("_CLAP_COMPLETE_INDEX", words.len().to_string())
                .output()
                .unwrap();
            assert!(out.status.success(), "{words:?} {shell}: {out:?}");
            let result = String::from_utf8(out.stdout).unwrap();
            assert!(!result.contains('\x1b'));
            if want.is_empty() {
                assert!(result.is_empty(), "{words:?} {shell}: {result:?}");
            } else {
                assert!(result.starts_with(want), "{words:?} {shell}: {result:?}");
            }
        }
    }
}
