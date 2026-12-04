//! A page that sends the browser to an address `goto` refuses: a link, a script, an automatic
//! navigation, a frame, a redirect, and a host name that resolves to such an address. Each
//! ends with the tab on `about:blank` (or the frame not shown), and what the refused address
//! answered appears in no result. The refused address is the container's own non-loopback
//! address on the daemon's port, which answers `/readyz` with `"browser":"running"`.

use nb_api::ErrorCode;
use nb_api::tools::{ActData, PageEvent};
use nb_e2e::{Reply, Session, a};
use serde_json::{Value, json};

use crate::{container, exec, page, strings};

/// The container's address on its own network, which no setting lets `goto` open.
async fn inside() -> String {
    let output = tokio::process::Command::new("podman")
        .args([
            "container",
            "inspect",
            "--format",
            "{{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}",
            &container(),
        ])
        .output()
        .await
        .expect("podman runs");
    let addresses = String::from_utf8_lossy(&output.stdout);
    let address = addresses
        .split_whitespace()
        .next()
        .unwrap_or_else(|| panic!("the container has no address: {addresses:?}"));
    format!("http://{address}:7310/readyz")
}

/// Fails when what the refused address answered is anywhere in the answer.
fn shows_nothing_of_it(what: &str, raw: &Value) {
    strings(raw, &mut |value| {
        assert!(
            !value.contains("\"browser\":\"running\"") && !value.contains("browser\": \"running"),
            "{what} shows the refused page: {value}"
        );
    });
}

/// Checks that the act ended `blocked_url` with the tab on `about:blank` and said so.
fn blocked(reply: &Reply<ActData>, to: &str) {
    reply.failed(ErrorCode::BlockedUrl);
    shows_nothing_of_it("the act", &reply.raw);
    let data = reply.data();
    assert_eq!(page(data).url, "about:blank", "{}", reply.text());
    assert!(
        data.events
            .iter()
            .any(|event| matches!(event, PageEvent::Blocked { url, .. } if url.starts_with(to))),
        "no blocked event for {to}: {:#?}",
        data.events
    );
    assert!(
        reply.text().contains("shows about:blank instead"),
        "{}",
        reply.text()
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_link_or_a_script_to_a_refused_address_leaves_the_tab_blank() {
    let to = inside().await;
    let start = a(&format!("/nav/goes-inside.html?to={to}"));
    let s = Session::open(&start).await;
    // The step itself refuses the address.
    s.steps(json!([{"do": "goto", "url": to}]))
        .await
        .failed(ErrorCode::BlockedUrl);
    for (role, name) in [
        ("link", "안쪽 주소로 가는 링크"),
        ("button", "스크립트로 이동"),
    ] {
        s.goto(&start).await;
        let target = s.ref_of(role, name).await;
        let went = s
            .act(json!({"steps": [{"do": "click", "ref": target}]}))
            .await;
        blocked(&went, &to);
        let shot = s.snapshot(json!({"mode": "full"})).await;
        shows_nothing_of_it("the snapshot after", &shot.raw);
        assert!(
            shot.ok()
                .notes
                .iter()
                .any(|note| note.contains("shows about:blank instead")),
            "{name}: the snapshot does not say why the tab is blank"
        );
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_page_that_goes_to_a_refused_address_by_itself_is_stopped() {
    let to = inside().await;
    let s = Session::open("/index.html").await;
    let went = s
        .act(json!({
            "steps": [{"do": "goto", "url": a(&format!("/nav/goes-inside.html?auto=1&to={to}"))}],
            "until": {"url": "about:blank"}
        }))
        .await;
    shows_nothing_of_it("the act", &went.raw);
    let shot = s.snapshot(json!({"mode": "full"})).await;
    shows_nothing_of_it("the snapshot", &shot.raw);
    let data = shot.ok();
    assert_eq!(data.page.url, "about:blank");
    assert!(
        data.notes.iter().any(|note| note.contains(&to)),
        "{:#?}",
        data.notes
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_frame_on_a_refused_address_is_not_shown() {
    let to = inside().await;
    let s = Session::open(&a(&format!("/nav/goes-inside.html?frame=1&to={to}"))).await;
    s.sees("프레임을 넣었습니다").await;
    let shot = s.snapshot(json!({"mode": "full"})).await;
    shows_nothing_of_it("the snapshot", &shot.raw);
    let text = shot.text().to_owned();
    let line = text
        .lines()
        .find(|line| line.contains("iframe") && line.contains("안쪽 주소 프레임"))
        .unwrap_or_else(|| panic!("no line for the frame in:\n{text}"));
    assert!(
        line.ends_with("[not shown: this browser does not open its address]"),
        "{line}"
    );
    for read in [
        s.extract(json!({"what": "text"})).await.raw,
        s.call::<Value>(nb_api::ToolName::Find, json!({"text": "running"}))
            .await
            .raw,
    ] {
        shows_nothing_of_it("a read", &read);
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_redirect_to_a_refused_address_leaves_the_tab_blank() {
    let to = inside().await;
    let s = Session::open("/index.html").await;
    let went = s
        .act(json!({"steps": [{"do": "goto", "url": a(&format!("/away?to={to}"))}]}))
        .await;
    blocked(&went, &to);
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_name_that_resolves_to_a_refused_address_is_judged_by_its_answer() {
    let to = inside().await;
    let host = to
        .trim_start_matches("http://")
        .split(':')
        .next()
        .expect("an address")
        .to_owned();
    // Only inside this container, which scripts/e2e.sh removes afterwards.
    let added = exec(
        Some("0:0"),
        &[
            "sh",
            "-c",
            &format!("echo '{host} nb-inside.test' >> /etc/hosts"),
        ],
    )
    .await;
    assert!(added.status.success(), "{added:?}");
    let s = Session::open("/index.html").await;
    let went = s
        .act(json!({"steps": [{"do": "goto", "url": "http://nb-inside.test:7310/readyz"}]}))
        .await;
    blocked(&went, "http://nb-inside.test:7310/");
    let message = &went.response.error.as_ref().expect("an error").message;
    assert!(message.contains("it was answered by"), "{message}");
}
