//! Reproduce a redraw between the initial capture and the first detail click.
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::testkit::Recorded;
use nb_cdp::fake::{Answer, Request as BrowserRequest};

fn places() -> Pinned {
    let temp = std::env::temp_dir().join(nb_api::new_call_id("map-qa").unwrap().as_str());
    let store = nb_plugin::Store::new(temp.clone(), false);
    let file = std::env::current_dir()
        .unwrap()
        .join("../../qa/site-plugins/data/places.json");
    store
        .install(file.to_str().unwrap(), None, None, None)
        .unwrap();
    let pin = store.pin("sample_places_detail".parse().unwrap()).unwrap();
    std::fs::remove_dir_all(temp).unwrap();
    pin
}

#[derive(Clone, Copy)]
enum Change {
    Redraw,
    Input,
    Revoke,
    ContinuousRedraw,
}

async fn capture(change: Change) -> (Result<()>, usize) {
    let recorded = Recorded::open("hostile-text").await;
    let inner = &recorded.driver.inner;
    let tab = inner.lock().pick_tab(None).unwrap();
    let live = Arc::downgrade(inner);
    let page = Arc::clone(&recorded.page);
    let count = Arc::new(AtomicUsize::new(0));
    let captures = Arc::clone(&count);
    recorded.browser.respond(
        "Accessibility.getFullAXTree",
        move |request: &BrowserRequest| {
            let frame = request.params["frameId"].as_str().unwrap();
            let ax = page["sessions"]["page"]["ax"][frame].clone();
            if captures.fetch_add(1, Ordering::Relaxed) == 0
                || matches!(change, Change::ContinuousRedraw)
            {
                let model = live.upgrade().unwrap();
                let mut state = model.lock();
                let stamp = &mut state.tabs.get_mut(&tab).unwrap().stamp;
                stamp.dom += 1;
                if matches!(change, Change::Input) {
                    stamp.input += 1;
                }
            }
            (Vec::new(), Answer::Result(ax))
        },
    );
    let request = Request {
        visitor: true,
        call: &nb_api::new_call_id("test").unwrap(),
        tool: "sample_places_detail".parse().unwrap(),
        pin: &places(),
        cancel: &Cancel::new(),
        authorize: &|| {
            if matches!(change, Change::Revoke) && count.load(Ordering::Relaxed) > 0 {
                Err("plugin_revoked")
            } else {
                Ok(())
            }
        },
    };
    let flow = Flow {
        inner,
        request: &request,
    };
    let result = flow.detail_source(Binding::Places, tab).await.map(|_| ());
    assert_eq!(recorded.sent("Input.dispatchMouseEvent"), 0);
    (result, count.load(Ordering::Relaxed))
}

#[tokio::test(start_paused = true)]
async fn detail_retries_a_redraw_without_repeating_input_or_ignoring_revocation() {
    assert_eq!(capture(Change::Redraw).await, (Ok(()), 2));
    assert_eq!(capture(Change::Input).await.0, Err(Failure("stale_result")));
    assert_eq!(
        capture(Change::Revoke).await,
        (Err(Failure("plugin_revoked")), 1)
    );
    let (result, reads) = capture(Change::ContinuousRedraw).await;
    assert_eq!(result, Err(Failure("unverified_query")));
    assert!((2..=100).contains(&reads));
}
