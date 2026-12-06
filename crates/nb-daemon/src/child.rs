//! How the daemon starts its children (Xvnc, openbox, Chromium): with an environment of its
//! own choosing rather than its own environment, which may hold the tokens
//! (`NODEUL_BROWSER_*_TOKEN`) or the paths of the token files. Chromium hands its environment on
//! to its crash handler and its helpers, and a crash dump carries it, so nothing passes that the
//! children do not need.

use std::ffi::OsStr;

use tokio::process::Command;

/// The variables a child gets from the daemon's environment when they are set. The caller adds
/// what it sets itself (`DISPLAY`, `XAUTHORITY`, `TZ`).
const PASSED: &[&str] = &["PATH", "HOME", "LANG", "LANGUAGE", "LC_ALL", "TMPDIR"];

/// A command for `program` with nothing of the daemon's environment but [`PASSED`], stdin
/// closed, and killed when dropped.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .envs(
            PASSED
                .iter()
                .filter_map(|&name| std::env::var_os(name).map(|value| (name, value))),
        )
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    command
}

/// Desktop session endpoints and locale: still do not pass credentials from the
/// daemon environment to Chromium, its renderers, or its crash handler.
pub fn desktop_environment(command: &mut Command) {
    let names = [
        "DISPLAY",
        "XAUTHORITY",
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "XDG_SESSION_TYPE",
        "XDG_CURRENT_DESKTOP",
        "DBUS_SESSION_BUS_ADDRESS",
        "GTK_IM_MODULE",
        "QT_IM_MODULE",
        "XMODIFIERS",
        "TZ",
    ];
    command.envs(
        names
            .into_iter()
            .filter_map(|key| std::env::var_os(key).map(|v| (key, v))),
    );
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::journal::tests::Scratch;

    #[tokio::test]
    async fn a_child_sees_only_the_passed_variables_and_what_the_caller_sets() {
        // `cargo test` runs this process with CARGO_* and other variables; none may pass.
        assert!(std::env::vars_os().any(|(name, _)| !PASSED.contains(&name.to_str().unwrap())));
        let scratch = Scratch::new();
        let script = scratch.0.join("child");
        std::fs::write(&script, "#!/bin/sh\nenv > \"$0.env\"\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();

        let status = command(&script)
            .env("DISPLAY", ":0")
            .status()
            .await
            .unwrap();
        assert!(status.success());
        let seen = std::fs::read_to_string(scratch.0.join("child.env")).unwrap();
        let mut names: Vec<&str> = seen
            .lines()
            .filter_map(|line| line.split('=').next())
            .collect();
        names.sort_unstable();
        names.dedup();
        for name in &names {
            // sh itself sets PWD (and may set SHLVL or `_`).
            assert!(
                PASSED.contains(name) || matches!(*name, "DISPLAY" | "PWD" | "SHLVL" | "_"),
                "{name} reached the child: {names:?}"
            );
        }
        assert!(
            names.contains(&"DISPLAY") && names.contains(&"PATH"),
            "{names:?}"
        );
    }
}
