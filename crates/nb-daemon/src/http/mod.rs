//! The HTTP API on one TCP port and two Unix sockets, each with its own access rule.

mod access;
mod control;
mod desktop;
mod help;
mod input;
pub(crate) mod manager;
mod mcp;
#[cfg(test)]
mod people;
mod review;
mod routes;
mod serve;
mod site;
#[cfg(test)]
mod tests;
mod tools;
mod trace;

use std::io;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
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
    tcp: Option<TcpListener>,
    agent: UnixListener,
    control: UnixListener,
}

/// The three listeners being served.
pub struct Servers(JoinSet<()>);

impl Listeners {
    pub async fn bind(config: &Config) -> io::Result<Self> {
        let tcp = match config.listen() {
            None => None,
            Some(addr) => Some(
                TcpListener::bind(addr)
                    .await
                    .map_err(|error| context(&error, &format!("cannot listen on {addr}")))?,
            ),
        };
        let agent_mode = if config.desktop() || config.multi_server() {
            CONTROL_SOCKET_MODE
        } else {
            AGENT_SOCKET_MODE
        };
        let agent = bind_socket(&config.agent_socket(), agent_mode)?;
        let control =
            bind_socket(&config.control_socket(), CONTROL_SOCKET_MODE).inspect_err(|_| {
                let _ = std::fs::remove_file(config.agent_socket());
            })?;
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
        if let Some(tcp) = self.tcp {
            servers.spawn(serve::serve(
                tcp,
                app(Listener::Tcp),
                LIMITS,
                shutdown.clone(),
            ));
        }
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
    if state.config.dedicated_mcp() && listener == Listener::Tcp {
        // Construct a separate router. Nothing else, including the otherwise
        // public health probes, is registered on a desktop's optional port.
        return mcp::router(state.clone())
            .route_layer(from_fn_with_state(limits, serve::limit_body))
            .route_layer(from_fn_with_state(access, access::authorize));
    }
    let mut served = routes::router(state.clone());
    if listener == Listener::Tcp {
        served = served.merge(mcp::router(state.clone()));
    }
    let served = served
        .layer(from_fn_with_state(limits, serve::limit_body))
        .layer(from_fn_with_state(access, access::authorize));
    if state.config.desktop() || state.config.multi_server() {
        return served;
    }
    match listener {
        Listener::AgentSocket => served,
        // The live view's paths answer a wrong method with an error body like the rest.
        Listener::Tcp | Listener::ControlSocket => served
            .merge(nb_live::router(Arc::clone(&state.live)))
            .method_not_allowed_fallback(routes::wrong_method),
    }
}

/// Serves the input area on its own listener, until `shutdown` turns true.
pub async fn serve_input(
    listener: TcpListener,
    input: nb_input::Input,
    shutdown: watch::Receiver<bool>,
) {
    let limits = Limits {
        max_body: nb_input::MAX_BODY,
        ..LIMITS
    };
    let app = nb_input::router(input).layer(from_fn_with_state(limits, serve::limit_body));
    serve::serve(listener, app, limits, shutdown).await;
}

/// Binds a Unix socket in place of one a previous run left behind.
fn bind_socket(path: &Path, mode: u32) -> io::Result<UnixListener> {
    let shown = path.display();
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => std::fs::remove_file(path)?,
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{shown} is not a socket"),
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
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
