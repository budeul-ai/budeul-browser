//! `nodeul-browserd`: runs inside the browser container under a small init. It starts the
//! virtual display, the window manager and Chromium, keeps Chromium running, and serves the
//! browser over HTTP. Settings come from the environment; see [`config`].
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
    let filter = std::env::var("NODEUL_BROWSER_LOG").unwrap_or_else(|_| "info".to_owned());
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
        tracing::warn!(%error, filter, "NODEUL_BROWSER_LOG is not a log filter; using info");
    }
}

async fn run(config: Config) -> Result<(), Error> {
    let started = Instant::now();
    dirs::own(&config.run_dir, dirs::RUN)?;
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

    let listeners = Listeners::bind(&config).await?;
    let app = AppState::open(Arc::clone(&config), browser_state.clone(), started)?;
    tokio::spawn(events::watch_browser(app.events.clone(), browser_state));
    let servers = listeners.serve(&app, &shutting_down);
    tracing::info!(listen = %config.listen, run_dir = %config.run_dir.display(), ms = started.elapsed().as_millis(), "serving");

    let mut display = Display::start(&config).await?;
    let supervisor = tokio::spawn(browser::supervise(
        Arc::clone(&config),
        display.client(),
        app.driver.clone(),
        browser,
        shutting_down,
    ));

    let outcome = tokio::select! {
        () = stop_signal() => Ok(()),
        exit = display.exited() => Err(Error::DisplayExited(exit)),
    };
    let stopping = Instant::now();
    // Calls first: a call that waits for its turn or for a browser must not wait for one that
    // will not come.
    let cancelled = app.calls.close();
    // The event streams end, so that their connections do not keep the listeners open.
    app.events.close();
    tracing::info!(cancelled, "shutting down");
    let _ = shutdown.send(true);
    if let Err(error) = supervisor.await {
        tracing::error!(%error, "the browser supervisor failed");
    }
    display.stop().await;
    servers.stop(DRAIN_GRACE).await;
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
