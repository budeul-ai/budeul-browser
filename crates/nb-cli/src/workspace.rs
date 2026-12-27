//! Lifecycle commands go to the installed desktop helper or the owner-only
//! manager under --run-dir. A browser tool never chooses a different workspace.
use std::fs::FileType;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hyper::StatusCode;
use nb_api::{
    PageText,
    workspace::{OpenWorkspace, WorkspaceId, WorkspaceSpec},
};
use nb_cli::{
    client::{Answer, Endpoint},
    profiles::{self, DEFAULT},
    reply::refusal,
};
use serde_json::{Value, json};
use tokio::process::Command;
use tokio::time::{sleep, timeout};

use crate::args::{Global, WorkspaceCommand, WorkspaceOp as Op};
use crate::{Exit, Failure, print};

pub(crate) async fn manage(global: &Global, command: WorkspaceCommand) -> Result<Exit, Failure> {
    use nb_api::workspace::deletion::Target;
    let mut op = match command {
        WorkspaceCommand::Delete { id, options } => {
            return crate::management::delete(global, Target::Workspace(id), options).await;
        }
        WorkspaceCommand::DeleteClosed { options } => {
            return crate::management::delete(global, Target::Closed, options).await;
        }
        WorkspaceCommand::Lifecycle(op) => op,
    };
    if global.socket.is_some() || global.tcp.is_some() {
        return Err(Failure::usage(
            "workspace commands require a desktop profile or --run-dir",
        ));
    }
    let profile = global.profile.as_deref().unwrap_or(DEFAULT);
    if profile.parse::<WorkspaceId>().is_err() {
        return Err(Failure::usage("invalid profile id"));
    }
    if let Some(selected) = &global.workspace {
        match &op {
            Op::List => (),
            Op::Ensure { .. } => {
                return Err(Failure::usage(
                    "workspace ensure selects a thread. Omit --workspace",
                ));
            }
            Op::Create { id, .. } | Op::Open { id, .. } | Op::Close { id } => {
                if selected != id {
                    return Err(Failure::usage(
                        "the workspace id does not match --workspace",
                    ));
                }
            }
        }
    }
    if let Op::Open {
        mcp_token_file: Some(file),
        ..
    } = &op
        && (!file.is_absolute() || file.to_str().is_none())
    {
        return Err(Failure::usage(
            "--mcp-token-file needs an absolute path on the daemon host",
        ));
    }
    // On desktop perform slow mirror I/O before launching a profile or
    // acquiring a launcher lock. On the server the owner socket resolves
    // package IDs against its own catalog after the refresh.
    if global.run_dir.is_none()
        && let Op::Open { plugins, tools, .. } = &mut op
        && (!plugins.is_empty() || tools.is_some())
    {
        let store = crate::plugin::store(global)?;
        *tools = store
            .prepare_tools(plugins, tools.as_ref())
            .map_err(|e| Failure::usage(e.to_string()))?;
    }
    let mut result = if let Some(root) = &global.run_dir {
        timeout(Duration::from_secs(40), server(root, &op))
            .await
            .map_err(|_| {
                Failure::unreachable("the workspace manager did not finish within 40 seconds")
            })??
    } else {
        desktop(profile, &op).await?
    };
    if matches!(op, Op::List)
        && let Some(id) = &global.workspace
    {
        let list = result
            .as_array_mut()
            .ok_or_else(|| Failure::unreachable("expected workspace list"))?;
        list.retain(|row| row["workspace"] == id.as_str());
        if list.is_empty() {
            return Err(Failure::usage(format!("unknown workspace {id}")));
        }
    }
    if global.json {
        print(&result.to_string())?;
    } else {
        show(profile, &op, &result, global)?;
    }
    Ok(Exit::Ok)
}

fn show(profile: &str, op: &Op, result: &Value, global: &Global) -> Result<(), Failure> {
    match op {
        Op::List => {
            let rows = result
                .as_array()
                .ok_or_else(|| Failure::unreachable("expected workspace list"))?;
            if global.styled() {
                let target = if global.run_dir.is_some() {
                    "server"
                } else {
                    profile
                };
                return print(&crate::output::workspaces(target, rows));
            }
            for row in rows {
                let id = row["workspace"].as_str().unwrap_or_default();
                let name = row["name"].as_str().unwrap_or_default();
                let status = row["error"]
                    .as_str()
                    .or_else(|| row["control"].as_str())
                    .unwrap_or("closed");
                print(&format!(
                    "{profile}/{}\t{}\t{}",
                    PageText(id),
                    PageText(status),
                    PageText(name)
                ))?;
            }
            Ok(())
        }
        Op::Ensure { .. } => {
            let value = result["workspace"]
                .as_str()
                .ok_or_else(|| Failure::unreachable("expected workspace id"))?;
            let id = value.parse::<WorkspaceId>().map_err(Failure::unreachable)?;
            print(id.as_str())
        }
        Op::Create { id, .. } => global.success(&format!("created {profile}/{id}")),
        Op::Open { id, .. } => global.success(&format!("opened {profile}/{id}")),
        Op::Close { id } => global.success(&format!("closed {profile}/{id}")),
    }
}

pub(crate) async fn desktop(profile: &str, op: &Op) -> Result<Value, Failure> {
    // macOS can report the symlink used to launch the CLI. Only use the
    // helper next to the installed executable, never one next to the link.
    let path = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|err| Failure::unreachable(err.to_string()))?
        .with_file_name("budeul-browser-desktop");
    let mut helper = Command::new(path);
    match op {
        Op::List => {
            helper.args(["workspaces", "--profile", profile]);
        }
        Op::Ensure { thread_id, name } => {
            helper.args(["ensure-workspace", profile, "--thread-id", thread_id]);
            if let Some(name) = name {
                helper.arg("--name").arg(name);
            }
        }
        Op::Create {
            id,
            name,
            thread_id,
        } => {
            helper.args(["create-workspace", profile, id.as_str()]);
            if let Some(name) = name {
                helper.arg("--name").arg(name);
            }
            if let Some(thread) = thread_id {
                helper.arg("--thread-id").arg(thread);
            }
        }
        Op::Open {
            id,
            tools,
            mcp_port,
            mcp_token_file,
            ..
        } => {
            helper.args(["open", profile, "--workspace", id.as_str()]);
            if let Some(names) = tools {
                helper.arg("--tools").arg(names.csv());
            }
            if let (Some(port), Some(file)) = (mcp_port, mcp_token_file) {
                helper
                    .arg("--mcp-port")
                    .arg(port.to_string())
                    .arg("--mcp-token-file")
                    .arg(file);
            }
        }
        Op::Close { id } => {
            helper.args(["quit", profile, "--workspace", id.as_str()]);
        }
    }
    let output = helper
        .output()
        .await
        .map_err(|err| Failure::unreachable(format!("cannot start the desktop helper: {err}")))?;
    if !output.status.success() {
        return Err(Failure(
            Exit::ToolFailed,
            PageText(String::from_utf8_lossy(&output.stderr).trim()).to_string(),
        ));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|err| Failure::unreachable(format!("invalid desktop response: {err}")))
}

// The server agent socket is intentionally usable by a different UID. Rely on
// the daemon's permissions, but never follow a link to another workspace.
pub(crate) fn server_socket(root: &Path, id: &WorkspaceId, name: &str) -> Result<PathBuf, Failure> {
    use std::os::unix::fs::FileTypeExt;
    let dir = id.run_dir(root);
    let socket = dir.join(name);
    let check = |path: &Path, expected: fn(&FileType) -> bool| match std::fs::symlink_metadata(path)
    {
        Ok(meta) if expected(&meta.file_type()) => Ok(()),
        Ok(_) => Err(Failure::usage("invalid workspace socket or directory")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Failure::unreachable(e.to_string())),
    };
    check(root, FileType::is_dir)?;
    if !id.is_default() {
        check(&root.join("ws"), FileType::is_dir)?;
        check(&dir, FileType::is_dir)?;
    }
    check(&socket, FileTypeExt::is_socket)?;
    Ok(socket)
}

pub(crate) async fn server(root: &Path, op: &Op) -> Result<Value, Failure> {
    let path = server_socket(root, &WorkspaceId::default(), "manager.sock")?;
    profiles::check_socket(&path).map_err(|err| Failure::unreachable(err.to_string()))?;
    let manager = Endpoint::Unix(path);
    let post = async |action: &str, value: Value| {
        let reply = manager.post(action, value.to_string().into_bytes()).await?;
        response(action, &reply)
    };
    match op {
        Op::List => {
            let action = "/v1/workspaces";
            response(action, &manager.get(action).await?)
        }
        Op::Ensure { thread_id, name } => {
            post(
                "/v1/workspaces/ensure",
                json!({"thread_id":thread_id,"name":name}),
            )
            .await
        }
        Op::Create {
            id,
            name,
            thread_id,
        } => {
            let spec = WorkspaceSpec {
                id: id.clone(),
                name: name.clone().unwrap_or_else(|| id.to_string()),
                thread_id: thread_id.clone(),
            };
            post("/v1/workspaces/create", json!(spec)).await
        }
        Op::Open {
            id,
            tools,
            mcp_port,
            mcp_token_file,
            plugins,
        } => {
            let req = OpenWorkspace {
                plugins: plugins.clone(),
                tools: tools.clone(),
                workspace: id.clone(),
                mcp_port: *mcp_port,
                mcp_token_file: mcp_token_file.clone(),
            };
            let action = "/v1/workspaces/open";
            let result = loop {
                let answer = manager
                    .post(action, json!(req).to_string().into_bytes())
                    .await?;
                if answer.status != StatusCode::SERVICE_UNAVAILABLE {
                    break response(action, &answer)?;
                }
                sleep(Duration::from_millis(50)).await;
            };
            let endpoint = Endpoint::Unix(server_socket(root, id, "control.sock")?);
            loop {
                let answer = endpoint.get("/readyz").await?;
                if answer.status == StatusCode::OK {
                    return Ok(result);
                }
                if answer.status != StatusCode::SERVICE_UNAVAILABLE {
                    return Err(Failure::unreachable(refusal(&answer, "/readyz")));
                }
                sleep(Duration::from_millis(50)).await;
            }
        }
        Op::Close { id } => {
            if id.is_default() {
                return Err(Failure::usage("the server owns the default workspace"));
            }
            let socket = server_socket(root, id, "control.sock")?;
            let result = post("/v1/workspaces/close", json!({"workspace":id})).await?;
            while socket
                .try_exists()
                .map_err(|err| Failure::unreachable(err.to_string()))?
            {
                sleep(Duration::from_millis(50)).await;
            }
            Ok(result)
        }
    }
}

pub(crate) fn response(path: &str, answer: &Answer) -> Result<Value, Failure> {
    if !answer.status.is_success() {
        let code = if answer.status == StatusCode::BAD_REQUEST {
            Exit::Usage
        } else {
            Exit::ToolFailed
        };
        return Err(Failure(code, refusal(answer, path)));
    }
    if answer.status == StatusCode::NO_CONTENT {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&answer.body)
        .map_err(|err| Failure::unreachable(format!("invalid workspace manager response: {err}")))
}
