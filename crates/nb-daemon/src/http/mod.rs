//! The HTTP API on one TCP port and two Unix sockets, each with its own access rule.

mod access;
mod control;
mod help;
#[cfg(test)]
mod people;
mod review;
mod routes;
mod serve;
#[cfg(test)]
mod tests;
mod tools;
mod trace;

use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::middleware::from_fn_with_state;
use tokio::net::{TcpListener, UnixListener};
use tokio::sync::watch;
use tokio::task::JoinSet;

use access::{Access, Listener};
pub use routes::AppState;
use serve::{LIMITS, Limits};

use crate::config::Config;

/// Anyone in the container may use the agent socket; only the daemon's user the control socket.
const AGENT_SOCKET_MODE: u32 = 0o666;
const CONTROL_SOCKET_MODE: u32 = 0o600;

/// The bound listeners, so the daemon answers before the browser is up.
pub struct Listeners {
    tcp: TcpListener,
    agent: UnixListener,
    control: UnixListener,
}

/// The three listeners being served.
pub struct Servers(JoinSet<()>);

impl Listeners {
    pub async fn bind(config: &Config) -> io::Result<Self> {
        let tcp = TcpListener::bind(config.listen)
            .await
            .map_err(|error| context(&error, &format!("cannot listen on {}", config.listen)))?;
        let agent = bind_socket(&config.agent_socket(), AGENT_SOCKET_MODE)?;
        let control = bind_socket(&config.control_socket(), CONTROL_SOCKET_MODE)?;
        Ok(Self {
            tcp,
            agent,
            control,
        })
    }

    /// Serves until `shutdown` turns true, then lets open requests finish; see
    /// [`Servers::stop`].
    pub fn serve(self, state: &AppState, shutdown: &watch::Receiver<bool>) -> Servers {
        let app = |listener| app(state, listener, LIMITS);
        let mut servers = JoinSet::new();
        servers.spawn(serve::serve(
            self.tcp,
            app(Listener::Tcp),
            LIMITS,
            shutdown.clone(),
        ));
        servers.spawn(serve::serve(
            self.agent,
            app(Listener::AgentSocket),
            LIMITS,
            shutdown.clone(),
        ));
        servers.spawn(serve::serve(
            self.control,
            app(Listener::ControlSocket),
            LIMITS,
            shutdown.clone(),
        ));
        Servers(servers)
    }
}

impl Servers {
    /// After the shutdown: waits up to `grace` for the open requests to be answered, then
    /// closes whatever connections are left, such as a client that never finishes its request.
    pub async fn stop(mut self, grace: Duration) {
        let drained = tokio::time::timeout(grace, async {
            while let Some(served) = self.0.join_next().await {
                if let Err(error) = served {
                    tracing::warn!(%error, "a listener task failed");
                }
            }
        })
        .await;
        if drained.is_err() {
            tracing::warn!(
                grace_ms = grace.as_millis(),
                "connections were still open; closed them"
            );
            self.0.shutdown().await;
        }
    }
}

/// The routes with the access rule of `listener` around them: who may call is checked first,
/// then the body is read within `limits`.
///
/// The live view is served beside them on the TCP port and the control socket, outside that
/// check, because a person who watches has a live token and no other, which the live view
/// checks itself. The agent's socket does not have it: there its paths are refused like
/// everything else outside the tools.
fn app(state: &AppState, listener: Listener, limits: Limits) -> axum::Router {
    let access = Access::new(
        listener,
        Arc::clone(&state.config.tokens),
        Arc::clone(state.live.tokens()),
    );
    let served = routes::router(state.clone())
        .layer(from_fn_with_state(limits, serve::limit_body))
        .layer(from_fn_with_state(access, access::authorize));
    match listener {
        Listener::AgentSocket => served,
        // The live view's paths answer a wrong method with an error body like the rest.
        Listener::Tcp | Listener::ControlSocket => served
            .merge(nb_live::router(Arc::clone(&state.live)))
            .method_not_allowed_fallback(routes::wrong_method),
    }
}

/// Binds a Unix socket in place of one a previous run left behind.
fn bind_socket(path: &Path, mode: u32) -> io::Result<UnixListener> {
    let shown = path.display();
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(context(&error, &format!("cannot remove {shown}")));
        }
        _ => {}
    }
    let listener = UnixListener::bind(path)
        .map_err(|error| context(&error, &format!("cannot listen on {shown}")))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .map_err(|error| context(&error, &format!("cannot set the mode of {shown}")))?;
    Ok(listener)
}

fn context(error: &io::Error, what: &str) -> io::Error {
    io::Error::new(error.kind(), format!("{what}: {error}"))
}
