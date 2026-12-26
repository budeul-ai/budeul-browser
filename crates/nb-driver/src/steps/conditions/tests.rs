//! Force an event during a read, independent of CPU speed and browser timers.

use super::*;
use crate::Cancel;
use crate::testkit::{Recorded, call_id};
use nb_cdp::fake::{Answer, Request};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const AX: &str = "Accessibility.getFullAXTree";
const RESULT: &str = "변경 직후 결과";
#[derive(Clone, Copy, Debug)]
enum Change {
    Clean,
    Once,
    Repeated,
    NewDocument,
    Removed,
    Input,
    Popup,
    Cancel,
    NoTime,
}

async fn changed_when_read(change: Change, destination: bool) -> (bool, usize) {
    let page = Recorded::open("form-post").await;
    let inner = &page.driver.inner;
    let (tab, cdp, since, noted, doc) = {
        let state = inner.lock();
        let tab = state.pick_tab(None).unwrap();
        (
            tab,
            state.cdp.clone().unwrap(),
            state.seq,
            state.noted,
            state.tabs[&tab].stamp.doc,
        )
    };
    let (document, query) = if destination {
        let frame = page.frame();
        let url = "https://app.example/result";
        page.browser.emit(Some("page"), "Page.frameStartedNavigating",
            serde_json::json!({"frameId":frame, "url":url, "loaderId":"L2", "navigationType":"differentDocument"}));
        page.browser.emit(Some("page"), "Page.frameNavigated",
            serde_json::json!({"frame":{"id":frame, "loaderId":"L2","url":url}, "type":"Navigation"}));
        page.browser.emit(
            Some("page"),
            "Page.lifecycleEvent",
            serde_json::json!({"frameId":frame,"loaderId":"L2","name":"load"}),
        );
        crate::testkit::settle().await;
        (
            ResultDocument::Destination(Some("L2".into())),
            OutlineCondition::from_fields(Some(RESULT), None, None),
        )
    } else {
        (
            ResultDocument::Unchanged(doc),
            OutlineCondition::from_fields(None, Some("button"), Some(RESULT)),
        )
    };
    let before = ResultWatch {
        condition: Condition::Outline(query.unwrap()),
        document,
        since,
        noted,
        mode: Some(SnapshotMode::Viewport),
        max_chars: 4000,
    };
    let cancel = Cancel::new();
    let call = call_id();
    let now = Instant::now();
    let mut run = Run::new(inner, cdp, &call, &cancel, Some(tab), now, None);
    run.deadline = now
        + if matches!(change, Change::NoTime) {
            LOOK_APART
        } else {
            Duration::from_secs(3)
        };
    let model = Arc::downgrade(inner);
    let data = Arc::clone(&page.page);
    let reads = AtomicUsize::new(0);
    let stop = cancel.clone();
    page.browser.respond(AX, move |request: &Request| {
        let index = reads.fetch_add(1, Ordering::Relaxed);
        let frame = request.params["frameId"].as_str().unwrap();
        let mut answer = data["sessions"]["page"]["ax"][frame].clone();
        if (index == 0 && !matches!(change, Change::Clean)) || matches!(change, Change::Repeated) {
            let model = model.upgrade().unwrap();
            let mut state = model.lock();
            let stamp = &mut state.tabs.get_mut(&tab).unwrap().stamp;
            stamp.dom += 1;
            match change {
                Change::Input => stamp.input += 1,
                Change::NewDocument => stamp.doc += 1,
                Change::Popup => state.noted += 1,
                Change::Cancel => {
                    let _ = stop.cancel();
                }
                _ => {}
            }
        }
        // The original recording repeats the name as child text. Use a
        // distinct, transient label so the negative case has no match.
        if index == 0 || !matches!(change, Change::Removed) {
            for node in answer["nodes"].as_array_mut().unwrap() {
                if node["role"]["value"] == "button" {
                    node["name"]["value"] = serde_json::json!(RESULT);
                }
            }
        }
        (Vec::new(), Answer::Result(answer))
    });
    let result = run.new_result(tab, &before, since).await;
    assert!(now.elapsed() < Duration::from_secs(1));
    (result.is_some(), page.sent(AX))
}

#[tokio::test(start_paused = true)]
async fn one_change_during_confirmation_needs_a_fresh_matching_view() {
    for destination in [false, true] {
        for (change, expected) in [
            (Change::Clean, (true, 1)),
            (Change::Once, (true, 2)),
            (Change::Repeated, (false, 2)),
            (Change::Removed, (false, 2)),
            (Change::NewDocument, (false, 2)),
            (Change::Input, (false, 1)),
            (Change::Popup, (false, 1)),
            (Change::Cancel, (false, 1)),
            (Change::NoTime, (false, 1)),
        ] {
            assert_eq!(
                changed_when_read(change, destination).await,
                expected,
                "{change:?}, destination={destination}"
            );
        }
    }
}
