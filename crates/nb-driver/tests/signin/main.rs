//! The sign-in, and the tab as a person elsewhere uses it ([`view`]), against a real Chromium and the fixture site of `/signin/` (`qa/fixtures/server`).
//! `qa/secure-input/driver.sh` builds the fixture server and runs these; they are ignored
//! otherwise, since they need a browser:
//!
//! - `BUDEUL_BROWSER_TEST_CHROME`: the browser to start;
//! - `BUDEUL_BROWSER_TEST_FIXTURE`: the fixture server to start.

#![allow(clippy::unwrap_used)]

mod view;

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use nb_api::Secret;
use nb_api::tools::{ActArgs, SnapshotArgs};
use nb_cdp::{Cdp, CdpOptions, ChromiumPipe};
use nb_driver::signin::{
    Cleaned, Digits, Entered, Entry, Limits, NotSent, Rules, Screen, Seen, Signin, Unsupported,
};
use nb_driver::{AgentOnly, Cancel, Counters, Driver, Options};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::time::{Instant, sleep, timeout};

const NAME: &str = "moon.rabbit@example.com";
const WORD: &str = "Gyesu-나무아래 7!";
const CODE: &str = "482913";

static PORTS: AtomicU16 = AtomicU16::new(0);

struct Bench {
    driver: Driver,
    port: u16,
    rules: Rules,
    cdp: Cdp,
    _chrome: Child,
    _fixture: Child,
    profile: PathBuf,
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.profile);
    }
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

async fn bench(variant: &str) -> Bench {
    let number = PORTS.fetch_add(2, Ordering::Relaxed);
    let port = 18_300 + (std::process::id() % 200) as u16 * 40 + number;
    let program = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let site = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../qa/fixtures/site");
    let fixture = Command::new(program("BUDEUL_BROWSER_TEST_FIXTURE"))
        .arg("--root")
        .arg(site)
        .args([
            "--port-a",
            &port.to_string(),
            "--port-b",
            &(port + 1).to_string(),
        ])
        .stdout(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let profile = std::env::temp_dir().join(format!("nb-signin-{}-{port}", std::process::id()));
    let mut command = Command::new(program("BUDEUL_BROWSER_TEST_CHROME"));
    command
        .args([
            "--headless=new",
            "--remote-debugging-pipe",
            "--no-first-run",
            "--no-default-browser-check",
            "--password-store=basic",
            "--use-mock-keychain",
            "--window-size=1280,800",
        ])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let pipe = ChromiumPipe::attach(&mut command).unwrap();
    let chrome = command.spawn().unwrap();
    drop(command);
    let cdp = Cdp::start(pipe, &CdpOptions::default()).unwrap();
    let options = Options {
        allow_loopback: true,
        downloads_dir: profile.join("downloads"),
        ..Options::default()
    };
    let driver = Driver::new(options, Arc::new(AgentOnly), Counters::default());
    timeout(Duration::from_secs(30), driver.attach_workspace(&cdp))
        .await
        .expect("the browser started")
        .unwrap();
    let origin = format!("http://127.0.0.1:{port}");
    let text = json!({"version": 1, "sites": [rule(variant, &origin)]}).to_string();
    let limits = Limits {
        loopback: true,
        strict: &|_| false,
    };
    let bench = Bench {
        driver,
        port,
        rules: Rules::parse(&text, &limits).unwrap(),
        cdp,
        _chrome: chrome,
        _fixture: fixture,
        profile,
    };
    bench.goto(&format!("/signin/{variant}/login")).await;
    bench
}

impl Bench {
    async fn act(&self, steps: Value) -> Value {
        let args: ActArgs = serde_json::from_value(json!({"steps": steps})).unwrap();
        let call = nb_api::new_call_id("test").unwrap();
        let (response, _) = self.driver.act(&call, &args, &Cancel::new()).await;
        serde_json::to_value(&response).unwrap()
    }

    async fn goto(&self, path: &str) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let done = self.act(json!([{"do": "goto", "url": url}])).await;
        assert_eq!(done["ok"], true, "{done}");
    }

    async fn page(&self) -> String {
        let args: SnapshotArgs = serde_json::from_value(json!({})).unwrap();
        self.driver.snapshot(&args, &Cancel::new()).await.text
    }

    /// What a script of the page itself would see.
    async fn evaluate(&self, expression: &str) -> Value {
        let target = json!({"targetId": target(self).await, "flatten": true});
        let reply = self
            .cdp
            .call_raw(None, "Target.attachToTarget", &target)
            .await
            .unwrap();
        let reply: Value = reply.decode().unwrap();
        let session = reply["sessionId"].as_str().unwrap().into();
        let ask = json!({"expression": expression, "returnByValue": true});
        let answer = self
            .cdp
            .call_raw(Some(&session), "Runtime.evaluate", &ask)
            .await
            .unwrap();
        let answer: Value = answer.decode().unwrap();
        answer["result"]["value"].clone()
    }

    async fn start(&self) -> Result<(Signin, Screen), Unsupported> {
        self.driver.signin(&self.rules, &Cancel::new()).await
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

fn login(word: &str) -> Entry {
    Entry::Login {
        username: Secret::new(NAME.to_owned()),
        password: Secret::new(word.to_owned()),
    }
}

fn code(code: &str) -> Entry {
    Entry::Code(Secret::new(code.to_owned()))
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
    let other = format!("http://localhost:{}/signin/plain/login", bench.port + 1);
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
    assert!(!bench.driver.tabs()[0].url.contains("pw="));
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
    assert_eq!(bench.driver.tabs()[0].url, "about:blank");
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
    let tabs = bench.driver.tabs();
    bench
        .act(json!([{"do": "tab", "op": "focus", "id": tabs[0].id}]))
        .await;
    let (mut signin, _) = bench.start().await.unwrap();
    let entry = login(WORD);
    let cancel = Cancel::new();
    let (entered, ()) = tokio::join!(signin.enter(&entry, &cancel), async {
        sleep(Duration::from_secs(2)).await;
        bench
            .cdp
            .call_raw(
                None,
                "Target.closeTarget",
                &json!({"targetId": target(&bench).await}),
            )
            .await
            .unwrap();
    });
    assert_eq!(entered, Entered::Sent(Seen::Gone));
    assert_eq!(signin.clean().await, Cleaned::Cleared);
}

async fn target(bench: &Bench) -> String {
    let found = bench
        .cdp
        .call_raw(None, "Target.getTargets", &json!({}))
        .await
        .unwrap();
    let found: Value = found.decode().unwrap();
    let infos = found["targetInfos"].as_array().unwrap();
    let page = infos
        .iter()
        .find(|info| info["url"].as_str().unwrap().contains("/signin/"));
    page.unwrap()["targetId"].as_str().unwrap().to_owned()
}
