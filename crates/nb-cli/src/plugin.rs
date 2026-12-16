//! Owner management stays local. Site commands go through the normal agent transport.
use crate::{
    Exit, Failure,
    args::{Global, PluginCommand, SiteCommand},
    print, tool,
};
use nb_api::site::Site;
use nb_plugin::{Operation, Store};
use serde_json::{Map, json};
use std::{env, path::PathBuf};

pub(super) async fn call(
    global: &Global,
    site: Site,
    command: SiteCommand,
) -> Result<Exit, Failure> {
    let mut args = Map::new();
    let (detail, call) = match command {
        SiteCommand::Search { query, limit, call } => {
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

pub(super) fn manage(global: &Global, command: PluginCommand) -> Result<Exit, Failure> {
    use PluginCommand as C;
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
    let store = Store::new(
        root.join("plugins"),
        env::var("BUDEUL_BROWSER_ALLOW_LOOPBACK").as_deref() == Ok("1"),
    );
    let reply = match command {
        C::Install {
            package,
            approve_scope,
        } => {
            let id = package
                .strip_suffix("@latest")
                .ok_or_else(|| Failure::usage("expected navermap@latest or navershopping@latest"))?
                .parse()
                .map_err(Failure::usage)?;
            store.apply(id, Operation::Install, approve_scope)
        }
        C::Update {
            site,
            approve_scope,
        } => store.apply(site, Operation::Update, approve_scope),
        C::Rollback {
            site,
            approve_scope,
        } => store.apply(site, Operation::Rollback, approve_scope),
        C::Enable { site } => store.apply(site, Operation::Enable, false),
        C::Disable { site } => store.apply(site, Operation::Disable, false),
        C::Describe { site } => store.describe(Some(site)),
        C::List => store.describe(None),
        C::Refresh => store
            .refresh(true, None)
            .and_then(|()| store.describe(None)),
        C::Registry { source, root } => store.registry(&source, &root),
        C::Check { file } => store.check(&file),
    }
    .map_err(fail)?;
    print(&if global.json {
        reply.to_string()
    } else {
        serde_json::to_string_pretty(&reply).map_err(|e| Failure::unreachable(e.to_string()))?
    })?;
    Ok(Exit::Ok)
}
