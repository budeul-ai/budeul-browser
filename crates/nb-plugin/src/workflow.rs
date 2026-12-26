//! Declarative tools. The advertised schema and the execution-time validator
//! are derived from the same bounded types. No $ref, regex, code or secrets.
use crate::{
    checked_url, invalid,
    rules::{legal, version},
};
use nb_api::{ToolName, site::Site};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};
use url::Url;

type Strings = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    pub id: Site,
    pub version: String,
    #[serde(alias = "schema_version")]
    pub engine_api: u32,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    pub permissions: Permissions,
    pub tools: Vec<Tool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    pub origins: Vec<String>,
    pub session: Session,
    pub actions: Vec<Capability>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Session {
    Public,
    Authenticated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Navigate,
    Read,
    Fill,
    Click,
    Select,
    Press,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub description: String,
    #[serde(rename = "inputSchema")]
    input: Inputs,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Inputs {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    properties: BTreeMap<String, Parameter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    required: Vec<String>,
    #[serde(default)]
    additional_properties: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Parameter {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    min_length: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_length: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    minimum: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    maximum: Option<i64>,
    #[serde(default, rename = "enum", skip_serializing_if = "Option::is_none")]
    choices: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Goto {
        url: String,
        #[serde(default)]
        query: Strings,
    },
    Fill {
        role: String,
        name: String,
        value: String,
    },
    Select {
        role: String,
        name: String,
        value: String,
    },
    Click {
        role: String,
        name: String,
    },
    Press {
        role: String,
        name: String,
        key: String,
    },
    Wait {
        role: String,
        name: String,
    },
    Extract {
        role: String,
        name: String,
        fields: Strings,
        #[serde(default = "default_limit")]
        limit: usize,
        #[serde(default)]
        query: Strings,
        #[serde(default)]
        path: Option<String>,
    },
}

fn default_limit() -> usize {
    20
}

fn key(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && name.as_bytes()[0].is_ascii_alphabetic()
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn variable(s: &str) -> Option<&str> {
    s.strip_prefix("${")?.strip_suffix('}')
}

impl Parameter {
    fn check(&mut self) -> bool {
        if self.description.as_deref().is_some_and(|v| !legal(v)) {
            return false;
        }
        match self.kind.as_str() {
            "string" if self.minimum.is_none() && self.maximum.is_none() => {
                let max = *self.max_length.get_or_insert(512);
                if !(1..=2048).contains(&max) || self.min_length.unwrap_or(0) > max {
                    return false;
                }
            }
            "integer"
                if self.min_length.is_none()
                    && self.max_length.is_none()
                    && self.minimum.unwrap_or(i64::MIN) <= self.maximum.unwrap_or(i64::MAX) => {}
            "boolean"
                if self.minimum.is_none()
                    && self.maximum.is_none()
                    && self.min_length.is_none()
                    && self.max_length.is_none() => {}
            _ => return false,
        }
        self.choices.as_ref().is_none_or(|items| {
            (1..=64).contains(&items.len())
                && items
                    .iter()
                    .enumerate()
                    .all(|(i, v)| !items[..i].contains(v) && self.matches(v))
        }) && self
            .default
            .as_ref()
            .is_none_or(|value| self.matches(value))
    }

    fn matches(&self, value: &Value) -> bool {
        if self
            .choices
            .as_ref()
            .is_some_and(|items| !items.contains(value))
        {
            return false;
        }
        match self.kind.as_str() {
            "string" => value.as_str().is_some_and(|s| {
                !s.chars().any(char::is_control)
                    && (self.min_length.unwrap_or(0)..=self.max_length.unwrap_or(512))
                        .contains(&s.chars().count())
            }),
            "integer" => value.as_i64().is_some_and(|n| {
                (self.minimum.unwrap_or(i64::MIN)..=self.maximum.unwrap_or(i64::MAX)).contains(&n)
            }),
            "boolean" => value.is_boolean(),
            _ => false,
        }
    }
}

impl Tool {
    fn check(&mut self, permissions: &Permissions, loopback: bool) -> io::Result<()> {
        let input = &mut self.input;
        if !legal(&self.description)
            || input.kind != "object"
            || input.additional_properties
            || input.properties.len() > 16
            || input
                .properties
                .iter_mut()
                .any(|(k, p)| !key(k) || !p.check())
            || input
                .required
                .iter()
                .enumerate()
                .any(|(i, k)| !input.properties.contains_key(k) || input.required[..i].contains(k))
        {
            return Err(invalid("invalid tool description or closed input schema"));
        }
        if !(2..=20).contains(&self.steps.len())
            || !matches!(self.steps.first(), Some(Step::Goto { .. }))
            || !matches!(self.steps.last(), Some(Step::Extract { .. }))
        {
            return Err(invalid("expected 2 to 20 steps from goto to extract"));
        }
        let known = |s: &str| match variable(s) {
            Some(k) => input
                .properties
                .get(k)
                .is_some_and(|p| input.required.iter().any(|r| r == k) || p.default.is_some()),
            None => legal(s) && !s.contains("${"),
        };
        for (i, step) in self.steps.iter().enumerate() {
            let (capability, valid) = step.validate(permissions, loopback, &known)?;
            if !valid
                || !permissions.actions.contains(&capability)
                || matches!(step, Step::Extract { .. }) && i + 1 != self.steps.len()
            {
                return Err(invalid(&format!(
                    "tool {} step {} is invalid, unbound or missing a permission",
                    self.name,
                    i + 1
                )));
            }
        }
        Ok(())
    }

    pub fn arguments(&self, args: &Value) -> Result<Strings, &'static str> {
        let bad = "arguments do not match plugin inputSchema";
        let values = args.as_object().ok_or(bad)?;
        if values
            .keys()
            .any(|k| !self.input.properties.contains_key(k))
            || self.input.required.iter().any(|k| !values.contains_key(k))
        {
            return Err(bad);
        }
        let mut resolved = Strings::new();
        for (k, p) in &self.input.properties {
            if let Some(v) = values.get(k).or(p.default.as_ref()) {
                if !p.matches(v) {
                    return Err(bad);
                }
                resolved.insert(
                    k.clone(),
                    v.as_str().map_or_else(|| v.to_string(), str::to_owned),
                );
            }
        }
        Ok(resolved)
    }

    pub(crate) fn spec(&self, name: ToolName) -> Value {
        let Some(Step::Extract {
            role,
            fields,
            limit,
            ..
        }) = self.steps.last()
        else {
            unreachable!("validated workflows end in extract");
        };
        let properties = fields
            .keys()
            .map(|key| (key.clone(), json!({"type":"string","minLength":1})))
            .collect::<serde_json::Map<_, _>>();
        let row = json!({"type":"object","properties":properties,"required":fields.keys().collect::<Vec<_>>(),"additionalProperties":false});
        let ok = if matches!(role.as_str(), "table" | "grid") {
            json!({"type":"object","properties":{"status":{"const":"ok"},"items":{"type":"array","items":row,
                "maxItems":limit,"minItems":1},"truncated":{"type":"boolean"}},"required":["status","items","truncated"],"additionalProperties":false})
        } else {
            json!({"type":"object","properties":{"status":{"const":"ok"},"fields":row},
                "required":["status","fields"],"additionalProperties":false})
        };
        let error = json!({"type":"object","properties":{"status":{"type":"string","not":{"const":"ok"}},
            "reason":{"type":"string"},"plugin_version":{"type":"string"},"update":{"type":"string"}},
            "required":["status"],"additionalProperties":false});
        json!({"name":name, "description":self.description, "inputSchema":self.input,
            "outputSchema":{"type":"object","oneOf":[ok,error]}})
    }
}

impl Permissions {
    #[must_use]
    pub fn allows(&self, url: &Url) -> bool {
        url.username().is_empty()
            && url.password().is_none()
            && self.origins.contains(&url.origin().ascii_serialization())
    }
}

impl Step {
    fn validate(
        &self,
        p: &Permissions,
        loopback: bool,
        known: &impl Fn(&str) -> bool,
    ) -> io::Result<(Capability, bool)> {
        let target = |role: &str, name: &str| key(role) && legal(name) && !name.contains("${");
        let params = |q: &Strings| q.len() <= 16 && q.iter().all(|(k, v)| key(k) && known(v));
        Ok(match self {
            Self::Goto { url, query } => {
                let dest = checked_url(url, loopback)?;
                (
                    Capability::Navigate,
                    p.allows(&dest)
                        && dest.query().is_none()
                        && dest.fragment().is_none()
                        && !url.contains("${")
                        && params(query),
                )
            }
            Self::Fill { role, name, value } => {
                (Capability::Fill, target(role, name) && known(value))
            }
            Self::Select { role, name, value } => {
                (Capability::Select, target(role, name) && known(value))
            }
            Self::Click { role, name } => (Capability::Click, target(role, name)),
            Self::Press { role, name, key } => {
                (Capability::Press, target(role, name) && key == "Enter")
            }
            Self::Wait { role, name } => (Capability::Read, target(role, name)),
            Self::Extract {
                role,
                name,
                fields,
                limit,
                query,
                path,
            } => (
                Capability::Read,
                target(role, name)
                    && (1..=100).contains(limit)
                    && params(query)
                    && (1..=32).contains(&fields.len())
                    && fields.iter().all(|(k, v)| key(k) && legal(v))
                    && fields.values().collect::<BTreeSet<_>>().len() == fields.len()
                    && path.as_ref().is_none_or(|s| {
                        legal(s) && s.starts_with('/') && !s.contains(['?', '#', '\\'])
                    }),
            ),
        })
    }

    /// A parameter can only occupy a whole value. Names, roles, path and origin
    /// are static. The URL serializer escapes every query value exactly once.
    pub fn resolve(&self, args: &Strings) -> Result<Self, &'static str> {
        let mut step = self.clone();
        let resolve = |s: &mut String| -> Result<(), &'static str> {
            if let Some(k) = variable(s) {
                *s = args.get(k).ok_or("missing plugin input")?.clone();
            }
            Ok(())
        };
        match &mut step {
            Self::Goto { url, query } => {
                let mut target = Url::parse(url).map_err(|_| "invalid plugin address")?;
                for (k, v) in query {
                    resolve(v)?;
                    target.query_pairs_mut().append_pair(k, v);
                }
                *url = target.into();
                if url.len() > 8192 {
                    return Err("plugin URL too long");
                }
            }
            Self::Fill { value, .. } | Self::Select { value, .. } => resolve(value)?,
            Self::Extract { query, .. } => {
                for v in query.values_mut() {
                    resolve(v)?;
                }
            }
            Self::Click { .. } | Self::Wait { .. } | Self::Press { .. } => (),
        }
        Ok(step)
    }
}

impl Workflow {
    pub(crate) fn parse(bytes: &[u8], loopback: bool) -> io::Result<Self> {
        let mut result: Self = serde_json::from_slice(bytes)
            .map_err(|_| invalid("invalid plugin manifest, inputSchema or steps"))?;
        version(&result.version)?;
        let p = &result.permissions;
        if result.engine_api != 1
            || !(1..=32).contains(&result.tools.len())
            || result.name.as_deref().is_some_and(|n| !legal(n))
            || result.description.as_deref().is_some_and(|n| !legal(n))
            || !(1..=16).contains(&p.origins.len())
            || p.actions.len() > 6
            || p.actions
                .iter()
                .enumerate()
                .any(|(i, c)| p.actions[..i].contains(c))
        {
            return Err(invalid("invalid workflow metadata or permissions"));
        }
        for (i, origin) in p.origins.iter().enumerate() {
            let u = checked_url(origin, loopback)?;
            if *origin != u.origin().ascii_serialization()
                || p.origins[..i].contains(origin)
                || u.scheme() == "http" && p.origins.len() != 1
            {
                return Err(invalid("expected distinct, exact HTTPS origins"));
            }
        }
        let mut names = BTreeSet::new();
        for tool in &mut result.tools {
            result.id.tool(&tool.name).map_err(|e| invalid(&e))?;
            if !names.insert(tool.name.clone()) {
                return Err(invalid("duplicate plugin tool"));
            }
            tool.check(p, loopback)?;
        }
        Ok(result)
    }

    pub(crate) fn expands(&self, old: &Self) -> bool {
        self.permissions.session != old.permissions.session
            || self
                .permissions
                .origins
                .iter()
                .any(|v| !old.permissions.origins.contains(v))
            || self
                .permissions
                .actions
                .iter()
                .any(|v| !old.permissions.actions.contains(v))
            || self.tools.iter().any(|tool| {
                !old.tools.iter().any(|other| {
                    other.name == tool.name
                        && other.steps == tool.steps
                        && other.input == tool.input
                })
            })
    }
}
