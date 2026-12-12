//! Per-profile operations for the native profile windows. The daemon owns Chromium. This
//! short-lived launcher serializes concurrent opens, waits for readiness, then disconnects.
mod bridge;
mod session;
mod workspaces;

use std::error::Error;
use std::io;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use nb_api::control::StateResponse;
use nb_cli::client::{Answer, ClientError, Endpoint};
use nb_cli::profiles::{self, DEFAULT, Profile};
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Args)]
struct Target {
    #[arg(default_value = DEFAULT)]
    profile: String,
}

#[derive(Subcommand)]
enum Action {
    List,
    /// Read the current workspace of every local profile without opening a browser.
    Workspaces,
    /// Request one set of eligible page previews when the user opens the overview.
    Overview,
    /// Serve the native window's frame and input messages on a private pipe.
    Bridge(Target),
    Create(Target),
    Open(Target),
    Focus(Target),
    State(Target),
    Take(Target),
    Release(Target),
    Quit(Target),
    /// Close running profiles, trying every profile even if one fails.
    QuitAll,
}

#[derive(Parser)]
#[command(version, about = "Manage local budeul Browser desktop windows")]
struct Desktop {
    #[command(subcommand)]
    action: Action,
}

fn main() -> ExitCode {
    let args = Desktop::parse();
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Into::into)
        .and_then(|rt| rt.block_on(run(args.action)));
    match result {
        Ok(value) => {
            if !value.is_null() {
                println!("{value}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

fn check(answer: &Answer) -> Result<()> {
    if answer.status.is_success() {
        return Ok(());
    }
    Err(format!(
        "daemon returned {}: {}",
        answer.status,
        String::from_utf8_lossy(&answer.body)
    )
    .into())
}

async fn run(action: Action) -> Result<Value> {
    match action {
        Action::List => Ok(json!(profiles::list()?)),
        Action::Workspaces => Ok(serde_json::to_value(workspaces::list().await?)?),
        Action::Overview => workspaces::overview().await,
        Action::Bridge(target) => {
            bridge::serve(&target.endpoint()?).await?;
            Ok(Value::Null)
        }
        Action::Create(target) => {
            Profile::create(&target.profile)?;
            Ok(json!({"profile": target.profile}))
        }
        Action::Open(target) => {
            let profile = if target.profile == DEFAULT {
                Profile::open_default()?
            } else {
                Profile::existing(&target.profile)?
            };
            session::open(&profile).await?;
            Ok(json!({"open": true}))
        }
        Action::Quit(target) => {
            session::quit(&Profile::existing(&target.profile)?).await?;
            Ok(json!({"open": false}))
        }
        Action::QuitAll => {
            session::quit_all().await?;
            Ok(json!({"open": false}))
        }
        Action::State(target) => Ok(match target.state().await? {
            Some(state) => {
                json!({"open": true, "control": state.control, "help": state.help.map(|h| h.message)})
            }
            None => json!({"open": false}),
        }),
        Action::Take(target) => {
            target
                .post("/v1/control/take", br#"{"by":"desktop"}"#)
                .await
        }
        Action::Release(target) => {
            target
                .post("/v1/control/release", br#"{"by":"desktop"}"#)
                .await
        }
        Action::Focus(target) => target.post("/v1/desktop/focus", b"").await,
    }
}

impl Target {
    async fn state(&self) -> Result<Option<StateResponse>> {
        let endpoint = self.endpoint()?;
        let answer = match endpoint.get("/v1/state").await {
            Ok(answer) => answer,
            Err(error) if disconnected(&error) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        check(&answer)?;
        Ok(Some(serde_json::from_slice(&answer.body)?))
    }

    fn endpoint(&self) -> Result<Endpoint> {
        let dir = Profile::existing(&self.profile)?.run_dir()?;
        Ok(Endpoint::Unix(dir.join("control.sock")))
    }

    async fn post(&self, path: &str, body: &[u8]) -> Result<Value> {
        check(&self.endpoint()?.post(path, body.to_vec()).await?)?;
        Ok(json!({"ok": true}))
    }
}

fn disconnected(error: &ClientError) -> bool {
    matches!(error, ClientError::Connect { source, .. } if
        matches!(source.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused))
}
