//! Chromium: how it is started, kept running, and closed.
//!
//! The desktop app owns its native tabs and connects once per workspace over a Unix socket.
//! For a browser the daemon launches, the transport is Chromium's private pipe on fds 3 and
//! 4. If container Chromium exits on its own, or its connection ends while it still runs, it is
//! started again after a pause that grows while it keeps failing. On shutdown it is asked to
//! close with `Browser.close`, so it writes its profile out, and killed only if it does not
//! exit in time.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nb_api::info::BrowserStatus;
use nb_cdp::protocol::browser::{Close, GetVersion, Version};
use nb_cdp::{Cdp, CdpError, CdpOptions, ChromiumPipe, SessionId};
use nb_driver::Driver;
use tokio::process::Child;
use tokio::sync::watch;

use crate::child;
use crate::config::{Config, Engine};
use crate::display::{Client, describe};

/// Flags for the virtual display and constrained container environment.
const CONTAINER_FLAGS: &[&str] = &[
    // A kill or crash would otherwise ask "Restore pages?" on the next start.
    "--hide-crash-restore-bubble",
    // No keyring in the container: without this Chromium waits for one on D-Bus.
    "--password-store=basic",
    // Software WebGL. Headful Chromium on X11 does not fall back to SwiftShader by itself.
    "--use-gl=angle",
    "--use-angle=swiftshader-webgl",
    "--enable-unsafe-swiftshader",
    // Containers give /dev/shm 64 MB; Debian's launcher adds this flag, which is skipped here.
    "--disable-dev-shm-usage",
    "--window-position=0,0",
];
/// Files a running Chromium keeps in its profile. A container that was killed leaves them
/// behind, and a changed hostname then makes Chromium refuse the profile.
const PROFILE_LOCKS: &[&str] = &["SingletonLock", "SingletonSocket", "SingletonCookie"];
/// How long a new browser may take to answer its first commands.
const READY_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a closing browser gets before it is killed; part of the daemon's stop, which must
/// stay under 10 s in all (see `main.rs`).
const CLOSE_GRACE: Duration = Duration::from_secs(7);
/// A session id Chromium never gives (its ids are 32 hex digits): subscribed to, it delivers no
/// event and ends when the connection does.
const NO_SESSION: &str = "budeul-browser:connection";

/// What the rest of the daemon may know about the browser.
#[derive(Clone)]
pub struct BrowserState {
    pub status: BrowserStatus,
    pub cdp: Option<Cdp>,
    pub version: Option<Arc<Version>>,
    pub pid: Option<u32>,
    pub ready_at: Option<Instant>,
    pub restarts: u32,
}

impl Default for BrowserState {
    fn default() -> Self {
        Self {
            status: BrowserStatus::Starting,
            cdp: None,
            version: None,
            pid: None,
            ready_at: None,
            restarts: 0,
        }
    }
}

/// Runs Chromium on `display` until `shutdown` turns true, then closes it.
pub async fn supervise(
    config: Arc<Config>,
    display: Option<Client>,
    driver: Driver,
    state: watch::Sender<BrowserState>,
    shutdown: watch::Receiver<bool>,
) -> io::Result<()> {
    let Engine::Chromium(executable) = &config.engine else {
        return native_session(&config, &driver, &state, shutdown).await;
    };
    let desktop = config.desktop();
    let launch = || {
        launch(&config, executable, display.as_ref())
            .map_err(|error| format!("cannot start {}: {error}", executable.display()))
    };
    if desktop {
        let (child, cdp) = launch().map_err(io::Error::other)?;
        let mut shutdown = shutdown;
        let result = run_once(child, cdp, &driver, &state, &mut shutdown, true).await;
        driver.detach();
        if let Run::Exited(why) = result {
            return Err(io::Error::other(why));
        }
    } else {
        keep_running(launch, driver, state, shutdown).await;
    }
    Ok(())
}

/// One session in an application that may also own other profiles. Never
/// launch, restart, or signal the application process. Browser.close applies
/// only to this connection's tabs.
async fn native_session(
    config: &Config,
    driver: &Driver,
    state: &watch::Sender<BrowserState>,
    mut shutdown: watch::Receiver<bool>,
) -> io::Result<()> {
    let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
    let stream = tokio::select! {
        () = stopping(&mut shutdown) => return Ok(()),
        result = tokio::time::timeout_at(deadline, crate::native::accept(config)) => {
            result.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "desktop app did not connect in time"))??
        }
    };
    let cdp = Cdp::start(stream, &CdpOptions::default())?;
    let first_tab = driver.counters().next_tab;
    let session = async {
        let version = match tokio::time::timeout_at(deadline, ready(&cdp, driver)).await {
            Ok(Ok(version)) => version,
            Ok(Err(CdpError::Closed)) => return Ok(()),
            Ok(Err(error)) => return Err(io::Error::other(error)),
            Err(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "desktop tabs were not ready in time",
                ));
            }
        };
        publish_ready(state, &cdp, None, version);
        connection_ended(&cdp).await;
        Ok(())
    };
    let outcome = tokio::select! {
        () = stopping(&mut shutdown) => Ok(()),
        // A person can close the last tab before its first frame arrives.
        () = driver.all_tabs_closed(first_tab) => Ok(()),
        result = session => result,
    };
    state.send_modify(|s| {
        s.status = BrowserStatus::Stopping;
        s.cdp = None;
        s.ready_at = None;
    });
    driver.detach();
    // An app that disconnects first has already closed this workspace.
    request_close(&cdp, tokio::time::Instant::now() + CLOSE_GRACE).await;
    cdp.disconnect();
    outcome
}

/// Starts a browser with `launch` and starts it again whenever it is gone, until `shutdown`.
async fn keep_running(
    launch: impl Fn() -> Result<(Child, Cdp), String>,
    driver: Driver,
    state: watch::Sender<BrowserState>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut backoff = Backoff::default();
    loop {
        let started = Instant::now();
        let run = match launch() {
            Ok((child, cdp)) => run_once(child, cdp, &driver, &state, &mut shutdown, false).await,
            Err(why) => Run::Exited(why),
        };
        // Whatever ended it, this browser's tabs and refs are gone.
        driver.detach();
        let exit = match run {
            Run::ShutDown => break,
            Run::Exited(exit) => exit,
            Run::Closed => "Chromium exited normally".to_owned(),
        };
        let ran = started.elapsed();
        let delay = backoff.after(ran);
        tracing::warn!(%exit, ran_ms = ran.as_millis(), retry_in_ms = delay.as_millis(), "the browser stopped; starting it again");
        state.send_modify(|state| {
            state.status = BrowserStatus::Restarting;
            state.cdp = None;
            state.pid = None;
            state.ready_at = None;
            state.restarts += 1;
        });
        tokio::select! {
            () = tokio::time::sleep(delay) => {}
            () = stopping(&mut shutdown) => break,
        }
    }
    state.send_modify(|state| {
        state.status = BrowserStatus::Stopping;
        state.cdp = None;
    });
}

enum Run {
    Closed,
    ShutDown,
    /// Why the browser is gone.
    Exited(String),
}

/// One browser process, from launch to exit or shutdown. A browser whose DevTools connection
/// ends while it runs can no longer be driven, so it is killed and counts as gone.
async fn run_once(
    mut child: Child,
    cdp: Cdp,
    driver: &Driver,
    state: &watch::Sender<BrowserState>,
    shutdown: &mut watch::Receiver<bool>,
    desktop: bool,
) -> Run {
    let first_tab = driver.counters().next_tab;
    let pid = child.id();
    let answer = tokio::select! {
        answer = tokio::time::timeout(READY_TIMEOUT, ready(&cdp, driver)) => answer,
        status = child.wait() => return Run::Exited(describe(status)),
        () = stopping(shutdown) => {
            close(&cdp, &mut child).await;
            return Run::ShutDown;
        }
    };
    let version = match answer {
        Ok(Ok(version)) => version,
        Ok(Err(error)) => return Run::Exited(gone(&mut child, &error.to_string()).await),
        Err(_) => {
            let why = format!("not ready within {} s", READY_TIMEOUT.as_secs());
            return Run::Exited(gone(&mut child, &why).await);
        }
    };
    publish_ready(state, &cdp, pid, version);
    tokio::select! {
        status = child.wait() => exited(status),
        () = driver.all_tabs_closed(first_tab), if desktop => {
            close(&cdp, &mut child).await;
            Run::Closed
        }
        () = connection_ended(&cdp) => {
            // On desktop Chromium closes its pipe as part of quitting. Give it time
            // to flush its profile and exit before considering it a stranded process.
            if desktop && let Ok(status) = tokio::time::timeout(CLOSE_GRACE, child.wait()).await {
                return exited(status);
            }
            let why = "the DevTools connection ended while the browser ran; killed it";
            Run::Exited(gone(&mut child, why).await)
        }
        () = stopping(shutdown) => {
            close(&cdp, &mut child).await;
            Run::ShutDown
        }
    }
}

fn publish_ready(
    state: &watch::Sender<BrowserState>,
    cdp: &Cdp,
    pid: Option<u32>,
    version: Version,
) {
    tracing::info!(pid, product = %version.product, protocol = %version.protocol_version, "browser ready");
    state.send_modify(|state| {
        state.status = BrowserStatus::Running;
        state.cdp = Some(cdp.clone());
        state.version = Some(Arc::new(version));
        state.pid = pid;
        state.ready_at = Some(Instant::now());
    });
}

fn exited(status: io::Result<std::process::ExitStatus>) -> Run {
    if status.as_ref().is_ok_and(std::process::ExitStatus::success) {
        Run::Closed
    } else {
        Run::Exited(describe(status))
    }
}

/// The browser's first commands, as Playwright sends them: what it is, then attach to its
/// targets, which is the driver's part.
async fn ready(cdp: &Cdp, driver: &Driver) -> Result<Version, CdpError> {
    let version = cdp.call(None, &GetVersion {}).await?;
    driver.attach(cdp).await?;
    Ok(version)
}

fn launch(
    config: &Config,
    executable: &Path,
    display: Option<&Client>,
) -> io::Result<(Child, Cdp)> {
    let (child, pipe) = spawn_chromium(config, executable, display)?;
    Ok((child, Cdp::start(pipe, &CdpOptions::default())?))
}

fn spawn_chromium(
    config: &Config,
    executable: &Path,
    display: Option<&Client>,
) -> io::Result<(Child, ChromiumPipe)> {
    let profile = config.profile_dir();
    let mut command = child::command(executable);
    command
        .args([
            "--remote-debugging-pipe",
            "--no-first-run",
            "--no-default-browser-check",
        ])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(format!("--lang={}", config.language));
    if let Some(display) = display {
        // Only container restarts may recover Chromium locks from a different host.
        for lock in PROFILE_LOCKS {
            match std::fs::remove_file(profile.join(lock)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        command
            .args(CONTAINER_FLAGS)
            .arg(format!(
                "--window-size={},{}",
                config.screen.width, config.screen.height
            ))
            .env("TZ", &config.time_zone);
        if config.multi_server() {
            // Keep background workspaces schedulable even with no frontmost
            // window. The hub never publishes an unassigned restored target.
            command.args([
                "--disable-renderer-backgrounding",
                "--disable-background-timer-throttling",
                "--disable-backgrounding-occluded-windows",
                "about:blank",
            ]);
        }
        display.grant(&mut command);
    } else {
        // Only the Workspaces window is visible. Chromium owns profile storage and
        // renders the same tabs that the local driver exposes to the CLI and MCP.
        command.args([
            "--headless",
            "--force-device-scale-factor=1",
            "--restore-last-session",
        ]);
        command.arg(format!(
            "--window-size={},{}",
            config.screen.width, config.screen.height
        ));
        child::desktop_environment(&mut command);
    }
    let pipe = ChromiumPipe::attach(&mut command)?;
    let child = command.spawn()?;
    // The command holds the browser's ends of the pipe; while they are open here, the browser
    // exiting would not close the pipe.
    drop(command);
    Ok((child, pipe))
}

/// Resolves when the DevTools connection ends, from either side: Chromium closed its end, or
/// the client stopped reading or writing it.
async fn connection_ended(cdp: &Cdp) {
    let mut none = cdp.subscribe(Some(&SessionId::new(NO_SESSION)));
    while none.next().await.is_some() {}
}

/// Kills a browser that failed to come up and says why it was given up on.
async fn gone(child: &mut Child, why: &str) -> String {
    let _ = child.kill().await;
    why.to_owned()
}

/// Resolves once `shutdown` turns true. The guard `wait_for` returns is dropped here, so it is
/// never held across an await.
async fn stopping(shutdown: &mut watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|stop| *stop).await;
}

async fn request_close(cdp: &Cdp, deadline: tokio::time::Instant) {
    match tokio::time::timeout_at(deadline, cdp.call(None, &Close {})).await {
        // The browser may close the pipe before it answers.
        Ok(Ok(_) | Err(CdpError::Closed)) => {}
        Ok(Err(error)) => tracing::warn!(%error, "Browser.close failed"),
        Err(_) => tracing::warn!("Browser.close got no answer"),
    }
}

/// `Browser.close`, then up to [`CLOSE_GRACE`] for the process to exit, then SIGKILL.
async fn close(cdp: &Cdp, child: &mut Child) {
    let deadline = tokio::time::Instant::now() + CLOSE_GRACE;
    let asked = Instant::now();
    request_close(cdp, deadline).await;
    if let Ok(status) = tokio::time::timeout_at(deadline, child.wait()).await {
        let close_ms = asked.elapsed().as_millis();
        tracing::info!(status = %describe(status), close_ms, "browser closed");
    } else {
        let grace_s = CLOSE_GRACE.as_secs();
        tracing::warn!(grace_s, "the browser did not close in time; killing it");
        let _ = child.kill().await;
    }
}

/// The pause before the next start: 0.5 s, doubling up to 30 s, back to 0.5 s after a browser
/// that ran for a minute.
struct Backoff {
    next: Duration,
}

impl Backoff {
    const FIRST: Duration = Duration::from_millis(500);
    const LONGEST: Duration = Duration::from_secs(30);
    const STABLE: Duration = Duration::from_secs(60);

    fn after(&mut self, ran: Duration) -> Duration {
        if ran >= Self::STABLE {
            self.next = Self::FIRST;
        }
        let delay = self.next;
        self.next = (self.next * 2).min(Self::LONGEST);
        delay
    }
}

impl Default for Backoff {
    fn default() -> Self {
        Self { next: Self::FIRST }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use nb_cdp::fake::{Answer, FakeBrowser};
    use nb_driver::{AgentOnly, Counters, Options};
    use nix::errno::Errno;
    use nix::sys::signal::kill;
    use nix::unistd::Pid;
    use serde_json::json;
    use tokio::process::Command;

    use super::*;

    /// Launches `sleep` as the browser process, with a scripted browser on the DevTools
    /// connection, and keeps the scripted ends so the test can close them.
    fn fake_launch(
        browsers: Arc<Mutex<Vec<FakeBrowser>>>,
    ) -> impl Fn() -> Result<(Child, Cdp), String> {
        move || {
            let child = Command::new("sleep")
                .arg("60")
                .kill_on_drop(true)
                .spawn()
                .map_err(|error| error.to_string())?;
            let (cdp, browser) = FakeBrowser::connect(&CdpOptions::default());
            browser.answer(
                "Browser.getVersion",
                Answer::Result(json!({
                    "protocolVersion": "1.3",
                    "product": "Chrome/156.0.8078.114",
                    "revision": "@0",
                    "userAgent": "Mozilla/5.0",
                    "jsVersion": "15.6",
                })),
            );
            browser.answer_the_rest(Answer::Result(json!({})));
            browsers.lock().unwrap().push(browser);
            Ok((child, cdp))
        }
    }

    /// The browser state once `wanted` holds; fails the test after 5 s.
    async fn state_when(
        seen: &mut watch::Receiver<BrowserState>,
        wanted: impl FnMut(&BrowserState) -> bool,
    ) -> BrowserState {
        tokio::time::timeout(Duration::from_secs(5), seen.wait_for(wanted))
            .await
            .expect("the browser state did not come")
            .unwrap()
            .clone()
    }

    #[tokio::test]
    async fn a_browser_whose_devtools_connection_ends_is_killed_and_started_again() {
        let browsers = Arc::new(Mutex::new(Vec::new()));
        let driver = Driver::new(Options::default(), Arc::new(AgentOnly), Counters::default());
        let (state, mut seen) = watch::channel(BrowserState::default());
        let (_stop, shutdown) = watch::channel(false);
        let launch = fake_launch(Arc::clone(&browsers));
        let supervisor = tokio::spawn(keep_running(launch, driver, state, shutdown));

        let running = state_when(&mut seen, |state| state.status == BrowserStatus::Running).await;
        let first = Pid::from_raw(i32::try_from(running.pid.unwrap()).unwrap());
        assert_eq!(kill(first, None), Ok(()), "the browser process runs");

        // The connection ends; the process does not.
        browsers.lock().unwrap().remove(0).close();
        let state = state_when(&mut seen, |state| state.status != BrowserStatus::Running).await;
        assert_eq!(
            state.status,
            BrowserStatus::Restarting,
            "/readyz is 503 meanwhile"
        );
        assert!(state.cdp.is_none());
        assert_eq!(
            kill(first, None),
            Err(Errno::ESRCH),
            "the old process was killed"
        );

        // After the first pause, a new browser.
        let began = Instant::now();
        let state = state_when(&mut seen, |state| state.status == BrowserStatus::Running).await;
        assert!(began.elapsed() >= Duration::from_millis(400));
        assert_eq!(state.restarts, 1);
        assert_ne!(state.pid, Some(first.as_raw().unsigned_abs()));
        supervisor.abort();
    }

    #[test]
    fn backs_off_while_the_browser_keeps_failing_and_resets_once_it_ran() {
        let mut backoff = Backoff::default();
        let quick = Duration::from_secs(1);
        let delays: Vec<_> = (0..8).map(|_| backoff.after(quick).as_millis()).collect();
        assert_eq!(
            delays,
            [500, 1_000, 2_000, 4_000, 8_000, 16_000, 30_000, 30_000]
        );
        assert_eq!(
            backoff.after(Duration::from_secs(61)),
            Duration::from_millis(500)
        );
        assert_eq!(backoff.after(quick), Duration::from_secs(1));
    }
}

mod shared;
pub(super) use shared::{SharedBrowser, shared_profile};
