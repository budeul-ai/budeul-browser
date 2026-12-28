//! Shared package interface for the search bindings and custom workflows.
use crate::{
    Package, invalid, source,
    workflow::{Session, Step, Workflow},
};
use nb_api::{
    ApiError, ToolName,
    site::{Input, Site},
};
use serde_json::{Value, json};
use std::io;
use url::Url;

#[derive(Debug, Clone)]
pub enum Manifest {
    Search(Box<Package>),
    Workflow(Box<Workflow>),
}

/// Only the resolved inputs participate in the call fingerprint. The
/// immutable package digest already identifies the workflow's steps.
#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum Invocation {
    Search(Input),
    Workflow {
        parameters: std::collections::BTreeMap<String, String>,
        #[serde(skip)]
        steps: Vec<Step>,
    },
}

impl Manifest {
    pub fn parse(bytes: &[u8], loopback: bool) -> io::Result<Self> {
        if bytes.len() > source::LIMIT {
            return Err(invalid("plugin exceeds 64 KiB"));
        }
        let data: Value = serde_json::from_slice(bytes)?;
        if data.get("tools").is_some() {
            Ok(Self::Workflow(Box::new(Workflow::parse(bytes, loopback)?)))
        } else {
            Ok(Self::Search(Box::new(Package::parse(bytes, loopback)?)))
        }
    }

    #[must_use]
    pub fn id(&self) -> Site {
        match self {
            Self::Search(p) => p.id,
            Self::Workflow(p) => p.id,
        }
    }

    #[must_use]
    pub fn version(&self) -> &str {
        match self {
            Self::Search(p) => &p.version,
            Self::Workflow(p) => &p.version,
        }
    }

    #[must_use]
    pub fn public(&self) -> bool {
        match self {
            Self::Search(_) => true,
            Self::Workflow(p) => p.permissions.session == Session::Public,
        }
    }

    pub(crate) fn engine_api(&self) -> u32 {
        match self {
            Self::Search(p) => p.engine_api,
            Self::Workflow(p) => p.engine_api,
        }
    }

    pub(crate) fn scope(&self) -> Value {
        match self {
            Self::Workflow(p) => json!(p.permissions),
            Self::Search(p) => {
                let mut origins = p.detail.origins.clone();
                origins.push(p.search.origin.clone());
                if let Ok(start) = Url::parse(&p.start) {
                    origins.push(start.origin().ascii_serialization());
                }
                if let Some(order) = p.visit.as_ref().and_then(|v| v.order_menu.as_ref()) {
                    origins.push(order.origin.clone());
                }
                origins.sort();
                origins.dedup();
                let mut scope = json!({"origins":origins,"session":"public","actions":["navigate","read","fill","press","click"]});
                if let Some(visit) = &p.visit {
                    if let Some(order) = &visit.order_menu {
                        scope["order_menu"] = json!({"origin":order.origin,"menu_path":order.menu_path,"query_keys":order.query_keys,"read_only":true});
                    }
                    scope["menu_paths"] = json!(visit.menu_paths);
                    scope["directions_path"] = json!(visit.directions_path);
                }
                if let Some(limit) = p.search.scroll_limit {
                    scope["actions"]
                        .as_array_mut()
                        .expect("actions")
                        .push(json!("scroll"));
                    scope["scroll_limit"] = json!(limit);
                }
                scope
            }
        }
    }

    pub(crate) fn changed_tools(&self, prior: Option<&Self>) -> Vec<ToolName> {
        if let (Self::Workflow(new), Some(Self::Workflow(old))) = (self, prior) {
            return new
                .tools
                .iter()
                .filter(|t| !old.tools.contains(t))
                .filter_map(|t| new.id.tool(&t.name).ok())
                .collect();
        }
        self.names()
    }

    pub(crate) fn expands(&self, prior: &Self) -> bool {
        match (self, prior) {
            (Self::Search(p), Self::Search(old)) => p.expands(old),
            (Self::Workflow(p), Self::Workflow(old)) => p.expands(old),
            _ => true,
        }
    }

    #[must_use]
    pub fn names(&self) -> Vec<ToolName> {
        match self {
            Self::Search(p) => vec![p.id.action(false), p.id.action(true)],
            Self::Workflow(p) => p
                .tools
                .iter()
                .filter_map(|t| p.id.tool(&t.name).ok())
                .collect(),
        }
    }

    #[must_use]
    pub fn spec(&self, tool: ToolName) -> Option<Value> {
        match self {
            Self::Search(p) if p.id.action(tool.detail()) == tool => {
                let mut spec = if p.visit.is_some() {
                    nb_api::site::visit_spec(tool)
                } else {
                    nb_api::site::spec(p.binding(), tool)
                };
                if !tool.detail() && p.search.scroll_limit.is_some() {
                    nb_api::site::list_options(&mut spec, p.binding());
                }
                if tool.detail() && p.visit.as_ref().is_some_and(|v| v.order_menu.is_some()) {
                    let input = &mut spec["inputSchema"];
                    input["properties"]["menu_limit"] = json!({"type":"integer","minimum":1,"maximum":6,"description":"Prices per place. Use 1 for a single example, default 6."});
                    input["if"] = json!({"required":["menu_limit"]});
                    input["then"] =
                        json!({"required":["menu"],"properties":{"menu":{"const":true}}});
                    spec["description"] = json!(
                        "Compare up to four item_ids. Set menu for KRW prices and walk_from for walking routes. Label pickup and dine_in prices using menu_source. Null is unverified. Never infer order availability. Stop on errors."
                    );
                }
                Some(spec)
            }
            Self::Search(_) => None,
            Self::Workflow(p) => p
                .tools
                .iter()
                .find(|t| p.id.tool(&t.name) == Ok(tool))
                .map(|t| t.spec(tool)),
        }
    }

    pub fn invocation(&self, tool: ToolName, arguments: &Value) -> Result<Invocation, ApiError> {
        let bad = || ApiError::invalid_argument("plugin does not provide that tool");
        match self {
            Self::Search(p) if p.id.action(tool.detail()) == tool => {
                if tool.detail() && p.visit.as_ref().is_some_and(|v| v.order_menu.is_some()) {
                    nb_api::site::Visit::priced(arguments).map(Invocation::Search)
                } else if p.visit.is_some() && tool.detail() {
                    nb_api::site::Visit::parse(arguments).map(Invocation::Search)
                } else if !tool.detail()
                    && p.binding() == nb_api::site::Binding::Places
                    && p.search.scroll_limit.is_some()
                {
                    Input::filtered_search(tool, arguments).map(Invocation::Search)
                } else {
                    Input::parse(p.binding(), tool, arguments).map(Invocation::Search)
                }
            }
            Self::Search(_) => Err(bad()),
            Self::Workflow(p) => {
                let action = p
                    .tools
                    .iter()
                    .find(|t| p.id.tool(&t.name) == Ok(tool))
                    .ok_or_else(bad)?;
                let args = action
                    .arguments(arguments)
                    .map_err(ApiError::invalid_argument)?;
                let steps = action
                    .steps
                    .iter()
                    .map(|s| s.resolve(&args))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(ApiError::invalid_argument)?;
                Ok(Invocation::Workflow {
                    parameters: args,
                    steps,
                })
            }
        }
    }
}
