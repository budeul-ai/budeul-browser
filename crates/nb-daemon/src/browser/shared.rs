//! One physical server browser, with a virtual CDP connection for each
//! workspace. The profile owns the child process and handles its shutdown.
use std::io;

use nb_cdp::protocol::browser::GetVersion;
use nb_driver::Driver;
use tokio::sync::watch;
use tokio::time::timeout;

use super::{
    BrowserState, CLOSE_GRACE, Client, Config, Engine, READY_TIMEOUT, connection_ended,
    publish_ready, spawn_chromium, stopping,
};
use crate::server_mux::ServerMux;
use crate::{dirs, profile};

#[derive(Clone)]
pub(crate) struct SharedBrowser {
    mux: ServerMux,
    pid: Option<u32>,
}

impl SharedBrowser {
    pub(crate) async fn serve(
        self,
        config: &Config,
        driver: &Driver,
        status: watch::Sender<BrowserState>,
        mut shutdown: watch::Receiver<bool>,
    ) -> io::Result<()> {
        let first_tab = driver.counters().next_tab;
        let mut connection = None;
        let session = async {
            let startup = async {
                let cdp = self
                    .mux
                    .connect(config.initial_workspace().clone(), config.downloads_dir())
                    .await?;
                connection = Some(cdp.clone());
                let version = cdp
                    .call(None, &GetVersion {})
                    .await
                    .map_err(io::Error::other)?;
                driver
                    .attach_workspace(&cdp)
                    .await
                    .map_err(io::Error::other)?;
                Ok::<_, io::Error>((cdp, version))
            };
            let (cdp, version) = timeout(READY_TIMEOUT, startup).await.map_err(|_| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    "shared browser workspace did not become ready",
                )
            })??;
            publish_ready(&status, &cdp, self.pid, version);
            connection_ended(&cdp).await;
            Err(io::Error::other("workspace browser connection closed"))
        };
        let result = tokio::select! {
            result = session => result,
            () = stopping(&mut shutdown) => Ok(()),
            () = driver.all_tabs_closed(first_tab), if !config.initial_workspace().is_default() => Ok(()),
        };
        status.send_modify(|s| {
            s.cdp = None;
            s.status = nb_api::info::BrowserStatus::Stopping;
            s.ready_at = None;
        });
        driver.detach();
        if let Some(cdp) = connection {
            // This closes the virtual connection and its targets only. The
            // physical Browser.close is reserved for the profile supervisor.
            super::request_close(
                &cdp,
                tokio::time::Instant::now() + std::time::Duration::from_secs(1),
            )
            .await;
            cdp.disconnect();
        }
        result
    }
}

pub(crate) async fn shared_profile(
    config: Config,
    display: &Client,
    mut shutdown: watch::Receiver<bool>,
) -> io::Result<()> {
    let Engine::Chromium(executable) = &config.engine else {
        return Err(io::Error::other("server workspaces require Chromium"));
    };
    dirs::prepare_workspace(&config)?;
    let (mut child, pipe) = spawn_chromium(&config, executable, Some(display))?;
    let mux = ServerMux::start(
        pipe,
        config.data_dir.join("download-staging"),
        config.policy.public_search,
    )?;
    let browser = SharedBrowser {
        mux: mux.clone(),
        pid: child.id(),
    };
    let (stop, stopped) = watch::channel(false);
    let profile = profile::run(config, Some(browser), stopped);
    tokio::pin!(profile);
    let (result, done) = tokio::select! {
        result = &mut profile => (result,true),
        status = child.wait() => (Err(io::Error::other(super::describe(status))),false),
        () = mux.closed() => (Err(io::Error::other("shared browser pipe closed")),false),
        () = stopping(&mut shutdown) => (Ok(()),false),
    };
    if !done {
        stop.send_replace(true);
        let _ = profile.await;
    }
    if child.id().is_some()
        && timeout(CLOSE_GRACE, async {
            let _ = mux.shutdown().await;
            child.wait().await
        })
        .await
        .is_err()
    {
        child.kill().await?;
    }
    result
}
