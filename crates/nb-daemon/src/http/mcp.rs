//! Stateless Streamable HTTP. Requests get a single JSON reply. No session id, SSE stream,
//! or cross-client request-id map is needed. Closing a call drops the same handler and
//! journal waiter as closing its REST equivalent.
use axum::Router;
use axum::body::{Bytes, to_bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use base64::Engine;
use nb_api::mcp::{self, Era, RpcError};
use nb_api::{ErrorResponse, ToolName, ToolRequest};
use serde_json::Value;

use super::routes::AppState;
use super::tools;

const LEGACY: &[&str] = &["2025-11-25", "2025-06-18"];
const VERSION: &str = "mcp-protocol-version";
const MISMATCH: i64 = -32020;

pub(super) fn router(state: AppState) -> Router {
    Router::new().route("/mcp", any(handle)).with_state(state)
}

fn rpc(status: StatusCode, response: String) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        response,
    )
        .into_response()
}

fn bad(id: &Value, code: i64, message: &str) -> Response {
    rpc(
        StatusCode::BAD_REQUEST,
        mcp::failure(id, &RpcError::new(code, message)),
    )
}

async fn handle(
    State(app): State<AppState>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if method != Method::POST {
        return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST")]).into_response();
    }
    if !accepts_json(&headers) {
        return StatusCode::NOT_ACCEPTABLE.into_response();
    }
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !content_type
        .split(';')
        .next()
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"))
    {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let message: Value = match serde_json::from_slice(&body) {
        Ok(msg) => msg,
        Err(_) => return bad(&Value::Null, mcp::PARSE_ERROR, "Parse error"),
    };
    let (id, method, params) = match mcp::Incoming::read(&message) {
        Ok(mcp::Incoming::Method { id, method, params }) => (id, Some(method), params),
        // A valid legacy client response is accepted below; modern metadata requires
        // a request method and per-request version in the body.
        Ok(mcp::Incoming::Response) => (message.get("id"), None, None),
        Err(error) => {
            return rpc(
                StatusCode::BAD_REQUEST,
                mcp::failure(mcp::error_id(&message), &error),
            );
        }
    };
    let era = match metadata(&headers, method, params) {
        Ok(era) => era,
        Err(error) => {
            return rpc(
                StatusCode::BAD_REQUEST,
                mcp::failure(id.unwrap_or(&Value::Null), &error),
            );
        }
    };
    let (Some(id), Some(method)) = (id, method) else {
        // Notifications and accepted legacy responses are acknowledged without a body.
        return StatusCode::ACCEPTED.into_response();
    };
    let result = match mcp::request(era, method, params, LEGACY) {
        Ok(mcp::Reply::Result(result))
            if matches!(method, "initialize" | "server/discover")
                && app.config.policy.public_search =>
        {
            mcp::site_handshake(result, &app.config.available().unwrap_or_default())
        }
        Ok(mcp::Reply::Result(_)) if method == "tools/list" && app.config.policy.public_search => {
            mcp::site_list(era, &app.config.available().unwrap_or_default())
        }
        Ok(mcp::Reply::Result(result)) => result,
        Ok(mcp::Reply::Call { tool, arguments }) => {
            let stable = match mcp::site_call_id(tool, params) {
                Ok(id) => id,
                Err(e) => return rpc(StatusCode::OK, mcp::failure(id, &e)),
            };
            match call(app, tool, arguments, stable).await {
                Ok(reply) => reply.content(era),
                Err(text) => mcp::tool_result(era, &text, true),
            }
        }
        Err(error) => {
            let status = if era == Era::Modern && error.code == mcp::METHOD_NOT_FOUND {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::OK
            };
            return rpc(status, mcp::failure(id, &error));
        }
    };
    rpc(StatusCode::OK, mcp::success(id, &result))
}

/// This endpoint replies with JSON. Respect an explicit refusal before running a tool;
/// HTTP media ranges use the most specific match, even when its quality is zero.
fn accepts_json(headers: &HeaderMap) -> bool {
    if !headers.contains_key(header::ACCEPT) {
        return true;
    }
    let mut matches = [None; 3];
    for range in headers
        .get_all(header::ACCEPT)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
    {
        let mut fields = range.split(';').map(str::trim);
        let priority = match fields
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "application/json" => 0,
            "application/*" => 1,
            "*/*" => 2,
            _ => continue,
        };
        let accepted = fields
            .filter_map(|part| part.split_once('='))
            .find(|(name, _)| name.trim().eq_ignore_ascii_case("q"))
            .is_none_or(|(_, q)| q.trim().parse::<f32>().is_ok_and(|q| q > 0.0 && q <= 1.0));
        matches[priority] = Some(matches[priority].unwrap_or(false) || accepted);
    }
    matches.into_iter().flatten().next().unwrap_or(false)
}

/// Validate the HTTP metadata before choosing a handler. Neither a proxy's routing header nor
/// an unsupported protocol revision may cause execution under different body semantics.
fn metadata(
    headers: &HeaderMap,
    method: Option<&str>,
    params: Option<&Value>,
) -> Result<Era, RpcError> {
    let body_version = params
        .and_then(|p| p.get("_meta"))
        .and_then(|m| m.get(mcp::PROTOCOL_VERSION));
    let header_version = one(headers, VERSION)?;
    let modern =
        body_version.is_some() || header_version.is_some_and(|v| mcp::MODERN_VERSIONS.contains(&v));
    if modern {
        if !matches!(body_version, Some(v) if v.as_str().is_some() && v.as_str() == header_version)
        {
            return Err(mismatch(VERSION));
        }
        let era = Era::of(params, LEGACY)?;
        if one(headers, "mcp-method")? != method || method.is_none() {
            return Err(mismatch("Mcp-Method"));
        }
        let name = match method {
            Some("tools/call" | "prompts/get") => Some("name"),
            Some("resources/read") => Some("uri"),
            _ => None,
        };
        let expected = name.and_then(|field| params?.get(field)?.as_str());
        let actual = one(headers, "mcp-name")?;
        let matches = match (actual, expected) {
            (Some(actual), Some(expected)) => matches_name(actual, expected),
            (None, None) => name.is_none(),
            _ => false,
        };
        if !matches {
            return Err(mismatch("Mcp-Name"));
        }
        return Ok(era);
    }
    if let Some(version) = header_version.filter(|v| !LEGACY.contains(v)) {
        return Err(mcp::unsupported(&Value::from(version), LEGACY));
    }
    if header_version.is_none() && method != Some("initialize") {
        return Err(mismatch(VERSION));
    }
    Ok(Era::Legacy)
}

fn one<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, RpcError> {
    let mut values = headers.get_all(name).iter();
    let first = values
        .next()
        .map(|value| value.to_str())
        .transpose()
        .map_err(|_| mismatch(name))?;
    if values.next().is_some() {
        return Err(mismatch(name));
    }
    Ok(first)
}

fn mismatch(name: &str) -> RpcError {
    RpcError::new(
        MISMATCH,
        format!("Missing, invalid or conflicting {name} header"),
    )
}

fn matches_name(header: &str, value: &str) -> bool {
    if let Some(encoded) = header
        .strip_prefix("=?base64?")
        .and_then(|v| v.strip_suffix("?="))
    {
        return base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .is_ok_and(|raw| raw == value.as_bytes());
    }
    header == value
}

async fn call(
    app: AppState,
    tool: ToolName,
    arguments: Value,
    stable: Option<nb_api::CallId>,
) -> Result<mcp::ToolReply, String> {
    if !app.config.allowed(tool) {
        return Err("forbidden: tool outside this workspace".into());
    }
    nb_api::shape::arguments(tool, &arguments).map_err(|error| error.to_string())?;
    let request = ToolRequest {
        call_id: stable.map_or_else(|| nb_api::new_call_id("mcp-http"), Ok)?,
        caller: Some("mcp-http".into()),
        arguments,
    };
    let bytes = Bytes::from(serde_json::to_vec(&request).map_err(|error| error.to_string())?);
    let response = tools::dispatch(app, tool, bytes).await;
    let status = response.status();
    // These are the finite JSON responses of the internal handlers, never a client stream.
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .map_err(|error| error.to_string())?;
    if status != StatusCode::OK {
        return Err(serde_json::from_slice::<ErrorResponse>(&body).map_or_else(
            |_| format!("The daemon refused {} with HTTP {status}", tool.as_str()),
            |reply| reply.error.to_string(),
        ));
    }
    serde_json::from_slice(&body).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use serde_json::json;

    #[test]
    fn json_response_negotiation_honors_the_most_specific_media_range() {
        let mut headers = HeaderMap::new();
        assert!(accepts_json(&headers));
        for (accept, supported) in [
            ("text/event-stream, Application/JSON", true),
            ("text/event-stream", false),
            ("application/*;q=0.8, */*;q=0", true),
            ("*/*, application/json;q=0", false),
        ] {
            headers.insert(header::ACCEPT, HeaderValue::from_static(accept));
            assert_eq!(accepts_json(&headers), supported);
        }
    }

    #[test]
    fn modern_headers_are_unique_match_the_body_and_decode_the_name() {
        let params = json!({"_meta": {mcp::PROTOCOL_VERSION: "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {}}, "name": "act"});
        let mut headers = HeaderMap::new();
        let check = |headers: &HeaderMap| metadata(headers, Some("tools/call"), Some(&params));
        assert_eq!(check(&headers).unwrap_err().code, MISMATCH);
        headers.insert(VERSION, HeaderValue::from_static("2026-07-28"));
        headers.insert("mcp-method", HeaderValue::from_static("tools/call"));
        headers.insert("mcp-name", HeaderValue::from_static("=?base64?YWN0?="));
        assert_eq!(check(&headers), Ok(Era::Modern));
        headers.append("mcp-name", HeaderValue::from_static("act"));
        assert_eq!(check(&headers).unwrap_err().code, MISMATCH);
        headers.insert("mcp-name", HeaderValue::from_static("snapshot"));
        assert_eq!(check(&headers).unwrap_err().code, MISMATCH);
    }
}
