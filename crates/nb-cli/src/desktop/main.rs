//! Per-profile operations for the desktop app. The app owns the rendered tabs.
//! This helper serializes opens and connects each profile to its own daemon.
mod bridge;
mod session;
mod workspaces;

use std::error::Error;
use std::io;
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use nb_api::control::StateResponse;
use nb_api::workspace::{OpenWorkspace, WorkspaceId, WorkspaceSpec};
use nb_cli::client::{Answer, ClientError, Endpoint};
use nb_cli::profiles::{self, DEFAULT, Profile};
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Args)]
struct Target {
    #[arg(default_value = DEFAULT)]
    profile: String,
    /// Target a registered workspace. Omit for default, or for the whole profile with quit.
    #[arg(long)]
    workspace: Option<WorkspaceId>,
}

#[derive(Subcommand)]
enum Action {
    List,
    /// Private paths for the desktop host. Never pass these to a web page.
    Hosts,
    /// List registered workspaces and their current state without opening a browser.
    Workspaces {
        #[arg(long)]
        profile: Option<String>,
    },
    /// Request one set of eligible page previews when the user opens the overview.
    Overview,
    /// Serve the native window's frame and input messages on a private pipe.
    Bridge(Target),
    /// Create a login profile with its built-in default workspace.
    Create {
        #[arg(default_value = DEFAULT)]
        profile: String,
        #[arg(long, allow_hyphen_values = true)]
        agent_instance_id: Option<String>,
        /// A disposable visitor session for one named conversation.
        #[arg(long, conflicts_with = "agent_instance_id")]
        public_search: bool,
    },
    /// Register a workspace in an existing profile. This does not open it.
    CreateWorkspace {
        profile: String,
        id: WorkspaceId,
        #[arg(long, allow_hyphen_values = true)]
        name: Option<String>,
        #[arg(long, allow_hyphen_values = true)]
        thread_id: Option<String>,
    },
    /// Return a thread's workspace, registering it once if necessary.
    EnsureWorkspace {
        profile: String,
        #[arg(long, allow_hyphen_values = true)]
        thread_id: String,
        #[arg(long, allow_hyphen_values = true)]
        name: Option<String>,
    },
    /// Open a profile while the desktop app is running under the same account and data home.
    /// Only a new session can opt into loopback MCP.
    Open {
        #[command(flatten)]
        target: Target,
        #[arg(long)]
        tools: Option<nb_api::site::SiteTools>,
        /// Serve only /mcp on 127.0.0.1 at this port until the session ends.
        #[arg(long, requires = "mcp_token_file")]
        mcp_port: Option<NonZeroU16>,
        /// Absolute path to a private file containing a dedicated agent token.
        #[arg(long, requires = "mcp_port")]
        mcp_token_file: Option<PathBuf>,
    },
    Focus(Target),
    State(Target),
    Take(Target),
    Release(Target),
    /// Close the whole profile, or just the workspace named by --workspace.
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
        Action::Hosts => Ok(serde_json::to_value(workspaces::hosts()?)?),
        Action::Workspaces { profile } => {
            Ok(serde_json::to_value(workspaces::list(profile).await?)?)
        }
        Action::Overview => workspaces::overview().await,
        Action::Bridge(target) => {
            bridge::serve(&target.endpoint()?).await?;
            Ok(Value::Null)
        }
        Action::Create {
            profile,
            agent_instance_id,
            public_search,
        } => {
            Profile::create_kind(&profile, agent_instance_id.clone(), public_search)?;
            let mut response = json!({"profile": profile});
            if let Some(id) = agent_instance_id {
                response["agent_instance_id"] = Value::String(id);
            }
            Ok(response)
        }
        Action::CreateWorkspace {
            profile,
            id,
            name,
            thread_id,
        } => {
            let name = name.unwrap_or_else(|| id.to_string());
            let spec = WorkspaceSpec {
                id,
                name,
                thread_id,
            };
            let instance = Profile::existing(&profile)?.create_workspace(spec.clone())?;
            Ok(serde_json::to_value(workspaces::Entry::new(
                profile, spec, instance,
            ))?)
        }
        Action::EnsureWorkspace {
            profile,
            thread_id,
            name,
        } => {
            let (spec, instance) =
                Profile::existing(&profile)?.ensure_workspace(thread_id, name)?;
            Ok(serde_json::to_value(workspaces::Entry::new(
                profile, spec, instance,
            ))?)
        }
        Action::Open {
            target,
            tools,
            mcp_port,
            mcp_token_file,
        } => target.open(tools, mcp_port, mcp_token_file).await,
        Action::Quit(target) => {
            let profile = Profile::existing(&target.profile)?;
            if let Some(workspace) = target.workspace {
                session::close_workspace(&profile, &workspace).await?;
            } else {
                session::quit(&profile).await?;
            }
            Ok(json!({"open": false}))
        }
        Action::QuitAll => {
            session::quit_all().await?;
            Ok(json!({"open": false}))
        }
        Action::State(target) => Ok(match state_at(&target.endpoint()?).await? {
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

async fn state_at(endpoint: &Endpoint) -> Result<Option<StateResponse>> {
    let answer = match endpoint.get("/v1/state").await {
        Ok(answer) => answer,
        Err(error) if disconnected(&error) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    check(&answer)?;
    Ok(Some(serde_json::from_slice(&answer.body)?))
}

impl Target {
    async fn open(
        self,
        tools: Option<nb_api::site::SiteTools>,
        mcp_port: Option<NonZeroU16>,
        mcp_token_file: Option<PathBuf>,
    ) -> Result<Value> {
        if mcp_token_file
            .as_ref()
            .is_some_and(|path| !path.is_absolute() || path.to_str().is_none())
        {
            return Err("--mcp-token-file needs an absolute path".into());
        }
        let workspace = self.workspace.unwrap_or_default();
        let profile = if self.profile == DEFAULT && workspace.is_default() {
            Profile::open_default()?
        } else {
            Profile::existing(&self.profile)?
        };
        let catalog = nb_api::workspace::Catalog::read(&profile.data)?;
        if catalog.public_search && tools.is_none() || tools.is_some() && workspace.is_default() {
            return Err(
                "use a named workspace for explicit tool selection; visitor profiles require public tools".into(),
            );
        }
        // Also support direct calls to this owner helper. No profile lease
        // or startup lock may be held while waiting for a signed mirror.
        let store = nb_plugin::Store::new(profiles::data_root()?.join("plugins"), false);
        if let Some(selection) = &tools {
            let _ = store.refresh_for(selection.names(), None);
        } else {
            store.renew_expired();
        }
        let check_workspace = workspace.clone();
        session::open(
            &profile,
            &OpenWorkspace {
                plugins: Vec::new(),
                tools: tools.clone(),
                workspace,
                mcp_port,
                mcp_token_file,
            },
        )
        .await?;
        if tools.is_some() || (!check_workspace.is_default() && store.has_catalog()) {
            let path = profile
                .workspace(&check_workspace)?
                .socket("control.sock")?;
            let state = state_at(&Endpoint::Unix(path))
                .await?
                .ok_or("workspace not open")?;
            if tools.is_some() && state.site_tools != tools {
                return Err("workspace did not install the requested tool policy".into());
            }
            if let Some(granted) = state.site_tools {
                return Ok(
                    json!({"open":true,"profile":self.profile,"workspace":check_workspace,"tools":granted,"available_tools":state.available_tools,"generation":state.generation}),
                );
            }
        }
        Ok(json!({"open": true}))
    }

    fn endpoint(&self) -> Result<Endpoint> {
        let id = self.workspace.clone().unwrap_or_default();
        let paths = Profile::existing(&self.profile)?.workspace(&id)?;
        Ok(Endpoint::Unix(paths.socket("control.sock")?))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sharing_is_an_explicit_pair_of_options_on_open_only() {
        let parse = |args: &[&str]| Desktop::try_parse_from(["desktop"].iter().chain(args));
        assert!(parse(&["open"]).is_ok());
        assert!(parse(&["open", "work"]).is_ok());
        let args = [
            "open",
            "work",
            "--mcp-port",
            "7310",
            "--mcp-token-file",
            "/private/key",
        ];
        assert!(parse(&args).is_ok());
        assert!(parse(&args[..4]).is_err());
        assert!(parse(&["open", "--mcp-token-file", "/private/key"]).is_err());
        for value in ["0", "65536", "0.0.0.0:7310"] {
            let mut invalid = args;
            invalid[3] = value;
            assert!(parse(&invalid).is_err());
        }
        let mut invalid = args;
        invalid[0] = "create";
        assert!(parse(&invalid).is_err());
        let mut relative = args;
        relative[5] = "key";
        let error = run(parse(&relative).unwrap().action).await.unwrap_err();
        assert!(error.to_string().contains("absolute path"));
    }
}
