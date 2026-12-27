//! The profile lifecycle API has its own local socket. Its routes never
//! appear on a workspace socket, the public HTTP server, or an MCP listener.
use std::io;
use std::path::Path;

use axum::extract::State;
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use nb_api::ErrorCode;
use nb_api::workspace::{OpenWorkspace, WorkspaceId, WorkspaceSpec};
use serde::Deserialize;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;

use super::{Servers, routes, serve};
use crate::native::{self, SocketFile};
use crate::profile::{Action, Command, OpenError};

struct OwnerOnly(UnixListener);

impl serve::Accept for OwnerOnly {
    type Io = UnixStream;

    async fn accept(&self) -> io::Result<Self::Io> {
        loop {
            let (stream, _) = self.0.accept().await?;
            if stream.peer_cred()?.uid() == nix::unistd::Uid::effective().as_raw() {
                return Ok(stream);
            }
        }
    }
}

type Sender = mpsc::Sender<Command>;

pub(crate) fn start(
    root: &Path,
    tx: Sender,
    shutdown: watch::Receiver<bool>,
    server: bool,
    plugins: nb_plugin::Store,
) -> io::Result<(Servers, SocketFile)> {
    let (socket, file) = native::bind(root.join("manager.sock"))?;
    let limits = serve::Limits {
        max_body: 8192,
        ..serve::LIMITS
    };
    let app = Router::new()
        .route("/v1/workspaces/open", post(open).layer(Extension(plugins)))
        .route("/v1/workspaces/delete", post(delete_workspaces));
    let app = if server {
        app.route("/v1/workspaces", get(list))
            .route("/v1/workspaces/create", post(create))
            .route("/v1/workspaces/ensure", post(ensure))
            .route("/v1/workspaces/close", post(close))
    } else {
        app.route("/v1/profile/quit", post(quit))
    };
    let app = app
        .route_layer(from_fn_with_state(limits, serve::limit_body))
        .with_state(tx);
    let mut tasks = JoinSet::new();
    tasks.spawn(serve::serve(OwnerOnly(socket), app, limits, shutdown));
    Ok((Servers(tasks), file))
}

fn closing() -> Response {
    routes::refusal(
        StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::Busy,
        "the profile or workspace is shutting down",
    )
}

async fn open(
    State(tx): State<Sender>,
    Extension(store): Extension<nb_plugin::Store>,
    Json(mut request): Json<OpenWorkspace>,
) -> Response {
    // A slow mirror cannot hold the profile actor. Disconnecting drops this
    // handler before it can enqueue an open. The blocking task only refreshes
    // metadata and never owns a workspace or a grant.
    {
        let ids = std::mem::take(&mut request.plugins);
        let explicit = request.tools.take();
        let result =
            tokio::task::spawn_blocking(move || store.prepare_tools(&ids, explicit.as_ref())).await;
        request.tools = match result {
            Ok(Ok(selected)) => selected,
            Ok(Err(error)) => {
                return routes::refusal(
                    StatusCode::CONFLICT,
                    ErrorCode::WrongState,
                    error.to_string(),
                );
            }
            Err(_) => return closing(),
        };
    }
    dispatch(tx, Action::Open(request)).await
}

async fn list(State(tx): State<Sender>) -> Response {
    dispatch(tx, Action::List).await
}

async fn delete_workspaces(
    State(tx): State<Sender>,
    Json(request): Json<nb_api::workspace::deletion::Request>,
) -> Response {
    dispatch(tx, Action::Delete(request)).await
}

async fn create(State(tx): State<Sender>, Json(spec): Json<WorkspaceSpec>) -> Response {
    dispatch(tx, Action::Create(spec)).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ensure {
    thread_id: String,
    name: Option<String>,
}

async fn ensure(
    State(tx): State<Sender>,
    Json(Ensure { thread_id, name }): Json<Ensure>,
) -> Response {
    dispatch(tx, Action::Ensure { thread_id, name }).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Close {
    workspace: WorkspaceId,
}

async fn close(State(tx): State<Sender>, Json(request): Json<Close>) -> Response {
    dispatch(tx, Action::Close(request.workspace)).await
}

async fn quit(State(tx): State<Sender>) -> Response {
    dispatch(tx, Action::Quit).await
}

async fn dispatch(tx: Sender, action: Action) -> Response {
    let (reply, result) = oneshot::channel();
    if tx.send(Command { action, reply }).await.is_err() {
        return closing();
    }
    let result = match result.await {
        Ok(Ok(reply)) => reply.resolve().await,
        Ok(Err(error)) => Err(error),
        Err(_) => return closing(),
    };
    match result {
        Ok(result) => Json(result).into_response(),
        Err(OpenError::Closing) => closing(),
        Err(OpenError::Conflict(message)) => {
            routes::refusal(StatusCode::CONFLICT, ErrorCode::WrongState, message)
        }
        Err(OpenError::Missing) => routes::refusal(
            StatusCode::NOT_FOUND,
            ErrorCode::NotFound,
            "workspace does not exist",
        ),
        Err(OpenError::Io(error)) => {
            let (status, code) = match error.kind() {
                io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData => {
                    (StatusCode::BAD_REQUEST, ErrorCode::InvalidArgument)
                }
                io::ErrorKind::AddrInUse => (StatusCode::CONFLICT, ErrorCode::WrongState),
                _ => (StatusCode::INTERNAL_SERVER_ERROR, ErrorCode::Internal),
            };
            routes::refusal(status, code, error.to_string())
        }
    }
}
