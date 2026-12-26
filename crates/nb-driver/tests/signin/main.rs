//! The sign-in, and the tab as a person elsewhere uses it ([`view`]), against a real Chromium
//! and the fixture site of `/signin/` (`qa/fixtures/server`).
//! `qa/secure-input/driver.sh` builds the fixture server and runs these; they are ignored
//! otherwise, since they need a browser:
//!
//! - `BUDEUL_BROWSER_TEST_CHROME`: the browser to start;
//! - `BUDEUL_BROWSER_TEST_FIXTURE`: the fixture server to start.

#![allow(clippy::unwrap_used)]

mod chrome;
mod view;

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use nb_api::tools::{ActArgs, SnapshotArgs};
use nb_api::{Credentials, Secret};
use nb_driver::Cancel;
use nb_driver::signin::{
    Cleaned, Digits, Entered, Limits, NotSent, Rules, Screen, Seen, Signin, Unsupported,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::time::{Instant, sleep, timeout};

use self::chrome::Chrome;

const NAME: &str = "moon.rabbit@example.com";
const WORD: &str = "Gyesu-나무아래 7!";
const CODE: &str = "482913";

struct Bench {
    chrome: Chrome,
    port: u16,
    other_port: u16,
    rules: Rules,
    _fixture: Child,
}

fn rule(variant: &str, origin: &str) -> Value {
    let submit = if variant == "two-buttons" {
        json!([{"id": "go_column"}, {"id": "go_row"}])
    } else {
        json!([{"id": "go"}])
    };
    let mut site = json!({
        "name": format!("시험 {variant}"),
        "login": {
            "origin": origin, "path": format!("/signin/{variant}/login"),
            "username": [{"id": "id"}], "password": [{"id": "pw"}], "submit": submit,
        },
        "person_check": [{"id": "captcha"}],
    });
    if variant.starts_with("otp") {
        let path = if variant == "otp-same" {
            "login"
        } else {
            "code"
        };
        site["code"] = json!({
            "origin": origin, "path": format!("/signin/{variant}/{path}"),
            "field": [{"role": "textbox", "label": "인증번호"}], "digits": 6,
            "submit": if variant == "otp-auto" { json!([]) } else { json!([{"role": "button", "label": "확인"}]) },
        });
    }
    if variant == "approve" {
        site["approve"] = json!({
            "origin": origin, "path": "/signin/approve/approve",
            "shows": [{"role": "heading", "label": "휴대폰 승인"}],
        });
    }
    site
}

/// A spawned process need not have bound either listener yet. Let the OS
/// choose two independent ports and wait for this child's startup record.
async fn start_fixture(program: &str) -> (Child, u16, u16) {
    let site = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../qa/fixtures/site");
    let mut fixture = Command::new(program)
        .arg("--root")
        .arg(site)
        .args(["--port-a", "0", "--port-b", "0"])
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut startup = BufReader::new(fixture.stdout.take().unwrap());
    let mut ready = String::new();
    timeout(Duration::from_secs(15), startup.read_line(&mut ready))
        .await
        .expect("the sign-in fixture did not announce its listeners")
        .unwrap();
    let (_, origins) = ready
        .trim_end()
        .rsplit_once(" as ORIGIN_A http://127.0.0.1:")
        .expect("the fixture did not bind the first loopback origin");
    let (first, second) = origins
        .split_once(" and ORIGIN_B http://localhost:")
        .expect("the fixture did not bind the second loopback origin");
    let port = first.parse::<u16>().unwrap();
    let other_port = second.parse::<u16>().unwrap();
    assert!(port != 0 && other_port != 0 && port != other_port);
    (fixture, port, other_port)
}

async fn bench(variant: &str) -> Bench {
    let program = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let (fixture, port, other_port) = start_fixture(&program("BUDEUL_BROWSER_TEST_FIXTURE")).await;
    let browser = program("BUDEUL_BROWSER_TEST_CHROME");
    let chrome = Chrome::start(&browser, &["--headless=new"], &port.to_string(), true)
        .await
        .expect("the browser starts");
    let origin = format!("http://127.0.0.1:{port}");
    let text = json!({"version": 1, "sites": [rule(variant, &origin)]}).to_string();
    let limits = Limits {
        loopback: true,
        strict: &|_| false,
    };
    let bench = Bench {
        chrome,
        port,
        other_port,
        rules: Rules::parse(&text, &limits).unwrap(),
        _fixture: fixture,
    };
    bench.goto(&format!("/signin/{variant}/login")).await;
    bench
}

impl Bench {
    async fn act(&self, steps: Value) -> Value {
        let args: ActArgs = serde_json::from_value(json!({"steps": steps})).unwrap();
        let call = nb_api::new_call_id("test").unwrap();
        let (response, _) = self.chrome.driver.act(&call, &args, &Cancel::new()).await;
        serde_json::to_value(&response).unwrap()
    }

    async fn goto(&self, path: &str) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let done = self.act(json!([{"do": "goto", "url": url}])).await;
        assert_eq!(done["ok"], true, "{done}");
    }

    async fn page(&self) -> String {
        let args: SnapshotArgs = serde_json::from_value(json!({})).unwrap();
        self.chrome
            .driver
            .snapshot(&args, &Cancel::new())
            .await
            .text
    }

    /// What a script of the page itself would see.
    async fn evaluate(&self, expression: &str) -> Value {
        let tab = self.tab().await;
        self.chrome.evaluate(&tab, expression).await.unwrap()
    }

    async fn tab(&self) -> String {
        let signin = |url: &str| url.contains("/signin/");
        self.chrome.tab(signin).await.unwrap()
    }

    async fn start(&self) -> Result<(Signin, Screen), Unsupported> {
        self.chrome.driver.signin(&self.rules, &Cancel::new()).await
    }

    async fn http(&self, method: &str, path: &str) -> String {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", self.port))
            .await
            .unwrap();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer.split_once("\r\n\r\n").unwrap().1.to_owned()
    }

    /// What was sent: `login+` for a right password, `login-` for a wrong one.
    async fn sent(&self) -> Vec<String> {
        let log: Vec<Value> =
            serde_json::from_str(&self.http("GET", "/signin/_/log").await).unwrap();
        log.iter()
            .map(|one| {
                let right = one["right"].as_bool().unwrap();
                assert_eq!(one["method"], "POST", "a value went into an address");
                format!(
                    "{}{}",
                    one["step"].as_str().unwrap(),
                    if right { '+' } else { '-' }
                )
            })
            .collect()
    }
}

fn login(word: &str) -> Credentials {
    Credentials::Login {
        username: Secret::new(NAME.to_owned()),
        password: Secret::new(word.to_owned()),
    }
}

fn code(code: &str) -> Credentials {
    Credentials::Code(Secret::new(code.to_owned()))
}

const SIX: Screen = Screen::Code(Digits { min: 6, max: 6 });

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn signs_in_once_whatever_the_page_is_made_of() {
    for variant in ["plain", "two-buttons", "no-form", "script"] {
        let bench = bench(variant).await;
        let (mut signin, screen) = bench.start().await.unwrap();
        assert_eq!(screen, Screen::Login, "{variant}");
        let entered = signin.enter(&login(WORD), &Cancel::new()).await;
        assert_eq!(entered, Entered::Sent(Seen::LeftLogin), "{variant}");
        assert_eq!(signin.clean().await, Cleaned::Cleared, "{variant}");
        assert_eq!(bench.sent().await, ["login+"], "{variant}");
        let page = bench.page().await;
        assert!(page.contains("예약하기"), "{variant}: {page}");
        // The browser may keep the login page for its back button: with empty fields.
        let back = bench.act(json!([{"do": "back"}])).await;
        assert_eq!(back["ok"], true, "{variant}: {back}");
        for id in ["id", "pw"] {
            let held = format!("document.getElementById('{id}')?.value.length || 0");
            assert_eq!(bench.evaluate(&held).await, 0, "{variant} {id}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn a_wrong_password_shows_the_login_again() {
    for variant in ["plain", "no-form", "alert"] {
        let bench = bench(variant).await;
        let (mut signin, _) = bench.start().await.unwrap();
        let entered = signin.enter(&login("아닌데요"), &Cancel::new()).await;
        assert_eq!(
            entered,
            Entered::Sent(Seen::Screen(Screen::Login)),
            "{variant}"
        );
        signin.clear_secret().await;
        let entered = signin.enter(&login(WORD), &Cancel::new()).await;
        assert_eq!(entered, Entered::Sent(Seen::LeftLogin), "{variant}");
        assert_eq!(signin.clean().await, Cleaned::Cleared);
        assert_eq!(bench.sent().await, ["login-", "login+"], "{variant}");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn a_slow_site_is_waited_for_and_asked_once() {
    for (word, seen, sent) in [
        (WORD, Seen::LeftLogin, "login+"),
        ("아닌데요", Seen::Screen(Screen::Login), "login-"),
    ] {
        let bench = bench("slow").await;
        let (mut signin, _) = bench.start().await.unwrap();
        let began = Instant::now();
        let entered = signin.enter(&login(word), &Cancel::new()).await;
        assert_eq!(entered, Entered::Sent(seen));
        assert!(began.elapsed() >= Duration::from_secs(10));
        assert_eq!(bench.sent().await, [sent]);
        assert_eq!(signin.clean().await, Cleaned::Cleared);
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn refuses_pages_that_are_not_what_the_rule_says() {
    for (variant, why) in [
        ("framed", Unsupported::Unrecognized),
        ("get", Unsupported::Unrecognized),
        ("double", Unsupported::Unrecognized),
    ] {
        let bench = bench(variant).await;
        assert_eq!(bench.start().await.err(), Some(why), "{variant}");
        assert_eq!(bench.sent().await, [""; 0]);
    }
    let bench = bench("plain").await;
    bench.goto("/signin/no-form/login").await;
    assert_eq!(bench.start().await.err(), Some(Unsupported::NotRegistered));
    // The same path on another host is another site.
    let other = format!("http://localhost:{}/signin/plain/login", bench.other_port);
    bench.act(json!([{"do": "goto", "url": other}])).await;
    assert_eq!(bench.start().await.err(), Some(Unsupported::NotRegistered));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn sends_nothing_when_the_page_changes_under_the_keys() {
    for variant in ["swap", "steal"] {
        let bench = bench(variant).await;
        let (mut signin, _) = bench.start().await.unwrap();
        let entered = signin.enter(&login(WORD), &Cancel::new()).await;
        assert_eq!(entered, Entered::NotSent(NotSent::Changed), "{variant}");
        assert_eq!(signin.clean().await, Cleaned::Cleared, "{variant}");
        assert_eq!(bench.sent().await, [""; 0], "{variant}");
        let page = bench.page().await;
        assert!(
            !page.contains("esu") && !page.contains(NAME),
            "{variant}: {page}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn a_form_never_puts_the_password_in_the_address() {
    let bench = bench("implicit-get").await;
    let (mut signin, _) = bench.start().await.unwrap();
    let entered = signin.enter(&login(WORD), &Cancel::new()).await;
    assert_eq!(entered, Entered::Sent(Seen::Screen(Screen::Login)));
    assert_eq!(signin.clean().await, Cleaned::Cleared);
    assert_eq!(bench.sent().await, [""; 0]);
    assert!(!bench.chrome.driver.tabs()[0].url.contains("pw="));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn a_page_that_keeps_the_password_is_emptied() {
    let bench = bench("stubborn").await;
    let (mut signin, _) = bench.start().await.unwrap();
    let entered = signin.enter(&login(WORD), &Cancel::new()).await;
    assert_eq!(entered, Entered::Sent(Seen::Screen(Screen::Login)));
    let began = Instant::now();
    assert_eq!(signin.clean().await, Cleaned::Blanked);
    assert!(began.elapsed() < Duration::from_secs(8));
    assert_eq!(bench.chrome.driver.tabs()[0].url, "about:blank");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn a_check_for_a_person_ends_it() {
    let bench = bench("picture").await;
    let (mut signin, _) = bench.start().await.unwrap();
    let entered = signin.enter(&login("아닌데요"), &Cancel::new()).await;
    assert_eq!(entered, Entered::Sent(Seen::PersonCheck));
    assert_eq!(signin.clean().await, Cleaned::Cleared);
    assert_eq!(bench.start().await.err(), Some(Unsupported::PersonCheck));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn a_code_follows_the_password() {
    for variant in ["otp", "otp-auto", "otp-same"] {
        let bench = bench(variant).await;
        let (mut signin, _) = bench.start().await.unwrap();
        let entered = signin.enter(&login(WORD), &Cancel::new()).await;
        assert_eq!(entered, Entered::Sent(Seen::Screen(SIX)), "{variant}");
        let entered = signin.enter(&code("000000"), &Cancel::new()).await;
        assert_eq!(entered, Entered::Sent(Seen::Screen(SIX)), "{variant}");
        let entered = signin.enter(&code(CODE), &Cancel::new()).await;
        assert_eq!(entered, Entered::Sent(Seen::LeftLogin), "{variant}");
        assert_eq!(
            bench.sent().await,
            ["login+", "code-", "code+"],
            "{variant}"
        );
        assert_eq!(signin.clean().await, Cleaned::Cleared);
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn waits_for_a_phone_and_presses_nothing() {
    let bench = bench("approve").await;
    let (mut signin, _) = bench.start().await.unwrap();
    let entered = signin.enter(&login(WORD), &Cancel::new()).await;
    assert_eq!(entered, Entered::Sent(Seen::Screen(Screen::Approve)));
    let cancel = Cancel::new();
    let early = timeout(Duration::from_secs(3), signin.approved(&cancel)).await;
    assert!(early.is_err(), "{early:?}");
    bench.http("POST", "/signin/_/approve").await;
    assert_eq!(signin.approved(&cancel).await, Seen::LeftLogin);
    assert_eq!(bench.sent().await, ["login+"]);
    assert_eq!(signin.clean().await, Cleaned::Cleared);
}

/// Wherever the person stops it, nothing is sent afterwards and nothing stays in the tab.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn a_cancel_at_any_moment_leaves_no_value() {
    let bench = bench("slow").await;
    for after_ms in [0, 5, 20, 40, 80, 150, 300, 600, 1500] {
        bench.http("POST", "/signin/_/reset").await;
        bench.goto("/signin/slow/login").await;
        let (mut signin, _) = bench.start().await.unwrap();
        let cancel = Cancel::new();
        let stop = cancel.clone();
        tokio::spawn(async move {
            sleep(Duration::from_millis(after_ms)).await;
            assert!(stop.cancel());
        });
        let entered = signin.enter(&login(WORD), &cancel).await;
        let sent = bench.sent().await.len();
        match entered {
            Entered::NotSent(NotSent::Cancelled) => assert_eq!(sent, 0, "{after_ms}"),
            Entered::Sent(Seen::Cancelled) => assert!(sent <= 1, "{after_ms}"),
            other => panic!("{after_ms}: {other:?}"),
        }
        let began = Instant::now();
        assert_eq!(signin.clean().await, Cleaned::Cleared, "{after_ms}");
        assert!(began.elapsed() < Duration::from_secs(2), "{after_ms}");
        let page = bench.page().await;
        assert!(
            !page.contains(NAME) && !page.contains("Gyesu"),
            "{after_ms}: {page}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: qa/secure-input/driver.sh"]
async fn a_tab_that_closes_ends_it() {
    let bench = bench("slow").await;
    bench.act(json!([{"do": "tab", "op": "new"}])).await;
    let tabs = bench.chrome.driver.tabs();
    bench
        .act(json!([{"do": "tab", "op": "focus", "id": tabs[0].id}]))
        .await;
    let (mut signin, _) = bench.start().await.unwrap();
    let entry = login(WORD);
    let cancel = Cancel::new();
    let (entered, ()) = tokio::join!(signin.enter(&entry, &cancel), async {
        sleep(Duration::from_secs(2)).await;
        bench
            .chrome
            .cdp
            .call_raw(
                None,
                "Target.closeTarget",
                &json!({"targetId": bench.tab().await}),
            )
            .await
            .unwrap();
    });
    assert_eq!(entered, Entered::Sent(Seen::Gone));
    assert_eq!(signin.clean().await, Cleaned::Cleared);
}
