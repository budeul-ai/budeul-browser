//! The dynamic endpoints of `qa/fixtures/site/README.md`, "Dynamic endpoints". Bodies are exact.

use std::fmt::Write;
use std::time::Duration;

use hyper::header::{self, HeaderValue};
use hyper::{Method, StatusCode};
use serde::Serialize;

use crate::form::{self, escape, first};
use crate::site::{Answer, HTML, JSON, Reply, Request, TEXT};

/// The longest delay `/slow` and `/api/delayed` accept, in milliseconds.
const MAX_DELAY_MS: u64 = 60_000;
const SLOW_DEFAULT_MS: u64 = 1_500;
const DELAYED_DEFAULT_MS: u64 = 700;
const MAX_COOKIE_AGE_S: u64 = 315_360_000;

/// 82 bytes, SHA-256 `76aaa85b…ceb99`.
const ORDERS_CSV: &str =
    "order_id,item,amount\nNB-0001,무선 이어폰,129000\nNB-0002,USB-C 케이블,9900\n";

/// The answer of a dynamic endpoint, or `None` when the path is not one.
pub fn route(request: &Request) -> Option<Answer> {
    let with_post = matches!(request.path.as_str(), "/echo" | "/redirect");
    let handler: fn(&Request) -> Answer = match request.path.as_str() {
        "/echo" => echo,
        "/slow" => slow,
        "/api/delayed" => delayed,
        "/redirect" => redirect,
        "/away" => away,
        "/hangup" => |_| Answer::hangup(),
        "/download/orders.csv" => |_| orders(),
        "/cookie/set" => cookie_set,
        "/cookie/delete" => cookie_delete,
        "/cookie/list" => cookie_list,
        "/challenge" => challenge,
        _ => return None,
    };
    let allowed = request.method == Method::GET
        || request.method == Method::HEAD
        || (with_post && request.method == Method::POST);
    Some(if allowed {
        handler(request)
    } else {
        Answer::now(Reply::method_not_allowed())
    })
}

/// A page as a shop behind Cloudflare answers while its check runs: the refusal status with
/// `cf-mitigated: challenge`, and a body that says nothing of a check: the check is known by
/// how the server answered.
fn challenge(request: &Request) -> Answer {
    let status = match first(&query(request), "status") {
        None | Some("403") => Some(StatusCode::FORBIDDEN),
        Some("429") => Some(StatusCode::TOO_MANY_REQUESTS),
        Some("503") => Some(StatusCode::SERVICE_UNAVAILABLE),
        Some(_) => None,
    };
    let Some(status) = status else {
        return Answer::now(Reply::bad_request());
    };
    let inner = "<form action=\"/echo\" method=\"get\">\n\
                 <label>검색어 <input name=\"q\" value=\"\"></label>\n\
                 <button type=\"submit\">검색하기</button>\n</form>\n\
                 <p>오늘의 특가 상품을 만나 보세요.</p>\n";
    let mut reply = Reply::new(status, HTML, page("쇼핑", inner));
    reply.header(
        header::HeaderName::from_static("cf-mitigated"),
        HeaderValue::from_static("challenge"),
    );
    Answer::now(reply)
}

fn query(request: &Request) -> Vec<(String, String)> {
    form::pairs(request.query.as_deref().unwrap_or("").as_bytes())
}

/// The shared page around the dynamic HTML bodies; every line of `inner` ends in `\n`.
fn page(title: &str, inner: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"ko\">\n<head><meta charset=\"utf-8\"><title>{title}</title>\
         <link rel=\"icon\" href=\"data:,\"><link rel=\"stylesheet\" href=\"/style.css\"></head>\n\
         <body>\n<main class=\"page\">\n<h1>{title}</h1>\n{inner}</main>\n</body>\n</html>\n"
    )
}

fn echo(request: &Request) -> Answer {
    let (method, fields) = if request.method == Method::POST {
        let media_type = request
            .content_type
            .as_deref()
            .and_then(|value| value.split(';').next())
            .map(str::trim);
        if !media_type
            .is_some_and(|media| media.eq_ignore_ascii_case("application/x-www-form-urlencoded"))
        {
            return Answer::now(Reply::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                TEXT,
                "unsupported content type",
            ));
        }
        ("POST", form::pairs(&request.body))
    } else {
        ("GET", query(request))
    };
    let mut inner = format!(
        "<p id=\"method\">방식: {method}</p>\n<p id=\"count\">항목 수: {}</p>\n\
         <table id=\"fields\" class=\"data\">\n<thead><tr><th>이름</th><th>값</th></tr></thead>\n<tbody>\n",
        fields.len()
    );
    for (name, value) in &fields {
        let _ = writeln!(
            inner,
            "<tr><td>{}</td><td>{}</td></tr>",
            escape(name),
            escape(value)
        );
    }
    inner.push_str("</tbody>\n</table>\n<p><a href=\"/index.html\">처음으로</a></p>\n");
    Answer::now(Reply::ok(HTML, page("전송 결과", &inner)))
}

/// `ms` as a delay: the default when absent, `None` when malformed or out of range.
fn delay_ms(pairs: &[(String, String)], default: u64) -> Option<u64> {
    match first(pairs, "ms") {
        None => Some(default),
        Some(ms) => integer(ms).filter(|&ms| ms <= MAX_DELAY_MS),
    }
}

/// A plain decimal integer: digits only, no sign, no spaces.
fn integer(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn slow(request: &Request) -> Answer {
    let Some(ms) = delay_ms(&query(request), SLOW_DEFAULT_MS) else {
        return Answer::now(Reply::bad_request());
    };
    let inner = format!(
        "<p id=\"delay\">지연: {ms} ms</p>\n\
         <p><a href=\"/nav/nav-timing.html\">이동 시점 페이지로 돌아가기</a></p>\n"
    );
    Answer::after(
        Duration::from_millis(ms),
        Reply::ok(HTML, page("느린 응답 도착", &inner)),
    )
}

#[derive(Serialize)]
struct Delayed<'a> {
    query: &'a str,
    delay_ms: u64,
    items: Vec<String>,
}

fn delayed(request: &Request) -> Answer {
    let pairs = query(request);
    let Some(ms) = delay_ms(&pairs, DELAYED_DEFAULT_MS) else {
        return Answer::now(Reply::bad_request());
    };
    let q = first(&pairs, "q").unwrap_or("");
    let items = (1..=3)
        .map(|n| {
            if q.is_empty() {
                format!("결과 {n}")
            } else {
                format!("{q} 결과 {n}")
            }
        })
        .collect();
    json(
        Duration::from_millis(ms),
        &Delayed {
            query: q,
            delay_ms: ms,
            items,
        },
    )
}

fn json(delay: Duration, value: &impl Serialize) -> Answer {
    match serde_json::to_vec(value) {
        Ok(body) => Answer::after(delay, Reply::ok(JSON, body)),
        Err(_) => Answer::now(Reply::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            TEXT,
            "internal error",
        )),
    }
}

fn redirect(request: &Request) -> Answer {
    let pairs = query(request);
    let status = match first(&pairs, "status") {
        None | Some("303") => StatusCode::SEE_OTHER,
        Some("302") => StatusCode::FOUND,
        Some(_) => return Answer::now(Reply::bad_request()),
    };
    let location = first(&pairs, "to")
        .filter(|to| to.starts_with('/') && !to.starts_with("//"))
        .and_then(|to| HeaderValue::from_bytes(to.as_bytes()).ok());
    let Some(location) = location else {
        return Answer::now(Reply::bad_request());
    };
    let mut reply = Reply::empty(status);
    reply.header(header::LOCATION, location);
    Answer::now(reply)
}

/// A redirect to a whole `http` or `https` address, for the URL rule's cases: the browser is sent
/// somewhere `goto` would refuse by an answer, not by a step. Only GET and HEAD.
fn away(request: &Request) -> Answer {
    let pairs = query(request);
    let status = match first(&pairs, "status") {
        None | Some("302") => StatusCode::FOUND,
        Some("303") => StatusCode::SEE_OTHER,
        Some("307") => StatusCode::TEMPORARY_REDIRECT,
        Some(_) => return Answer::now(Reply::bad_request()),
    };
    let location = first(&pairs, "to")
        .filter(|to| to.starts_with("http://") || to.starts_with("https://"))
        .and_then(|to| HeaderValue::from_bytes(to.as_bytes()).ok());
    let Some(location) = location else {
        return Answer::now(Reply::bad_request());
    };
    let mut reply = Reply::empty(status);
    reply.header(header::LOCATION, location);
    Answer::now(reply)
}

fn orders() -> Answer {
    let mut reply = Reply::ok("text/csv; charset=utf-8", ORDERS_CSV);
    reply.header(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"orders.csv\""),
    );
    Answer::now(reply)
}

/// `^[A-Za-z0-9_-]{1,64}$`
fn cookie_token(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[derive(Serialize)]
struct CookieSet<'a> {
    name: &'a str,
    value: &'a str,
    max_age: Option<u64>,
}

fn cookie_set(request: &Request) -> Answer {
    let pairs = query(request);
    let name = first(&pairs, "name").filter(|name| cookie_token(name));
    let value = first(&pairs, "value").filter(|value| cookie_token(value));
    let max_age = match first(&pairs, "max_age") {
        None => Ok(None),
        Some(age) => integer(age)
            .filter(|&age| age <= MAX_COOKIE_AGE_S)
            .map(Some)
            .ok_or(()),
    };
    let (Some(name), Some(value), Ok(max_age)) = (name, value, max_age) else {
        return Answer::now(Reply::bad_request());
    };
    let cookie = match max_age {
        Some(age) => format!("{name}={value}; Path=/; Max-Age={age}; SameSite=Lax"),
        None => format!("{name}={value}; Path=/; SameSite=Lax"),
    };
    with_cookie(
        json(
            Duration::ZERO,
            &CookieSet {
                name,
                value,
                max_age,
            },
        ),
        &cookie,
    )
}

#[derive(Serialize)]
struct CookieDeleted<'a> {
    deleted: &'a str,
}

fn cookie_delete(request: &Request) -> Answer {
    let pairs = query(request);
    let Some(name) = first(&pairs, "name").filter(|name| cookie_token(name)) else {
        return Answer::now(Reply::bad_request());
    };
    with_cookie(
        json(Duration::ZERO, &CookieDeleted { deleted: name }),
        &format!("{name}=; Path=/; Max-Age=0; SameSite=Lax"),
    )
}

/// Adds `Set-Cookie` to the reply; `cookie` holds only token characters, so it is a valid
/// header value.
fn with_cookie(mut answer: Answer, cookie: &str) -> Answer {
    if let (Some(reply), Ok(value)) = (answer.reply.as_mut(), HeaderValue::from_str(cookie)) {
        reply.header(header::SET_COOKIE, value);
    }
    answer
}

fn cookie_list(request: &Request) -> Answer {
    let mut cookies: Vec<(&str, &str)> = request
        .cookie
        .as_deref()
        .unwrap_or("")
        .split(';')
        .map(str::trim)
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .collect();
    cookies.sort_unstable();
    let mut inner = format!(
        "<p id=\"count\">쿠키 수: {}</p>\n<ul id=\"cookies\">\n",
        cookies.len()
    );
    for (name, value) in cookies {
        let _ = writeln!(inner, "<li>{}={}</li>", escape(name), escape(value));
    }
    inner.push_str("</ul>\n<p><a href=\"/browser/cookies.html\">쿠키 페이지로 돌아가기</a></p>\n");
    Answer::now(Reply::ok(HTML, page("쿠키 목록", &inner)))
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use super::*;
    use crate::site::tests::{body, get, header, request, site};

    fn route_of(method: Method, target: &str) -> Answer {
        site().route(&request(method, target))
    }

    #[test]
    fn echo_shows_posted_fields_exactly() {
        let mut post = request(Method::POST, "/echo?ignored=1");
        post.content_type = Some("application/x-www-form-urlencoded; charset=UTF-8".to_owned());
        post.body = Bytes::from_static(b"name=%ED%99%8D%EA%B8%B8%EB%8F%99&interest=it");
        let reply = site().route(&post).reply.expect("a reply");
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(header(&reply, &header::CONTENT_TYPE), Some(HTML));
        assert_eq!(header(&reply, &header::CACHE_CONTROL), Some("no-store"));
        assert_eq!(
            body(&reply),
            "<!DOCTYPE html>\n\
             <html lang=\"ko\">\n\
             <head><meta charset=\"utf-8\"><title>전송 결과</title><link rel=\"icon\" href=\"data:,\"><link rel=\"stylesheet\" href=\"/style.css\"></head>\n\
             <body>\n\
             <main class=\"page\">\n\
             <h1>전송 결과</h1>\n\
             <p id=\"method\">방식: POST</p>\n\
             <p id=\"count\">항목 수: 2</p>\n\
             <table id=\"fields\" class=\"data\">\n\
             <thead><tr><th>이름</th><th>값</th></tr></thead>\n\
             <tbody>\n\
             <tr><td>name</td><td>홍길동</td></tr>\n\
             <tr><td>interest</td><td>it</td></tr>\n\
             </tbody>\n\
             </table>\n\
             <p><a href=\"/index.html\">처음으로</a></p>\n\
             </main>\n\
             </body>\n\
             </html>\n"
        );
    }

    #[test]
    fn echo_reads_the_query_on_get_and_escapes() {
        let reply = get("/echo?a=%3Cb%3E&a=&empty&q=x+y");
        let text = body(&reply);
        assert!(text.contains("<p id=\"method\">방식: GET</p>\n<p id=\"count\">항목 수: 4</p>"));
        assert!(text.contains(
            "<tbody>\n<tr><td>a</td><td>&lt;b&gt;</td></tr>\n<tr><td>a</td><td></td></tr>\n\
             <tr><td>empty</td><td></td></tr>\n<tr><td>q</td><td>x y</td></tr>\n</tbody>"
        ));
        let none = get("/echo");
        assert!(body(&none).contains("항목 수: 0</p>\n<table id=\"fields\" class=\"data\">\n<thead><tr><th>이름</th><th>값</th></tr></thead>\n<tbody>\n</tbody>"));
    }

    #[test]
    fn echo_refuses_other_post_bodies() {
        for content_type in [
            None,
            Some("multipart/form-data; boundary=x"),
            Some("text/plain"),
        ] {
            let mut post = request(Method::POST, "/echo");
            post.content_type = content_type.map(str::to_owned);
            let reply = site().route(&post).reply.expect("a reply");
            assert_eq!(reply.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
            assert_eq!(body(&reply), "unsupported content type");
            assert_eq!(header(&reply, &header::CONTENT_TYPE), Some(TEXT));
        }
    }

    #[test]
    fn slow_waits_then_names_the_delay() {
        let answer = route_of(Method::GET, "/slow");
        assert_eq!(answer.delay, Duration::from_millis(1500));
        let reply = answer.reply.expect("a reply");
        assert_eq!(
            body(&reply),
            "<!DOCTYPE html>\n\
             <html lang=\"ko\">\n\
             <head><meta charset=\"utf-8\"><title>느린 응답 도착</title><link rel=\"icon\" href=\"data:,\"><link rel=\"stylesheet\" href=\"/style.css\"></head>\n\
             <body>\n\
             <main class=\"page\">\n\
             <h1>느린 응답 도착</h1>\n\
             <p id=\"delay\">지연: 1500 ms</p>\n\
             <p><a href=\"/nav/nav-timing.html\">이동 시점 페이지로 돌아가기</a></p>\n\
             </main>\n\
             </body>\n\
             </html>\n"
        );
        let answer = super::route(&request(Method::GET, "/slow?ms=0")).expect("an answer");
        assert_eq!(answer.delay, Duration::ZERO);
        assert!(body(answer.reply.as_ref().expect("a reply")).contains("지연: 0 ms"));
        assert_eq!(
            super::route(&request(Method::GET, "/slow?ms=60000"))
                .expect("an answer")
                .delay,
            Duration::from_secs(60)
        );
        for bad in ["ms=60001", "ms=-1", "ms=", "ms=1.5", "ms=+3", "ms=abc"] {
            let answer = route_of(Method::GET, &format!("/slow?{bad}"));
            assert_eq!(answer.delay, Duration::ZERO, "{bad}");
            let reply = answer.reply.expect("a reply");
            assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{bad}");
            assert_eq!(body(&reply), "bad request");
        }
    }

    #[test]
    fn delayed_api_answers_compact_json_in_order() {
        let answer = route_of(
            Method::GET,
            "/api/delayed?ms=700&q=%EB%85%B8%ED%8A%B8%EB%B6%81",
        );
        assert_eq!(answer.delay, Duration::from_millis(700));
        let reply = answer.reply.expect("a reply");
        assert_eq!(header(&reply, &header::CONTENT_TYPE), Some(JSON));
        assert_eq!(
            body(&reply),
            r#"{"query":"노트북","delay_ms":700,"items":["노트북 결과 1","노트북 결과 2","노트북 결과 3"]}"#
        );
        let answer = super::route(&request(Method::GET, "/api/delayed")).expect("an answer");
        assert_eq!(answer.delay, Duration::from_millis(700));
        assert_eq!(
            body(answer.reply.as_ref().expect("a reply")),
            r#"{"query":"","delay_ms":700,"items":["결과 1","결과 2","결과 3"]}"#
        );
        let reply = get("/api/delayed?ms=x");
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    }

    #[test]
    fn redirect_sends_location_and_nothing_else() {
        let mut post = request(Method::POST, "/redirect?to=%2Fnav%2Fredirect-done.html");
        post.content_type = Some("application/x-www-form-urlencoded".to_owned());
        post.body = Bytes::from_static(b"memo=x");
        let reply = site().route(&post).reply.expect("a reply");
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(
            header(&reply, &header::LOCATION),
            Some("/nav/redirect-done.html")
        );
        assert!(reply.body.is_empty());
        assert!(header(&reply, &header::CONTENT_TYPE).is_none());
        assert_eq!(header(&reply, &header::CACHE_CONTROL), Some("no-store"));
        let found = get("/redirect?to=/nav/spa.html%3Fview%3Dcart&status=302");
        assert_eq!(found.status, StatusCode::FOUND);
        assert_eq!(
            header(&found, &header::LOCATION),
            Some("/nav/spa.html?view=cart")
        );
        for bad in [
            "/redirect",
            "/redirect?to=",
            "/redirect?to=nav/spa.html",
            "/redirect?to=//evil.example/",
            "/redirect?to=https://evil.example/",
            "/redirect?to=/x&status=301",
            "/redirect?to=/x%0D%0ASet-Cookie:a=b",
        ] {
            assert_eq!(get(bad).status, StatusCode::BAD_REQUEST, "{bad}");
        }
    }

    #[test]
    fn away_sends_a_whole_address_and_nothing_else() {
        let reply = get("/away?to=http%3A%2F%2F10.88.0.5%3A7310%2Freadyz");
        assert_eq!(reply.status, StatusCode::FOUND);
        assert_eq!(
            header(&reply, &header::LOCATION),
            Some("http://10.88.0.5:7310/readyz")
        );
        assert!(reply.body.is_empty());
        assert_eq!(header(&reply, &header::CACHE_CONTROL), Some("no-store"));
        let other = get("/away?to=https://example.test/x&status=307");
        assert_eq!(other.status, StatusCode::TEMPORARY_REDIRECT);
        for bad in [
            "/away",
            "/away?to=/index.html",
            "/away?to=file:///etc/passwd",
            "/away?to=javascript:alert(1)",
            "/away?to=http://x/&status=301",
            "/away?to=http://x/%0D%0ASet-Cookie:a=b",
        ] {
            assert_eq!(get(bad).status, StatusCode::BAD_REQUEST, "{bad}");
        }
        let post = route_of(Method::POST, "/away?to=http://x/")
            .reply
            .expect("a reply");
        assert_eq!(post.status, StatusCode::METHOD_NOT_ALLOWED);
    }

    #[test]
    fn hangup_answers_nothing() {
        let answer = route_of(Method::GET, "/hangup");
        assert!(answer.reply.is_none());
    }

    #[test]
    fn orders_csv_is_the_exact_attachment() {
        let reply = get("/download/orders.csv");
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.body.len(), 82);
        assert_eq!(
            body(&reply),
            "order_id,item,amount\nNB-0001,무선 이어폰,129000\nNB-0002,USB-C 케이블,9900\n"
        );
        assert_eq!(
            header(&reply, &header::CONTENT_TYPE),
            Some("text/csv; charset=utf-8")
        );
        assert_eq!(
            header(&reply, &header::CONTENT_DISPOSITION),
            Some("attachment; filename=\"orders.csv\"")
        );
    }

    #[test]
    fn cookies_are_set_and_deleted() {
        let reply = get("/cookie/set?name=nb_persist&value=keep&max_age=31536000");
        assert_eq!(header(&reply, &header::CONTENT_TYPE), Some(JSON));
        assert_eq!(
            header(&reply, &header::SET_COOKIE),
            Some("nb_persist=keep; Path=/; Max-Age=31536000; SameSite=Lax")
        );
        assert_eq!(
            body(&reply),
            r#"{"name":"nb_persist","value":"keep","max_age":31536000}"#
        );
        let reply = get("/cookie/set?name=nb_session&value=temp");
        assert_eq!(
            header(&reply, &header::SET_COOKIE),
            Some("nb_session=temp; Path=/; SameSite=Lax")
        );
        assert_eq!(
            body(&reply),
            r#"{"name":"nb_session","value":"temp","max_age":null}"#
        );
        let reply = get("/cookie/delete?name=nb_persist");
        assert_eq!(
            header(&reply, &header::SET_COOKIE),
            Some("nb_persist=; Path=/; Max-Age=0; SameSite=Lax")
        );
        assert_eq!(body(&reply), r#"{"deleted":"nb_persist"}"#);
        for bad in [
            "/cookie/set?name=a",
            "/cookie/set?value=b",
            "/cookie/set?name=a%3Bb&value=c",
            "/cookie/set?name=a&value=b&max_age=315360001",
            "/cookie/set?name=a&value=b&max_age=-1",
            "/cookie/delete",
            "/cookie/delete?name=",
        ] {
            let reply = get(bad);
            assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{bad}");
            assert!(header(&reply, &header::SET_COOKIE).is_none(), "{bad}");
        }
        let long = "x".repeat(65);
        assert_eq!(
            get(&format!("/cookie/set?name={long}&value=v")).status,
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn cookie_list_sorts_what_the_request_carried() {
        let mut list = request(Method::GET, "/cookie/list");
        list.cookie = Some("nb_session=temp; ; nb_persist=keep;a=<b>".to_owned());
        let reply = site().route(&list).reply.expect("a reply");
        assert_eq!(
            body(&reply),
            "<!DOCTYPE html>\n\
             <html lang=\"ko\">\n\
             <head><meta charset=\"utf-8\"><title>쿠키 목록</title><link rel=\"icon\" href=\"data:,\"><link rel=\"stylesheet\" href=\"/style.css\"></head>\n\
             <body>\n\
             <main class=\"page\">\n\
             <h1>쿠키 목록</h1>\n\
             <p id=\"count\">쿠키 수: 3</p>\n\
             <ul id=\"cookies\">\n\
             <li>a=&lt;b&gt;</li>\n\
             <li>nb_persist=keep</li>\n\
             <li>nb_session=temp</li>\n\
             </ul>\n\
             <p><a href=\"/browser/cookies.html\">쿠키 페이지로 돌아가기</a></p>\n\
             </main>\n\
             </body>\n\
             </html>\n"
        );
        let empty = get("/cookie/list");
        assert!(
            body(&empty).contains("<p id=\"count\">쿠키 수: 0</p>\n<ul id=\"cookies\">\n</ul>\n")
        );
    }

    #[test]
    fn endpoints_take_their_methods_and_win_over_files() {
        for target in ["/slow", "/hangup", "/cookie/list", "/download/orders.csv"] {
            let reply = route_of(Method::POST, target).reply.expect("a reply");
            assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED, "{target}");
        }
        let reply = route_of(Method::PUT, "/echo").reply.expect("a reply");
        assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED);
        let head = route_of(Method::HEAD, "/cookie/list")
            .reply
            .expect("a reply");
        assert_eq!(head.status, StatusCode::OK);
    }

    #[test]
    fn a_challenge_answers_its_status_with_the_cloudflare_marker() {
        for (target, status) in [
            ("/challenge", StatusCode::FORBIDDEN),
            ("/challenge?status=429", StatusCode::TOO_MANY_REQUESTS),
            ("/challenge?status=503", StatusCode::SERVICE_UNAVAILABLE),
        ] {
            let reply = site().route(&request(Method::GET, target)).reply.unwrap();
            assert_eq!(reply.status, status, "{target}");
            assert!(
                reply
                    .headers
                    .iter()
                    .any(|(name, value)| name == "cf-mitigated" && value == "challenge"),
                "{target}"
            );
            let body = String::from_utf8_lossy(&reply.body);
            assert!(body.contains("<title>쇼핑</title>"), "{body}");
        }
        let reply = site()
            .route(&request(Method::GET, "/challenge?status=200"))
            .reply
            .unwrap();
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    }
}
