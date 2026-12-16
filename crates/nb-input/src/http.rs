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
/// The largest body a request has: a sealed login is about 1.5 KB, and the page sends what is
/// done in the tab in pieces of at most 4 KB.
pub const MAX_BODY: usize = 8 * 1024;

const PAGE: &str = include_str!("../page/index.html");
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
struct SealedBody {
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

impl SealedBody {
    /// The sender's key and the message.
    fn bytes(&self) -> Result<(Vec<u8>, Vec<u8>), Refused> {
        let bytes = |text: &str| URL_SAFE_NO_PAD.decode(text).map_err(|_| Refused::Invalid);
        Ok((bytes(&self.enc)?, bytes(&self.ct)?))
    }
}

fn taken(result: Result<(), Refused>) -> Response {
    answered(result.map(|()| StatusCode::NO_CONTENT.into_response()))
}

async fn submit(State(input): State<Input>, headers: HeaderMap, body: Bytes) -> Response {
    let submitted = async {
        let body: SealedBody = own(&input, &headers, &body)?;
        let (sender, sealed) = body.bytes()?;
        let secret = credential(&headers)?;
        input.submit(secret, body.version, &sender, &sealed).await
    };
    taken(submitted.await)
}

async fn act(State(input): State<Input>, headers: HeaderMap, body: Bytes) -> Response {
    let acted = async {
        let body: SealedBody = own(&input, &headers, &body)?;
        let (sender, sealed) = body.bytes()?;
        let secret = credential(&headers)?;
        input.act(secret, body.version, &sender, &sealed).await
    };
    taken(acted.await)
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
    Query(watching): Query<Watching>,
    headers: HeaderMap,
) -> Response {
    let scene = match credential(&headers) {
        Ok(secret) => input.scene(secret, watching.seen).await,
        Err(refused) => Err(refused),
    };
    answered(scene.and_then(|scene| {
        let about = serde_json::to_vec(&scene).map_err(|_| Refused::Failed)?;
        let length = u32::try_from(about.len()).map_err(|_| Refused::Failed)?;
        let mut body = length.to_be_bytes().to_vec();
        body.extend(about);
        if let Some(picture) = &scene.picture
            && Some(picture.number) != watching.picture
        {
            body.extend_from_slice(&picture.jpeg);
        }
        Ok(([(header::CONTENT_TYPE, "application/octet-stream")], body).into_response())
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

async fn done(State(input): State<Input>, headers: HeaderMap, body: Bytes) -> Response {
    let given = async {
        let Nothing {} = own(&input, &headers, &body)?;
        input.done(credential(&headers)?).await
    };
    taken(given.await)
}

async fn close(State(input): State<Input>, headers: HeaderMap, body: Bytes) -> Response {
    let closed = async {
        let Nothing {} = own(&input, &headers, &body)?;
        input.close(credential(&headers)?).await
    };
    taken(closed.await)
}

#[cfg(test)]
mod tests;
