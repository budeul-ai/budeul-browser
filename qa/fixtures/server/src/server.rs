//! HTTP/1.1 on a listener: reads each request, asks the [`Site`], waits, and answers or hangs up.

use std::convert::Infallible;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;

use crate::site::{Request, Site};

/// Returned to hyper to make it close the connection without writing a response.
#[derive(Debug)]
struct Hangup;

impl fmt::Display for Hangup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("hung up on purpose")
    }
}

impl std::error::Error for Hangup {}

/// Accepts connections until the process ends.
pub async fn serve(listener: TcpListener, site: Arc<Site>) -> Infallible {
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                eprintln!("budeul-browser-fixture: accept failed: {error}");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let site = Arc::clone(&site);
        tokio::spawn(async move {
            let service = service_fn(move |request| answer(Arc::clone(&site), request));
            // A connection that ends early, or one this server hangs up on, is not an error here.
            let _ = http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

async fn answer(
    site: Arc<Site>,
    request: hyper::Request<Incoming>,
) -> Result<hyper::Response<Full<Bytes>>, Hangup> {
    let (parts, body) = request.into_parts();
    let body = body.collect().await.map_err(|_| Hangup)?.to_bytes();
    let text = |name: header::HeaderName| {
        let values: Vec<_> = parts
            .headers
            .get_all(name)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect();
        (!values.is_empty()).then(|| values.join("; "))
    };
    let request = Request {
        method: parts.method.clone(),
        path: parts.uri.path().to_owned(),
        query: parts.uri.query().map(str::to_owned),
        content_type: text(header::CONTENT_TYPE),
        cookie: text(header::COOKIE),
        body,
    };
    let answer = site.route(&request);
    tokio::time::sleep(answer.delay).await;
    let shown = match &answer.reply {
        Some(reply) => reply.status.as_u16().to_string(),
        None => "hangup".to_owned(),
    };
    eprintln!("{} {} -> {shown}", parts.method, parts.uri);
    let reply = answer.reply.ok_or(Hangup)?;
    let mut response = hyper::Response::new(Full::new(reply.body));
    *response.status_mut() = reply.status;
    for (name, value) in reply.headers {
        response.headers_mut().append(name, value);
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    use super::*;
    use crate::site::tests::site;

    /// Sends one raw request on a new connection and reads until the server closes it.
    async fn exchange(raw: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(serve(listener, Arc::new(site())));
        let mut stream = TcpStream::connect(address).await.unwrap();
        stream.write_all(raw.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await.unwrap();
        String::from_utf8(answer).unwrap()
    }

    #[tokio::test]
    async fn hangup_closes_without_a_byte() {
        let answer = exchange("GET /hangup HTTP/1.1\r\nHost: localhost\r\n\r\n").await;
        assert_eq!(answer, "");
    }

    #[tokio::test]
    async fn head_has_the_headers_and_no_body() {
        let answer =
            exchange("HEAD /index.html HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .await;
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
        let lower = head.to_ascii_lowercase();
        assert!(lower.contains("\r\ncache-control: no-store"), "{head}");
        assert!(lower.contains("\r\ncontent-length: "), "{head}");
        assert_eq!(body, "");
    }

    #[tokio::test]
    async fn a_posted_form_is_echoed_and_the_status_line_waits_for_the_delay() {
        let form = "name=%ED%99%8D&x=1";
        let answer = exchange(&format!(
            "POST /echo HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\
             Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
            form.len()
        ))
        .await;
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
        assert!(
            answer.contains("<tr><td>name</td><td>홍</td></tr>"),
            "{answer}"
        );

        let started = Instant::now();
        let answer =
            exchange("GET /slow?ms=300 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .await;
        assert!(started.elapsed() >= Duration::from_millis(300));
        assert!(answer.contains("지연: 300 ms"), "{answer}");
    }
}
