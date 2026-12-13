//! Serialize profile launches, supervise startup, and wait for shutdown before reopening.
use std::fs::{File, OpenOptions};
use std::io;
use std::num::NonZeroU16;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use nb_cli::client::Endpoint;
use nb_cli::profiles::{self, Profile};
use tokio::process::{Child, Command};
use tokio::time::{Instant, sleep, timeout, timeout_at};

use super::{Result, check, disconnected};

const START_TIMEOUT: Duration = Duration::from_secs(40);
const STOP_TIMEOUT: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(100);

pub(super) async fn quit_all() -> Result<()> {
    let mut errors = Vec::new();
    for id in profiles::list()? {
        let result = match Profile::existing(&id) {
            Ok(profile) => quit(&profile).await,
            Err(err) => Err(err.into()),
        };
        if let Err(error) = result {
            errors.push(format!("{id}: {error}"));
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n").into());
    }
    Ok(())
}

pub(super) async fn quit(profile: &Profile) -> Result<()> {
    let dir = profile.run_dir()?;
    let _lock = match launch_lock(&dir, false) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        result => Some(result?),
    };
    if !session_in_use(profile)? {
        return Ok(());
    }
    let endpoint = Endpoint::Unix(dir.join("control.sock"));
    let deadline = Instant::now() + STOP_TIMEOUT;
    timeout_at(deadline, async {
        // A directly started daemon may hold its lease before its socket is ready.
        while session_in_use(profile)? {
            match endpoint.post("/v1/desktop/quit", vec![]).await {
                Ok(answer) => {
                    check(&answer)?;
                    break;
                }
                Err(err) if disconnected(&err) => sleep(POLL).await,
                Err(err) => return Err(err.into()),
            }
        }
        while session_in_use(profile)? {
            sleep(POLL).await;
        }
        Ok(())
    })
    .await
    .map_err(|_| "profile did not shut down in 15 seconds")?
}

async fn ready(endpoint: &Endpoint, deadline: Instant) -> bool {
    matches!(timeout_at(deadline, endpoint.get("/readyz")).await,
        Ok(Ok(answer)) if answer.status.is_success())
}

// The daemon holds this lease from before binding its sockets through Chromium shutdown.
// A missing socket alone does not mean another process can safely open the profile yet.
fn session_in_use(profile: &Profile) -> io::Result<bool> {
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .open(profile.data.join("daemon.lock"))
    {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    match file.try_lock() {
        Ok(()) => Ok(false),
        Err(std::fs::TryLockError::WouldBlock) => Ok(true),
        Err(std::fs::TryLockError::Error(err)) => Err(err),
    }
}

fn launch_lock(dir: &Path, create: bool) -> io::Result<File> {
    let lock = OpenOptions::new()
        .create(create)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(dir.join("launcher.lock"))?;
    lock.lock()?;
    Ok(lock)
}

// The app owns the Chromium views. Only explicit development and fixture
// overrides should ask the daemon to spawn its own browser process.
fn configure_browser(command: &mut Command, chromium: Option<&str>) -> bool {
    command.env("BUDEUL_BROWSER_DESKTOP", "1");
    if let Some(path) = chromium.filter(|path| !path.trim().is_empty()) {
        command
            .env_remove("BUDEUL_BROWSER_DESKTOP_NATIVE")
            .env("BUDEUL_BROWSER_CHROMIUM", path);
        false
    } else {
        command
            .env_remove("BUDEUL_BROWSER_CHROMIUM")
            .env("BUDEUL_BROWSER_DESKTOP_NATIVE", "1");
        true
    }
}

// Every invocation makes a fresh decision. A desktop launched from a shell or
// another profile must never inherit an HTTP listener or server credentials.
fn configure_mcp(command: &mut Command, mcp: Option<(NonZeroU16, &Path)>) {
    const PORT: &str = "BUDEUL_BROWSER_DESKTOP_MCP_PORT";
    const FILE: &str = "BUDEUL_BROWSER_DESKTOP_MCP_TOKEN_FILE";
    for key in [
        PORT,
        FILE,
        "BUDEUL_BROWSER_LISTEN",
        "BUDEUL_BROWSER_AGENT_TOKEN",
        "BUDEUL_BROWSER_AGENT_TOKEN_FILE",
        "BUDEUL_BROWSER_CONTROL_TOKEN",
        "BUDEUL_BROWSER_CONTROL_TOKEN_FILE",
    ] {
        command.env_remove(key);
    }
    if let Some((port, file)) = mcp {
        command.env(PORT, port.to_string()).env(FILE, file);
    }
}

pub(super) async fn open(profile: &Profile, mcp: Option<(NonZeroU16, &Path)>) -> Result<()> {
    let dir = profile.prepare_run_dir()?;
    let endpoint = Endpoint::Unix(dir.join("control.sock"));
    let _lock = launch_lock(&dir, true)?;
    let existing_deadline = Instant::now() + START_TIMEOUT;
    while session_in_use(profile)? {
        if mcp.is_some() {
            return Err("profile already open. Close this profile before enabling MCP".into());
        }
        if ready(&endpoint, existing_deadline).await {
            return check(&endpoint.post("/v1/desktop/focus", vec![]).await?);
        }
        if Instant::now() >= existing_deadline {
            return Err("existing profile did not become ready".into());
        }
        sleep(POLL).await;
    }
    let bin = std::env::current_exe()?
        .parent()
        .ok_or("missing executable directory")?
        .to_owned();
    let log_path = profile.data.join("daemon.log");
    let log = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&log_path)?;
    let mut daemon = Command::new(bin.join("budeul-browserd"));
    configure_mcp(&mut daemon, mcp);
    let chromium = std::env::var("BUDEUL_BROWSER_CHROMIUM").ok();
    let native = configure_browser(&mut daemon, chromium.as_deref());
    let mut child = daemon
        .env("BUDEUL_BROWSER_DATA_DIR", &profile.data)
        .env("BUDEUL_BROWSER_RUN_DIR", dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .process_group(0)
        .spawn()?;
    let hint = if native {
        " Start the budeul Browser app first with the same account and desktop data home."
    } else {
        ""
    };
    let end = Instant::now() + START_TIMEOUT;
    loop {
        if ready(&endpoint, end).await {
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            return Err(format!(
                "browser daemon exited ({status}), see {}.{hint}",
                log_path.display()
            )
            .into());
        }
        if Instant::now() >= end {
            stop_child(&mut child, STOP_TIMEOUT).await?;
            return Err(format!(
                "Chromium did not become ready, see {}.{hint}",
                log_path.display()
            )
            .into());
        }
        sleep(POLL).await;
    }
}

// Give our own child time to flush the profile; a stuck daemon must not hold the launch lock forever.
async fn stop_child(child: &mut Child, grace: Duration) -> Result<()> {
    if let Some(id) = child.id() {
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(i32::try_from(id)?),
            nix::sys::signal::Signal::SIGTERM,
        );
    }
    match timeout(grace, child.wait()).await {
        Ok(status) => {
            status?;
        }
        Err(_) => child.kill().await?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, BufReader};

    use super::*;

    #[test]
    fn app_views_are_the_default_and_only_an_explicit_engine_uses_the_compatibility_path() {
        for (chromium, native) in [
            (None, true),
            (Some(""), true),
            (Some("/test engine"), false),
        ] {
            let mut command = Command::new("budeul-browserd");
            command.env("BUDEUL_BROWSER_DESKTOP_NATIVE", "inherited");
            command.env("BUDEUL_BROWSER_CHROMIUM", "inherited");
            assert_eq!(configure_browser(&mut command, chromium), native);
            let value = |name: &str| {
                command
                    .as_std()
                    .get_envs()
                    .find(|(key, _)| *key == OsStr::new(name))
                    .and_then(|(_, value)| value)
                    .and_then(OsStr::to_str)
            };
            assert_eq!(value("BUDEUL_BROWSER_DESKTOP"), Some("1"));
            assert_eq!(
                value("BUDEUL_BROWSER_DESKTOP_NATIVE"),
                native.then_some("1")
            );
            assert_eq!(
                value("BUDEUL_BROWSER_CHROMIUM"),
                (!native).then_some("/test engine")
            );
        }
    }

    #[test]
    fn normal_open_strips_listener_settings_even_after_an_explicit_launch() {
        let mut command = Command::new("budeul-browserd");
        command.env("BUDEUL_BROWSER_LISTEN", "0.0.0.0:12345");
        command.env("BUDEUL_BROWSER_CONTROL_TOKEN", "server-control-token");
        configure_mcp(
            &mut command,
            Some((NonZeroU16::new(7310).unwrap(), Path::new("/private/key"))),
        );
        assert_eq!(
            command
                .as_std()
                .get_envs()
                .filter(|(_, value)| value.is_some())
                .count(),
            2
        );
        configure_mcp(&mut command, None);
        assert!(
            command
                .as_std()
                .get_envs()
                .all(|(_, value)| value.is_none())
        );
    }

    #[tokio::test]
    async fn expires_a_child_that_does_not_handle_termination() {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "trap '' TERM; echo ready; exec sleep 30"])
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("ready"));
        timeout(
            Duration::from_secs(3),
            stop_child(&mut child, Duration::from_millis(50)),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(child.try_wait().unwrap().is_some());
    }
}
