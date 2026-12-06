//! Serialize profile launches, supervise startup, and wait for shutdown before reopening.
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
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

fn chromium(bin: &Path) -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("NODEUL_BROWSER_CHROMIUM") {
        return Ok(PathBuf::from(path));
    }
    let path = if cfg!(target_os = "macos") {
        bin.join("../Helpers/Chromium.app/Contents/MacOS/Chromium")
    } else {
        bin.join("chromium/chromium")
    };
    if path.is_file() {
        return Ok(path);
    }
    Err(format!("Chromium runtime missing at {}", path.display()).into())
}

pub(super) async fn open(profile: &Profile) -> Result<()> {
    let dir = profile.prepare_run_dir()?;
    let endpoint = Endpoint::Unix(dir.join("control.sock"));
    let _lock = launch_lock(&dir, true)?;
    let existing_deadline = Instant::now() + START_TIMEOUT;
    while session_in_use(profile)? {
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
    let mut child = Command::new(bin.join("nodeul-browserd"))
        .env("NODEUL_BROWSER_DESKTOP", "1")
        .env("NODEUL_BROWSER_CHROMIUM", chromium(&bin)?)
        .env("NODEUL_BROWSER_DATA_DIR", &profile.data)
        .env("NODEUL_BROWSER_RUN_DIR", dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .process_group(0)
        .spawn()?;
    let end = Instant::now() + START_TIMEOUT;
    loop {
        if ready(&endpoint, end).await {
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            return Err(format!(
                "browser daemon exited ({status}), see {}",
                log_path.display()
            )
            .into());
        }
        if Instant::now() >= end {
            stop_child(&mut child, STOP_TIMEOUT).await?;
            return Err(
                format!("Chromium did not become ready, see {}", log_path.display()).into(),
            );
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
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, BufReader};

    use super::*;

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
