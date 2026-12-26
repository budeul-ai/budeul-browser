use nb_api::TabId;
use serde_json::json;
use tokio::time::{Duration, Instant, sleep};

use super::{LifecycleEvent, PARSE_GRACE, STREAM_AFTER};
use crate::Cancel;
use crate::snapshot::Captured;
use crate::testkit::{Recorded, settle};

const URL: &str = "https://example.com/response";
const TAB: TabId = TabId(1);

async fn pending(tracked: bool) -> Recorded {
    let r = Recorded::open("form-post").await;
    r.browser.emit(
        Some("page"),
        "Page.frameStartedNavigating",
        json!({"frameId":r.frame(),"url":URL,"loaderId":"N","navigationType":"differentDocument"}),
    );
    if tracked {
        r.browser.emit(
            Some("page"),
            "Network.requestWillBeSent",
            json!({"frameId":r.frame(),"requestId":"N","loaderId":"N","type":"Document"}),
        );
    }
    settle().await;
    r
}

async fn commit(r: &Recorded, kind: &'static str) {
    r.browser.emit(
        Some("page"),
        "Page.frameNavigated",
        json!({"frame":{"id":r.frame(),"loaderId":"N","url":URL},"type":kind}),
    );
    settle().await;
}

fn read_at(r: &Recorded) -> Option<Instant> {
    let now = Instant::now();
    r.driver
        .inner
        .lock()
        .tabs
        .get_mut(&TAB)
        .unwrap()
        .wait_to_read(now + Duration::from_secs(10))
}

#[tokio::test(start_paused = true)]
async fn only_an_observed_pending_navigation_gets_a_parse_window() {
    let r = pending(true).await;
    commit(&r, "Navigation").await;
    assert_eq!(read_at(&r), None);
    for (kind, expected) in [
        ("Navigation", Some(PARSE_GRACE)),
        ("BackForwardCacheRestore", None),
    ] {
        let r = pending(false).await;
        let now = Instant::now();
        assert_eq!(read_at(&r), Some(now + Duration::from_secs(10)));
        commit(&r, kind).await;
        assert_eq!(read_at(&r), expected.map(|grace| now + grace));
    }
}

#[tokio::test(start_paused = true)]
async fn a_stream_is_bounded_from_commit_and_only_its_own_completion_shortens_the_wait() {
    let r = pending(true).await;
    assert!(read_at(&r).is_some());
    sleep(Duration::from_secs(23)).await;
    let committed = Instant::now();
    commit(&r, "Navigation").await;
    r.browser.emit(
        Some("page"),
        "Network.requestWillBeSent",
        json!({"frameId":r.frame(),"requestId":"A","loaderId":"N","type":"Image"}),
    );
    r.browser.emit(
        Some("page"),
        "Network.loadingFinished",
        json!({"requestId":"A"}),
    );
    r.browser.emit(
        Some("page"),
        "Page.navigatedWithinDocument",
        json!({"frameId":r.frame(),"url":format!("{URL}#1")}),
    );
    settle().await;
    assert!(
        !r.driver.inner.lock().tabs.get_mut(&TAB).unwrap().lifecycle(
            "other",
            &LifecycleEvent {
                frame_id: r.frame(),
                loader_id: "N",
                name: "DOMContentLoaded"
            },
        )
    );
    assert_eq!(read_at(&r), Some(committed + STREAM_AFTER));
    sleep(Duration::from_millis(210)).await;
    let finished = Instant::now();
    r.browser.emit(
        Some("page"),
        "Network.loadingFinished",
        json!({"requestId":"N"}),
    );
    settle().await;
    assert_eq!(read_at(&r), Some(finished + PARSE_GRACE));
    sleep(PARSE_GRACE).await;
    assert_eq!(read_at(&r), None);
    assert!(!r.driver.inner.lock().tabs[&TAB].loaded());
}

#[tokio::test(start_paused = true)]
async fn stop_failure_or_load_can_end_the_wait_without_a_dom_event() {
    for (event, params) in [
        ("Page.frameStoppedLoading", json!({})),
        (
            "Network.loadingFailed",
            json!({"requestId":"N","errorText":"net::ERR_ABORTED"}),
        ),
        ("Page.lifecycleEvent", json!({"name":"load","loaderId":"N"})),
    ] {
        let r = pending(true).await;
        assert!(read_at(&r).is_some());
        let committed = Instant::now();
        commit(&r, "Navigation").await;
        assert_eq!(read_at(&r), Some(committed + STREAM_AFTER));
        let mut params = params;
        params["frameId"] = json!(r.frame());
        r.browser.emit(Some("page"), event, params);
        settle().await;
        assert_eq!(read_at(&r), None, "{event}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_dialog_interrupts_the_read_and_parsing_does_not_mark_the_page_loaded() {
    let r = pending(true).await;
    assert!(read_at(&r).is_some());
    commit(&r, "Navigation").await;
    let now = Instant::now();
    let cancel = Cancel::new();
    let read = r.driver.inner.capture(TAB, &cancel, now + STREAM_AFTER);
    let (page, ()) = tokio::join!(read, async {
        sleep(Duration::from_millis(25)).await;
        r.browser.emit(
            Some("page"),
            "Page.javascriptDialogOpening",
            json!({"message":"Wait","type":"alert"}),
        );
    });
    assert!(matches!(page, Ok(Captured::Dialog)));
    assert_eq!(now.elapsed(), Duration::from_millis(25));
    assert_eq!(r.sent("DOMSnapshot.captureSnapshot"), 0);
    r.browser.emit(
        Some("page"),
        "Page.javascriptDialogClosed",
        json!({"result":true}),
    );
    r.browser.emit(
        Some("page"),
        "Page.lifecycleEvent",
        json!({"frameId":r.frame(),"loaderId":"N","name":"DOMContentLoaded"}),
    );
    settle().await;
    assert_eq!(read_at(&r), None);
    assert!(!r.driver.inner.lock().tabs[&TAB].loaded());
}

#[tokio::test(start_paused = true)]
async fn a_stream_can_be_cancelled_or_read_at_the_callers_original_deadline() {
    let r = pending(true).await;
    assert!(read_at(&r).is_some());
    let committed = Instant::now();
    commit(&r, "Navigation").await;
    let start = Instant::now();
    let cancel = Cancel::new();
    let deadline = start + Duration::from_millis(230);
    let (cancelled, ()) = tokio::join!(r.driver.inner.capture(TAB, &cancel, deadline), async {
        sleep(Duration::from_millis(20)).await;
        assert!(cancel.cancel());
    },);
    assert_eq!(cancelled.err().unwrap().code, nb_api::ErrorCode::Cancelled);
    assert_eq!(start.elapsed(), Duration::from_millis(20));
    assert_eq!(r.sent("DOMSnapshot.captureSnapshot"), 0);
    let page = r
        .driver
        .inner
        .capture(TAB, &Cancel::new(), deadline)
        .await
        .unwrap();
    assert!(matches!(page, Captured::Page(_)));
    assert_eq!(Instant::now(), deadline);
    let long = deadline + Duration::from_secs(10);
    r.driver
        .inner
        .capture(TAB, &Cancel::new(), long)
        .await
        .unwrap();
    assert_eq!(committed.elapsed(), STREAM_AFTER);
}
