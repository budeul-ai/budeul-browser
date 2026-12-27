//! One actor per profile serializes workspace registration and startup. It
//! never waits on a browser action, CDP handshake or a human interaction.
//! Each workspace runs as an independent task inside this daemon process.
use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;

use nb_api::info::BrowserStatus;
use nb_api::workspace::deletion;
use nb_api::workspace::{Catalog, OpenWorkspace, WorkspaceId, WorkspaceSpec};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::{Id, JoinSet};

use crate::browser::{BrowserState, SharedBrowser};
use crate::config::{Config, Tokens};
use crate::control::Control;
use crate::input::Inputs;
use crate::workspace::{Host, WorkspaceRuntime};
use crate::{DRAIN_GRACE, http};

pub(super) enum Action {
    Open(OpenWorkspace),
    List,
    Create(WorkspaceSpec),
    Ensure {
        thread_id: String,
        name: Option<String>,
    },
    Close(WorkspaceId),
    Delete(deletion::Request),
    Quit,
}

pub(super) struct Command {
    pub action: Action,
    pub reply: oneshot::Sender<Result<Reply, OpenError>>,
}

pub(super) enum Reply {
    Ready(Value),
    Cleanup(tokio::task::JoinHandle<io::Result<deletion::Report>>),
}

impl Reply {
    pub(super) async fn resolve(self) -> Result<Value, OpenError> {
        match self {
            Self::Ready(value) => Ok(value),
            Self::Cleanup(task) => Ok(json!(task.await.map_err(io::Error::other)??)),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub(super) enum OpenError {
    #[error("workspace is shutting down")]
    Closing,
    #[error("{0}")]
    Conflict(&'static str),
    #[error("workspace does not exist")]
    Missing,
    #[error(transparent)]
    Io(#[from] io::Error),
}

struct Slot {
    task: Id,
    config: Arc<Config>,
    generation: Arc<str>,
    status: watch::Receiver<BrowserState>,
    tokens: Arc<Tokens>,
    control: Control,
    port: Option<u16>,
    quit: Arc<Notify>,
    closing: bool,
}

impl Slot {
    fn stopping(&self) -> bool {
        self.closing
            || self.status.has_changed().is_err()
            || self.status.borrow().status == BrowserStatus::Stopping
    }
}

struct ProfileRuntime {
    /// Profile roots and policy, without the initial workspace's credentials.
    base: Config,
    host: Host,
    active: BTreeMap<WorkspaceId, Slot>,
    tasks: JoinSet<io::Result<()>>,
    shutdown: watch::Sender<bool>,
    input: Option<Inputs>,
}

impl ProfileRuntime {
    fn new(config: &Config, browser: Option<SharedBrowser>) -> io::Result<Self> {
        Ok(Self {
            input: config
                .input
                .as_ref()
                .map(|area| Inputs::new(config, area))
                .transpose()?,
            base: config.workspace(&WorkspaceId::default(), None)?,
            host: browser.map_or(Host::Dedicated(None), Host::Shared),
            active: BTreeMap::new(),
            tasks: JoinSet::new(),
            shutdown: watch::channel(false).0,
        })
    }

    async fn start(&mut self, mut config: Config) -> Result<(), OpenError> {
        let id = config.initial_workspace().clone();
        // The request handler already attempted renewal outside this queue.
        // Re-read the catalog at the point the workspace actually opens.
        config.grant_plugins().map_err(OpenError::Conflict)?;
        let tokens = Arc::clone(&config.tokens);
        if let Some(key) = &tokens.agent
            && self.active.values().any(|entry| {
                [&entry.tokens.agent, &entry.tokens.control]
                    .into_iter()
                    .flatten()
                    .any(|other| bool::from(key.bytes().ct_eq(other.bytes())))
            })
        {
            return Err(OpenError::Conflict(
                "each shared workspace needs its own MCP token",
            ));
        }
        let port = config.mcp_port();
        let mut runtime = WorkspaceRuntime::bind(config).await?;
        if let Some(input) = &self.input {
            if id.is_default() {
                input.tell(runtime.state.events.clone());
            }
            runtime.state.input = Some(input.clone());
        }
        let status = runtime.state.browser.clone();
        let config = runtime.state.config.clone();
        let generation = runtime.state.generation.clone();
        let control = runtime.state.control.clone();
        let quit = Arc::clone(&runtime.state.workspace_quit);
        let task = self
            .tasks
            .spawn(runtime.run(self.host.clone(), self.shutdown.subscribe()))
            .id();
        self.active.insert(
            id,
            Slot {
                config,
                generation,
                task,
                status,
                tokens,
                control,
                port,
                quit,
                closing: false,
            },
        );
        Ok(())
    }

    async fn open(&mut self, request: OpenWorkspace) -> Result<(), OpenError> {
        let sharing = match (request.mcp_port, request.mcp_token_file.as_deref()) {
            (None, None) => None,
            (Some(port), Some(path)) if path.is_absolute() => Some((port, path)),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "provide an MCP port and absolute token file together",
                )
                .into());
            }
        };
        if let Some(slot) = self.active.get(&request.workspace) {
            if slot.stopping() {
                return Err(OpenError::Closing);
            }
            if sharing.is_some() || request.tools.is_some() || self.base.policy.public_search {
                return Err(OpenError::Conflict(
                    "workspace already open. Close it before changing MCP or plugin grants",
                ));
            }
            return Ok(());
        }
        registered(&self.base, &request.workspace)?;
        let mut config = self.base.workspace(&request.workspace, sharing)?;
        config.policy.site_tools = request.tools;
        self.start(config).await
    }

    fn list(&self) -> io::Result<Value> {
        let catalog = Catalog::read(&self.base.data_dir)?;
        let rows = catalog
            .workspaces
            .iter()
            .map(|spec| {
                let mut row = metadata(spec);
                let slot = self.active.get(&spec.id).filter(|s| !s.stopping());
                row["open"] = json!(slot.is_some());
                if self.base.policy.public_search {
                    row["public_search"] = json!(true);
                }
                if let Some(slot) = slot
                    && slot.config.policy.site_tools.is_some()
                {
                    row["generation"] = json!(slot.generation);
                    row["tools"] = json!(slot.config.policy.site_tools);
                    row["available_tools"] = json!(slot.config.available());
                }
                row["control"] = json!(slot.map(|s| s.control.state()));
                if let Some(port) = slot.and_then(|s| s.port) {
                    row["mcp_port"] = json!(port);
                }
                row
            })
            .collect();
        Ok(Value::Array(rows))
    }

    async fn manage(&mut self, action: Action) -> Result<Reply, OpenError> {
        let result: Result<Value, OpenError> = match action {
            Action::Open(request) => {
                let id = request.workspace.clone();
                self.open(request).await?;
                if self.active[&id].config.policy.site_tools.is_some() {
                    let slot = &self.active[&id];
                    Ok(
                        json!({"profile":"default","workspace":id,"open":true,"tools":slot.config.policy.site_tools,"available_tools":slot.config.available(),"generation":slot.generation}),
                    )
                } else {
                    Ok(json!({"open":true}))
                }
            }
            Action::Close(id) => {
                if id.is_default() {
                    return Err(OpenError::Conflict(
                        "the default workspace lives with the server",
                    ));
                }
                let slot = self.active.get_mut(&id).ok_or(OpenError::Missing)?;
                slot.closing = true;
                slot.quit.notify_one();
                Ok(json!({"open":false}))
            }
            Action::List => Ok(self.list()?),
            Action::Delete(request) => {
                // A stopping slot may have lost its sockets while workers
                // are still finishing a journal entry. Count it as active.
                let active = self
                    .active
                    .keys()
                    .cloned()
                    .collect::<std::collections::BTreeSet<_>>();
                let data = self.base.data_dir.clone();
                let run = self.base.run_dir.clone();
                let change = tokio::task::spawn_blocking(move || {
                    deletion::workspaces(&data, &run, &request, |id| active.contains(id))
                })
                .await
                .map_err(io::Error::other)??;
                // Already committed. Finish on disk even if the client leaves.
                return Ok(Reply::Cleanup(tokio::task::spawn_blocking(move || {
                    change.finish()
                })));
            }
            Action::Create(spec) => {
                let _lock = deletion::lock_catalog(&self.base.data_dir)?;
                let mut catalog = Catalog::read(&self.base.data_dir)?;
                if catalog.get(&spec.id).is_some() {
                    return Err(OpenError::Conflict("workspace already exists"));
                }
                let response = metadata(&spec);
                catalog.workspaces.push(spec);
                catalog.write(&self.base.data_dir)?;
                Ok(response)
            }
            Action::Ensure { thread_id, name } => {
                let _lock = deletion::lock_catalog(&self.base.data_dir)?;
                let mut catalog = Catalog::read(&self.base.data_dir)?;
                let (spec, added) = catalog.ensure(thread_id, name)?;
                if added {
                    catalog.write(&self.base.data_dir)?;
                }
                Ok(metadata(&spec))
            }
            Action::Quit => Ok(json!({"open":false})),
        };
        result.map(Reply::Ready)
    }

    fn finished(&mut self, task: Id, outcome: &io::Result<()>) {
        self.active.retain(|id, entry| {
            if entry.task != task {
                return true;
            }
            if let Err(error) = outcome {
                tracing::error!(workspace=%id, %error, "workspace stopped unexpectedly");
            }
            false
        });
    }

    async fn dispatch(
        &mut self,
        mut commands: mpsc::Receiver<Command>,
        mut stop: watch::Receiver<bool>,
    ) -> io::Result<()> {
        loop {
            tokio::select! {
                biased;
                _ = stop.wait_for(|s|*s) => return Ok(()),
                Some(done) = self.tasks.join_next_with_id() => {
                    let (id,result) = done.unwrap_or_else(|error| (error.id(), Err(io::Error::other(error))));
                    self.finished(id,&result);
                    if self.active.is_empty() ||
                        (self.base.multi_server() && !self.active.contains_key(&WorkspaceId::default())) {
                        return result;
                    }
                }
                command = commands.recv() => {
                    let Some(Command{action,reply})=command else {return Ok(())};
                    if !reply.is_closed() {
                        let quit=matches!(action,Action::Quit);
                        let opening=match &action {
                            Action::Open(request) if !self.active.contains_key(&request.workspace) => Some(request.workspace.clone()),
                            _=>None,
                        };
                        let outcome=self.manage(action).await;
                        if let Err(Ok(_))=reply.send(outcome)
                            && let Some(id)=opening
                            && let Some(slot)=self.active.get_mut(&id) {
                            // The owner went away while binding listeners. Never
                            // leave a new grant behind or close a pre-existing one.
                            slot.closing=true;
                            slot.quit.notify_one();
                        }
                        if quit { return Ok(()); }
                    }
                }
            }
        }
    }
}

fn registered(base: &Config, id: &WorkspaceId) -> Result<(), OpenError> {
    if Catalog::read(&base.data_dir)?.get(id).is_some() {
        Ok(())
    } else {
        Err(OpenError::Missing)
    }
}

fn metadata(spec: &WorkspaceSpec) -> Value {
    json!({"profile":"default","workspace":spec.id,"name":spec.name,"thread_id":spec.thread_id})
}

pub(super) async fn run(
    config: Config,
    browser: Option<SharedBrowser>,
    stop: watch::Receiver<bool>,
) -> io::Result<()> {
    registered(&config, config.initial_workspace()).map_err(io::Error::other)?;
    let mut profile = ProfileRuntime::new(&config, browser)?;
    let (tx, commands) = mpsc::channel(32);
    let (manager, _socket) = http::manager::start(
        &config.run_dir,
        tx,
        profile.shutdown.subscribe(),
        config.multi_server(),
        config.plugins(),
    )?;
    let mut area = JoinSet::new();
    if let (Some(input), Some(settings)) = (&profile.input, &config.input) {
        let listener = TcpListener::bind(settings.listen).await.map_err(|error| {
            let shown = settings.listen;
            io::Error::new(error.kind(), format!("cannot listen on {shown}: {error}"))
        })?;
        tracing::info!(listen = %settings.listen, url = settings.url, "serving the input area");
        let stop = profile.shutdown.subscribe();
        area.spawn(http::serve_input(listener, input.area().clone(), stop));
    }
    profile
        .start(config.into_initial_workspace())
        .await
        .map_err(io::Error::other)?;
    let result = profile.dispatch(commands, stop).await;
    profile.shutdown.send_replace(true);
    let drain = async {
        while let Some(done) = profile.tasks.join_next().await {
            match done {
                Ok(Ok(())) => {}
                Ok(Err(e)) => tracing::warn!(%e, "workspace ended with an error"),
                Err(e) => tracing::error!(%e, "failed to stop workspace"),
            }
        }
    };
    tokio::join!(drain, manager.stop(DRAIN_GRACE));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dirs;
    use crate::journal::tests::Scratch;
    use std::os::unix::fs::DirBuilderExt;
    use std::path::Path;

    // A short private run path is necessary for macOS sockaddr_un.
    fn roots() -> (Scratch, Config) {
        let dir = Path::new("/tmp").join(nb_api::new_call_id("nb-ws").unwrap().as_str());
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let scratch = Scratch(dir);
        let config = Config::from_lookup(|k| match k {
            "BUDEUL_BROWSER_DESKTOP" | "BUDEUL_BROWSER_DESKTOP_NATIVE" => Some("1".to_owned()),
            "BUDEUL_BROWSER_DATA_DIR" => Some(scratch.0.join("data").to_string_lossy().to_string()),
            "BUDEUL_BROWSER_RUN_DIR" => Some(scratch.0.join("run").to_string_lossy().to_string()),
            _ => None,
        })
        .unwrap();
        dirs::own(&config.data_dir, dirs::PRIVATE).unwrap();
        dirs::own(&config.run_dir, dirs::PRIVATE).unwrap();
        (scratch, config)
    }

    fn open(name: &str) -> OpenWorkspace {
        OpenWorkspace {
            plugins: Vec::new(),
            tools: None,
            workspace: name.parse().unwrap(),
            mcp_port: None,
            mcp_token_file: None,
        }
    }

    #[tokio::test]
    async fn registered_does_not_imply_running_and_open_is_idempotent() {
        let (_temp, config) = roots();
        let mut profile = ProfileRuntime::new(&config, None).unwrap();
        let mut catalog = Catalog::default();
        let (alpha, _) = catalog.ensure("room-1".into(), None).unwrap();
        let (beta, _) = catalog.ensure("room-2".into(), None).unwrap();
        catalog.write(&config.data_dir).unwrap();
        assert!(matches!(
            profile.open(open("absent")).await,
            Err(OpenError::Missing)
        ));
        assert!(!config.run_dir.join("ws").exists());
        // No Electron peer attaches here. A pending handshake must not block
        // another workspace or hold up profile shutdown.
        for spec in [&alpha, &beta, &alpha] {
            profile.open(open(spec.id.as_str())).await.unwrap();
        }
        assert_eq!(profile.active.len(), 2);
        assert_eq!(profile.tasks.len(), 2);
        assert!(!config.agent_socket().exists());
        assert!(!config.control_socket().exists());
        let a = alpha.id.run_dir(&config.run_dir).join("control.sock");
        let b = beta.id.run_dir(&config.run_dir).join("control.sock");
        assert!(a.exists() && b.exists());
        profile
            .manage(Action::Close(alpha.id.clone()))
            .await
            .unwrap();
        // The API may already show "closed" while the actor still owns the
        // journal and sockets. Neither deletion path may remove that data.
        let preview = |target| {
            Action::Delete(deletion::Request {
                target,
                confirm: None,
            })
        };
        assert!(
            profile
                .manage(preview(deletion::Target::Workspace(alpha.id.clone())))
                .await
                .is_err()
        );
        let plan = profile
            .manage(preview(deletion::Target::Closed))
            .await
            .unwrap()
            .resolve()
            .await
            .unwrap();
        assert_eq!(plan["count"], 0);
        assert!(alpha.id.data_dir(&config.data_dir).is_dir());
        assert!(beta.id.data_dir(&config.data_dir).is_dir());
        assert!(matches!(
            profile.open(open(alpha.id.as_str())).await,
            Err(OpenError::Closing)
        ));
        let (task, result) = profile.tasks.join_next_with_id().await.unwrap().unwrap();
        profile.finished(task, &result);
        result.unwrap();
        assert!(!a.exists() && b.exists());
        profile.open(open(alpha.id.as_str())).await.unwrap();
        assert_eq!(profile.active.len(), 2);
        profile.shutdown.send_replace(true);
        while let Some(task) = profile.tasks.join_next().await {
            task.unwrap().unwrap();
        }
        assert!(!a.exists() && !b.exists());
    }

    #[tokio::test]
    async fn rejected_token_or_path_never_rebinds_existing_workspaces() {
        let (_temp, config) = roots();
        let mut catalog = Catalog::default();
        catalog.ensure("room-1".into(), None).unwrap();
        catalog.write(&config.data_dir).unwrap();
        let mut profile = ProfileRuntime::new(&config, None).unwrap();
        profile.open(open("default")).await.unwrap();
        let first = profile.active[&WorkspaceId::default()].task;
        let mut req = open("thread-1");
        req.mcp_port = std::num::NonZeroU16::new(12345);
        assert!(profile.open(req.clone()).await.is_err());
        req.mcp_token_file = Some("relative".into());
        assert!(profile.open(req.clone()).await.is_err());
        req.mcp_token_file = Some(config.data_dir.join("absent"));
        assert!(profile.open(req).await.is_err());
        assert_eq!(profile.active.len(), 1);
        assert_eq!(profile.active[&WorkspaceId::default()].task, first);
        assert!(config.agent_socket().exists());
        profile.shutdown.send_replace(true);
        profile.tasks.join_next().await.unwrap().unwrap().unwrap();
    }
}
