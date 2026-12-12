//! The CLI's control commands against the real daemon, run inside the container as the
//! daemon's user (`podman exec` without `--user`), as an operator would run them. Tokens go to
//! files in a private directory there (`--out`); the case reads them into memory to compare
//! and never prints them, nor any output that might hold one.

use std::process::{Output, Stdio};
use std::time::Duration;

use nb_api::CallId;
use nb_api::control::ControlState;
use nb_cli::reply::new_call_id;
use nb_e2e::{Session, control};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::{container, exec};

/// The case's own directory in the container, the daemon's user's alone.
const DIR: &str = "/tmp/nb-e2e-cli";

/// Exit code and both outputs, for commands whose output holds no token.
fn shown(output: &Output) -> String {
    format!(
        "exit {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// `budeul-browser ARGS` as the daemon's user, checked to exit with `code`.
async fn cli(code: i32, args: &[&str]) -> Output {
    let output = exec(None, &[&["budeul-browser"], args].concat()).await;
    assert_eq!(
        output.status.code(),
        Some(code),
        "{args:?}: {}",
        shown(&output)
    );
    output
}

/// The same for a command whose output may hold a token: a wrong exit shows nothing else.
async fn cli_with_token(code: i32, args: &[&str]) -> Output {
    let output = exec(None, &[&["budeul-browser"], args].concat()).await;
    assert_eq!(output.status.code(), Some(code), "{:?}", args.first());
    output
}

/// A file the CLI wrote: its mode and owner, and its first bytes, which are never shown.
async fn written(path: &str) -> (String, Vec<u8>) {
    let mode = exec(None, &["stat", "-c", "%a %U", path]).await;
    assert!(mode.status.success(), "{path}: {}", shown(&mode));
    let bytes = exec(None, &["cat", path]).await;
    assert!(bytes.status.success(), "{path} cannot be read back");
    (stdout(&mode).trim().to_owned(), bytes.stdout)
}

/// The secret of a token file, without its line break.
fn secret(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_end().to_owned()
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_control_commands_work_against_the_daemon() {
    let s = Session::open("/guard/shop/checkout.html").await;
    let fresh = exec(
        None,
        &["sh", "-c", &format!("rm -rf {DIR} && mkdir -m 700 {DIR}")],
    )
    .await;
    assert!(fresh.status.success(), "{}", shown(&fresh));
    let call_id = approve_and_pay(&s).await;
    trace_and_screenshot(&call_id).await;
    take_and_hand_back().await;
    live_tokens().await;
    assert_eq!(control::state().await.control, ControlState::Agent);
    exec(None, &["rm", "-rf", DIR]).await;
}

async fn payment_approval_id(pay: &str) -> String {
    let preflight = cli(0, &["preflight", "click", pay]).await;
    let verdict = stdout(&preflight);
    assert!(
        verdict.starts_with("1 approval_required ")
            && verdict
                .contains(" · payment · button \"결제하기\" · page \"주문/결제 - budeul 마켓\""),
        "{}",
        shown(&preflight)
    );
    verdict
        .split(' ')
        .nth(2)
        .expect("an approval id")
        .to_owned()
}

/// preflight gives the id; approve writes the token to a new private file; act takes it from
/// there. Returns the act's call id.
async fn approve_and_pay(s: &Session) -> CallId {
    let agree = s
        .ref_of(
            "checkbox",
            "주문 내용을 확인했으며 결제에 동의합니다 (필수)",
        )
        .await;
    s.run(serde_json::json!([{"do": "check", "ref": agree}]))
        .await;
    let pay = s.ref_of("button", "결제하기").await.to_string();
    let id = payment_approval_id(&pay).await;
    // `approvals` lists it, one line, as waiting.
    let listed = |state: &str| {
        let (id, state) = (id.clone(), state.to_owned());
        move |output: &Output| {
            stdout(output).lines().any(|line| {
                line.starts_with(&format!("{id} {state} · asked "))
                    && line.contains(" UTC · waits until ")
                    && line.contains("button \"결제하기\"")
            })
        }
    };
    let waits = cli(0, &["approvals"]).await;
    assert!(listed("waiting")(&waits), "{}", shown(&waits));
    let token_file = format!("{DIR}/approval");
    let approved =
        cli_with_token(0, &["approve", &id, "--by", "김철수", "--out", &token_file]).await;
    let waits = cli(0, &["approvals"]).await;
    assert!(
        listed("approved, token not used yet")(&waits),
        "{}",
        shown(&waits)
    );
    let (file_mode, file_bytes) = written(&token_file).await;
    let approval = secret(&file_bytes);
    assert!(
        approval.starts_with("nbt_") && approval.len() == 68,
        "not an approval token"
    );
    assert_eq!(file_mode, "600 browser");
    assert!(
        !stdout(&approved).contains(&approval)
            && !String::from_utf8_lossy(&approved.stderr).contains(&approval),
        "approve --out printed the token"
    );
    assert!(
        stdout(&approved).starts_with(&format!(
            "approval {id} by \"김철수\" · the token opens one step once, until "
        )) && stdout(&approved)
            .trim_end()
            .ends_with(&format!(" UTC · the token is in {token_file}")),
        "approve said something else"
    );
    // A refused approval (an id of the right form that nobody asked for) leaves no file.
    let none = format!("{DIR}/none");
    cli_with_token(1, &["approve", "a1", "--by", "김철수", "--out", &none]).await;
    let gone = exec(None, &["test", "-e", &none]).await;
    assert_eq!(gone.status.code(), Some(1), "{none} was left behind");

    let call_id = new_call_id("e2e-cli").unwrap_or_else(|error| panic!("{error}"));
    let paid = exec(
        None,
        &[
            "budeul-browser",
            "act",
            "--call-id",
            call_id.as_str(),
            "--approval-file",
            &token_file,
            "click",
            &pay,
        ],
    )
    .await;
    // What is shown of the act has the token taken out, should the result hold it.
    let seen = shown(&paid).replace(&approval, "<the approval token>");
    assert!(
        !stdout(&paid).contains(&approval),
        "the act's result holds the token: {seen}"
    );
    assert_eq!(paid.status.code(), Some(0), "{seen}");
    s.sees("결제가 완료되었습니다").await;
    // A used approval waits no more.
    let waits = cli(0, &["approvals"]).await;
    assert!(
        !stdout(&waits)
            .lines()
            .any(|line| line.starts_with(&format!("{id} "))),
        "{}",
        shown(&waits)
    );
    call_id
}

/// trace shows what the act did and saves its pictures; screenshot saves the page.
async fn trace_and_screenshot(call_id: &CallId) {
    let (before, after) = (format!("{DIR}/before.jpg"), format!("{DIR}/after.jpg"));
    let trace = cli(
        0,
        &[
            "trace",
            call_id.as_str(),
            "--before",
            &before,
            "--after",
            &after,
        ],
    )
    .await;
    let text = stdout(&trace);
    assert!(
        text.starts_with(&format!("[trace] act {call_id}"))
            && text.contains("\nfrom http://127.0.0.1:18080/guard/shop/checkout.html\n")
            && text.contains("\nto   http://127.0.0.1:18080/guard/shop/order-complete.html"),
        "{}",
        shown(&trace)
    );
    for picture in [&before, &after] {
        let (_, bytes) = written(picture).await;
        assert!(
            bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
            "{picture} is not a JPEG"
        );
    }
    let page = format!("{DIR}/page.jpg");
    cli(0, &["screenshot", "--out", &page]).await;
    assert!(
        written(&page).await.1.starts_with(&[0xFF, 0xD8, 0xFF]),
        "{page} is not a JPEG"
    );
}

/// state, control take and release, and events that see the take.
async fn take_and_hand_back() {
    let state = cli(0, &["state"]).await;
    assert!(
        stdout(&state).starts_with("control    agent since "),
        "{}",
        shown(&state)
    );
    let mut events = Command::new("podman")
        .args(["exec", &container(), "budeul-browser", "events"])
        .args(["--until", "control_changed", "--timeout", "20"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap_or_else(|error| panic!("cannot run podman: {error}"));
    let mut said = BufReader::new(events.stderr.take().expect("stderr")).lines();
    let subscribed = tokio::time::timeout(Duration::from_secs(10), said.next_line())
        .await
        .expect("events said nothing within 10 s")
        .expect("events' stderr")
        .unwrap_or_default();
    assert!(
        subscribed.starts_with("budeul-browser: subscribed to the events of "),
        "{subscribed}"
    );
    let held = cli(0, &["control", "take", "--by", "김철수"]).await;
    assert!(
        stdout(&held).starts_with("control    human, held by 김철수 since "),
        "{}",
        shown(&held)
    );
    let seen = tokio::time::timeout(Duration::from_secs(10), events.wait_with_output())
        .await
        .expect("events did not stop at the first control change")
        .unwrap_or_else(|error| panic!("events: {error}"));
    assert_eq!(seen.status.code(), Some(0), "{}", shown(&seen));
    assert!(
        stdout(&seen).contains(" control_changed agent -> human by 김철수 ("),
        "{}",
        shown(&seen)
    );
    let again = cli(1, &["control", "take", "--by", "박영희"]).await;
    assert!(
        String::from_utf8_lossy(&again.stderr).contains("has the browser already"),
        "{}",
        shown(&again)
    );
    let back = cli(0, &["control", "release", "--by", "김철수", "--note", "끝"]).await;
    assert!(
        stdout(&back).starts_with("control    agent since "),
        "{}",
        shown(&back)
    );
    let quiet = cli(1, &["events", "--timeout", "1"]).await;
    assert_eq!(stdout(&quiet), "", "{}", shown(&quiet));
}

/// live-token to a private file, and alone on stdout; live-token revoke.
async fn live_tokens() {
    let live_file = format!("{DIR}/live");
    let to_file = cli_with_token(
        0,
        &[
            "live-token",
            "viewer",
            "--label",
            "보는 사람",
            "--ttl",
            "60",
            "--out",
            &live_file,
        ],
    )
    .await;
    let (file_mode, file_bytes) = written(&live_file).await;
    let kept = secret(&file_bytes);
    assert!(kept.len() >= 32, "not a live token");
    assert_eq!(file_mode, "600 browser");
    assert!(
        !stdout(&to_file).contains(&kept),
        "live-token --out printed the token"
    );
    assert!(
        stdout(&to_file).contains(" · viewer · \"보는 사람\" · opens connections until ")
            && stdout(&to_file)
                .trim_end()
                .ends_with(&format!(" UTC · the token is in {live_file}")),
        "live-token said something else"
    );
    // `live-token revoke ID` takes it back: once, and with the id alone.
    let id = stdout(&to_file)
        .strip_prefix("live token ")
        .and_then(|rest| rest.split(' ').next())
        .map(str::to_owned)
        .expect("the live token's id");
    cli(2, &["live-token", "revoke", &id, "--label", "보는 사람"]).await;
    let revoked = cli(0, &["live-token", "revoke", &id]).await;
    assert!(
        stdout(&revoked).starts_with(&format!("revoked live token {id}\n")),
        "{}",
        shown(&revoked)
    );
    cli(1, &["live-token", "revoke", &id]).await;
    let printed = cli_with_token(
        0,
        &[
            "live-token",
            "viewer",
            "--label",
            "보는 사람",
            "--ttl",
            "60",
        ],
    )
    .await;
    let alone = stdout(&printed);
    assert!(
        alone.lines().count() == 1 && alone.trim_end().len() >= 32 && alone.trim_end() != kept,
        "stdout is not one new token"
    );
    assert!(
        !String::from_utf8_lossy(&printed.stderr).contains(alone.trim_end()),
        "the token went to stderr too"
    );
}
