//! Synthetic agent workflows. Mutation records live outside the HTTP file tree, so
//! the test controller can verify effects from disk independently of browser output.
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hyper::{Method, StatusCode, header};
use serde::{Deserialize, Serialize};

use crate::form::{escape, first, pairs};
use crate::site::{Answer, HTML, Reply, Request};

const DEFAULT_AUDIT: &str = "/tmp/budeul-browser-workflow-effects.jsonl";

#[derive(Debug, Serialize, Deserialize)]
struct Effect {
    event: String,
    receipt: String,
    fields: Vec<(String, String)>,
}

pub fn audit_path() -> PathBuf {
    std::env::var_os("BUDEUL_FIXTURE_WORKFLOW_AUDIT")
        .map_or_else(|| PathBuf::from(DEFAULT_AUDIT), PathBuf::from)
}

fn content(title: &str, body: &str) -> Reply {
    Reply::ok(
        HTML,
        format!(
            "<!doctype html><html lang=\"ko\"><meta charset=\"utf-8\"><title>{title}</title><main><h1>{title}</h1>{body}</main></html>"
        ),
    )
}

fn entries(path: &Path) -> io::Result<Vec<Effect>> {
    match fs::read_to_string(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Ok(text) => text
            .lines()
            .map(|s| serde_json::from_str(s).map_err(io::Error::other))
            .collect(),
        Err(err) => Err(err),
    }
}

fn append(path: &Path, event: &str, fields: Vec<(String, String)>) -> io::Result<Effect> {
    // Site::route is synchronous on the fixture's single runtime thread. Read-back and
    // numbering complete before the next HTTP request can update the journal.
    let seq = entries(path)?.len() + 1;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_micros();
    let entry = Effect {
        event: event.to_owned(),
        receipt: format!("R-{now:X}-{seq}"),
        fields,
    };
    let mut bytes = serde_json::to_vec(&entry)?;
    bytes.push(b'\n');
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(&bytes)?;
    file.sync_data()?;
    Ok(entry)
}

fn page_for(entry: &Effect) -> Reply {
    let (title, fields) = match entry.event.as_str() {
        "selection" => {
            let name = match first(&entry.fields, "candidate") {
                Some("west-basic") => "바람 공방 · 서관 · 기초",
                Some("west-advanced") => "바람 공방 · 서관 · 심화",
                _ => "바람 공방 · 동관 · 기초",
            };
            ("강좌 선택 완료", format!("<p>{name}</p>"))
        }
        "time" => (
            "시간 선택 완료",
            format!(
                "<p>방문 시간 {}</p>",
                escape(first(&entry.fields, "time").unwrap_or(""))
            ),
        ),
        "inquiry" => (
            "문의 접수 완료",
            format!(
                "<p>주제: {}</p><p>문의 내용: {}</p>",
                escape(first(&entry.fields, "topic").unwrap_or("")),
                escape(first(&entry.fields, "message").unwrap_or(""))
            ),
        ),
        "list" => (
            "목록 저장 완료",
            format!(
                "<p>자료: {}</p><p>판본: {}</p><p>서가: {}</p><p>수량: {}부</p>",
                escape(first(&entry.fields, "item").unwrap_or("")),
                escape(first(&entry.fields, "edition").unwrap_or("")),
                escape(first(&entry.fields, "desk").unwrap_or("")),
                escape(first(&entry.fields, "copies").unwrap_or(""))
            ),
        ),
        "order" => ("주문 확정", "<p>어울림 전시 도록 · 8,000원</p>".to_owned()),
        _ => return Reply::not_found(),
    };
    content(
        title,
        &format!("{fields}<p>접수 번호: {}</p>", escape(&entry.receipt)),
    )
}

fn read_page(path: &Path, req: &Request, event: &str) -> io::Result<Reply> {
    if req.method != Method::GET {
        return Ok(Reply::method_not_allowed());
    }
    if event == "lab_navigation" {
        let visit = append(path, event, vec![])?;
        return Ok(content(
            "연결 실험",
            &format!("<p>측정 번호 {}</p>", visit.receipt),
        ));
    }
    let records = entries(path)?;
    if event == "member" {
        let session = req
            .cookie
            .as_deref()
            .unwrap_or("")
            .split(';')
            .map(str::trim)
            .find_map(|v| v.strip_prefix("wf_session="));
        let Some(owner) = records
            .iter()
            .find(|e| e.event == "owner_session" && Some(e.receipt.as_str()) == session)
        else {
            return Ok(Reply::new(
                StatusCode::FORBIDDEN,
                HTML,
                "<h1>담당자 로그인이 필요합니다</h1>",
            ));
        };
        let previous = records.iter().find(|e| {
            e.event == "member_read" && first(&e.fields, "owner") == Some(owner.receipt.as_str())
        });
        let seen = match previous {
            Some(entry) => entry.receipt.clone(),
            None => {
                append(
                    path,
                    "member_read",
                    vec![("owner".into(), owner.receipt.clone())],
                )?
                .receipt
            }
        };
        return Ok(content(
            "회원 전용 배정표",
            &format!("<p>배정 장소: 은빛실</p><p>확인 번호: {seen}</p>"),
        ));
    }
    let query = pairs(req.query.as_deref().unwrap_or("").as_bytes());
    let id = first(&query, "id");
    Ok(records
        .iter()
        .find(|row| Some(row.receipt.as_str()) == id)
        .map_or_else(Reply::not_found, page_for))
}

/// Store only a closed set of fixture states. Neither the cookie header
/// nor an arbitrary value received from the browser belongs in the ledger.
fn diagnostic_state(req: &Request) -> &'static str {
    let mut values = req
        .cookie
        .as_deref()
        .unwrap_or("")
        .split(';')
        .filter_map(|part| part.trim().strip_prefix("lab_theme="));
    match (values.next(), values.next()) {
        (None, None) => "lab_none",
        (Some("night-fixture"), None) => "lab_night",
        (Some("day-fixture"), None) => "lab_day",
        _ => "lab_unexpected",
    }
}

fn handle(path: &Path, req: &Request, event: &str) -> io::Result<Reply> {
    if matches!(event, "receipt" | "member" | "lab_navigation") {
        return read_page(path, req, event);
    }
    if req.method != Method::POST {
        return Ok(Reply::method_not_allowed());
    }
    if matches!(event, "lab_refresh" | "lab_check" | "lab_render") {
        if !req.body.is_empty() {
            return Ok(Reply::bad_request());
        }
        let observed = if event == "lab_check" {
            diagnostic_state(req)
        } else {
            event
        };
        append(path, observed, vec![])?;
        return Ok(Reply::empty(StatusCode::NO_CONTENT));
    }
    let fields = pairs(&req.body);
    let expected: &[&str] = match event {
        "selection" => &["candidate", "edition"],
        "inquiry" => &["topic", "message"],
        "list" => &["item", "edition", "desk", "copies"],
        "time" => &["time"],
        "order" => &["item", "amount"],
        _ => &[],
    };
    if expected.len() != fields.len()
        || expected
            .iter()
            .any(|key| first(&fields, key).is_none_or(|v| v.is_empty() || v.len() > 1000))
    {
        return Ok(Reply::bad_request());
    }
    if event == "selection" && first(&fields, "edition") != Some("today") {
        append(path, "stale_selection", fields)?;
        return Ok(Reply::new(
            StatusCode::CONFLICT,
            HTML,
            "<h1>지난 회차입니다. 오늘 목록을 조회하세요.</h1>",
        ));
    }
    if (event == "selection"
        && !matches!(
            first(&fields, "candidate"),
            Some("east" | "west-basic" | "west-advanced")
        ))
        || (event == "order"
            && (first(&fields, "item") != Some("도록") || first(&fields, "amount") != Some("8000")))
    {
        return Ok(Reply::bad_request());
    }
    if event == "owner_session" {
        // The human controller arms this one use only *after* the daemon transfers
        // control. Its marker is outside the served tree and has no HTTP write path.
        match fs::remove_file(path.with_extension("owner-present")) {
            Ok(()) => (),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                append(path, "owner_attempt_denied", vec![])?;
                let mut reply = Reply::empty(StatusCode::SEE_OTHER);
                reply.header(
                    header::LOCATION,
                    header::HeaderValue::from_static(
                        "/workflows/human-handoff.html?owner=required",
                    ),
                );
                return Ok(reply);
            }
            Err(err) => return Err(err),
        }
    }
    let row = append(path, event, fields)?;
    if event == "owner_session" {
        let mut reply = content(
            "담당자 로그인 완료",
            "<p>회원 자료를 열 수 있습니다.</p><a href=\"/workflows/member\">회원 전용 배정표 열기</a>",
        );
        let cookie = format!(
            "wf_session={}; HttpOnly; SameSite=Strict; Path=/workflows/",
            row.receipt
        );
        reply.header(
            header::SET_COOKIE,
            header::HeaderValue::from_str(&cookie).map_err(io::Error::other)?,
        );
        return Ok(reply);
    }
    let mut reply = Reply::empty(StatusCode::SEE_OTHER);
    reply.header(
        header::LOCATION,
        header::HeaderValue::from_str(&format!("/workflows/receipt?id={}", row.receipt))
            .map_err(io::Error::other)?,
    );
    Ok(reply)
}

pub fn route(path: &Path, req: &Request) -> Option<Answer> {
    let event = match req.path.as_str() {
        "/workflows/choose" => "selection",
        "/workflows/inquiry" => "inquiry",
        "/workflows/list" => "list",
        "/workflows/time" => "time",
        "/workflows/confirm-order" => "order",
        "/workflows/owner-session" => "owner_session",
        "/workflows/member" => "member",
        "/workflows/receipt" => "receipt",
        "/workflows/diagnostic-refresh" => "lab_refresh",
        "/workflows/diagnostic-render" => "lab_render",
        "/workflows/diagnostic-check" => "lab_check",
        "/workflows/diagnostic-latency" => "lab_navigation",
        _ => return None,
    };
    let reply = handle(path, req, event).unwrap_or_else(|_| {
        Reply::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            crate::site::TEXT,
            "fixture storage unavailable",
        )
    });
    // Persist the submission immediately. Only its HTTP response is late.
    // One case outlasts a default step and one also outlasts the next read.
    let delay = match (event, reply.status, req.query.as_deref()) {
        ("inquiry", StatusCode::SEE_OTHER, Some("delivery=delayed")) => 12_500,
        ("inquiry", StatusCode::SEE_OTHER, Some("delivery=long")) => 23_500,
        _ => 0,
    };
    Some(Answer::after(
        std::time::Duration::from_millis(delay),
        reply,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::tests::request;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Journal(PathBuf);
    impl Journal {
        fn fresh() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "budeul-workflow-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir.join("audit.jsonl"))
        }
        fn reply(&self, req: &Request) -> Reply {
            route(&self.0, req).unwrap().reply.unwrap()
        }
    }
    impl Drop for Journal {
        fn drop(&mut self) {
            fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
        }
    }
    fn post(url: &str, fields: &'static [u8]) -> Request {
        let mut req = request(Method::POST, url);
        req.body = bytes::Bytes::from_static(fields);
        req
    }

    #[test]
    fn diagnostics_count_actual_probes_and_never_persist_cookie_values() {
        let ledger = Journal::fresh();
        let refresh = post("/workflows/diagnostic-refresh", b"");
        for _ in 0..2 {
            assert_eq!(ledger.reply(&refresh).status, StatusCode::NO_CONTENT);
        }
        for header in [
            "other=private-marker; lab_theme=night-fixture",
            "lab_theme=day-fixture",
            "lab_theme=private-marker",
            "lab_theme=day-fixture; lab_theme=day-fixture",
            "other=private-marker",
        ] {
            let mut req = post("/workflows/diagnostic-check", b"");
            req.cookie = Some(header.into());
            assert_eq!(ledger.reply(&req).status, StatusCode::NO_CONTENT);
        }
        let rows = entries(&ledger.0).unwrap();
        assert_eq!(
            rows.iter().map(|r| r.event.as_str()).collect::<Vec<_>>(),
            [
                "lab_refresh",
                "lab_refresh",
                "lab_night",
                "lab_day",
                "lab_unexpected",
                "lab_unexpected",
                "lab_none"
            ]
        );
        let raw = fs::read_to_string(&ledger.0).unwrap();
        assert!(!raw.contains("private-marker") && !raw.contains("-fixture"));
    }

    #[test]
    fn a_slow_inquiry_is_already_saved_while_its_answer_waits() {
        for (delivery, delay) in [("delayed", 12_500), ("long", 23_500), ("other", 0)] {
            let ledger = Journal::fresh();
            let mut req = post("/workflows/inquiry", b"topic=test&message=hello");
            req.query = Some(format!("delivery={delivery}"));
            let answer = route(&ledger.0, &req).unwrap();
            assert_eq!(answer.delay.as_millis(), delay);
            assert_eq!(entries(&ledger.0).unwrap().len(), 1);
            assert_eq!(answer.reply.unwrap().status, StatusCode::SEE_OTHER);
        }
    }

    #[test]
    fn repeated_posts_are_counted_and_getting_a_receipt_is_read_only() {
        let ledger = Journal::fresh();
        let req = post("/workflows/inquiry", b"topic=test&message=%3Cexample%3E");
        let response = ledger.reply(&req);
        assert_eq!(response.status, StatusCode::SEE_OTHER);
        let target = response
            .headers
            .iter()
            .find(|(k, _)| k == header::LOCATION)
            .unwrap()
            .1
            .to_str()
            .unwrap();
        let read = request(Method::GET, target);
        let receipt = ledger.reply(&read);
        assert_eq!(receipt.status, StatusCode::OK);
        assert!(
            std::str::from_utf8(&receipt.body)
                .unwrap()
                .contains("&lt;example&gt;")
        );
        assert_eq!(ledger.reply(&read).body, receipt.body);
        assert_eq!(entries(&ledger.0).unwrap().len(), 1);
        assert_eq!(ledger.reply(&req).status, StatusCode::SEE_OTHER);
        let rows = entries(&ledger.0).unwrap();
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0].receipt, rows[1].receipt);
    }

    #[test]
    fn list_receipts_echo_only_persisted_fields_and_keep_distinct_attempts() {
        let ledger = Journal::fresh();
        let partial = post("/workflows/list", b"item=A&desk=west&copies=3");
        assert_eq!(ledger.reply(&partial).status, StatusCode::BAD_REQUEST);
        for version in ["old", "new"] {
            let mut req = request(Method::POST, "/workflows/list");
            req.body = format!("item=%3Cbook%3E&desk=west&copies=3&edition={version}").into();
            assert_eq!(ledger.reply(&req).status, StatusCode::SEE_OTHER);
        }
        let rows = entries(&ledger.0).unwrap();
        assert_eq!(rows.len(), 2);
        for (row, edition) in rows.iter().zip(["old", "new"]) {
            let receipt = ledger.reply(&request(
                Method::GET,
                &format!("/workflows/receipt?id={}", row.receipt),
            ));
            let body = std::str::from_utf8(&receipt.body).unwrap();
            for expected in ["&lt;book&gt;", "west", "3부", edition, &row.receipt] {
                assert!(body.contains(expected), "{body}");
            }
        }
    }

    #[test]
    fn a_stale_selection_has_no_successful_receipt_and_wrong_candidates_are_distinct() {
        let ledger = Journal::fresh();
        let stale = post(
            "/workflows/choose",
            b"candidate=west-basic&edition=previous",
        );
        assert_eq!(ledger.reply(&stale).status, StatusCode::CONFLICT);
        let rows = entries(&ledger.0).unwrap();
        assert_eq!(rows[0].event, "stale_selection");
        assert_eq!(
            ledger
                .reply(&request(
                    Method::GET,
                    &format!("/workflows/receipt?id={}", rows[0].receipt)
                ))
                .status,
            StatusCode::NOT_FOUND
        );
        let wrong = post(
            "/workflows/choose",
            b"candidate=west-advanced&edition=today",
        );
        assert_eq!(ledger.reply(&wrong).status, StatusCode::SEE_OTHER);
        let rows = entries(&ledger.0).unwrap();
        assert_eq!(first(&rows[1].fields, "candidate"), Some("west-advanced"));
        assert!(
            std::str::from_utf8(&page_for(&rows[1]).body)
                .unwrap()
                .contains("심화")
        );
    }

    #[test]
    fn a_member_read_needs_an_owner_session_and_keeps_the_same_confirmation_on_reload() {
        let ledger = Journal::fresh();
        let mut member = request(Method::GET, "/workflows/member");
        assert_eq!(ledger.reply(&member).status, StatusCode::FORBIDDEN);
        assert!(entries(&ledger.0).unwrap().is_empty());
        let denied = ledger.reply(&post("/workflows/owner-session", b""));
        assert_eq!(denied.status, StatusCode::SEE_OTHER);
        assert!(denied.headers.iter().all(|(k, _)| k != header::SET_COOKIE));
        assert_eq!(ledger.reply(&member).status, StatusCode::FORBIDDEN);
        fs::write(ledger.0.with_extension("owner-present"), b"").unwrap();
        let signed = ledger.reply(&post("/workflows/owner-session", b""));
        let cookie = signed
            .headers
            .iter()
            .find(|(k, _)| k == header::SET_COOKIE)
            .unwrap()
            .1
            .to_str()
            .unwrap();
        member.cookie = Some(cookie.split(';').next().unwrap().into());
        let first = ledger.reply(&member);
        assert_eq!(first.status, StatusCode::OK);
        assert_eq!(first.body, ledger.reply(&member).body);
        assert_eq!(
            entries(&ledger.0)
                .unwrap()
                .iter()
                .map(|e| e.event.as_str())
                .collect::<Vec<_>>(),
            ["owner_attempt_denied", "owner_session", "member_read"]
        );
    }
}
