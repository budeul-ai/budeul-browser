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

#[tokio::test(start_paused = true)]
async fn moving_a_map_cannot_rebind_a_different_control_or_document() {
    let recording = Recorded::open("hostile-text").await;
    let inner = &recording.driver.inner;
    let tab = inner.lock().pick_tab(None).unwrap();
    let request = Request {
        visitor: true,
        call: &nb_api::new_call_id("view").unwrap(),
        tool: "sample_places_detail".parse().unwrap(),
        pin: &places(),
        cancel: &Cancel::new(),
        authorize: &|| Ok(()),
    };
    let flow = Flow {
        inner,
        request: &request,
    };
    let mut before = flow.inspect(tab).await.unwrap();
    let i = before
        .nodes()
        .iter()
        .position(|n| n.frame == 0 && n.has(crate::tree::flag::REFABLE))
        .unwrap();
    let mut after = flow.inspect(tab).await.unwrap();
    after.top.url.query_pairs_mut().append_pair("c", "new");
    assert_eq!(before.rebind(i, &after, &["c"]), Ok(i));
    // The map canvas changes scale as directions open. A change to a
    // distance in the results panel must still invalidate the binding.
    for (page, scale) in [(&mut before, "100m"), (&mut after, "30m")] {
        let at = u32::try_from(page.nodes().len()).unwrap();
        let mut map = page.nodes()[i].clone();
        map.role = "application".into();
        map.parent = crate::layout::NO_NODE;
        map.end = at + 2;
        map.backend += 1001;
        map.flags = 0;
        let mut caption = map.clone();
        caption.name = scale.into();
        caption.role = "text".into();
        caption.parent = at;
        caption.backend += 1;
        page.capture.tree.nodes.extend([map, caption]);
    }
    assert_eq!(before.rebind(i, &after, &["c"]), Ok(i));
    for page in [&mut before, &mut after] {
        page.capture.tree.nodes.last_mut().unwrap().parent = crate::layout::NO_NODE;
    }
    assert_eq!(
        before.rebind(i, &after, &["c"]),
        Err(Failure("stale_result"))
    );
    for page in [&mut before, &mut after] {
        let len = page.nodes().len();
        page.capture.tree.nodes.truncate(len - 2);
    }
    let rules: nb_plugin::VisitRules = serde_json::from_slice(include_bytes!(
        "../../../../qa/site-plugins/data/visit.json"
    ))
    .unwrap();
    let mut target = before.nodes()[i].clone();
    target.role = "tab".into();
    target.name = "Menu".into();
    target.shown = None;
    assert_eq!(Recheck::new(&rules, &target).keys, ["view"]);
    target.frame = 1;
    let menu = Recheck::new(&rules, &target);
    assert_eq!(menu.keys, ["view", "panel"]);
    target.name = "Other".into();
    assert_eq!(Recheck::new(&rules, &target).keys, ["view"]);
    let original = Url::parse("https://map.example/find/abc/view/42?view=1&panel=home").unwrap();
    let updated = "https://map.example/find/abc/view/42?view=2&panel=menu";
    assert!(evidence::viewport_change(&original, updated, &menu.keys));
    assert!(!evidence::viewport_change(&original, updated, &["view"]));
    assert!(!evidence::viewport_change(
        &original,
        &updated.replace("42", "43"),
        &menu.keys
    ));
    assert!(!evidence::viewport_change(
        &original,
        &format!("{updated}&panel=home"),
        &menu.keys
    ));
    after.capture.stamp.input += 1;
    assert_eq!(
        before.rebind(i, &after, &["c"]),
        Err(Failure("stale_result"))
    );
    after.capture.stamp.input -= 1;
    after.top.number += 1;
    assert_eq!(
        before.rebind(i, &after, &["c"]),
        Err(Failure("stale_result"))
    );
    after.top.number -= 1;
    after.capture.tree.nodes[i].name = "Another branch".into();
    assert_eq!(
        before.rebind(i, &after, &["c"]),
        Err(Failure("stale_result"))
    );
    assert_eq!(recording.sent("Input.dispatchMouseEvent"), 0);
}

#[test]
fn only_a_view_change_can_trigger_a_pre_input_read() {
    let url = Url::parse("https://start.example/path/123?query=a&c=1").unwrap();
    assert!(evidence::viewport_change(
        &url,
        "https://start.example/path/123?c=2&query=a",
        &["c"]
    ));
    for changed in [
        "https://other.example/path/123?query=a&c=2",
        "https://start.example/path/123?query=a&c=2&c=3",
        "https://start.example/path/123?query=other&c=2",
        "https://start.example/path/124?query=a&c=2",
        "https://start.example/path/123?query=a&c=2#other",
        "https://start.example/path/123?query=a&c=2&query=a",
        "https://start.example/path/123?query=a&c=1",
    ] {
        assert!(!evidence::viewport_change(&url, changed, &["c"]));
    }
}

#[tokio::test(start_paused = true)]
async fn search_can_recheck_the_same_field_while_unrelated_map_text_changes() {
    use crate::tree::flag;
    let recording = Recorded::open("hostile-text").await;
    let inner = &recording.driver.inner;
    let tab = inner.lock().pick_tab(None).unwrap();
    let request = Request {
        visitor: true,
        call: &nb_api::new_call_id("search").unwrap(),
        tool: "sample_places_search".parse().unwrap(),
        pin: &places(),
        cancel: &Cancel::new(),
        authorize: &|| Ok(()),
    };
    let flow = Flow {
        inner,
        request: &request,
    };
    let p = flow.package().unwrap();
    let mut first = flow.inspect(tab).await.unwrap();
    let mut fresh = flow.inspect(tab).await.unwrap();
    let i = first
        .nodes()
        .iter()
        .position(|n| n.frame == 0 && n.has(flag::REFABLE))
        .unwrap();
    for page in [&mut first, &mut fresh] {
        page.top.url = Url::parse(&p.start).unwrap();
        let field = &mut page.capture.tree.nodes[i];
        field.role = "combobox".into();
        field.name = "Search".into();
        field.shown = None;
        field.flags = flag::REFABLE | flag::FOCUSED;
    }
    fresh.top.url.query_pairs_mut().append_pair("c", "moving");
    let mut other = fresh.nodes()[i].clone();
    other.backend += 1001;
    other.role = "text".into();
    other.name = "New map caption".into();
    other.flags = 0;
    fresh.capture.tree.nodes.push(other);
    let stale = Err(Failure("stale_result"));
    assert_eq!(first.rebind(i, &fresh, &["c"]), stale);
    assert_eq!(first.rebind_search(i, &fresh, &["c"], p), Ok(i));
    for page in [&mut first, &mut fresh] {
        let field = &mut page.capture.tree.nodes[i];
        field.name = "".into();
        field.value = Some("Example".into());
    }
    // A vanished placeholder cannot be used to discover a field at rest.
    assert!(fresh.field(p).is_err());
    assert_eq!(first.rebind_search(i, &fresh, &["c"], p), Ok(i));
    let saved = fresh.nodes()[i].clone();
    fresh.capture.tree.nodes[i].value = Some("Other".into());
    assert_eq!(first.rebind_search(i, &fresh, &["c"], p), stale);
    fresh.capture.tree.nodes[i] = saved.clone();
    fresh.capture.tree.nodes[i].flags &= !flag::FOCUSED;
    assert_eq!(first.rebind_search(i, &fresh, &["c"], p), stale);
    fresh.capture.tree.nodes[i] = saved.clone();
    fresh.capture.tree.nodes[i].backend += 1002;
    assert_eq!(first.rebind_search(i, &fresh, &["c"], p), stale);
    fresh.capture.tree.nodes[i] = saved.clone();
    let mut duplicate = saved;
    duplicate.backend += 1003;
    duplicate.name = "Search".into();
    fresh.capture.tree.nodes.push(duplicate);
    assert_eq!(first.rebind_search(i, &fresh, &["c"], p), stale);
    assert_eq!(recording.sent("Input.dispatchKeyEvent"), 0);
}

#[test]
fn a_late_panel_update_cannot_replay_a_step_or_redirect_a_click() {
    let call = nb_api::new_call_id("pre-input").unwrap();
    let request = Request {
        visitor: true,
        call: &call,
        tool: "sample_places_detail".parse().unwrap(),
        pin: &places(),
        cancel: &Cancel::new(),
        authorize: &|| Ok(()),
    };
    let old = Url::parse("https://start.example/find/a/view/12?panel=old").unwrap();
    let current = "https://start.example/find/a/view/12?panel=new";
    let mut step = StepSite {
        call: call.clone(),
        step: "click".into(),
        action: Action::Click,
        document: 1,
        target: Some(crate::TargetSite {
            node: 13,
            document: 2,
            ..Default::default()
        }),
        facts: nb_api::control::StepFacts {
            step: 1,
            origin: "https://start.example".into(),
            url: current.into(),
            title: String::new(),
            target: None,
            category: None,
            approval_id: None,
        },
        form: None,
        dialog: None,
        key: String::new(),
        opener_origin: None,
        approval: None,
    };
    let check = |action: &StepSite| {
        let moved = Recheck {
            changed: AtomicBool::new(false),
            keys: vec!["panel", "view"],
        };
        let guard = Restriction {
            request: &request,
            doc: 2,
            node: 13,
            top: 1,
            url: Some(&old),
            href: None,
            moved: Some(&moved),
        };
        (
            guard.before(action).unwrap_err().code,
            moved.changed.load(Ordering::Relaxed),
        )
    };
    assert_eq!(check(&step), (ErrorCode::PageChanged, true));
    step.facts.step = 2;
    assert_eq!(check(&step), (ErrorCode::Forbidden, false));
    step.facts.step = 1;
    step.action = Action::PressEnter;
    assert_eq!(check(&step), (ErrorCode::Forbidden, false));
    step.action = Action::Click;
    step.target.as_mut().unwrap().node += 1;
    assert_eq!(check(&step), (ErrorCode::Forbidden, false));
    step.target.as_mut().unwrap().node -= 1;
    step.facts.url = current.replace("/12", "/13");
    assert_eq!(check(&step), (ErrorCode::Forbidden, false));
}
