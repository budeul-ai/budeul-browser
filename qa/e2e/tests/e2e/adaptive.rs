//! The last action's default observation must contain the result that made it ready.
use std::time::Duration;

use nb_api::tools::{ActData, Receipt, ToolName};
use nb_api::{ErrorCode, Ref};
use nb_cli::reply::new_call_id;
use nb_e2e::{Reply, Session, env};
use serde_json::json;

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn hidden_regions_and_unrelated_slide_motion_do_not_starve_the_visible_result() {
    let s = Session::open("/index.html").await;
    let moving = s
        .goto(&nb_e2e::a("/nav/slide-list.html?count=256&bulk&motion"))
        .await;
    assert!(
        moving.elapsed_ms < 3_000,
        "clipped animation: {} ms",
        moving.elapsed_ms
    );
    let url = nb_e2e::a("/nav/order-regions.html");
    let orders = s.steps(json!([{"do":"goto","url":url}])).await;
    assert!(
        orders.is_ok() && orders.text().contains("Pickup · 79 items"),
        "{}",
        orders.text()
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn unknown_messages_in_a_result_region_are_followed_until_the_rows_arrive() {
    let s = Session::open("/index.html").await;
    for options in [
        "message=찾는%20중",
        "message=Chargement…&reuse",
        "message=Zunali&action",
        "message=Обновление&action&previous&reuse",
    ] {
        let url = nb_e2e::a(&format!(
            "/nav/late-document.html?mode=region-message&{options}"
        ));
        let mut result = s.steps(json!([{"do":"goto","url":url}])).await;
        if options.contains("action") {
            let button = s.ref_of("button", "Show inventory").await;
            result = s.steps(json!([{"do":"click","ref":button}])).await;
        }
        assert!(
            result.is_ok() && result.text().contains("West garden · 17 seats available"),
            "{options}: {}",
            result.text()
        );
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn ordinary_named_paragraphs_stay_fast_and_unreplaced_messages_have_a_bound() {
    let s = Session::open("/index.html").await;
    let static_page = s
        .goto(&nb_e2e::a("/nav/late-document.html?mode=static"))
        .await;
    assert!(
        static_page.elapsed_ms < 1_500,
        "static: {} ms",
        static_page.elapsed_ms
    );
    let url = nb_e2e::a("/nav/late-document.html?mode=region-message&message=Zunali&stable");
    let stable = s.steps(json!([{"do":"goto","url":url}])).await;
    assert!(
        stable.is_ok() && stable.text().contains("Zunali"),
        "{}",
        stable.text()
    );
    assert!(
        stable.data().elapsed_ms < 3_500,
        "persistent: {} ms",
        stable.data().elapsed_ms
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn inactive_aria_and_many_clipped_messages_do_not_hide_a_revealed_late_result() {
    let s = Session::open("/index.html").await;
    for options in [
        "count=1&off",
        "count=1&false",
        "count=12",
        "count=80&off&false",
        "count=80&bulk",
    ] {
        let url = nb_e2e::a(&format!("/nav/slide-list.html?{options}"));
        let opened = s.steps(json!([{"do":"goto", "url":url}])).await;
        assert!(
            opened.is_ok() && opened.text().contains("Current stock · 41 cans"),
            "{options}: {}",
            opened.text()
        );
        assert!(
            opened.data().elapsed_ms < 2_000,
            "{options}: {} ms",
            opened.data().elapsed_ms
        );
        let button = s.ref_of("button", "Open last department").await;
        let clicked = s.steps(json!([{"do":"click", "ref":button}])).await;
        assert!(
            clicked.is_ok() && clicked.text().contains("Final stock · 29 panels"),
            "{options}: {}",
            clicked.text()
        );
        assert!(
            !clicked.text().contains("still busy"),
            "{options}: {}",
            clicked.text()
        );
    }
    for final_signal in ["active", "below"] {
        let url = nb_e2e::a(&format!(
            "/nav/slide-list.html?count=80&off&bulk&{final_signal}"
        ));
        let result = s.steps(json!([{"do":"goto","url":url}])).await;
        assert!(
            result.is_ok() && result.text().contains("Verified stock · 41 cans"),
            "{final_signal}: {}",
            result.text()
        );
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_clipped_slide_waits_only_when_its_loading_copy_is_revealed() {
    let s = Session::open("/index.html").await;
    for mode in ["ordinary", "positioned"] {
        let url = nb_e2e::a(&format!("/nav/clipped-slides.html?{mode}"));
        let opened = s.steps(json!([{"do": "goto", "url": url}])).await;
        assert!(
            opened.text().contains("Paint · 41 cans available"),
            "{}",
            opened.text()
        );
        assert!(
            opened.data().elapsed_ms < 3_000,
            "{mode}: {} ms",
            opened.data().elapsed_ms
        );
        let button = s.ref_of("button", "Next department").await;
        let result = s.steps(json!([{"do": "click", "ref": button}])).await;
        assert!(result.is_ok(), "{}", result.text());
        assert!(
            result.text().contains("Wood · 29 panels available"),
            "{}",
            result.text()
        );
        assert!(
            !result.data().steps[0]
                .receipts
                .iter()
                .any(|r| matches!(r, Receipt::Unsettled { .. })),
            "{}",
            result.text()
        );
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_populated_document_shell_keeps_waiting_for_its_late_inventory() {
    let s = Session::open("/index.html").await;
    for mode in ["request", "status", "frame", "plain-status"] {
        let url = nb_e2e::a(&format!("/nav/late-document.html?mode={mode}"));
        let result = s.steps(json!([{"do": "goto", "url": url}])).await;
        assert!(result.is_ok(), "{mode}: {}", result.text());
        assert!(
            result.text().contains("West garden · 17 seats available"),
            "{mode} returned the document before the inventory: {}",
            result.text()
        );
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_partial_slide_or_an_offscreen_document_status_can_still_announce_pending_work() {
    let s = Session::open("/index.html").await;
    for mode in ["partial", "below", "overflowing", "escape"] {
        let url = nb_e2e::a(&format!("/nav/clipped-slides.html?{mode}"));
        let result = s.steps(json!([{"do": "goto", "url": url}])).await;
        assert!(result.is_ok(), "{mode}: {}", result.text());
        assert!(
            result.text().contains("Current stock verified · 41 cans"),
            "{mode} returned the earlier stock: {}",
            result.text()
        );
    }
}

async fn prepare_search(session: &Session, variant: &str) -> Ref {
    session
        .goto(&format!("/nav/search-ready.html?{variant}"))
        .await;
    let field = session.ref_of("searchbox", "검색어").await;
    let button = session.ref_of("button", "검색").await;
    session
        .run(json!([{"do":"fill","ref":field,"text":"노을"}]))
        .await;
    button
}

fn has_final_rows(reply: &Reply<ActData>, variant: &str) {
    let text = reply.text();
    assert!(reply.is_ok(), "{variant}: {text}");
    for expected in ["검색 완료", "3건", "서쪽 정원", "물빛 책방", "저녁 마루"] {
        assert!(
            text.contains(expected),
            "{variant}: missing {expected} in the returned observation:\n{text}"
        );
    }
    assert!(!text.contains("찾는 중"), "{variant}: {text}");
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn default_search_observes_the_final_rows_on_quick_and_delayed_pages() {
    let s = Session::open("/index.html").await;
    for variant in [
        "mode=immediate",
        "mode=silent&delay=320",
        "mode=silent&delay=470",
        "mode=silent&delay=850",
        "mode=loading&delay=650",
        "mode=control&delay=650",
        "mode=request&delay=900",
        "mode=reveal&delay=650&spin=1",
    ] {
        let button = prepare_search(&s, variant).await;
        let reply = s.steps(json!([{"do":"click","ref":button}])).await;
        has_final_rows(&reply, variant);
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn no_response_does_not_promise_a_result_beyond_the_grace_period() {
    let s = Session::open("/index.html").await;
    for variant in ["mode=noop&spin=1", "mode=silent&delay=2400&spin=1"] {
        let button = prepare_search(&s, variant).await;
        let reply = s.steps(json!([{"do":"click","ref":button}])).await;
        assert!(
            reply.text().contains("검색을 기다립니다") && !reply.text().contains("서쪽 정원"),
            "{variant}: {}",
            reply.text()
        );
        let data = reply.ok();
        let receipts = &data.steps[0].receipts;
        assert!(
            receipts.contains(&Receipt::NoChange),
            "{variant}: {receipts:?}"
        );
        assert!(
            !receipts
                .iter()
                .any(|r| matches!(r, Receipt::Settled { .. })),
            "{variant}: {receipts:?}"
        );
        if variant.starts_with("mode=silent") {
            // A later explicit observation can still see the timer's eventual result.
            let later = s.steps(json!([{"do":"wait","text":"서쪽 정원"}])).await;
            has_final_rows(&later, variant);
        }
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_pending_search_can_be_cancelled_during_the_default_wait() {
    let s = Session::open("/index.html").await;
    let button = prepare_search(&s, "mode=request&delay=8000").await;
    let id = new_call_id("adaptive-cancel").unwrap();
    let call = s.call_as::<ActData>(
        id.clone(),
        ToolName::Act,
        json!({"steps":[{"do":"click","ref":button}]}),
    );
    let cancel = async {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let answer = env()
            .control
            .post("/v1/cancel", json!({"call_id":id}).to_string().into_bytes())
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&answer.body).contains(id.as_str()));
    };
    let (reply, ()) = tokio::join!(call, cancel);
    reply.failed(ErrorCode::Cancelled);
    assert!(!reply.text().contains("서쪽 정원"), "{}", reply.text());
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn an_unfinished_visible_search_returns_its_actual_loading_state_at_the_cap() {
    let s = Session::open("/index.html").await;
    let button = prepare_search(&s, "mode=loading&delay=8000").await;
    let reply = s.steps(json!([{"do":"click","ref":button}])).await;
    assert!(
        reply.text().contains("찾는 중") && !reply.text().contains("서쪽 정원"),
        "{}",
        reply.text()
    );
    let data = reply.ok();
    let receipts = &data.steps[0].receipts;
    assert!(
        receipts
            .iter()
            .any(|r| matches!(r, Receipt::Unsettled { .. })),
        "{receipts:?}"
    );
    assert!(
        !receipts
            .iter()
            .any(|r| matches!(r, Receipt::Settled { .. })),
        "{receipts:?}"
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_first_read_of_a_populated_screen_waits_for_the_pending_panel() {
    let s = Session::open("/index.html").await;
    for mode in [
        "empty",
        "late",
        "pending",
        "after-request",
        "hydration",
        "removed-script",
        "route",
        "delayed-request",
    ] {
        let url = nb_e2e::a(&format!("/nav/first-observation.html?{mode}"));
        let reply = s.steps(json!([{"do":"goto","url":url}])).await;
        assert!(
            reply.is_ok() && reply.text().contains("Available today"),
            "{mode}: {}",
            reply.text()
        );
        assert!(
            !reply.text().contains("Previous availability"),
            "{mode}: {}",
            reply.text()
        );
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_control_change_is_not_the_result_of_a_scripted_filter() {
    let s = Session::open("/index.html").await;
    for path in [
        "/nav/first-observation.html?filter",
        "/nav/inline-filter.html",
    ] {
        let page = s.steps(json!([{"do":"goto", "url":nb_e2e::a(path)}])).await;
        assert!(page.is_ok(), "{}", page.text());
        if path.contains("inline") {
            assert!(page.text().contains("Available today"), "{}", page.text());
        }
        let reply = s
            .steps(json!([{"do":"click", "role":"checkbox", "name":"Available only"}]))
            .await;
        assert!(
            reply.is_ok() && reply.text().contains("8 titles"),
            "{path}: {}",
            reply.text()
        );
        if path.ends_with("?filter") {
            let reply = s.steps(json!([{"do":"check", "role":"checkbox", "name":"Available only", "checked":false}])).await;
            assert!(
                reply.is_ok() && reply.text().contains("21 titles"),
                "{}",
                reply.text()
            );
        }
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn native_control_results_show_the_current_state_without_a_no_change_warning() {
    let s = Session::open("/nav/static-filters.html").await;
    for (role, name) in [
        ("checkbox", "Available only"),
        ("radio", "Local"),
        ("radio", "Online"),
    ] {
        let reply = s
            .steps(json!([{"do":"click", "role":role, "name":name}]))
            .await;
        let text = reply.text();
        assert!(
            reply.is_ok()
                && text
                    .lines()
                    .any(|line| line.contains(name) && line.contains(" checked")),
            "{text}"
        );
        assert!(!text.contains("no change seen yet"), "{text}");
        if name == "Online" {
            assert!(
                !text
                    .lines()
                    .any(|line| line.contains("Local") && line.contains(" checked")),
                "{text}"
            );
        }
    }
    let branch = s.ref_of("combobox", "Branch").await;
    let chosen = s
        .steps(json!([{"do":"select","ref":branch,"option":"West"}]))
        .await;
    assert!(
        chosen.is_ok()
            && chosen.text().lines().any(|line| {
                line.contains("combobox \"Branch\"") && line.contains("value=\"West\"")
            }),
        "{}",
        chosen.text()
    );
    let date = s.ref_of("date", "Reading date").await;
    let day = s
        .steps(json!([{"do":"fill","ref":date,"text":"2027-02-14"}]))
        .await;
    let selected_date = |text: &str| {
        text.lines().any(|line| {
            line.contains("date \"Reading date\"") && line.contains("value=\"2027-02-14\"")
        })
    };
    assert!(day.is_ok() && selected_date(day.text()), "{}", day.text());
    s.steps(json!([{"do":"fill","ref":date,"text":"2027-02-30"}]))
        .await
        .failed(ErrorCode::NotEditable);
    // A text wait intentionally excludes editable values.
    let after = s.snapshot(json!({})).await;
    assert!(
        after.is_ok() && selected_date(after.text()),
        "{}",
        after.text()
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn deferred_scan_does_not_lose_the_static_form_control_change() {
    // Formatted source has enough text nodes to exceed the first parser
    // batch's synchronous scan budget even though the tree is small.
    let s = Session::open("/workflows/reading-list.html").await;
    let reply = s
        .steps(json!([{"do":"click","role":"radio","name":"바다 산책"}]))
        .await;
    let text = reply.text();
    assert!(
        reply.is_ok()
            && text.lines().any(|line| {
                line.contains("radio \"바다 산책\"") && line.contains(" checked")
            }),
        "{text}"
    );
    assert!(!text.contains("no change seen yet"), "{text}");
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_live_status_replacement_can_still_be_an_intermediate_result() {
    let s = Session::open("/index.html").await;
    for variant in ["", "click-route", "locked", "aria-locked"] {
        s.goto(&format!("/nav/first-observation.html?{variant}"))
            .await;
        let reply = s
            .steps(json!([{"do":"click","role":"button","name":"Refresh"}]))
            .await;
        assert!(
            reply.is_ok()
                && reply.text().contains("Edition 3")
                && reply.text().contains("Available today")
                && !reply.text().contains("Edition 2"),
            "{variant}: {}",
            reply.text()
        );
    }
}
