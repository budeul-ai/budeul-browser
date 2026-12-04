//! The browser's managed policy (image/chromium-policy.json), seen by the agent and through the
//! live view: fullscreen is never entered, whether a page asks for it after a click of the agent
//! or of a person or the person presses F11 (Chromium leaves the page's request unanswered
//! rather than refusing it); and a person who types a `file://`, `view-source:`, `chrome://`,
//! `devtools://` or `chrome-untrusted://` address into the address bar gets the browser's block
//! page, not the file, the source or the browser's own page. The agent cannot ask for these
//! addresses at all (api.rs).

use std::time::Duration;

use nb_api::control::LiveRole;
use nb_e2e::Session;
use nb_e2e::control::{self, LiveToken, live_token, take_with};
use nb_e2e::live::{CONTROL_L, F11, RETURN, Rfb};

use serde_json::json;

use crate::exec;

/// The browser's fullscreen would make the page as tall as the screen: the window is 1280 by
/// 800 and the browser's bars take the rest of the height.
const PAGE_SIZE: &str = "창 크기: 1280x";

/// The page's own size line, `창 크기: WxH`, once the page shows one.
async fn size_of(s: &Session) -> String {
    s.sees(PAGE_SIZE).await;
    let text = s.page_text().await;
    text.lines()
        .find_map(|line| {
            let at = line.find(PAGE_SIZE)?;
            Some(line[at..].split('"').next().unwrap_or_default().to_owned())
        })
        .unwrap_or_else(|| panic!("no size line on the page:\n{text}"))
}

/// A controller link for `by`, its connection, and the browser taken with it.
async fn person_takes(by: &str) -> (LiveToken, Rfb) {
    let controller = live_token(LiveRole::Controller, by, None).await;
    let person = Rfb::open(controller.token()).await;
    take_with(&controller).await;
    (controller, person)
}

async fn hand_back(controller: &LiveToken) {
    control::control_with(&controller.bearer, "release", &json!({}))
        .await
        .unwrap_or_else(|refusal| panic!("release: {refusal:?}"));
}

/// What the page says of its request, once it has an answer or has waited 2 s for one; then,
/// a second later, that nothing changed since: no `fullscreenchange`, the same size, and no
/// late `들어감`.
async fn not_entered(s: &Session, before: &str, whose: &str) {
    s.sees("전체 화면: 들어가지 않음").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let text = s.page_text().await;
    assert!(
        text.contains("전체 화면 바뀜: 0") && !text.contains("전체 화면: 들어감"),
        "{whose}:\n{text}"
    );
    assert_eq!(size_of(s).await, before, "{whose}");
    let said = text
        .lines()
        .find(|line| line.contains("전체 화면: 들어가지 않음"))
        .unwrap_or_default();
    println!("{whose}: {}", said.trim());
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn fullscreen_is_never_entered_by_the_agent_or_a_person() {
    let s = Session::open("/browser/fullscreen.html").await;
    // The API is there (`document.fullscreenEnabled` is true under the policy too); asking
    // is what the policy refuses.
    s.sees("fullscreenEnabled: true").await;
    let before = size_of(&s).await;
    s.click("button", "전체 화면").await;
    not_entered(&s, &before, "after the agent's click").await;
    drop(s);

    let s = Session::open("/browser/fullscreen.html").await;
    let at = s.point("단추 위치: ").await;
    let (controller, mut person) = person_takes("김철수").await;
    person.click(at.0, at.1).await;
    person.round_trip().await;
    // F11 is the browser's own fullscreen, for the whole window.
    person.chord(&[F11]).await;
    person.round_trip().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    hand_back(&controller).await;
    not_entered(&s, &before, "after the person's click and F11").await;
}

/// Types `address` into the address bar as a person does and lets the browser go there.
async fn person_goes_to(person: &mut Rfb, address: &str) {
    person.chord(&[CONTROL_L, u32::from('l')]).await;
    person.round_trip().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    person.type_ascii(address).await;
    person.chord(&[RETURN]).await;
    person.round_trip().await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_person_who_types_a_blocked_address_gets_the_block_page() {
    let hostname = exec(None, &["cat", "/etc/hostname"]).await;
    let hostname = String::from_utf8_lossy(&hostname.stdout).trim().to_owned();
    assert!(!hostname.is_empty(), "the container has no /etc/hostname");
    let source = format!("view-source:{}", nb_e2e::a("/browser/fullscreen.html"));
    for address in [
        "file:///etc/hostname",
        source.as_str(),
        "chrome://settings",
        "chrome://version",
        "devtools://devtools/bundled/inspector.html",
        "chrome-untrusted://terminal",
    ] {
        let s = Session::open("/browser/fullscreen.html").await;
        let (controller, mut person) = person_takes("김철수").await;
        person_goes_to(&mut person, address).await;
        hand_back(&controller).await;
        // The browser's block page stands in the tab, under its error address, once the
        // navigation the person started has ended.
        let text = s
            .page_when(&format!("block page for {address}"), |text| {
                (text.contains("· chrome-error://chromewebdata/ ·")
                    && text
                        .lines()
                        .any(|line| line.contains("- heading \"") && line.contains("차단")))
                .then(|| text.to_owned())
            })
            .await;
        let heading = text.lines().find(|line| line.contains("- heading \""));
        println!("{address}: {}", heading.unwrap_or_default().trim());
        assert!(
            !text.contains(&hostname),
            "{address}: the file is shown:\n{text}"
        );
        assert!(
            !text.contains("requestFullscreen"),
            "{address}: the source is shown:\n{text}"
        );
        let state = control::state().await;
        assert!(
            state.tabs.iter().all(|tab| !tab.url.starts_with(address)),
            "{address}: {:?}",
            state.tabs
        );
        drop(s);
    }
}
