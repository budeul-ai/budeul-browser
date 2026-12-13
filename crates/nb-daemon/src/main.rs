//! `budeul-browserd` supervises its own Chromium process in a container or in
//! compatibility mode. The native desktop app owns the tabs. Each profile's
//! daemon handles one app connection. Settings come from [`config`].
//!
//! The stop, from SIGTERM to exit, takes at most about 9 s, inside the 10 s the design gives it
//! and `podman stop` waits by default, whatever clients are connected or stalled: every call is
//! cancelled at once, the browser gets at most 7 s to close (`browser.rs`), the display 1 s
//! (`display.rs`), and the listeners [`DRAIN_GRACE`] after that to send what is left.

mod browser;
mod calls;
mod child;
mod config;
mod control;
mod dirs;
mod display;
mod events;
mod gate;
mod http;
mod journal;
mod marks;
mod native;
mod rules;
mod trace;

use std::io;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::watch;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use crate::browser::BrowserState;
use crate::config::Config;
use crate::display::{Display, DisplayError};
use crate::http::{AppState, Listeners};

/// How long the listeners get, once the browser and the display are stopped, to answer the
/// requests still open; a connection still open after that is closed.
const DRAIN_GRACE: Duration = Duration::from_secs(1);

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Display(#[from] DisplayError),
    #[error("{0}; stopping so the container is started again")]
    DisplayExited(String),
}

fn main() -> ExitCode {
    dirs::private_by_default();
    init_logging();
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(%error, "invalid configuration");
            return ExitCode::from(2);
        }
    };
    // One thread is enough for one browser and a handful of callers.
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::error!(%error, "cannot start the async runtime");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "stopped");
            ExitCode::FAILURE
        }
    }
}

fn init_logging() {
    let filter = std::env::var("BUDEUL_BROWSER_LOG").unwrap_or_else(|_| "info".to_owned());
    let (targets, problem) = match filter.parse::<Targets>() {
        Ok(targets) => (targets, None),
        Err(error) => ("info".parse().unwrap_or_default(), Some(error)),
    };
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(io::stderr)
                .with_ansi(false),
        )
        .with(targets)
        .init();
    if let Some(error) = problem {
        tracing::warn!(%error, filter, "BUDEUL_BROWSER_LOG is not a log filter; using info");
    }
}

async fn run(config: Config) -> Result<(), Error> {
    let started = Instant::now();
    // Take both leases before unlinking any stale Unix socket or touching the
    // browser. Alternate run directories cannot attach to a profile twice.
    let _leases = if config.desktop() {
        dirs::own(&config.data_dir, dirs::PRIVATE)?;
        dirs::own(&config.run_dir, dirs::PRIVATE)?;
        Some((
            dirs::lock_session(&config.data_dir)?,
            dirs::lock_session(&config.run_dir)?,
        ))
    } else {
        dirs::own(&config.run_dir, dirs::RUN)?;
        None
    };
    for dir in [
        config.profile_dir(),
        config.downloads_dir(),
        config.journal_dir(),
        config.trace_dir(),
    ] {
        dirs::own(&dir, dirs::PRIVATE)?;
    }
    let journal = config.journal_dir();
    dirs::tighten_files(&journal).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "cannot make the files in {} private: {error}",
                journal.display()
            ),
        )
    })?;
    let config = Arc::new(config);
    let (shutdown, shutting_down) = watch::channel(false);
    let (browser, browser_state) = watch::channel(BrowserState::default());

    let app = AppState::open(Arc::clone(&config), browser_state.clone(), started)?;
    let listeners = Listeners::bind(&config).await?;
    let desktop_sockets = if config.desktop() {
        Some([
            native::SocketFile::track(config.agent_socket())?,
            native::SocketFile::track(config.control_socket())?,
        ])
    } else {
        None
    };
    tokio::spawn(events::watch_browser(app.events.clone(), browser_state));
    let servers = listeners.serve(&app, &shutting_down);
    tracing::info!(desktop = config.desktop(), native = config.native(), run_dir = %config.run_dir.display(), ms = started.elapsed().as_millis(), "serving");

    let mut display = if config.desktop() {
        None
    } else {
        Some(Display::start(&config).await?)
    };
    let supervisor = browser::supervise(
        Arc::clone(&config),
        display.as_ref().map(Display::client),
        app.driver.clone(),
        browser,
        shutting_down,
    );
    tokio::pin!(supervisor);

    let (mut outcome, supervisor_done) = tokio::select! {
        () = stop_signal() => (Ok(()), false),
        () = app.desktop_quit.notified(), if config.desktop() => (Ok(()), false),
        result = &mut supervisor => (result.map_err(Error::Io), true),
        exit = async {
            match &mut display {
                Some(display) => display.exited().await,
                None => std::future::pending().await,
            }
        } => (Err(Error::DisplayExited(exit)), false),
    };
    let stopping = Instant::now();
    // Calls first: a call that waits for its turn or for a browser must not wait for one that
    // will not come.
    let cancelled = app.calls.close();
    // The event streams end, so that their connections do not keep the listeners open.
    app.events.close();
    tracing::info!(cancelled, "shutting down");
    let _ = shutdown.send(true);
    if !supervisor_done {
        outcome = outcome.and(supervisor.await.map_err(Error::Io));
    }
    if let Some(display) = display {
        display.stop().await;
    }
    servers.stop(DRAIN_GRACE).await;
    drop(desktop_sockets);
    tracing::info!(ms = stopping.elapsed().as_millis(), "stopped");
    outcome
}

/// SIGTERM, as Kubernetes and `podman stop` send it, or SIGINT from a terminal.
async fn stop_signal() {
    let (Ok(mut terminate), Ok(mut interrupt)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) else {
        tracing::error!("cannot listen for signals; only a kill stops the daemon");
        return std::future::pending().await;
    };
    tokio::select! {
        _ = terminate.recv() => tracing::info!("SIGTERM"),
        _ = interrupt.recv() => tracing::info!("SIGINT"),
    }
}
