//! `budeul-browserd` supervises its own Chromium process in a container or in
//! compatibility mode. The native desktop app owns the tabs. Each profile's
//! daemon manages an independent driver and connection per open workspace.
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
mod input;
mod journal;
mod marks;
mod native;
mod profile;
mod rules;
mod server_mux;
mod trace;
mod workspace;

use std::io;
use std::process::ExitCode;
use std::time::Duration;

use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::watch;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use crate::config::Config;
use crate::display::{Display, DisplayError};
use crate::workspace::WorkspaceRuntime;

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
    // Keep independent browser work moving while another workspace decodes
    // a large page. The standalone server retains its single-thread runtime.
    let mut builder = if config.managed() {
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        builder.worker_threads(2);
        builder
    } else {
        tokio::runtime::Builder::new_current_thread()
    };
    let runtime = match builder.enable_all().build() {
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

async fn run(mut config: Config) -> Result<(), Error> {
    // Take both leases before unlinking any stale Unix socket or touching the
    // browser. Alternate run directories cannot attach to a profile twice.
    let _leases = if config.desktop() || config.multi_server() {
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

    if config.managed() {
        let catalog = nb_api::workspace::Catalog::read(&config.data_dir)?;
        if catalog.public_search != config.policy.public_search {
            if config.multi_server()
                && config.policy.public_search
                && !config.profile_dir().try_exists()?
                && !config.data_dir.join("workspaces.json").try_exists()?
            {
                nb_api::workspace::Catalog {
                    public_search: true,
                    ..Default::default()
                }
                .write(&config.data_dir)?;
            } else {
                return Err(io::Error::other(
                    "profile kind mismatch; use a new dedicated public profile",
                )
                .into());
            }
        }
    }
    // A desktop launcher has already handled startup before taking its lease.
    if !config.desktop() && !config.policy.public_search && !config.dev_cdp {
        let plugins = config.plugins();
        tokio::task::spawn_blocking(move || plugins.renew_expired())
            .await
            .map_err(io::Error::other)?;
    }
    if config.policy.public_search {
        let plugins = config.plugins();
        tokio::spawn(async move {
            loop {
                let copy = plugins.clone();
                let _ = tokio::task::spawn_blocking(move || copy.refresh(false, None)).await;
                tokio::time::sleep(Duration::from_secs(300)).await;
            }
        });
    }
    // The original container and explicit Chromium compatibility mode use
    // the very same workspace execution state and shutdown contract.
    let mut display = if config.desktop() {
        None
    } else {
        Some(Display::start(&config).await?)
    };
    let (shutdown, stop) = watch::channel(false);
    let client = display.as_ref().map(Display::client);
    let workspace = async move {
        if config.multi_server() {
            let display = client.ok_or_else(|| io::Error::other("missing server display"))?;
            browser::shared_profile(config, &display, stop).await
        } else if config.native() {
            profile::run(config, None, stop).await
        } else {
            config.grant_plugins().map_err(io::Error::other)?;
            WorkspaceRuntime::bind(config)
                .await?
                .run(workspace::Host::Dedicated(client), stop)
                .await
        }
    };
    tokio::pin!(workspace);
    let (mut outcome, done) = tokio::select! {
        () = stop_signal() => (Ok(()), false),
        result = &mut workspace => (result.map_err(Error::Io), true),
        exit = async {
            match &mut display {
                Some(display) => display.exited().await,
                None => std::future::pending().await,
            }
        } => (Err(Error::DisplayExited(exit)), false),
    };
    let stopping = std::time::Instant::now();
    if !done {
        shutdown.send_replace(true);
        outcome = outcome.and(workspace.await.map_err(Error::Io));
    }
    if let Some(display) = display {
        display.stop().await;
    }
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
