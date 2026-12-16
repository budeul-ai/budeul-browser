//! One live browser workspace. Each instance owns all of its call state,
//! access policy, listener lifetimes and driver. The profile only shares login
//! storage and physical browser resources, never a driver's active tab.
use std::io;
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::watch;

use crate::browser::{self, BrowserState, SharedBrowser};
use crate::config::Config;
use crate::display::Client;
use crate::http::{AppState, Listeners};
use crate::native::SocketFile;
use crate::{DRAIN_GRACE, dirs, events};

#[derive(Clone)]
pub(super) enum Host {
    Dedicated(Option<Client>),
    Shared(SharedBrowser),
}

pub(super) struct WorkspaceRuntime {
    pub state: AppState,
    browser: watch::Sender<BrowserState>,
    listeners: Listeners,
    // Drop only after draining the servers. A concurrent open must not
    // mistake a stale worker for the next generation of this workspace.
    _sockets: Option<[SocketFile; 2]>,
}

impl WorkspaceRuntime {
    pub async fn bind(config: Config) -> io::Result<Self> {
        let start = Instant::now();
        dirs::prepare_workspace(&config)?;
        let config = Arc::new(config);
        let (browser, status) = watch::channel(BrowserState::default());
        let state = AppState::open(Arc::clone(&config), status.clone(), start)?;
        let listeners = Listeners::bind(&config).await?;
        let sockets = if config.desktop() || config.multi_server() {
            Some([
                SocketFile::track(config.agent_socket())?,
                SocketFile::track(config.control_socket())?,
            ])
        } else {
            None
        };
        tokio::spawn(events::watch_browser(state.events.clone(), status));
        tracing::info!(workspace=%config.initial_workspace(), desktop=config.desktop(), native=config.native(), ms=start.elapsed().as_millis(), "serving workspace");
        Ok(Self {
            state,
            browser,
            listeners,
            _sockets: sockets,
        })
    }

    /// Stop only this workspace on last-tab close or a workspace quit request.
    /// All workers receive the same profile shutdown, but never send it.
    pub async fn run(
        self,
        host: Host,
        mut profile_shutdown: watch::Receiver<bool>,
    ) -> io::Result<()> {
        let (stop, stopping) = watch::channel(false);
        let app = self.state;
        let servers = self.listeners.serve(&app, &stopping);
        let supervisor = async {
            match host {
                Host::Dedicated(display) => {
                    browser::supervise(
                        Arc::clone(&app.config),
                        display,
                        app.driver.clone(),
                        self.browser,
                        stopping,
                    )
                    .await
                }
                Host::Shared(browser) => {
                    browser
                        .serve(&app.config, &app.driver, self.browser, stopping)
                        .await
                }
            }
        };
        tokio::pin!(supervisor);
        let outcome = tokio::select! {
            _ = profile_shutdown.wait_for(|s| *s) => None,
            () = app.workspace_quit.notified() => None,
            result = &mut supervisor => Some(result),
        };
        if let Some(input) = &app.input {
            input.leave(app.config.initial_workspace());
        }
        let cancelled = app.calls.close();
        app.events.close();
        tracing::info!(workspace=%app.config.initial_workspace(),cancelled,"closing workspace");
        let _ = stop.send(true);
        let result = match outcome {
            None => supervisor.await,
            Some(result) => result,
        };
        // A disconnected HTTP caller may still have a worker committing its
        // ticket. Keep ownership of the journal until these workers finish.
        let deadline = tokio::time::Instant::now() + DRAIN_GRACE;
        tokio::join!(servers.stop(DRAIN_GRACE), async {
            app.calls.drain(deadline).await;
            if let Some(trace) = &app.trace {
                trace.drain(deadline).await;
            }
        });
        result
    }
}
