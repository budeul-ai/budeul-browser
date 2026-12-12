//! Timing regressions for native tab creation and cancellation of stale captures.

use std::time::Duration;

use nb_api::{TabId, ToolName};
use nb_cdp::fake::{Answer, FakeBrowser, FakeEvent};
use nb_cdp::{CdpError, CdpOptions};
use serde_json::json;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use super::DesktopDialog;
use super::tests::{send, workspace};
use crate::testkit::{Recorded, settle};
use crate::{AgentOnly, Cancel, Counters, Driver, Options};

#[tokio::test(start_paused = true)]
async fn desktop_attach_waits_for_a_usable_first_tab_or_a_disconnect() {
    for close in [false, true] {
        let driver = Driver::new(
            Options {
                desktop: true,
                ..Options::default()
            },
            std::sync::Arc::new(AgentOnly),
            Counters::default(),
        );
        let (cdp, browser) = FakeBrowser::connect(&CdpOptions::default());
        browser.answer_the_rest(Answer::Result(json!({})));
        let attach = driver.attach(&cdp);
        tokio::pin!(attach);
        let short = Duration::from_millis(50);
        assert!(timeout(short, &mut attach).await.is_err());
        // A client with an already-open tunnel can reach the HTTP listener
        // before the desktop launcher has finished opening this profile.
        let cancel = Cancel::new();
        let tool = driver.inner.enter(ToolName::Snapshot, &cancel);
        tokio::pin!(tool);
        assert!(timeout(short, &mut tool).await.is_err());
        if close {
            browser.close();
            assert!(matches!(
                timeout(short, &mut attach).await.unwrap(),
                Err(CdpError::Closed)
            ));
            continue;
        }
        browser.emit(
            None,
            "Target.attachedToTarget",
            json!({
                "sessionId":"page","waitingForDebugger":false,
                "targetInfo":{"targetId":"first","type":"page","url":"","title":""}
            }),
        );
        assert!(timeout(short, &mut attach).await.is_err());
        browser.emit(
            Some("page"),
            "Page.frameNavigated",
            json!({
                "frame":{"id":"first","loaderId":"restore","url":"https://example.org/"}
            }),
        );
        timeout(short, &mut attach).await.unwrap().unwrap();
        let _turn = timeout(short, &mut tool).await.unwrap().unwrap();
        assert!(driver.tabs()[0].active);
    }
}

/// Let the waiter subscribe before triggering the event. A stale check only
/// after the screenshot returns cannot wake this future.
async fn waiting(r: &Recorded) -> JoinHandle<Option<DesktopDialog>> {
    let driver = r.driver.clone();
    let target = driver.tabs().into_iter().find(|tab| tab.active).unwrap();
    let doc = driver.desktop_document(target.id).unwrap();
    let task = tokio::spawn(async move {
        driver
            .wait_desktop_frame_change(target.id, doc, &target.url)
            .await
    });
    settle().await;
    assert!(!task.is_finished());
    task
}

async fn interrupted(task: JoinHandle<Option<DesktopDialog>>) -> Option<DesktopDialog> {
    timeout(Duration::from_millis(100), task)
        .await
        .expect("the old frame must be abandoned before the screenshot times out")
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn new_tab_waits_for_the_internal_document_then_wakes_the_previous_capture() {
    let r = workspace().await;
    let capture = waiting(&r).await;
    let session = Some("new");
    r.browser.answer_after(
        "Target.createTarget",
        vec![
            FakeEvent::new(
                None,
                "Target.attachedToTarget",
                json!({
                    "sessionId":"new", "waitingForDebugger":true,
                    "targetInfo":{"targetId":"new", "type":"page","url":"","title":""}
                }),
            ),
            FakeEvent::new(
                session,
                "Page.frameNavigated",
                json!({
                    "frame":{"id":"new","loaderId":"initial","url":"about:blank"}
                }),
            ),
        ],
        Answer::Result(json!({"targetId":"new"})),
    );
    let open = send(&r, json!({"op":"new","tab":"t1"}));
    tokio::pin!(open);
    // The Linux target reports ready while the initial blank document is still showing.
    assert!(timeout(Duration::from_millis(50), &mut open).await.is_err());
    assert!(r.driver.inner.lock().tabs[&TabId(2)].ready);
    assert!(!capture.is_finished());
    r.browser.emit(
        session,
        "Page.frameNavigated",
        json!({
            "frame":{"id":"new", "loaderId":"internal", "url":"chrome://new-tab-page-third-party/"}
        }),
    );
    open.await.unwrap();
    assert!(interrupted(capture).await.is_none());
    let tabs = r.driver.tabs();
    assert!(tabs[1].active && tabs[1].is_new_tab_page());
}

#[tokio::test(start_paused = true)]
async fn a_reload_or_a_same_document_route_interrupts_an_old_capture() {
    let r = workspace().await;
    let capture = waiting(&r).await;
    let original = r.driver.tabs()[0].url.clone();
    r.browser.emit(
        Some("page"),
        "Page.frameNavigated",
        json!({
            "frame":{"id": r.frame(), "loaderId":"new-loader", "url":original}
        }),
    );
    assert!(interrupted(capture).await.is_none());
    let capture = waiting(&r).await;
    r.browser.emit(
        Some("page"),
        "Page.navigatedWithinDocument",
        json!({
            "frameId":r.frame(), "url":format!("{original}#route")
        }),
    );
    assert!(interrupted(capture).await.is_none());
}

#[tokio::test(start_paused = true)]
async fn only_return_a_dialog_while_the_requested_document_is_current() {
    let r = workspace().await;
    let capture = waiting(&r).await;
    r.browser.emit(
        Some("page"),
        "Page.javascriptDialogOpening",
        json!({
            "type":"alert", "message":"Check the screen"
        }),
    );
    assert_eq!(
        interrupted(capture).await.unwrap().message,
        "Check the screen"
    );
    let tab = TabId(1);
    let doc = r.driver.desktop_document(tab).unwrap();
    let url = &r.driver.tabs()[0].url;
    assert!(
        r.driver
            .wait_desktop_frame_change(tab, doc + 1, url)
            .await
            .is_none()
    );
    assert!(
        r.driver
            .wait_desktop_frame_change(tab, doc, "about:blank")
            .await
            .is_none()
    );
}
