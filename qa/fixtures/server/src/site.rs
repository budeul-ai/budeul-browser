//! What the server answers, decided without sockets: the dynamic endpoints first, then the
//! files of the fixture tree.

use std::path::{Path, PathBuf};
use std::time::Duration;

use bytes::Bytes;
use hyper::header::{self, HeaderName, HeaderValue};
use hyper::{Method, StatusCode};

use crate::endpoints;
use crate::form;

/// The fixture tree and the two origins its pages name.
#[derive(Debug)]
pub struct Site {
    root: PathBuf,
    origin_a: String,
    origin_b: String,
    audit: PathBuf,
    signin: crate::signin::Signin,
}

/// A request, with its body already read.
#[derive(Debug)]
pub struct Request {
    pub method: Method,
    /// The path without the query, as sent.
    pub path: String,
    pub query: Option<String>,
    pub content_type: Option<String>,
    /// The `Cookie` headers, joined with `; `.
    pub cookie: Option<String>,
    pub body: Bytes,
}

/// A response. Every constructor adds `Cache-Control: no-store`.
#[derive(Debug)]
pub struct Reply {
    pub status: StatusCode,
    pub headers: Vec<(HeaderName, HeaderValue)>,
    pub body: Bytes,
}

/// What to do with a request: wait, then answer or hang up.
#[derive(Debug)]
pub struct Answer {
    pub delay: Duration,
    /// `None`: close the connection without writing a byte.
    pub reply: Option<Reply>,
}

impl Answer {
    pub fn now(reply: Reply) -> Self {
        Self::after(Duration::ZERO, reply)
    }

    pub fn after(delay: Duration, reply: Reply) -> Self {
        Self {
            delay,
            reply: Some(reply),
        }
    }

    pub fn hangup() -> Self {
        Self {
            delay: Duration::ZERO,
            reply: None,
        }
    }
}

pub const HTML: &str = "text/html; charset=utf-8";
pub const JSON: &str = "application/json; charset=utf-8";
pub const TEXT: &str = "text/plain; charset=utf-8";

impl Reply {
    /// A body with its content type.
    pub fn new(status: StatusCode, content_type: &'static str, body: impl Into<Bytes>) -> Self {
        let mut reply = Self::empty(status);
        reply.header(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        reply.body = body.into();
        reply
    }

    /// No body and no content type.
    pub fn empty(status: StatusCode) -> Self {
        Self {
            status,
            headers: vec![(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
            body: Bytes::new(),
        }
    }

    pub fn ok(content_type: &'static str, body: impl Into<Bytes>) -> Self {
        Self::new(StatusCode::OK, content_type, body)
    }

    pub fn bad_request() -> Self {
        Self::new(StatusCode::BAD_REQUEST, TEXT, "bad request")
    }

    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, TEXT, "not found")
    }

    pub fn method_not_allowed() -> Self {
        Self::new(StatusCode::METHOD_NOT_ALLOWED, TEXT, "method not allowed")
    }

    pub fn header(&mut self, name: HeaderName, value: HeaderValue) {
        self.headers.push((name, value));
    }
}

impl Site {
    pub fn new(root: PathBuf, origin_a: String, origin_b: String) -> Self {
        Self {
            root,
            origin_a,
            origin_b,
            audit: crate::workflows::audit_path(),
            signin: crate::signin::Signin::default(),
        }
    }

    pub fn route(&self, request: &Request) -> Answer {
        crate::workflows::route(&self.audit, request)
            .or_else(|| self.signin.route(request))
            .or_else(|| endpoints::route(request))
            .unwrap_or_else(|| Answer::now(self.file(request)))
    }

    /// A file of the tree, for `GET`, `HEAD` and `POST` (whose body is ignored).
    fn file(&self, request: &Request) -> Reply {
        if ![Method::GET, Method::HEAD, Method::POST].contains(&request.method) {
            return Reply::method_not_allowed();
        }
        let Some(path) = self.resolve(&request.path) else {
            return Reply::not_found();
        };
        let Ok(bytes) = std::fs::read(&path) else {
            return Reply::not_found();
        };
        let extension = path.extension().and_then(|extension| extension.to_str());
        match extension {
            Some("html") => match String::from_utf8(bytes) {
                Ok(text) => Reply::ok(HTML, self.substitute(&text)),
                Err(error) => Reply::ok(HTML, error.into_bytes()),
            },
            _ => Reply::ok(content_type(extension), bytes),
        }
    }

    /// The file a request path names: `/` is `/index.html`; a `..` segment, a directory or a
    /// missing file is `None`.
    fn resolve(&self, path: &str) -> Option<PathBuf> {
        let path = form::decode(path.as_bytes(), false);
        let path = if path == "/" { "/index.html" } else { &path };
        let mut file = self.root.clone();
        for segment in path.split('/').filter(|segment| !segment.is_empty()) {
            if segment == ".." || segment.contains('\0') {
                return None;
            }
            file.push(segment);
        }
        is_file(&file).then_some(file)
    }

    fn substitute(&self, text: &str) -> String {
        text.replace("{{ORIGIN_A}}", &self.origin_a)
            .replace("{{ORIGIN_B}}", &self.origin_b)
    }
}

fn is_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
}

fn content_type(extension: Option<&str>) -> &'static str {
    match extension {
        Some("html") => HTML,
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("md") => TEXT,
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn site() -> Site {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../site");
        Site::new(
            root,
            "http://127.0.0.1:18080".to_owned(),
            "http://localhost:18081".to_owned(),
        )
    }

    pub fn request(method: Method, target: &str) -> Request {
        let (path, query) = match target.split_once('?') {
            Some((path, query)) => (path, Some(query.to_owned())),
            None => (target, None),
        };
        Request {
            method,
            path: path.to_owned(),
            query,
            content_type: None,
            cookie: None,
            body: Bytes::new(),
        }
    }

    pub fn get(target: &str) -> Reply {
        let answer = site().route(&request(Method::GET, target));
        assert_eq!(answer.delay, Duration::ZERO, "{target}");
        answer.reply.expect("a reply")
    }

    pub fn header<'a>(reply: &'a Reply, name: &HeaderName) -> Option<&'a str> {
        reply
            .headers
            .iter()
            .find(|(key, _)| key == name)
            .and_then(|(_, value)| value.to_str().ok())
    }

    pub fn body(reply: &Reply) -> &str {
        std::str::from_utf8(&reply.body).expect("UTF-8 body")
    }

    #[test]
    fn serves_files_with_their_types_and_no_caching() {
        for (target, content_type) in [
            ("/", HTML),
            ("/index.html", HTML),
            ("/frames/child.html", HTML),
            ("/style.css", "text/css; charset=utf-8"),
            ("/icons/heart.svg", "image/svg+xml"),
            ("/README.md", TEXT),
        ] {
            let reply = get(target);
            assert_eq!(reply.status, StatusCode::OK, "{target}");
            assert_eq!(
                header(&reply, &header::CONTENT_TYPE),
                Some(content_type),
                "{target}"
            );
            assert_eq!(
                header(&reply, &header::CACHE_CONTROL),
                Some("no-store"),
                "{target}"
            );
            assert!(header(&reply, &header::ETAG).is_none(), "{target}");
            assert!(header(&reply, &header::LAST_MODIFIED).is_none(), "{target}");
        }
    }

    #[test]
    fn puts_the_origins_into_html_only() {
        let index = get("/index.html");
        assert!(
            body(&index)
                .contains("ORIGIN_A: http://127.0.0.1:18080 · ORIGIN_B: http://localhost:18081"),
            "{}",
            body(&index)
        );
        assert!(!body(&index).contains("{{"));
        assert_eq!(body(&get("/")), body(&index));
        let readme = get("/README.md");
        assert!(body(&readme).contains("{{ORIGIN_A}}"));
    }

    #[test]
    fn ignores_the_query_and_the_post_body_of_files() {
        let plain = get("/nav/spa.html");
        let with_query = get("/nav/spa.html?view=cart");
        assert_eq!(plain.body, with_query.body);
        let mut post = request(Method::POST, "/secrets/secrets-done.html?form=signin");
        post.content_type = Some("application/x-www-form-urlencoded".to_owned());
        post.body = Bytes::from_static(b"password=secret");
        let reply = site().route(&post).reply.expect("a reply");
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.body, get("/secrets/secrets-done.html").body);
    }

    #[test]
    fn refuses_what_is_not_a_file() {
        for target in [
            "/nope.html",
            "/frames",
            "/frames/",
            "/../Cargo.toml",
            "/frames/../index.html",
            "/%2e%2e/Cargo.toml",
            "/frames/%2E%2E/index.html",
        ] {
            let reply = get(target);
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{target}");
            assert_eq!(header(&reply, &header::CONTENT_TYPE), Some(TEXT));
            assert_eq!(body(&reply), "not found");
        }
    }

    #[test]
    fn allows_get_head_and_post_only() {
        let head = site().route(&request(Method::HEAD, "/index.html"));
        assert_eq!(head.reply.expect("a reply").status, StatusCode::OK);
        for method in [Method::PUT, Method::DELETE, Method::PATCH, Method::OPTIONS] {
            let reply = site()
                .route(&request(method.clone(), "/index.html"))
                .reply
                .expect("a reply");
            assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED, "{method}");
        }
    }
}
