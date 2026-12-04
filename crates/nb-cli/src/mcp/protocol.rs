//! The MCP messages this server speaks, for both eras of the protocol (checked against the
//! specification on 2026-12-04):
//!
//! - modern, revision `2026-07-28`: stateless; every request names its version and the client's
//!   capabilities in `_meta`, `server/discover` describes the server, results carry
//!   `resultType`, and list results carry `ttlMs` and `cacheScope`;
//! - legacy, revisions `2025-11-25`, `2025-06-18` and `2024-11-05`: an `initialize` handshake,
//!   then `ping`, `tools/list` and `tools/call`. `2025-03-26` is left out: it requires JSON-RPC
//!   batches, which this server does not take (a client asking for it is offered `2025-11-25`).

use nb_api::{ToolName, tool_specs};
use serde_json::{Map, Value, json};

/// Versions served statelessly, from per-request `_meta`.
pub const MODERN_VERSIONS: &[&str] = &["2026-07-28"];
/// Versions served after `initialize`, newest first.
pub const LEGACY_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2024-11-05"];

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;

const META: &str = "_meta";
const PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";
/// The tool list never changes while this binary runs.
const LIST_TTL_MS: u64 = 3_600_000;

/// A JSON-RPC error to send back.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

/// Which protocol a request speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Era {
    /// No version in `_meta`: the client did, or will do, `initialize`.
    Legacy,
    Modern,
}

impl Era {
    /// Reads the request's `_meta`: a supported version with the client's capabilities is
    /// modern, no version is legacy, anything else is refused.
    pub fn of(params: Option<&Value>) -> Result<Self, RpcError> {
        let meta = params.and_then(|params| params.get(META));
        let Some(version) = meta.and_then(|meta| meta.get(PROTOCOL_VERSION)) else {
            return Ok(Era::Legacy);
        };
        if !version
            .as_str()
            .is_some_and(|version| MODERN_VERSIONS.contains(&version))
        {
            // Every version served, legacy ones too, as the specification's example of a
            // dual-era server lists them; a legacy one is reached through `initialize`.
            let supported: Vec<&str> = MODERN_VERSIONS
                .iter()
                .chain(LEGACY_VERSIONS)
                .copied()
                .collect();
            return Err(RpcError {
                code: UNSUPPORTED_PROTOCOL_VERSION,
                message: "Unsupported protocol version".to_owned(),
                data: Some(json!({"supported": supported, "requested": version})),
            });
        }
        if !meta
            .and_then(|meta| meta.get(CLIENT_CAPABILITIES))
            .is_some_and(Value::is_object)
        {
            return Err(RpcError::new(
                INVALID_PARAMS,
                format!("_meta needs {CLIENT_CAPABILITIES}"),
            ));
        }
        Ok(Era::Modern)
    }

    /// Completes a result for this era: modern results name their type and the server.
    pub fn result(self, mut result: Map<String, Value>) -> Value {
        if self == Era::Modern {
            result.insert("resultType".to_owned(), json!("complete"));
            result.insert(META.to_owned(), json!({ SERVER_INFO: server_info() }));
        }
        Value::Object(result)
    }

    /// A list result, which in the modern era also says how long it may be cached.
    fn cacheable(self, mut result: Map<String, Value>) -> Value {
        if self == Era::Modern {
            result.insert("ttlMs".to_owned(), json!(LIST_TTL_MS));
            result.insert("cacheScope".to_owned(), json!("public"));
        }
        self.result(result)
    }
}

fn server_info() -> Value {
    json!({"name": "nodeul-browser", "version": env!("CARGO_PKG_VERSION")})
}

fn capabilities() -> Value {
    json!({"tools": {}})
}

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// `initialize`: the requested legacy version if this server has it, else its newest.
pub fn initialize(params: Option<&Value>) -> Value {
    let requested = params
        .and_then(|params| params.get("protocolVersion"))
        .and_then(Value::as_str);
    let version = requested
        .filter(|version| LEGACY_VERSIONS.contains(version))
        .unwrap_or(LEGACY_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": capabilities(),
        "serverInfo": server_info()
    })
}

/// `server/discover`, answered in the modern form whatever the request's era.
pub fn discover() -> Value {
    Era::Modern.cacheable(object(json!({
        "supportedVersions": MODERN_VERSIONS,
        "capabilities": capabilities()
    })))
}

/// `tools/list`: the five tools as `nb_api` describes them, in its order, under their bare names.
pub fn tools_list(era: Era) -> Value {
    let tools: Vec<Value> = tool_specs()
        .into_iter()
        .map(|spec| {
            json!({
                "name": spec.name.as_str(),
                "description": spec.description,
                "inputSchema": spec.input_schema
            })
        })
        .collect();
    era.cacheable(object(json!({ "tools": tools })))
}

/// The tool and arguments of `tools/call`.
pub fn tool_call(params: Option<&Value>) -> Result<(ToolName, Value), RpcError> {
    let name = params
        .and_then(|params| params.get("name"))
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::new(INVALID_PARAMS, "tools/call needs the tool's name"))?;
    let tool = ToolName::ALL
        .into_iter()
        .find(|tool| tool.as_str() == name)
        .ok_or_else(|| RpcError::new(INVALID_PARAMS, format!("Unknown tool: {name}")))?;
    let arguments = match params.and_then(|params| params.get("arguments")) {
        None | Some(Value::Null) => json!({}),
        Some(arguments @ Value::Object(_)) => arguments.clone(),
        Some(_) => {
            return Err(RpcError::new(
                INVALID_PARAMS,
                "tools/call arguments must be an object",
            ));
        }
    };
    Ok((tool, arguments))
}

/// A tool result: the daemon's `text` as the one content item.
pub fn tool_result(era: Era, text: &str, is_error: bool) -> Value {
    era.result(object(json!({
        "content": [{"type": "text", "text": text}],
        "isError": is_error
    })))
}

pub fn success(id: &Value, result: &Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string()
}

pub fn failure(id: &Value, error: RpcError) -> String {
    let mut body = json!({"code": error.code, "message": error.message});
    if let Some(data) = error.data {
        body["data"] = data;
    }
    json!({"jsonrpc": "2.0", "id": id, "error": body}).to_string()
}
