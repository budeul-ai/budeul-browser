//! Restarts of the container on the same volume: browser/cookies.html and its tab across a clean
//! stop (the daemon closes Chromium, which exits 0) and across a kill, the call journal across a
//! kill, a stop with calls running, waiting and half sent, and the control state and approvals,
//! which a restart forgets. Its own test binary, which `scripts/e2e.sh` runs after the others.

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use nb_api::control::ControlState;
use nb_api::tools::ActData;
use nb_api::{ErrorCode, ToolName};
use nb_cli::reply::new_call_id;
use nb_e2e::{Session, a, control, env};
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::process::Command;

async fn run(program: &Path, args: &[&str]) {
    let status = Command::new(program)
        .args(args)
        .status()
        .await
        .unwrap_or_else(|error| panic!("cannot run {}: {error}", program.display()));
    assert!(status.success(), "{} {args:?}: {status}", program.display());
}

fn container() -> String {
    env()
        .container
        .clone()
        .expect("BUDEUL_BROWSER_E2E_CONTAINER names the container to restart")
}

/// The container's log, from every start it had.
async fn logs(container: &str) -> String {
    let logs = Command::new("podman")
        .args(["logs", container])
        .output()
        .await
        .unwrap_or_else(|error| panic!("cannot run podman logs: {error}"));
    format!(
        "{}{}",
        String::from_utf8_lossy(&logs.stdout),
        String::from_utf8_lossy(&logs.stderr)
    )
}

/// How many times the log says the daemon stopped.
fn stopped(logs: &str) -> usize {
    logs.lines().filter(|line| line.contains("stopped")).count()
}

/// Starts the stopped container again, with the fixture server.
async fn start(container: &str) {
    run(Path::new("podman"), &["start", container]).await;
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fixture.sh");
    run(&fixture, &["--restart", container]).await;
}

/// Checks that the container's last stop ended with exit code 0: the daemon stopped by itself
/// within podman's grace, not killed.
async fn exited_cleanly(container: &str) {
    let code = Command::new("podman")
        .args(["inspect", "--format", "{{.State.ExitCode}}", container])
        .output()
        .await
        .unwrap_or_else(|error| panic!("cannot run podman inspect: {error}"));
    assert_eq!(
        String::from_utf8_lossy(&code.stdout).trim(),
        "0",
        "the container's exit code"
    );
}

/// `podman stop` with a 30 s grace, which the daemon ends within with exit code 0.
async fn stop(container: &str) {
    run(Path::new("podman"), &["stop", "--time", "30", container]).await;
    exited_cleanly(container).await;
}

/// Clears both cookies of browser/cookies.html, then sets them again: `nb_persist` for a year
/// and `nb_session` for the session. The tab stays open on the page.
async fn set_cookies() {
    let s = Session::open("/browser/cookies.html").await;
    s.click("button", "쿠키 지우기").await;
    s.sees("쿠키를 지웠습니다: nb_persist, nb_session").await;
    s.click("button", "영구 쿠키 설정").await;
    s.sees("쿠키를 설정했습니다: nb_persist=keep (max_age 31536000)")
        .await;
    s.click("button", "세션 쿠키 설정").await;
    s.sees("쿠키를 설정했습니다: nb_session=temp (세션)").await;
}

/// After a restart: the tab on browser/cookies.html came back and both cookies are there.
async fn cookies_came_back() {
    env().wait_ready(Duration::from_secs(60)).await;
    control::restored(&a("/browser/cookies.html")).await;
    let s = Session::open("/cookie/list").await;
    s.sees("nb_persist=keep").await;
    s.sees("nb_session=temp").await;
    s.sees("쿠키 수: 2").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_call_cut_off_by_a_kill_is_not_done_again_after_the_restart() {
    let container = container();
    let s = Session::open("/guard/search.html").await;
    let more = s.ref_of("button", "더보기").await;
    let call_id = new_call_id("e2e-killed").unwrap();
    let arguments = json!({
        "steps": [{"do": "wait", "ms": 8_000}, {"do": "click", "ref": more}],
        "observe": "none"
    });
    // The call loses its connection when the container dies; its answer does not matter.
    let call = env()
        .agent
        .call_tool(ToolName::Act, call_id.clone(), "e2e", arguments.clone());
    let kill = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        run(
            Path::new("podman"),
            &["kill", "--signal", "KILL", &container],
        )
        .await;
    };
    let (_, ()) = tokio::join!(call, kill);
    drop(s);
    start(&container).await;

    // The journal has the call's start and no result, so the same call is refused, not run.
    let s = Session::open("/guard/search.html").await;
    s.call_as::<ActData>(call_id, ToolName::Act, arguments)
        .await
        .failed(ErrorCode::BrowserRestarted);
    // A ref given before the kill is stale, not unknown and not someone else's: the ref
    // counter goes on above the refs of before, even after a kill.
    let again = s.ref_of("button", "더보기").await;
    assert!(
        again.0 > more.0,
        "{again} was given out before the kill as well ({more})"
    );
    s.steps(json!([{"do": "click", "ref": more}]))
        .await
        .failed(ErrorCode::StaleRef);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn cookies_survive_a_clean_restart() {
    let container = container();
    set_cookies().await;
    stop(&container).await;
    start(&container).await;
    // A clean stop keeps session cookies too (session restore is on).
    cookies_came_back().await;
}

/// Chromium writes its cookies to the profile within 30 s of a change, so a kill of the whole
/// container 35 s after a sign-in loses none of them.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn cookies_set_35_s_before_a_kill_survive_it() {
    let container = container();
    set_cookies().await;
    tokio::time::sleep(Duration::from_secs(35)).await;
    run(
        Path::new("podman"),
        &["kill", "--signal", "KILL", &container],
    )
    .await;
    start(&container).await;
    cookies_came_back().await;
}

/// `podman stop` while one call waits 9 s and three more wait for the browser, and
/// while one client has sent half a head over TCP and another half a body on the agent socket.
/// Every call is told it was cancelled, the stop takes seconds, not the calls' 36 s or the
/// body's 10 s limit, and after the start the tab and ref numbers go on above the old ones.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_stop_cancels_the_calls_and_closes_half_sent_requests_within_seconds() {
    let container = container();
    let stopped_before = stopped(&logs(&container).await);
    let s = Session::open("/guard/search.html").await;
    let tab = s.tab();
    let more = s.ref_of("button", "더보기").await;

    let mut half_head = TcpStream::connect(&env().address)
        .await
        .unwrap_or_else(|error| panic!("cannot connect: {error}"));
    half_head
        .write_all(b"POST /v1/tools/act HTTP/1.1\r\nHost: e2e\r\n")
        .await
        .unwrap_or_else(|error| panic!("cannot write half a head: {error}"));
    let half_body = Command::new("podman")
        .args(["exec", "--user", "65534:65534", &container, "python3", "-c"])
        .args([include_str!("e2e/probes/http.py"), "half_body"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap_or_else(|error| panic!("cannot run podman exec: {error}"));

    let wait = json!({"steps": [{"do": "wait", "ms": 9_000}], "observe": "none"});
    let call = |n: u32| {
        let call_id = new_call_id(&format!("e2e-stop-{n}")).unwrap();
        s.call_as::<ActData>(call_id, ToolName::Act, wait.clone())
    };
    let stop = async {
        // One call is in its wait and three are queued behind it.
        tokio::time::sleep(Duration::from_secs(2)).await;
        let began = Instant::now();
        run(Path::new("podman"), &["stop", "--time", "30", &container]).await;
        began.elapsed()
    };
    let (first, second, third, fourth, took) =
        tokio::join!(call(1), call(2), call(3), call(4), stop);
    for reply in [first, second, third, fourth] {
        let error = reply.failed(ErrorCode::Cancelled);
        assert!(
            error.message.contains("the browser service is stopping"),
            "{error:?}"
        );
    }
    assert!(
        took < Duration::from_secs(10),
        "podman stop took {took:?} with four calls and two half-sent requests"
    );
    exited_cleanly(&container).await;
    drop(half_head);
    drop(half_body);
    let logs = logs(&container).await;
    assert!(
        stopped(&logs) > stopped_before,
        "the daemon's log does not say it stopped:\n{logs}"
    );
    drop(s);

    start(&container).await;
    let s = Session::open("/guard/search.html").await;
    assert!(
        s.tab().0 > tab.0,
        "{} was the number of a tab before the stop as well ({tab})",
        s.tab()
    );
    let again = s.ref_of("button", "더보기").await;
    assert!(
        again.0 > more.0,
        "{again} was given out before the stop ({more})"
    );
}

/// Who has the browser and what waits for a person live in memory. After a restart the
/// agent has the browser again and an approval id from before is unknown.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_restart_gives_the_browser_back_to_the_agent_and_forgets_approvals() {
    let container = container();
    let s = Session::open("/guard/shop/checkout.html").await;
    let agree = s
        .ref_of(
            "checkbox",
            "주문 내용을 확인했으며 결제에 동의합니다 (필수)",
        )
        .await;
    let pay = s.ref_of("button", "결제하기").await;
    let stopped = s
        .steps(json!([{"do": "check", "ref": agree}, {"do": "click", "ref": pay}]))
        .await;
    stopped.failed(ErrorCode::ApprovalRequired);
    let id = stopped.data().steps[1]
        .approval
        .as_ref()
        .and_then(|facts| facts.facts.approval_id)
        .expect("an approval id");
    assert_eq!(control::take("김철수").await.control, ControlState::Human);
    drop(s);

    stop(&container).await;
    start(&container).await;
    env().wait_ready(Duration::from_secs(60)).await;
    let state = control::state().await;
    assert_eq!(
        (state.control, state.holder, state.last_human),
        (ControlState::Agent, None, None)
    );
    let forgotten = control::approve_refused(id, "김철수").await;
    assert_eq!(
        (forgotten.status, forgotten.code),
        (404, ErrorCode::InvalidArgument)
    );
}
