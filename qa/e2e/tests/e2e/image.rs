//! The image as the browser runs in it: Chromium runs as the daemon's user with its sandbox on,
//! nothing listens on TCP but the daemon (and, in this test, the fixture server), the daemon
//! stays small, `/v1/info` names Chromium's version, and a page sees the language, time zone,
//! WebGL and screen the image sets (browser/environment.html). The fonts are there for Korean
//! and emoji.

use std::collections::BTreeSet;

use nb_api::info::InfoResponse;
use nb_e2e::{Session, env};

use crate::exec;

/// `GET /v1/info` with the control token.
async fn info() -> InfoResponse {
    let answer = env()
        .control
        .get("/v1/info")
        .await
        .unwrap_or_else(|error| panic!("GET /v1/info: {error}"));
    serde_json::from_slice(&answer.body).unwrap_or_else(|error| panic!("GET /v1/info: {error}"))
}

/// What a shell script prints, run as the image's user (the daemon's) in the container.
async fn shell(script: &str) -> String {
    let output = exec(None, &["sh", "-c", script]).await;
    assert!(
        output.status.success(),
        "{script}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// One line per renderer process: its pid, its seccomp mode and how many PID namespaces it has
/// a pid in (`NSpid` lists one per namespace, from the container's down). The bracket keeps
/// the pattern from matching this script's own shell, whose command line holds it.
const RENDERERS: &str = r#"
    for p in /proc/[0-9]*; do
      tr '\0' ' ' <"$p/cmdline" 2>/dev/null | grep -q -- '--type=[r]enderer' || continue
      echo "${p#/proc/} seccomp=$(sed -n 's/^Seccomp:[[:space:]]*//p' "$p/status") nspids=$(sed -n 's/^NSpid:[[:space:]]*//p' "$p/status" | wc -w)"
    done
"#;

/// Chromium runs as the daemon's user and without `--no-sandbox`, and every renderer runs
/// under seccomp-BPF (mode 2) in a PID namespace of its own: the two layers `chrome://sandbox`
/// shows, read from /proc.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn chromium_runs_as_the_daemons_user_with_its_sandbox_on() {
    let _s = Session::open("/index.html").await;
    let pid = info().await.browser.pid.expect("the browser's pid");
    let uid = shell(&format!(
        "sed -n 's/^Uid:[[:space:]]*\\([0-9]*\\).*/\\1/p' /proc/{pid}/status"
    ))
    .await;
    assert_eq!(uid.trim(), "1000", "Chromium's uid");
    let command = shell(&format!("tr '\\0' ' ' </proc/{pid}/cmdline")).await;
    assert!(!command.contains("--no-sandbox"), "{command}");
    let renderers = shell(RENDERERS).await;
    println!("renderers:\n{renderers}");
    assert!(!renderers.trim().is_empty(), "no renderer process found");
    for line in renderers.lines() {
        let nspids: usize = line
            .rsplit("nspids=")
            .next()
            .and_then(|n| n.trim().parse().ok())
            .unwrap_or_default();
        assert!(
            line.contains(" seccomp=2 ") && nspids >= 2,
            "a renderer outside the sandbox: {line}"
        );
    }
}

/// Nothing listens on TCP but the daemon (7310) and the fixture server (18080 and 18081): no
/// DevTools port, no VNC port.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn nothing_listens_on_tcp_but_the_daemon_and_the_fixture_server() {
    let _s = Session::open("/index.html").await;
    let tables = shell("cat /proc/net/tcp /proc/net/tcp6").await;
    // Each row: sl, local address (hex address:hex port), remote address, state (0A: LISTEN).
    let listening: BTreeSet<u16> = tables
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let local = fields.nth(1)?;
            (fields.nth(1)? == "0A").then_some(())?;
            u16::from_str_radix(local.rsplit(':').next()?, 16).ok()
        })
        .collect();
    assert_eq!(listening, BTreeSet::from([7310, 18080, 18081]), "{tables}");
}

/// The daemon's resident memory after the cases before this one, as /proc says it.
const DAEMON_RSS: &str = r#"
    for p in /proc/[0-9]*; do
      [ "$(cat "$p/comm" 2>/dev/null)" = budeul-browserd ] &&
        sed -n 's/^VmRSS:[[:space:]]*\([0-9]*\) kB/\1/p' "$p/status"
    done; true
"#;

/// `/v1/info` names the Chromium it drives, and the daemon stays under 30 MiB resident.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_daemon_names_chromium_s_version_and_stays_under_30_mib() {
    let _s = Session::open("/index.html").await;
    let version = info().await.browser.version.expect("the browser's version");
    assert!(version.product.starts_with("Chrome/"), "{version:?}");
    let rss = shell(DAEMON_RSS).await;
    let kib: u64 = rss
        .trim()
        .parse()
        .unwrap_or_else(|error| panic!("the daemon's VmRSS {rss:?}: {error}"));
    println!("{}, daemon RSS {kib} KiB", version.product);
    assert!(kib < 30 * 1024, "the daemon holds {kib} KiB");
}

/// The value the page shows after `term` in its definition list: the line after the term's.
fn value_of(text: &str, term: &str) -> String {
    let quoted = format!("\"{term}\"");
    let mut lines = text.lines().map(str::trim);
    let line = lines
        .find(|line| line.ends_with(&quoted) || line.trim_start_matches("- ") == term)
        .and_then(|_| lines.next())
        .unwrap_or_else(|| panic!("no {term:?} on the page:\n{text}"));
    match (line.find('"'), line.rfind('"')) {
        (Some(start), Some(end)) if start < end => line[start + 1..end].to_owned(),
        _ => line.trim_start_matches("- ").to_owned(),
    }
}

/// What a page sees of the browser: Korean first, Seoul's time zone, WebGL, and a window as
/// wide as the 1280x800 screen.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_page_sees_korean_seoul_time_webgl_and_the_whole_screen_width() {
    let s = Session::open("/browser/environment.html").await;
    s.sees("처음 읽었습니다").await;
    let text = s.page_text().await;
    let value = |term| value_of(&text, term);
    assert_eq!(value("navigator.language"), "ko-KR", "{text}");
    assert!(
        value("navigator.languages").starts_with("ko-KR, ko"),
        "{text}"
    );
    assert_eq!(value("시간대"), "Asia/Seoul", "{text}");
    assert_eq!(value("WebGL"), "사용 가능", "{text}");
    assert_eq!(value("화면 크기"), "1280x800", "{text}");
    assert!(value("창 안쪽 크기").starts_with("1280x"), "{text}");
    println!("WebGL renderer: {}", value("WebGL 렌더러"));
}

/// Fonts for Korean and for emoji are installed.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn korean_and_emoji_fonts_are_installed() {
    let korean = shell("fc-list :lang=ko family").await;
    assert!(!korean.trim().is_empty(), "no font for Korean");
    let all = shell("fc-list : family").await;
    assert!(
        all.lines().any(|family| family.contains("Emoji")),
        "no emoji font:\n{all}"
    );
}
