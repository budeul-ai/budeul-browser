//! A profile has a single daemon. Its launch lock is held only while creating
//! the process. Each workspace has its own lifecycle lock and readiness wait.
use std::fs::File;
use std::io;
use std::num::NonZeroU16;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use hyper::StatusCode;
use nb_api::workspace::{OpenWorkspace, WorkspaceId};
use nb_cli::client::Endpoint;
use nb_cli::profiles::{self, Profile, WorkspacePaths};
use tokio::process::{Child, Command};
use tokio::time::{Instant, sleep, timeout, timeout_at};

use super::{Result, check, disconnected};

const START_TIMEOUT: Duration = Duration::from_secs(40);
const STOP_TIMEOUT: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(50);
const INITIAL: &str = "BUDEUL_BROWSER_DESKTOP_WORKSPACE";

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
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n").into())
    }
}

fn manager(dir: &Path) -> io::Result<Endpoint> {
    let path = dir.join("manager.sock");
    profiles::check_socket(&path)?;
    Ok(Endpoint::Unix(path))
}

fn compatibility() -> Option<String> {
    std::env::var("BUDEUL_BROWSER_CHROMIUM")
        .ok()
        .filter(|s| !s.trim().is_empty())
}

pub(super) async fn quit(profile: &Profile) -> Result<()> {
    let _profile = profile.pin()?;
    let dir = profile.run_dir()?;
    if !dir.try_exists()? && !session_in_use(profile)? {
        return Ok(());
    }
    let deadline = Instant::now() + STOP_TIMEOUT;
    let _lock = lock(&dir.join("launcher.lock"), deadline).await?;
    timeout_at(deadline, async {
        // The profile lock is held from before socket binding through shutdown.
        while session_in_use(profile)? {
            let answer = if compatibility().is_some() && !dir.join("manager.sock").try_exists()? {
                let socket = dir.join("control.sock");
                profiles::check_socket(&socket)?;
                Endpoint::Unix(socket)
                    .post("/v1/desktop/quit", vec![])
                    .await
            } else {
                manager(&dir)?
                    .post("/v1/profile/quit", b"{}".to_vec())
                    .await
            };
            match answer {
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

/// Explicit workspace close never falls back to a profile-wide quit. Wait
/// only for this socket to disappear, even for the default workspace.
pub(super) async fn close_workspace(profile: &Profile, id: &WorkspaceId) -> Result<()> {
    let _profile = profile.pin()?;
    let paths = profile.workspace(id)?;
    let deadline = Instant::now() + STOP_TIMEOUT;
    let dir = profile.run_dir()?;
    if !dir.try_exists()? {
        return Err("workspace is not open".into());
    }
    let _guard = workspace_lock(&dir, id, deadline).await?;
    let socket = paths.socket("control.sock")?;
    timeout_at(deadline, async {
        let endpoint = Endpoint::Unix(socket.clone());
        let answer = endpoint.post("/v1/desktop/quit", vec![]).await?;
        check(&answer)?;
        while socket.try_exists()? {
            sleep(POLL).await;
        }
        Ok(())
    })
    .await
    .map_err(|_| "workspace did not shut down in 15 seconds")?
}

async fn ready(endpoint: &Endpoint, deadline: Instant) -> bool {
    matches!(timeout_at(deadline, endpoint.get("/readyz")).await,
        Ok(Ok(answer)) if answer.status.is_success())
}

fn session_in_use(profile: &Profile) -> io::Result<bool> {
    let file = match profiles::private_file(&profile.data.join("daemon.lock"), false) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    match file.try_lock() {
        Ok(()) => Ok(false),
        Err(std::fs::TryLockError::WouldBlock) => Ok(true),
        Err(std::fs::TryLockError::Error(err)) => Err(err),
    }
}

async fn lock(path: &Path, deadline: Instant) -> io::Result<File> {
    let file = profiles::private_file(path, true)?;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::Error(err)) => return Err(err),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() >= deadline => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "another workspace operation is still running",
                ));
            }
            Err(std::fs::TryLockError::WouldBlock) => sleep(POLL).await,
        }
    }
}

async fn workspace_lock(dir: &Path, id: &WorkspaceId, deadline: Instant) -> io::Result<File> {
    lock(&dir.join(format!("launch-{id}.lock")), deadline).await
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
// another profile must never inherit an HTTP listener, server credentials or raw CDP.
fn configure_mcp(command: &mut Command, mcp: Option<(NonZeroU16, &Path)>) {
    const PORT: &str = "BUDEUL_BROWSER_DESKTOP_MCP_PORT";
    const FILE: &str = "BUDEUL_BROWSER_DESKTOP_MCP_TOKEN_FILE";
    for key in [
        PORT,
        FILE,
        "BUDEUL_BROWSER_MULTI_WORKSPACE",
        "BUDEUL_BROWSER_LISTEN",
        "BUDEUL_BROWSER_AGENT_TOKEN",
        "BUDEUL_BROWSER_AGENT_TOKEN_FILE",
        "BUDEUL_BROWSER_CONTROL_TOKEN",
        "BUDEUL_BROWSER_CONTROL_TOKEN_FILE",
        "BUDEUL_BROWSER_DEV_CDP",
    ] {
        command.env_remove(key);
    }
    if let Some((port, file)) = mcp {
        command.env(PORT, port.to_string()).env(FILE, file);
    }
}

/// Start the first workspace. All paths in the environment still identify
/// the profile root; the daemon derives the workspace paths from its id.
fn spawn(profile: &Profile, dir: &Path, request: &OpenWorkspace) -> Result<Child> {
    let daemon = std::env::current_exe()?.with_file_name("budeul-browserd");
    let log = profiles::private_file(&profile.data.join("daemon.log"), true)?;
    log.set_len(0)?;
    let mut child = Command::new(daemon);
    configure_browser(&mut child, compatibility().as_deref());
    configure_mcp(
        &mut child,
        request.mcp_port.zip(request.mcp_token_file.as_deref()),
    );
    child
        .env_remove(INITIAL)
        .env_remove("BUDEUL_BROWSER_PROFILE_KIND")
        .env_remove("BUDEUL_BROWSER_SITE_TOOLS");
    if let Some(tools) = &request.tools {
        if compatibility().is_some() {
            return Err("plugin tools require native desktop sessions".into());
        }
        if nb_api::workspace::Catalog::read(&profile.data)?.public_search {
            child.env("BUDEUL_BROWSER_PROFILE_KIND", "public_search");
        }
        child.env("BUDEUL_BROWSER_SITE_TOOLS", tools.csv());
    }
    if !request.workspace.is_default() {
        child.env(INITIAL, request.workspace.as_str());
    }
    Ok(child
        .env("BUDEUL_BROWSER_DATA_DIR", &profile.data)
        .env("BUDEUL_BROWSER_RUN_DIR", dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .process_group(0)
        .spawn()?)
}

fn exited(profile: &Profile, child: &mut Child) -> Result<()> {
    if let Some(status) = child.try_wait()? {
        let hint = if compatibility().is_none() {
            " Start the budeul Browser app first with the same account and desktop data home."
        } else {
            ""
        };
        return Err(format!(
            "browser daemon exited ({status}), see {}.{hint}",
            profile.data.join("daemon.log").display()
        )
        .into());
    }
    Ok(())
}

async fn wait_ready(
    endpoint: &Endpoint,
    profile: &Profile,
    mut child: Option<Child>,
    deadline: Instant,
) -> Result<()> {
    loop {
        if ready(endpoint, deadline).await {
            return Ok(());
        }
        if let Some(process) = child.as_mut() {
            exited(profile, process)?;
        } else if !session_in_use(profile)? {
            return Err("the profile closed before this workspace was ready".into());
        }
        if Instant::now() >= deadline {
            // A native daemon may now own other workspaces. Only the old
            // single-browser fixture process is ours to signal on timeout.
            if let Some(mut process) = child
                && compatibility().is_some()
            {
                stop_child(&mut process, STOP_TIMEOUT).await?;
            }
            return Err(
                "workspace did not become ready. Start the desktop app with the same data home."
                    .into(),
            );
        }
        sleep(POLL).await;
    }
}

async fn reopen(
    dir: &Path,
    paths: &WorkspacePaths,
    request: &OpenWorkspace,
    deadline: Instant,
) -> Result<bool> {
    let response = timeout_at(
        deadline,
        manager(dir)?.post("/v1/workspaces/open", serde_json::to_vec(request)?),
    )
    .await
    .map_err(|_| "workspace manager did not respond")?;
    match response {
        // The last workspace may have just closed. Until the daemon releases
        // its lease, only the manager may open another workspace.
        Ok(answer) if answer.status == StatusCode::SERVICE_UNAVAILABLE => Ok(false),
        Ok(answer) => {
            check(&answer)?;
            Ok(true)
        }
        Err(err) if disconnected(&err) => {
            if request.workspace.is_default() && compatibility().is_some() {
                let endpoint = Endpoint::Unix(paths.socket("control.sock")?);
                if ready(&endpoint, deadline).await {
                    if request.mcp_port.is_some() {
                        return Err("workspace already open. Close it before enabling MCP".into());
                    }
                    check(&endpoint.post("/v1/desktop/focus", vec![]).await?)?;
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Err(err) => Err(err.into()),
    }
}

pub(super) async fn open(profile: &Profile, request: &OpenWorkspace) -> Result<()> {
    let _profile = profile.pin()?;
    let paths = profile.workspace(&request.workspace)?;
    let control = Endpoint::Unix(paths.socket("control.sock")?);
    let dir = profile.prepare_run_dir()?;
    let deadline = Instant::now() + START_TIMEOUT;
    let _workspace = workspace_lock(&dir, &request.workspace, deadline).await?;
    loop {
        let launch = lock(&dir.join("launcher.lock"), deadline).await?;
        // A deletion can win between the initial lookup and this launch.
        profile.workspace(&request.workspace)?;
        if !session_in_use(profile)? {
            let mut child = spawn(profile, &dir, request)?;
            while !session_in_use(profile)? {
                exited(profile, &mut child)?;
                if Instant::now() >= deadline {
                    stop_child(&mut child, STOP_TIMEOUT).await?;
                    return Err("profile daemon did not acquire its session lock".into());
                }
                sleep(POLL).await;
            }
            drop(launch);
            return wait_ready(&control, profile, Some(child), deadline).await;
        }
        drop(launch);
        if reopen(&dir, &paths, request, deadline).await? {
            return wait_ready(&control, profile, None, deadline).await;
        }
        if Instant::now() >= deadline {
            return Err("profile manager did not become ready".into());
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
        command.env("BUDEUL_BROWSER_MULTI_WORKSPACE", "1");
        command.env("BUDEUL_BROWSER_CONTROL_TOKEN", "server-control-token");
        command.env("BUDEUL_BROWSER_DEV_CDP", "1");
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
