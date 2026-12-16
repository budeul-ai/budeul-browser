//! The input listener's routes. Nothing else is served there: no control API, no tools, no
//! file of a site.

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::area::{Input, Refused};

pub(crate) const PAGE_PATH: &str = "/input/v1/";
/// The largest body a request has: a sealed login is about 1.5 KB.
pub const MAX_BODY: usize = 8 * 1024;

const PAGE: &str = include_str!("../page/index.html");
const JS: &str = "text/javascript; charset=utf-8";
const FILES: [(&str, &str, &str); 5] = [
    ("app.js", JS, include_str!("../page/app.js")),
    ("seal.js", JS, include_str!("../page/seal.js")),
    (
        "style.css",
        "text/css; charset=utf-8",
        include_str!("../page/style.css"),
    ),
    ("hpke-core.js", JS, include_str!("../vendor/hpke-core.js")),
    (
        "hpke-license.txt",
        "text/plain; charset=utf-8",
        include_str!("../vendor/LICENSE.txt"),
    ),
];

pub fn router(input: Input) -> Router {
    Router::new()
        .route(PAGE_PATH, get(page))
        .route("/input/v1/{file}", get(file))
        .route("/input/v1/open", post(open))
        .route("/input/v1/state", get(state))
        .route("/input/v1/submit", post(submit))
        .route("/input/v1/close", post(close))
        .fallback(|| async { refused(StatusCode::NOT_FOUND, "not_found") })
        .method_not_allowed_fallback(|| async {
            refused(StatusCode::METHOD_NOT_ALLOWED, "not_found")
        })
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(input)
}

/// The headers of every answer: nothing is kept, nothing is guessed, no address is passed on.
fn guarded(mut response: Response) -> Response {
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CACHE_CONTROL, "no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

fn refused(status: StatusCode, error: &str) -> Response {
    guarded((status, Json(json!({ "error": error }))).into_response())
}

fn answered(result: Result<Response, Refused>) -> Response {
    match result {
        Ok(response) => guarded(response),
        Err(Refused::Gone) => refused(StatusCode::UNAUTHORIZED, "gone"),
        Err(Refused::Stale) => refused(StatusCode::CONFLICT, "stale"),
        Err(Refused::Invalid) => refused(StatusCode::BAD_REQUEST, "invalid"),
        Err(Refused::Failed) => refused(StatusCode::INTERNAL_SERVER_ERROR, "failed"),
    }
}

/// The page, which only the registered apps may hold in a frame, and which loads and reaches
/// nothing but this listener.
async fn page(State(input): State<Input>) -> Response {
    let policy = format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; \
         base-uri 'none'; form-action 'none'; frame-ancestors {}",
        input.shared().parents.join(" ")
    );
    let Ok(policy) = HeaderValue::from_str(&policy) else {
        return refused(StatusCode::INTERNAL_SERVER_ERROR, "failed");
    };
    let headers = [
        (
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        ),
        (header::CONTENT_SECURITY_POLICY, policy),
    ];
    guarded((headers, PAGE).into_response())
}

async fn file(Path(name): Path<String>) -> Response {
    match FILES.iter().find(|(file, ..)| *file == name) {
        Some((_, kind, text)) => guarded(([(header::CONTENT_TYPE, *kind)], *text).into_response()),
        None => refused(StatusCode::NOT_FOUND, "not_found"),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenBody {
    ticket: String,
    /// The origin of the page that handed over the ticket, as the browser told the input page.
    parent: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmitBody {
    version: u32,
    enc: String,
    ct: String,
}

#[derive(Deserialize)]
struct Looking {
    /// The version the page shows.
    seen: Option<u32>,
    /// The person typed since the last look.
    #[serde(default)]
    active: u8,
}

/// The body of a request that changes something: from the input page itself and from nowhere
/// else.
fn own<T: DeserializeOwned>(input: &Input, headers: &HeaderMap, body: &[u8]) -> Result<T, Refused> {
    let origin = headers.get(header::ORIGIN).map(HeaderValue::as_bytes);
    if origin != Some(input.shared().url.as_bytes()) {
        return Err(Refused::Invalid);
    }
    serde_json::from_slice(body).map_err(|_| Refused::Invalid)
}

fn credential(headers: &HeaderMap) -> Result<&str, Refused> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or(Refused::Gone)
}

async fn open(State(input): State<Input>, headers: HeaderMap, body: Bytes) -> Response {
    let opened = match own::<OpenBody>(&input, &headers, &body) {
        Ok(OpenBody { ticket, parent }) => input.open(&ticket, &parent).await,
        Err(refused) => Err(refused),
    };
    answered(opened.map(|opened| Json(opened).into_response()))
}

async fn state(
    State(input): State<Input>,
    Query(looking): Query<Looking>,
    headers: HeaderMap,
) -> Response {
    let screen = match credential(&headers) {
        Ok(secret) => input.state(secret, looking.seen, looking.active != 0).await,
        Err(refused) => Err(refused),
    };
    answered(
        screen.map(|screen| ([(header::CONTENT_TYPE, "application/json")], screen).into_response()),
    )
}

async fn submit(State(input): State<Input>, headers: HeaderMap, body: Bytes) -> Response {
    let taken = async {
        let SubmitBody { version, enc, ct } = own(&input, &headers, &body)?;
        let bytes = |text: &str| URL_SAFE_NO_PAD.decode(text).map_err(|_| Refused::Invalid);
        let (sender, sealed) = (bytes(&enc)?, bytes(&ct)?);
        input
            .submit(credential(&headers)?, version, &sender, &sealed)
            .await
    };
    answered(taken.await.map(|()| StatusCode::NO_CONTENT.into_response()))
}

async fn close(State(input): State<Input>, headers: HeaderMap, body: Bytes) -> Response {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Nothing {}
    let closed = async {
        let Nothing {} = own(&input, &headers, &body)?;
        input.close(credential(&headers)?).await
    };
    answered(
        closed
            .await
            .map(|()| StatusCode::NO_CONTENT.into_response()),
    )
}

#[cfg(test)]
mod tests;
