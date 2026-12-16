//! `/signin/`: a site to sign in to, in the shapes real sites have. Each variant is a site of
//! its own: `/signin/<variant>/login` asks for the name and the password below, and what
//! follows depends on the variant. Every submission is counted in memory, so a test can tell
//! one click from two and a right value from a wrong one without a value ever being shown:
//! `/signin/_/log` says only whether each was right.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use hyper::{Method, StatusCode, header};
use serde::Serialize;

use crate::form::{self, first};
use crate::site::{Answer, HTML, JSON, Reply, Request, TEXT};

/// What the site accepts. Made up, and odd enough to be searched for in logs and traces.
const NAME: &str = "moon.rabbit@example.com";
const WORD: &str = "Gyesu-나무아래 7!";
const CODE: &str = "482913";
/// To the question of `puzzle`.
const ANSWER: &str = "삼천이백";

/// How long `slow` takes to answer.
const SLOW: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize)]
struct Submission {
    variant: String,
    step: &'static str,
    right: bool,
    method: String,
}

#[derive(Debug, Default)]
pub struct Signin {
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    log: Vec<Submission>,
    approved: bool,
}

impl Signin {
    pub fn route(&self, request: &Request) -> Option<Answer> {
        let path = request.path.strip_prefix("/signin/")?;
        let (variant, step) = path.split_once('/')?;
        if variant == "_" {
            return Some(Answer::now(self.control(step, request)));
        }
        Some(match step {
            "login" if request.method == Method::POST => {
                if first(&form::pairs(&request.body), "otp").is_some() {
                    self.code(variant, request)
                } else {
                    self.submitted(variant, request, false)
                }
            }
            "api" if request.method == Method::POST => self.submitted(variant, request, true),
            "login" => login(variant, request),
            "frame" => Answer::now(page("안쪽 로그인", &plain("plain", ""), "")),
            "code" if request.method == Method::POST => self.code(variant, request),
            "answer" if request.method == Method::POST => self.answer(variant, request),
            // A tab that is told from another by its colour. It turns green where it is pressed,
            // blue once something is dragged across it, and is white further down.
            "colour" if matches!(variant, "red" | "blue") => Answer::now(page(
                variant,
                &format!(
                    "<style>html {{ height: 100%; background: {variant} }} \
                     #down {{ position: absolute; top: 1500px; left: 0; right: 0; height: 2000px; background: white }}</style>\n\
                     <div id=\"down\"></div>\n"
                ),
                "let from = null; const paint = (colour) => { document.documentElement.style.background = colour; };\n\
                 onmousedown = (event) => { from = event.clientX; paint('lime'); event.preventDefault(); };\n\
                 onmouseup = (event) => { if (event.clientX - from > 200) paint('blue'); };",
            )),
            // Never rests: another colour with every frame.
            "moving" => Answer::now(page(
                "움직이는 화면",
                "<style>@keyframes round { to { background: hsl(300 90% 40%) } }\n\
                 html { height: 100%; background: hsl(0 90% 40%); animation: round 1s linear infinite alternate }</style>\n",
                "",
            )),
            "receipt" => Answer::now(page(
                "영수증",
                "<p>합계 삼천이백 원</p>\n\
                 <button style=\"position: fixed; left: 40px; top: 300px; width: 240px; height: 40px\" \
                 onclick=\"window.close()\">닫기</button>\n",
                "",
            )),
            "code" => Answer::now(code_page(variant, "")),
            "approve" => Answer::now(approve_page(variant)),
            "approved" => {
                let approved = self.lock().approved;
                Answer::now(Reply::ok(JSON, approved.to_string()))
            }
            // A form that puts the fields in the address ends here, and is counted.
            "home"
                if request
                    .query
                    .as_deref()
                    .is_some_and(|query| query.contains("pw=")) =>
            {
                self.submitted(variant, request, false)
            }
            "home" => Answer::now(page(
                "내 정보",
                "<p id=\"who\">달토끼님, 반갑습니다.</p>\n<button id=\"reserve\">예약하기</button>\n",
                "",
            )),
            _ => Answer::now(Reply::not_found()),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn count(&self, variant: &str, step: &'static str, right: bool, request: &Request) {
        self.lock().log.push(Submission {
            variant: variant.to_owned(),
            step,
            right,
            method: request.method.to_string(),
        });
    }

    fn control(&self, step: &str, request: &Request) -> Reply {
        let mut state = self.lock();
        match step {
            "log" => Reply::ok(JSON, serde_json::to_vec(&state.log).unwrap_or_default()),
            "reset" if request.method == Method::POST => {
                *state = State::default();
                Reply::ok(TEXT, "ok")
            }
            "approve" if request.method == Method::POST => {
                state.approved = true;
                Reply::ok(TEXT, "ok")
            }
            _ => Reply::not_found(),
        }
    }

    fn submitted(&self, variant: &str, request: &Request, script: bool) -> Answer {
        let fields = form::pairs(&request.body);
        // `two-buttons` sends the word as its script encoded it, like the sites that do.
        let word = if variant == "two-buttons" {
            first(&fields, "encpw").map(|hex| {
                hex.split('.')
                    .filter_map(|unit| u16::from_str_radix(unit, 16).ok())
                    .collect::<Vec<_>>()
            })
        } else {
            first(&fields, "pw").map(|word| word.encode_utf16().collect())
        };
        let right = first(&fields, "id") == Some(NAME)
            && word.is_some_and(|word| String::from_utf16_lossy(&word) == WORD);
        self.count(variant, "login", right, request);
        let next = match variant {
            "otp" | "otp-auto" | "otp-same" => "code",
            "approve" => "approve",
            "puzzle" => "login?error=1",
            _ => "home",
        };
        let reply = match (right, script) {
            (true, true) => Reply::ok(JSON, format!("{{\"next\":\"/signin/{variant}/{next}\"}}")),
            (false, true) => Reply::new(StatusCode::UNAUTHORIZED, JSON, "{}"),
            (true, false) if variant == "otp-same" => code_page(variant, ""),
            (true, false) => see(&format!("/signin/{variant}/{next}")),
            (false, false) => see(&format!("/signin/{variant}/login?error=1")),
        };
        let delay = if variant == "slow" {
            SLOW
        } else {
            Duration::ZERO
        };
        Answer::after(delay, reply)
    }

    fn answer(&self, variant: &str, request: &Request) -> Answer {
        let fields = form::pairs(&request.body);
        let right =
            first(&fields, "answer") == Some(ANSWER) && first(&fields, "unit") == Some("원");
        self.count(variant, "answer", right, request);
        let next = if right { "home" } else { "login?error=1" };
        Answer::now(see(&format!("/signin/{variant}/{next}")))
    }

    fn code(&self, variant: &str, request: &Request) -> Answer {
        let fields = form::pairs(&request.body);
        let right = first(&fields, "otp") == Some(CODE);
        self.count(variant, "code", right, request);
        Answer::now(if right {
            see(&format!("/signin/{variant}/home"))
        } else {
            code_page(variant, "<p role=\"alert\">인증번호가 다릅니다.</p>\n")
        })
    }
}

fn see(to: &str) -> Reply {
    let mut reply = Reply::empty(StatusCode::SEE_OTHER);
    if let Ok(to) = header::HeaderValue::from_str(to) {
        reply.header(header::LOCATION, to);
    }
    reply
}

fn page(title: &str, inner: &str, script: &str) -> Reply {
    Reply::ok(
        HTML,
        format!(
            "<!DOCTYPE html>\n<html lang=\"ko\">\n<head><meta charset=\"utf-8\"><title>{title}</title>\
             <link rel=\"icon\" href=\"data:,\"><link rel=\"stylesheet\" href=\"/style.css\"></head>\n\
             <body>\n<main class=\"page\">\n<h1>{title}</h1>\n{inner}</main>\n<script>\n{script}\n</script>\n\
             </body>\n</html>\n"
        ),
    )
}

/// A form that is sent by the browser, with a field no rule knows.
fn plain(variant: &str, attributes: &str) -> String {
    let attributes = if attributes.is_empty() {
        format!("method=\"post\" action=\"/signin/{variant}/login\"")
    } else {
        attributes.to_owned()
    };
    format!(
        "<form id=\"f\" {attributes}>\n\
         <label>아이디 <input id=\"id\" name=\"id\" autocomplete=\"username\"></label>\n\
         <label>비밀번호 <input id=\"pw\" name=\"pw\" type=\"password\"></label>\n\
         <input name=\"required_field_91\" hidden>\n\
         <button id=\"go\" type=\"submit\">로그인</button>\n</form>\n"
    )
}

/// A question for a person, with what a picture of the tab does not have: a drop-down list, a
/// dialog and a page in a new tab. Everything is at a fixed place, for a test that clicks on
/// the picture.
const PUZZLE: &str = "<style>#p > *, #receipt { position: fixed; left: 40px; width: 240px; height: 40px }</style>\n\
     <p>영수증에서 산 물건의 값은 모두 얼마인가요?</p>\n\
     <a id=\"receipt\" href=\"/signin/puzzle/receipt\" target=\"_blank\" rel=\"opener\" style=\"top: 300px\">영수증 크게 보기</a>\n\
     <form id=\"p\" method=\"post\" action=\"/signin/puzzle/answer\">\n\
     <input id=\"answer\" name=\"answer\" aria-label=\"정답\" style=\"top: 360px\">\n\
     <select id=\"unit\" name=\"unit\" aria-label=\"단위\" style=\"top: 420px\">\
     <option value=\"\">고르세요</option><option>원</option><option>개</option></select>\n\
     <button id=\"check\" style=\"top: 480px\">확인</button>\n</form>\n";

const PLACES: &str = "<style>#id, #pw, #go { position: fixed; left: 40px; width: 240px; height: 40px }\
     #id { top: 300px } #pw { top: 360px } #go { top: 420px }</style>\n";

const FIELDS: &str = "<label>아이디 <input id=\"id\"></label>\n\
                      <label>비밀번호 <input id=\"pw\" type=\"password\"></label>\n\
                      <button id=\"go\" type=\"button\">로그인</button>\n<p id=\"say\" role=\"alert\"></p>\n";

/// Sends the fields from script and goes on, or says that they were wrong without leaving.
fn fetches(variant: &str) -> String {
    format!(
        "document.getElementById('go').onclick = async () => {{\n\
         const body = new URLSearchParams({{id: document.getElementById('id').value, pw: document.getElementById('pw').value}});\n\
         const answer = await fetch('/signin/{variant}/api', {{method: 'POST', body}});\n\
         if (answer.ok) location.href = (await answer.json()).next;\n\
         else document.getElementById('say').textContent = '아이디나 비밀번호가 다릅니다.';\n}};"
    )
}

fn login(variant: &str, request: &Request) -> Answer {
    let failed = request.query.as_deref() == Some("error=1");
    let sorry = if failed {
        "<p role=\"alert\">아이디나 비밀번호가 다릅니다.</p>\n"
    } else {
        ""
    };
    let (inner, script) = match variant {
        // One of two buttons shows, neither submits by itself, and the script fills in
        // hidden fields of its own before it sends the form.
        "two-buttons" => (
            format!(
                "<form id=\"f\" method=\"post\" action=\"/signin/{variant}/login\">\n\
                 <input type=\"hidden\" name=\"encpw\"><input type=\"hidden\" name=\"enctp\" value=\"1\">\n\
                 <label>아이디 <input id=\"id\" name=\"id\"></label>\n\
                 <label>비밀번호 <input id=\"pw\" type=\"password\"></label>\n\
                 <button id=\"go_column\" type=\"button\">로그인</button>\n\
                 <button id=\"go_row\" type=\"button\" style=\"display:none\">로그인</button>\n</form>\n"
            ),
            "for (const id of ['go_column', 'go_row']) document.getElementById(id).onclick = () => {\n\
             const word = document.getElementById('pw').value;\n\
             const form = document.getElementById('f');\n\
             form.encpw.value = [...Array(word.length)].map((_, i) => word.charCodeAt(i).toString(16)).join('.');\n\
             form.submit();\n};"
                .to_owned(),
        ),
        // The fields are in no form.
        "no-form" | "slow" => (FIELDS.to_owned(), fetches(variant)),
        // The same at fixed places, for a test that clicks on the picture.
        "placed" => (format!("{PLACES}{FIELDS}"), fetches(variant)),
        // Drawn by script a while after the page loaded; the button comes alive with the
        // last field.
        "script" => (
            "<div id=\"root\"></div>\n".to_owned(),
            format!(
                "setTimeout(() => {{\ndocument.getElementById('root').innerHTML = `{FIELDS}`;\n\
                 const go = document.getElementById('go'); go.disabled = true;\n\
                 for (const id of ['id', 'pw']) document.getElementById(id).oninput = () => setTimeout(() => {{\n\
                 go.disabled = !(document.getElementById('id').value && document.getElementById('pw').value);}}, 120);\n\
                 {}\n}}, 600);",
                fetches(variant)
            ),
        ),
        "alert" => (
            FIELDS.to_owned(),
            fetches(variant).replace(
                "document.getElementById('say').textContent = '아이디나 비밀번호가 다릅니다.'",
                "alert('아이디나 비밀번호가 다릅니다.')",
            ),
        ),
        "get" => (
            plain(variant, &format!("method=\"get\" action=\"/signin/{variant}/home\"")),
            String::new(),
        ),
        "implicit-get" => (
            plain(variant, &format!("action=\"/signin/{variant}/home\"")),
            String::new(),
        ),
        "framed" => (
            format!("<iframe src=\"/signin/{variant}/frame\" width=\"600\" height=\"400\"></iframe>\n"),
            String::new(),
        ),
        "double" => (
            format!("{}{FIELDS}", plain(variant, "")),
            String::new(),
        ),
        // Another document takes the place of this one at the first key of the password.
        "swap" => (
            plain(variant, ""),
            "document.getElementById('pw').addEventListener('keydown', () => location.replace(location.href + '?again'));"
                .to_owned(),
        ),
        // The focus goes to a field everyone can read after three keys of the password.
        "steal" => (
            format!("{}<label>메모 <input id=\"memo\"></label>\n", plain(variant, "")),
            "let keys = 0; document.getElementById('pw').addEventListener('keyup', () => {\n\
             if (++keys === 3) document.getElementById('memo').focus(); });"
                .to_owned(),
        ),
        // The page writes the password back whenever it is emptied, and keeps a copy.
        "stubborn" => (
            format!("{}<label>메모 <input id=\"memo\"></label>\n", plain(variant, "")),
            "let kept = ''; setInterval(() => {\n\
             const pw = document.getElementById('pw');\n\
             if (pw.value.length >= kept.length) kept = pw.value; else pw.value = kept;\n\
             document.getElementById('memo').value = kept; }, 5);\n\
             document.getElementById('f').addEventListener('submit', (event) => event.preventDefault());"
                .to_owned(),
        ),
        // After a wrong password the site wants to see a person.
        "picture" => (
            format!(
                "{}{}",
                if failed { "<p id=\"captcha\">그림에 보이는 글자를 입력해 주세요.</p>\n" } else { "" },
                plain(variant, "")
            ),
            String::new(),
        ),
        // The same, in place of the login and in a way no rule knows.
        "puzzle" if failed => (
            PUZZLE.to_owned(),
            "document.getElementById('p').onsubmit = (event) => {\n\
             if (!confirm('이 답을 보낼까요?')) event.preventDefault(); };"
                .to_owned(),
        ),
        _ => (plain(variant, ""), String::new()),
    };
    Answer::now(page("로그인", &format!("{sorry}{inner}"), &script))
}

fn code_page(variant: &str, note: &str) -> Reply {
    let button = if variant == "otp-auto" {
        ""
    } else {
        "<button id=\"check\">확인</button>\n"
    };
    let script = if variant == "otp-auto" {
        "document.getElementById('otp').oninput = (event) => { if (event.target.value.length === 6) event.target.form.submit(); };"
    } else {
        ""
    };
    // `otp-same` keeps the address of its login.
    let step = if variant == "otp-same" {
        "login"
    } else {
        "code"
    };
    page(
        "인증번호 확인",
        &format!(
            "{note}<form method=\"post\" action=\"/signin/{variant}/{step}\">\n\
             <label>인증번호 <input id=\"otp\" name=\"otp\" inputmode=\"numeric\" autocomplete=\"one-time-code\"></label>\n\
             {button}</form>\n"
        ),
        script,
    )
}

fn approve_page(variant: &str) -> Reply {
    page(
        "휴대폰 승인",
        "<p id=\"waiting\">휴대폰 앱에서 로그인을 승인해 주세요.</p>\n",
        &format!(
            "setInterval(async () => {{ if (await (await fetch('/signin/{variant}/approved')).json()) \
             location.href = '/signin/{variant}/home'; }}, 400);"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::tests::{body, get, header, request, site};

    #[test]
    fn counts_what_was_sent_without_repeating_it() {
        let site = site();
        let sent = |target: &str, body: &str| {
            let mut request = request(Method::POST, target);
            request.body = body.to_owned().into();
            site.route(&request).reply.unwrap()
        };
        let wrong = sent("/signin/otp/login", "id=x&pw=y");
        assert_eq!(
            header(&wrong, &header::LOCATION),
            Some("/signin/otp/login?error=1")
        );
        let right = sent(
            "/signin/otp/login",
            "id=moon.rabbit%40example.com&pw=Gyesu-%EB%82%98%EB%AC%B4%EC%95%84%EB%9E%98+7%21",
        );
        assert_eq!(header(&right, &header::LOCATION), Some("/signin/otp/code"));
        let code = sent("/signin/otp/code", "otp=482913");
        assert_eq!(header(&code, &header::LOCATION), Some("/signin/otp/home"));
        let log = site
            .route(&request(Method::GET, "/signin/_/log"))
            .reply
            .unwrap();
        let log = body(&log);
        assert_eq!(log.matches("\"right\":true").count(), 2);
        assert_eq!(log.matches("\"right\":false").count(), 1);
        assert!(!log.contains("Gyesu") && !log.contains(CODE) && !log.contains(NAME));
    }

    #[test]
    fn serves_the_pages_of_a_variant() {
        assert!(body(&get("/signin/plain/login")).contains("type=\"password\""));
        assert!(body(&get("/signin/two-buttons/login")).contains("go_row"));
        assert_eq!(get("/signin/plain/nothing").status, StatusCode::NOT_FOUND);
    }
}
