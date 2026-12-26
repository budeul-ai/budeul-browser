//! The input listener's routes. Nothing else is served there: no control API, no tools, no
//! file of a site.

use std::sync::LazyLock;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::area::{Input, Opened, Refused};
use crate::seal::Sealed;

pub(crate) const PAGE_PATH: &str = "/input/v1/";
/// The largest body a request has: a sealed login is about 1.5 KB, and the page sends what is
/// done in the tab in pieces of at most 4 KB.
pub const MAX_BODY: usize = 8 * 1024;

// Inline the bundled mark so this page needs neither an image endpoint nor an img-src exception.
static PAGE: LazyLock<String> = LazyLock::new(|| {
    include_str!("../page/index.html").replace(
        "<!-- browser-icon -->",
        include_str!("../../../packaging/desktop/icon.svg"),
    )
});
const JS: &str = "text/javascript; charset=utf-8";
const FILES: [(&str, &str, &str); 6] = [
    ("app.js", JS, include_str!("../page/app.js")),
    ("seal.js", JS, include_str!("../page/seal.js")),
    ("view.js", JS, include_str!("../page/view.js")),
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
        .route("/input/v1/scene", get(scene))
        .route("/input/v1/act", post(act))
        .route("/input/v1/done", post(done))
        .route("/input/v1/close", post(close))
        .fallback(|| async { refused(StatusCode::NOT_FOUND, "not_found") })
        .method_not_allowed_fallback(|| async {
            refused(StatusCode::METHOD_NOT_ALLOWED, "not_found")
        })
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(map_response(async |response| guarded(response)))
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
    (status, Json(json!({ "error": error }))).into_response()
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        match self {
            Self::Gone => refused(StatusCode::UNAUTHORIZED, "gone"),
            Self::Stale => refused(StatusCode::CONFLICT, "stale"),
            Self::Invalid => refused(StatusCode::BAD_REQUEST, "invalid"),
            Self::Failed => refused(StatusCode::INTERNAL_SERVER_ERROR, "failed"),
        }
    }
}

/// The page, which only the registered apps may hold in a frame, and which loads and reaches
/// nothing but this listener.
async fn page(State(input): State<Input>) -> Result<Response, Refused> {
    let policy = format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; \
         base-uri 'none'; form-action 'none'; frame-ancestors {}",
        input.shared().parents.join(" ")
    );
    let policy = HeaderValue::from_str(&policy).map_err(|_| Refused::Failed)?;
    let headers = [
        (
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        ),
        (header::CONTENT_SECURITY_POLICY, policy),
    ];
    Ok((headers, PAGE.as_str()).into_response())
}

async fn file(Path(name): Path<String>) -> Response {
    match FILES.iter().find(|(file, ..)| *file == name) {
        Some((_, kind, text)) => ([(header::CONTENT_TYPE, *kind)], *text).into_response(),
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

async fn open(
    State(input): State<Input>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Opened>, Refused> {
    let OpenBody { ticket, parent } = own(&input, &headers, &body)?;
    input.open(&ticket, &parent).await.map(Json)
}

async fn state(
    State(input): State<Input>,
    Query(Looking { seen, active }): Query<Looking>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Refused> {
    let screen = input
        .state(credential(&headers)?, seen, active != 0)
        .await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], screen))
}

async fn submit(
    State(input): State<Input>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    let message: Sealed = own(&input, &headers, &body)?;
    input.submit(credential(&headers)?, &message).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn act(
    State(input): State<Input>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    let message: Sealed = own(&input, &headers, &body)?;
    input.act(credential(&headers)?, &message).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Watching {
    /// The scene and the picture the page shows.
    seen: Option<u64>,
    picture: Option<u64>,
}

/// Everything but the picture as JSON after its length in four bytes, then the picture unless
/// the page has it.
async fn scene(
    State(input): State<Input>,
    Query(Watching { seen, picture }): Query<Watching>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Refused> {
    let scene = input.scene(credential(&headers)?, seen).await?;
    let about = serde_json::to_vec(&scene).map_err(|_| Refused::Failed)?;
    let length = u32::try_from(about.len()).map_err(|_| Refused::Failed)?;
    let new = scene.picture.filter(|now| Some(now.number) != picture);
    let jpeg = new.as_ref().map_or(&[][..], |picture| &picture.jpeg);
    let body = [&length.to_be_bytes()[..], &about, jpeg].concat();
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], body))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

async fn done(
    State(input): State<Input>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    let Nothing {} = own(&input, &headers, &body)?;
    input.done(credential(&headers)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn close(
    State(input): State<Input>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Refused> {
    let Nothing {} = own(&input, &headers, &body)?;
    input.close(credential(&headers)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests;
