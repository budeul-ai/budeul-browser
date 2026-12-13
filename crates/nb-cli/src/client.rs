//! HTTP/1.1 to the daemon, over a Unix socket (the socket's file mode decides the scope) or over
//! TCP with a bearer token. One connection per call: dropping a call's future closes its
//! connection, which the daemon takes as cancellation of that call. Every request but two has a
//! time limit longer than the daemon's own, so a daemon that accepts and never answers cannot
//! hold the CLI or an MCP call forever. The two are `request_help`, which waits for a person as
//! long as the daemon's help timeout says, and the event stream, which is meant to stay open.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode, header};
use hyper_util::rt::TokioIo;
use nb_api::{CallId, ToolName, ToolRequest};
use serde_json::Value;
use tokio::net::{TcpStream, UnixStream};
use tokio::task::JoinHandle;

/// A tool call: up to 120 s waiting for the browser's turn, then an `act` batch of at most
/// 120 s (design §4.3), plus a margin.
pub const CALL_LIMIT: Duration = Duration::from_secs(250);
/// Health, info, cancel and the control routes, which answer at once.
pub const REQUEST_LIMIT: Duration = Duration::from_secs(30);

/// How long a call of `tool` may take before the client gives up and closes the connection.
/// `request_help` has no limit here: it waits for a person until the daemon's
/// `BUDEUL_BROWSER_HELP_TIMEOUT` (1 s to a day) ends it, and closing the connection before that
/// would withdraw the request.
#[must_use]
pub fn limit_for(tool: ToolName) -> Option<Duration> {
    (tool != ToolName::RequestHelp).then_some(CALL_LIMIT)
}

/// A bearer token. Neither `Debug` nor any error shows it.
#[derive(Clone)]
pub struct Token(Arc<str>);

impl Token {
    #[must_use]
    pub fn new(token: &str) -> Self {
        Self(token.trim().into())
    }

    /// A file that holds the token and nothing else, such as a Kubernetes Secret.
    pub fn from_file(path: &Path) -> Result<Self, ClientError> {
        let token = std::fs::read_to_string(path).map_err(|source| ClientError::TokenFile {
            path: path.to_owned(),
            source,
        })?;
        let token = Self::new(&token);
        if token.0.is_empty() {
            return Err(ClientError::EmptyToken {
                path: path.to_owned(),
            });
        }
        Ok(token)
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(..)")
    }
}

/// Where the daemon listens.
#[derive(Debug, Clone)]
pub enum Endpoint {
    Unix(PathBuf),
    /// `host:port`; plain HTTP, since the daemon has no TLS.
    Tcp {
        address: String,
        token: Option<Token>,
    },
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Endpoint::Unix(socket) => write!(f, "{}", socket.display()),
            Endpoint::Tcp { address, .. } => write!(f, "http://{address}"),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("cannot connect to {endpoint}: {source}")]
    Connect { endpoint: String, source: io::Error },
    #[error("cannot talk HTTP to {endpoint}: {source}")]
    Http {
        endpoint: String,
        source: hyper::Error,
    },
    /// Only the token or the address can make a request fail to build; the paths are fixed.
    #[error("cannot build the request for {path} from the token or address given: {source}")]
    Request {
        path: String,
        source: hyper::http::Error,
    },
    #[error("cannot read the token file {}: {source}", path.display())]
    TokenFile { path: PathBuf, source: io::Error },
    #[error("the token file {} is empty", path.display())]
    EmptyToken { path: PathBuf },
    #[error("{address} is not a TCP address such as 127.0.0.1:7310 (plain http only)")]
    Address { address: String },
    #[error("{endpoint} did not answer {path} within {limit:?}")]
    TimedOut {
        endpoint: String,
        path: String,
        limit: Duration,
    },
}

/// What the daemon answered.
#[derive(Debug, Clone)]
pub struct Answer {
    pub status: StatusCode,
    pub body: Bytes,
}

impl Endpoint {
    /// A TCP endpoint from `host:port` or `http://host:port`.
    pub fn tcp(address: &str, token: Option<Token>) -> Result<Self, ClientError> {
        let bare = address.strip_prefix("http://").unwrap_or(address);
        let bare = bare.strip_suffix('/').unwrap_or(bare);
        let valid = !bare.is_empty()
            && !bare.contains('/')
            && bare
                .rsplit_once(':')
                .is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok());
        if !valid {
            return Err(ClientError::Address {
                address: address.to_owned(),
            });
        }
        Ok(Endpoint::Tcp {
            address: bare.to_owned(),
            token,
        })
    }

    pub async fn get(&self, path: &str) -> Result<Answer, ClientError> {
        self.send(Method::GET, path, None, Some(REQUEST_LIMIT))
            .await
    }

    pub async fn post(&self, path: &str, json: Vec<u8>) -> Result<Answer, ClientError> {
        self.send(Method::POST, path, Some(json), Some(REQUEST_LIMIT))
            .await
    }

    /// Return only the native desktop turn that the caller just observed.
    pub async fn release_native(
        &self,
        generation: &CallId,
        turn: u32,
        json: Vec<u8>,
    ) -> Result<Answer, ClientError> {
        const PATH: &str = "/v1/control/release";
        let mut request = self.request(Method::POST, PATH, Some(json))?;
        let generation = header::HeaderValue::from_str(generation.as_str()).map_err(|source| {
            ClientError::Request {
                path: PATH.to_owned(),
                source: source.into(),
            }
        })?;
        request
            .headers_mut()
            .insert("x-budeul-generation", generation);
        request.headers_mut().insert("x-budeul-turn", turn.into());
        self.exchange_with_limit(request, PATH, Some(REQUEST_LIMIT))
            .await
    }

    pub async fn delete(&self, path: &str) -> Result<Answer, ClientError> {
        self.send(Method::DELETE, path, None, Some(REQUEST_LIMIT))
            .await
    }

    /// `POST /v1/tools/{tool}` with the envelope around `arguments`, passed through as given.
    pub async fn call_tool(
        &self,
        tool: ToolName,
        call_id: CallId,
        caller: &str,
        arguments: Value,
    ) -> Result<Answer, ClientError> {
        let request = ToolRequest {
            call_id,
            caller: Some(caller.to_owned()),
            arguments,
        };
        // A `Value` with string keys always serializes.
        let body = serde_json::to_vec(&request).unwrap_or_default();
        let path = format!("/v1/tools/{}", tool.as_str());
        self.send(Method::POST, &path, Some(body), limit_for(tool))
            .await
    }

    /// One request on a new connection; past `limit`, if there is one, the connection is closed.
    async fn send(
        &self,
        method: Method,
        path: &str,
        json: Option<Vec<u8>>,
        limit: Option<Duration>,
    ) -> Result<Answer, ClientError> {
        let request = self.request(method, path, json)?;
        self.exchange_with_limit(request, path, limit).await
    }

    async fn exchange_with_limit(
        &self,
        request: Request<Full<Bytes>>,
        path: &str,
        limit: Option<Duration>,
    ) -> Result<Answer, ClientError> {
        let Some(limit) = limit else {
            return self.exchange(request).await;
        };
        tokio::time::timeout(limit, self.exchange(request))
            .await
            .unwrap_or_else(|_| {
                Err(ClientError::TimedOut {
                    endpoint: self.to_string(),
                    path: path.to_owned(),
                    limit,
                })
            })
    }

    fn request(
        &self,
        method: Method,
        path: &str,
        json: Option<Vec<u8>>,
    ) -> Result<Request<Full<Bytes>>, ClientError> {
        let mut request = Request::builder().method(method).uri(path);
        match self {
            Endpoint::Unix(_) => request = request.header(header::HOST, "localhost"),
            Endpoint::Tcp { address, token } => {
                request = request.header(header::HOST, address.as_str());
                if let Some(token) = token {
                    request = request.header(header::AUTHORIZATION, format!("Bearer {}", token.0));
                }
            }
        }
        if json.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        request
            .body(Full::new(Bytes::from(json.unwrap_or_default())))
            .map_err(|source| ClientError::Request {
                path: path.to_owned(),
                source,
            })
    }

    async fn exchange(&self, request: Request<Full<Bytes>>) -> Result<Answer, ClientError> {
        let (response, connection) = self.open(request).await?;
        let status = response.status();
        let body = response.into_body().collect().await;
        drop(connection);
        let body = body.map_err(|source| self.http(source))?.to_bytes();
        Ok(Answer { status, body })
    }

    /// Sends `request` on a new connection and returns the response head with the task that
    /// drives the connection; dropping that task closes it.
    async fn open(
        &self,
        request: Request<Full<Bytes>>,
    ) -> Result<(Response<Incoming>, AbortOnDrop), ClientError> {
        let connect = |source| ClientError::Connect {
            endpoint: self.to_string(),
            source,
        };
        let result = match self {
            Endpoint::Unix(socket) => {
                let stream = UnixStream::connect(socket).await.map_err(connect)?;
                open(TokioIo::new(stream), request).await
            }
            Endpoint::Tcp { address, .. } => {
                let stream = TcpStream::connect(address.as_str())
                    .await
                    .map_err(connect)?;
                // An event stream sends small messages; no Nagle delay on them.
                let _ = stream.set_nodelay(true);
                open(TokioIo::new(stream), request).await
            }
        };
        result.map_err(|source| self.http(source))
    }

    fn http(&self, source: hyper::Error) -> ClientError {
        ClientError::Http {
            endpoint: self.to_string(),
            source,
        }
    }

    /// `GET /v1/events`: the daemon's event stream (server-sent events). `Err` carries the
    /// daemon's answer when it did not open a stream (a refusal), read whole. The stream has no
    /// time limit; dropping it closes the connection.
    pub async fn events(&self) -> Result<Result<EventStream, Answer>, ClientError> {
        let path = "/v1/events";
        let request = self.request(Method::GET, path, None)?;
        let (response, connection) = tokio::time::timeout(REQUEST_LIMIT, self.open(request))
            .await
            .unwrap_or_else(|_| {
                Err(ClientError::TimedOut {
                    endpoint: self.to_string(),
                    path: path.to_owned(),
                    limit: REQUEST_LIMIT,
                })
            })?;
        let status = response.status();
        if status != StatusCode::OK {
            // A refusal's body explains it; one that does not come whole is left out.
            let body =
                match tokio::time::timeout(REQUEST_LIMIT, response.into_body().collect()).await {
                    Ok(Ok(body)) => body.to_bytes(),
                    _ => Bytes::new(),
                };
            return Ok(Err(Answer { status, body }));
        }
        Ok(Ok(EventStream {
            body: response.into_body(),
            buffer: Vec::new(),
            after_cr: false,
            endpoint: self.to_string(),
            _connection: connection,
        }))
    }
}

/// One item of an event stream: a comment (`: subscribed`, `: alive`) or an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamItem {
    Comment(String),
    Event { name: String, data: String },
}

/// The daemon's open event stream, read one item at a time.
pub struct EventStream {
    body: Incoming,
    /// What came and is not read yet, with every line ending turned into `\n`.
    buffer: Vec<u8>,
    /// The last byte that came was `\r`, so a `\n` that comes next ends no second line.
    after_cr: bool,
    endpoint: String,
    _connection: AbortOnDrop,
}

impl EventStream {
    /// The next comment or event; `None` when the daemon ended the stream.
    pub async fn next(&mut self) -> Result<Option<StreamItem>, ClientError> {
        loop {
            if let Some(item) = take_item(&mut self.buffer) {
                return Ok(Some(item));
            }
            match self.body.frame().await {
                None => return Ok(None),
                Some(Err(source)) => {
                    return Err(ClientError::Http {
                        endpoint: self.endpoint.clone(),
                        source,
                    });
                }
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data() {
                        self.push(&data);
                    }
                }
            }
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            match byte {
                b'\r' => self.buffer.push(b'\n'),
                b'\n' if self.after_cr => {}
                _ => self.buffer.push(byte),
            }
            self.after_cr = byte == b'\r';
        }
    }
}

/// Takes the first whole block (lines up to an empty line) off `buffer` and reads it, skipping
/// blocks that hold neither a comment nor data.
fn take_item(buffer: &mut Vec<u8>) -> Option<StreamItem> {
    loop {
        let end = buffer.windows(2).position(|pair| pair == b"\n\n")?;
        let block: Vec<u8> = buffer.drain(..end + 2).collect();
        let block = String::from_utf8_lossy(&block[..end]);
        let mut name = String::from("message");
        let mut data: Option<String> = None;
        let mut comment = None;
        for line in block.split('\n') {
            if let Some(text) = line.strip_prefix(':') {
                comment.get_or_insert_with(|| text.trim_start().to_owned());
                continue;
            }
            let (field, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "event" => value.clone_into(&mut name),
                "data" => match &mut data {
                    Some(data) => {
                        data.push('\n');
                        data.push_str(value);
                    }
                    None => data = Some(value.to_owned()),
                },
                _ => {}
            }
        }
        if let Some(data) = data {
            return Some(StreamItem::Event { name, data });
        }
        if let Some(comment) = comment {
            return Some(StreamItem::Comment(comment));
        }
    }
}

/// Aborts the connection task when the call is dropped, so the socket closes with it.
pub struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn open<T>(
    io: T,
    request: Request<Full<Bytes>>,
) -> Result<(Response<Incoming>, AbortOnDrop), hyper::Error>
where
    T: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    let (mut sender, connection) = hyper::client::conn::http1::handshake(io).await?;
    let connection = AbortOnDrop(tokio::spawn(async move {
        // The call's own result carries any error of the connection.
        let _ = connection.await;
    }));
    let response = sender.send_request(request).await?;
    Ok((response, connection))
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncReadExt;

    use super::*;

    #[test]
    fn tcp_addresses_are_host_and_port() {
        for (given, address) in [
            ("127.0.0.1:17312", "127.0.0.1:17312"),
            ("http://127.0.0.1:7310", "127.0.0.1:7310"),
            ("http://localhost:7310/", "localhost:7310"),
            ("[::1]:7310", "[::1]:7310"),
        ] {
            match Endpoint::tcp(given, None).unwrap() {
                Endpoint::Tcp { address: got, .. } => assert_eq!(got, address, "{given}"),
                Endpoint::Unix(_) => panic!("{given}"),
            }
        }
        for bad in [
            "",
            "127.0.0.1",
            "https://127.0.0.1:7310",
            "127.0.0.1:x",
            ":7310",
            "http://h:1/v1",
        ] {
            assert!(Endpoint::tcp(bad, None).is_err(), "{bad}");
        }
    }

    #[test]
    fn calls_may_take_longer_than_the_daemons_own_limits() {
        // Up to 120 s for the turn and 120 s for a batch.
        for tool in ToolName::ALL {
            if tool == ToolName::RequestHelp {
                assert_eq!(limit_for(tool), None, "the daemon's help timeout ends it");
            } else {
                assert!(
                    limit_for(tool) > Some(Duration::from_secs(240)),
                    "{}",
                    tool.as_str()
                );
            }
        }
    }

    #[test]
    fn event_streams_are_read_block_by_block() {
        let mut stream = Vec::new();
        let mut push = |bytes: &[u8], after_cr: &mut bool| {
            for &byte in bytes {
                match byte {
                    b'\r' => stream.push(b'\n'),
                    b'\n' if *after_cr => {}
                    _ => stream.push(byte),
                }
                *after_cr = byte == b'\r';
            }
        };
        let mut after_cr = false;
        push(
            b": subscribed\n\nevent: control_changed\r\ndata: {\"a\":",
            &mut after_cr,
        );
        push(b"1}\r", &mut after_cr);
        push(
            b"\n\r\nretry: 5\n\nid: 3\ndata: one\ndata: two\n\n: alive\n",
            &mut after_cr,
        );
        assert_eq!(
            take_item(&mut stream),
            Some(StreamItem::Comment("subscribed".to_owned()))
        );
        assert_eq!(
            take_item(&mut stream),
            Some(StreamItem::Event {
                name: "control_changed".to_owned(),
                data: "{\"a\":1}".to_owned()
            })
        );
        // A block with neither data nor a comment is skipped; data lines join with `\n`.
        assert_eq!(
            take_item(&mut stream),
            Some(StreamItem::Event {
                name: "message".to_owned(),
                data: "one\ntwo".to_owned()
            })
        );
        assert_eq!(
            take_item(&mut stream),
            None,
            "the last block is not whole yet"
        );
        assert_eq!(stream, b": alive\n");
    }

    #[tokio::test]
    async fn a_daemon_that_never_answers_runs_into_the_limit() {
        let dir = std::env::temp_dir().join(format!("nb-cli-limit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("agent.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let (closed, was_closed) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            // Reads the request, never answers, and reports when the client hangs up.
            let mut buffer = [0; 1024];
            while stream.read(&mut buffer).await.is_ok_and(|read| read > 0) {}
            let _ = closed.send(());
        });
        let endpoint = Endpoint::Unix(socket);
        let error = endpoint
            .send(
                Method::GET,
                "/readyz",
                None,
                Some(Duration::from_millis(200)),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, ClientError::TimedOut { .. }), "{error}");
        assert!(
            error
                .to_string()
                .ends_with("did not answer /readyz within 200ms"),
            "{error}"
        );
        tokio::time::timeout(Duration::from_secs(5), was_closed)
            .await
            .expect("the connection is closed at the limit")
            .unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn tokens_stay_hidden() {
        let token = Token::new("  s3cr3t-token-value \n");
        assert_eq!(format!("{token:?}"), "Token(..)");
        let endpoint = Endpoint::tcp("127.0.0.1:1", Some(token)).unwrap();
        assert!(!format!("{endpoint:?} {endpoint}").contains("s3cr3t"));
    }
}
