//! Serves the live routes on TCP against a running Xvnc, with a gate that can be flipped, so the
//! relay can be tried against a real display before the daemon serves it. A test tool.
//!
//! ```text
//! serve --display /run/nodeul-browser/vnc.sock --listen 127.0.0.1:7316 --tokens DIR
//!       [--stall SECONDS] [--dev-links]
//! ```
//!
//! - At start it makes a controller and a viewer token (one hour each) and writes them to
//!   `DIR/controller.token` and `DIR/viewer.token`, new files of mode 0600. It never prints them.
//! - The gate: `POST /v1/control/take` and `/v1/control/release` with a controller live token as
//!   bearer token give that token input and take it back, as the daemon's routes will.
//! - `GET /dev/stats`: input messages that went through, the holder's token id, tokens with a
//!   connection open.
//! - With `--dev-links`, for a browser that cannot be handed a token another way:
//!   `GET /dev/viewer?role=viewer|controller` redirects to the viewer page with that token in the
//!   fragment, and `GET /dev/field` is a page that is one large text field. Anyone who reaches
//!   the port then gets the tokens: bind it to a loopback address.

use std::error::Error;
use std::fs::OpenOptions;
use std::io::Write;
use std::net::SocketAddr;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::serve::ListenerExt;
use nb_api::control::{ControlState, LiveRole, LiveTokenId};
use nb_live::{InputGate, Live, LiveLimits, LiveTokens, LiveView, MAX_TTL, TokenInfo};
use tokio::net::TcpListener;

const USAGE: &str = "usage: serve --display SOCKET --listen ADDR --tokens DIR [--stall SECONDS] \
                     [--dev-links]";

struct Args {
    display: PathBuf,
    listen: SocketAddr,
    tokens: PathBuf,
    stall: Duration,
    dev_links: bool,
}

impl Args {
    fn parse() -> Result<Self, String> {
        let mut display = None;
        let mut listen = None;
        let mut tokens = None;
        let mut stall = LiveLimits::default().stall;
        let mut dev_links = false;
        let mut args = std::env::args().skip(1);
        while let Some(flag) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value"));
            match flag.as_str() {
                "--display" => display = Some(PathBuf::from(value()?)),
                "--listen" => {
                    listen = Some(
                        value()?
                            .parse()
                            .map_err(|error| format!("--listen: {error}"))?,
                    );
                }
                "--tokens" => tokens = Some(PathBuf::from(value()?)),
                "--stall" => {
                    let seconds = value()?
                        .parse()
                        .map_err(|error| format!("--stall: {error}"))?;
                    stall = Duration::from_secs(seconds);
                }
                "--dev-links" => dev_links = true,
                other => return Err(format!("unknown argument {other}\n{USAGE}")),
            }
        }
        Ok(Self {
            display: display.ok_or(USAGE)?,
            listen: listen.ok_or(USAGE)?,
            tokens: tokens.ok_or(USAGE)?,
            stall,
            dev_links,
        })
    }
}

/// The flippable gate: the token that holds input, or nobody (the agent drives).
#[derive(Default)]
struct Gate {
    holder: AtomicU64,
    holder_label: Mutex<Option<String>>,
    inputs: AtomicU64,
    open_tokens: AtomicU64,
}

impl InputGate for Gate {
    fn may_send(&self, token: LiveTokenId) -> bool {
        self.holder.load(Ordering::Acquire) == token.0
    }

    fn input_seen(&self, _token: LiveTokenId) {
        self.inputs.fetch_add(1, Ordering::AcqRel);
    }

    fn view(&self, token: LiveTokenId) -> LiveView {
        let holder = self.holder.load(Ordering::Acquire);
        LiveView {
            control: if holder == 0 {
                ControlState::Agent
            } else {
                ControlState::Human
            },
            holder: self
                .holder_label
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            holds_input: holder == token.0,
            help: None,
        }
    }

    fn opened(&self, token: &TokenInfo) {
        self.open_tokens.fetch_add(1, Ordering::AcqRel);
        tracing::info!(token = token.id.0, "the token's first connection opened");
    }

    fn closed(&self, token: LiveTokenId) {
        self.open_tokens.fetch_sub(1, Ordering::AcqRel);
        tracing::info!(token = token.0, "the token's last connection closed");
    }
}

struct App {
    tokens: Arc<LiveTokens>,
    gate: Arc<Gate>,
    /// For `/dev/viewer` only.
    secrets: [(LiveRole, String); 2],
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    let args = Args::parse()?;
    let tokens = Arc::new(LiveTokens::new());
    let controller = tokens.issue(LiveRole::Controller, "controller (example)", MAX_TTL)?;
    let viewer = tokens.issue(LiveRole::Viewer, "viewer (example)", MAX_TTL)?;
    std::fs::create_dir_all(&args.tokens)?;
    write_secret(
        &args.tokens.join("controller.token"),
        controller.secret.expose(),
    )?;
    write_secret(&args.tokens.join("viewer.token"), viewer.secret.expose())?;
    let gate = Arc::new(Gate::default());
    let limits = LiveLimits {
        stall: args.stall,
        ..LiveLimits::default()
    };
    let live = Arc::new(Live::new(
        Arc::clone(&tokens),
        Arc::clone(&gate) as Arc<dyn InputGate>,
        args.display,
        limits,
    ));
    let app = Arc::new(App {
        tokens,
        gate,
        secrets: [
            (LiveRole::Controller, controller.secret.expose().to_owned()),
            (LiveRole::Viewer, viewer.secret.expose().to_owned()),
        ],
    });
    let mut routes = Router::new()
        .route("/v1/control/take", post(take))
        .route("/v1/control/release", post(release))
        .route("/dev/stats", get(stats));
    if args.dev_links {
        routes = routes
            .route("/dev/viewer", get(viewer_link))
            .route("/dev/field", get(field));
    }
    let routes = routes.with_state(app).merge(nb_live::router(live));
    let listener = TcpListener::bind(args.listen).await?;
    tracing::info!(address = %listener.local_addr()?, dev_links = args.dev_links, "serving the live routes");
    // Without it the end of each screen update can wait for the viewer's delayed ACK (about
    // 40 ms on Linux): Nagle holds back the last short segment. The daemon must do the same.
    let listener = listener.tap_io(|tcp| {
        if let Err(error) = tcp.set_nodelay(true) {
            tracing::warn!(%error, "cannot turn Nagle's algorithm off");
        }
    });
    axum::serve(listener, routes).await?;
    Ok(())
}

/// A new file only this user can read, in place of one an earlier run left.
fn write_secret(path: &Path, secret: &str) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(secret.as_bytes())
}

/// The controller token a take or release call carries: one that has not expired to take, also
/// one whose connection still holds control to hand back, as in the daemon.
fn controller(app: &App, headers: &HeaderMap, releasing: bool) -> Result<TokenInfo, Response> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or_else(|| StatusCode::UNAUTHORIZED.into_response())?
        .trim();
    let info = if releasing {
        app.tokens.check_connected(token)
    } else {
        app.tokens.check(token)
    };
    let info = info.ok_or_else(|| StatusCode::UNAUTHORIZED.into_response())?;
    if info.role == LiveRole::Controller {
        Ok(info)
    } else {
        Err(StatusCode::FORBIDDEN.into_response())
    }
}

async fn take(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    match controller(&app, &headers, false) {
        Ok(info) => {
            *app.gate
                .holder_label
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(info.label);
            app.gate.holder.store(info.id.0, Ordering::Release);
            tracing::info!(token = info.id.0, "took control");
            r#"{"ok":true}"#.into_response()
        }
        Err(refused) => refused,
    }
}

async fn release(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    match controller(&app, &headers, true) {
        Ok(info) => {
            app.gate.holder.store(0, Ordering::Release);
            *app.gate
                .holder_label
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = None;
            tracing::info!(token = info.id.0, "handed control back");
            r#"{"ok":true}"#.into_response()
        }
        Err(refused) => refused,
    }
}

async fn stats(State(app): State<Arc<App>>) -> Response {
    let gate = &app.gate;
    format!(
        r#"{{"inputs":{},"holder":{},"open_tokens":{}}}"#,
        gate.inputs.load(Ordering::Acquire),
        gate.holder.load(Ordering::Acquire),
        gate.open_tokens.load(Ordering::Acquire)
    )
    .into_response()
}

async fn viewer_link(State(app): State<Arc<App>>, RawQuery(query): RawQuery) -> Response {
    let role = match query.as_deref() {
        Some("role=controller") => LiveRole::Controller,
        Some("role=viewer") => LiveRole::Viewer,
        _ => return (StatusCode::BAD_REQUEST, "role=viewer or role=controller").into_response(),
    };
    let secret = app
        .secrets
        .iter()
        .find_map(|(held, secret)| (*held == role).then_some(secret))
        .map_or("", String::as_str);
    Redirect::to(&format!("/live/#token={secret}")).into_response()
}

async fn field() -> Html<&'static str> {
    Html(
        "<!doctype html><title>field</title><textarea id=field aria-label=field autofocus \
         style=\"position:fixed;inset:0;width:100%;height:100%;font-size:32px\"></textarea>",
    )
}
