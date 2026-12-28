//! Owner management stays local. Site commands go through the normal agent transport.
use crate::{
    Exit, Failure,
    args::{Global, MapCommand, PluginCommand, SiteCommand, SiteSearch},
    print, tool,
};
use nb_api::{PageText, site::Site};
use nb_plugin::{Operation, Store};
use serde_json::{Map, Value, json};
use std::{env, path::PathBuf};

pub(super) async fn map(global: &Global, command: MapCommand) -> Result<Exit, Failure> {
    match command {
        MapCommand::Search { search, category } => {
            let mut args = Map::new();
            args.insert("query".into(), json!(search.query));
            args.insert("limit".into(), json!(search.limit));
            if let Some(c) = category {
                args.insert("category".into(), json!(c));
            }
            let site = "navermap".parse::<Site>().map_err(Failure::usage)?;
            tool(global, site.action(false), search.call.call_id, args, None).await
        }
        MapCommand::Detail {
            ids,
            menu,
            menu_limit,
            walk_from,
            call,
        } => {
            let mut args = Map::new();
            if let [one] = ids.as_slice() {
                args.insert("item_id".into(), json!(one));
            } else {
                args.insert("item_ids".into(), json!(ids));
            }
            if menu {
                args.insert("menu".into(), json!(true));
            }
            if let Some(max) = menu_limit {
                args.insert("menu_limit".into(), json!(max));
            }
            if let Some(origin) = walk_from {
                args.insert("walk_from".into(), json!(origin));
            }
            let site = "navermap".parse::<Site>().map_err(Failure::usage)?;
            tool(global, site.action(true), call.call_id, args, None).await
        }
    }
}

pub(super) async fn call(
    global: &Global,
    site: &str,
    command: SiteCommand,
) -> Result<Exit, Failure> {
    let site = site.parse::<Site>().map_err(Failure::usage)?;
    let mut args = Map::new();
    let (detail, call) = match command {
        SiteCommand::Search(SiteSearch { query, limit, call }) => {
            args.insert("query".into(), json!(query));
            args.insert("limit".into(), json!(limit));
            (false, call)
        }
        SiteCommand::Detail { item_id, call } => {
            args.insert("item_id".into(), json!(item_id));
            (true, call)
        }
    };
    tool(global, site.action(detail), call.call_id, args, None).await
}

pub(super) fn store(global: &Global) -> Result<Store, Failure> {
    let fail = |e: std::io::Error| Failure(Exit::ToolFailed, e.to_string());
    let root = if let Some(path) = env::var_os("BUDEUL_BROWSER_DATA_DIR") {
        PathBuf::from(path)
    } else if global.run_dir.is_some() || PathBuf::from("/run/budeul-browser/manager.sock").exists()
    {
        PathBuf::from("/data")
    } else {
        nb_cli::profiles::data_root().map_err(fail)?
    };
    if !root.is_absolute() {
        return Err(Failure::usage("expected absolute data root"));
    }
    Ok(Store::new(
        root.join("plugins"),
        env::var("BUDEUL_BROWSER_ALLOW_LOOPBACK").as_deref() == Ok("1"),
    ))
}

fn arguments(args: &str) -> Result<Map<String, serde_json::Value>, Failure> {
    use std::io::Read;
    let mut input = String::new();
    let text = if args == "-" {
        std::io::stdin()
            .take(65537)
            .read_to_string(&mut input)
            .map_err(|_| Failure::usage("cannot read JSON on stdin"))?;
        input.as_str()
    } else {
        args
    };
    if text.len() > 65536 {
        return Err(Failure::usage("plugin input exceeds 64 KiB"));
    }
    serde_json::from_str(text).map_err(|_| Failure::usage("--args expects a JSON object"))
}

fn list(values: &Value) -> String {
    values
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

fn packages(reply: &Value, installed: bool) -> String {
    let mut lines = Vec::new();
    for item in reply["plugins"].as_array().into_iter().flatten() {
        let id = item["id"].as_str().unwrap_or_default();
        let version = item["version"].as_str().unwrap_or_default();
        let state = item["status"].as_str().unwrap_or("unavailable");
        let session = item["permissions"]["session"].as_str().unwrap_or("unknown");
        let origin = if item["official"] == true {
            "budeul-ai official"
        } else {
            item["source"]["kind"].as_str().unwrap_or("registry")
        };
        lines.push(format!("{id}@{version}  {state}  {origin}  {session}"));
        lines.push(format!(
            "  Tools    {}",
            PageText(&list(&item["available_tools"]))
        ));
        if let Some(states) = item["tool_status"].as_object() {
            for (name, status) in states {
                if let Some(reason) = status.as_str().filter(|v| *v != "enabled") {
                    lines.push(format!("  {name}  {reason}"));
                }
            }
        }
        if installed {
            let domains = list(&item["permissions"]["origins"]);
            lines.push(format!("  Origins  {}", PageText(&domains)));
            if let Some(commit) = item["commit"].as_str() {
                lines.push(format!("  Commit   {}", PageText(commit)));
            }
            lines.push(format!(
                "  SHA-256  {}",
                item["sha256"].as_str().unwrap_or_default()
            ));
            if state == "enabled" {
                lines.push("Available in new conversations. Check with plugin tools.".to_owned());
            }
        }
    }
    if lines.is_empty() {
        "No plugins installed".into()
    } else {
        lines.join("\n")
    }
}

/// Use the agent transport and exactly the same filtered catalog as stdio MCP.
/// Never read the owner's package store from a tool-only connection.
async fn granted(global: &Global, name: Option<&str>) -> Result<Exit, Failure> {
    use nb_cli::mcp::Daemon;
    let endpoint = crate::endpoint(global, crate::Socket::Agent)?;
    let tools = endpoint
        .catalog()
        .await
        .map_err(Failure::unreachable)?
        .map_or_else(Vec::new, |c| c.tools);
    if let Some(name) = name {
        let selected = tools
            .iter()
            .find(|spec| spec["name"] == name)
            .ok_or_else(|| {
                Failure(
                    Exit::ToolFailed,
                    "plugin tool unavailable in this workspace".into(),
                )
            })?;
        if global.json {
            print(&selected.to_string())?;
        } else {
            print(
                &serde_json::to_string_pretty(&selected["inputSchema"])
                    .map_err(|e| Failure::unreachable(e.to_string()))?,
            )?;
        }
    } else if global.json {
        print(&json!({"tools":tools}).to_string())?;
    } else if tools.is_empty() {
        print("No plugin tools available in this workspace")?;
    } else {
        for spec in tools {
            let name = spec["name"].as_str().unwrap_or_default();
            let description = spec["description"].as_str().unwrap_or_default();
            print(&format!("{}  {}", PageText(name), PageText(description)))?;
        }
    }
    Ok(Exit::Ok)
}

pub(super) async fn manage(global: &Global, command: PluginCommand) -> Result<Exit, Failure> {
    use PluginCommand as C;
    if let C::Tools { name } = command {
        return granted(global, name.as_deref()).await;
    }
    if let C::Run {
        name,
        action,
        args,
        call,
    } = command
    {
        let tool_name = match action {
            Some(action) => name.parse::<Site>().and_then(|id| id.tool(&action)),
            None => name.parse().map(nb_api::ToolName::Plugin),
        }
        .map_err(Failure::usage)?;
        return tool(global, tool_name, call.call_id, arguments(&args)?, None).await;
    }
    if global.tcp.is_some()
        || global.socket.is_some()
        || global.workspace.is_some()
        || global.profile.is_some()
    {
        return Err(Failure::usage(
            "plugin management is local to the installation, omit transport and workspace selectors",
        ));
    }
    let fail = |e: std::io::Error| Failure(Exit::ToolFailed, e.to_string());
    let store = store(global)?;
    let concise = matches!(
        command,
        C::List
            | C::Install { .. }
            | C::Update { .. }
            | C::Enable { .. }
            | C::Disable { .. }
            | C::Rollback { .. }
    );
    let installed = matches!(command, C::Install { .. });
    let reply = match command {
        C::Run { .. } | C::Tools { .. } => unreachable!("handled above"),
        C::Install {
            source,
            package,
            revision,
            approve_scope,
        } => store.install(
            &source,
            package.as_deref(),
            revision.as_deref(),
            approve_scope.as_deref(),
        ),
        C::Uninstall { site } => store.uninstall(site),
        C::Update {
            site,
            approve_scope,
        } => store.apply(site, Operation::Update, approve_scope.as_deref()),
        C::Rollback {
            site,
            approve_scope,
        } => store.apply(site, Operation::Rollback, approve_scope.as_deref()),
        C::Enable { site } => store.apply(site, Operation::Enable, None),
        C::Disable { site } => store.apply(site, Operation::Disable, None),
        C::Describe { site } => store.describe(Some(site)),
        C::List => store.describe(None),
        C::Refresh => store
            .refresh(true, None)
            .and_then(|()| store.describe(None)),
        C::Registry { source, root } => store.registry(&source, &root),
        C::Check { file } => store.check(&file),
        C::Pack { file, out } => store.pack(&file, Some(&out)),
    }
    .map_err(fail)?;
    print(&if global.json {
        reply.to_string()
    } else if concise {
        packages(&reply, installed)
    } else {
        serde_json::to_string_pretty(&reply).map_err(|e| Failure::unreachable(e.to_string()))?
    })?;
    Ok(Exit::Ok)
}
