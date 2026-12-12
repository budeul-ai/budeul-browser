//! nav/popup.html and nav/popup-child.html: popups become tabs; the tab budget.

use nb_api::ErrorCode;
use nb_api::tools::{MIN_MAX_CHARS, PageEvent, StepStatus};
use nb_e2e::{Session, a};
use serde_json::json;

use crate::{page, popups};

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_window_open_popup_is_a_tab_that_can_write_back_and_close() {
    let s = Session::open("/nav/popup.html").await;
    let opened = s.click("button", "새 창 열기 (window.open)").await;
    let found = popups(&opened);
    assert_eq!(found.len(), 1, "{opened:#?}");
    let (popup, url) = found[0];
    assert_eq!(url, a("/nav/popup-child.html?via=window.open"));
    assert_eq!(page(&opened).tabs, 2);

    let focused = s
        .run(json!([{"do": "tab", "op": "focus", "id": popup}]))
        .await;
    assert_eq!(page(&focused).tab, popup);
    s.sees("opener: 있음").await;
    s.click("button", "부모 창에 쓰기").await;
    s.sees("부모 창에 썼습니다").await;
    let closed = s.click("button", "이 창 닫기").await;
    assert!(
        closed.events.contains(&PageEvent::TabClosed { tab: popup }),
        "{closed:#?}"
    );

    let back = s
        .run(json!([{"do": "tab", "op": "focus", "id": s.tab()}]))
        .await;
    assert_eq!(page(&back).tabs, 1);
    s.sees("자식 창 메시지 1개").await;
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn target_blank_links_open_tabs_with_and_without_an_opener() {
    let s = Session::open("/nav/popup.html").await;
    for (link, opener) in [
        ("새 탭에서 열기 (target=_blank)", "opener: 없음"),
        ("새 탭에서 열기 (opener 유지)", "opener: 있음"),
    ] {
        let opened = s.click("link", link).await;
        let found = popups(&opened);
        assert_eq!(found.len(), 1, "{link}: {opened:#?}");
        let tab = found[0].0;
        s.run(json!([{"do": "tab", "op": "focus", "id": tab}]))
            .await;
        s.sees(opener).await;
        let closed = s
            .run(json!([{"do": "tab", "op": "close", "id": tab}]))
            .await;
        assert!(
            closed.events.contains(&PageEvent::TabClosed { tab }),
            "{closed:#?}"
        );
        s.run(json!([{"do": "tab", "op": "focus", "id": s.tab()}]))
            .await;
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_ninth_tab_is_refused() {
    let s = Session::open("/index.html").await;
    let open = json!([{"do": "tab", "op": "new", "url": a("/index.html")}]);
    let mut extra = Vec::new();
    for opened in 2..=8 {
        let done = s.run(open.clone()).await;
        assert_eq!(page(&done).tabs, opened);
        extra.push(page(&done).tab);
    }
    let refused = s.steps(open).await;
    refused.failed(ErrorCode::TabLimit);
    assert_eq!(page(refused.data()).tabs, 8);

    // Leave one tab, as a case should. `Session::open` also clears up after a case that failed
    // before this point.
    let mut left = None;
    for tab in extra {
        left = s.close_tab(tab).await;
    }
    assert_eq!(left, Some(1));
}

/// What a case can leave behind when it fails half-way: every tab of the budget open, an
/// alert waiting in a tab behind, a `beforeunload` guard armed, a page that never goes quiet,
/// and in front a tab still waiting for a navigation's answer. The next case must start clean.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_next_case_starts_clean_whatever_this_one_leaves() {
    let s = Session::open("/dialogs/dialogs.html").await;
    let first = s.tab();
    let alert = s.ref_of("button", "알림 열기").await;
    let new = |url: &str| json!([{"do": "tab", "op": "new", "url": a(url)}]);
    s.run(new("/dialogs/dialogs-leave.html")).await;
    let body = s.ref_of("textbox", "내용").await;
    s.run(json!([
        {"do": "click", "ref": body},
        {"do": "fill", "ref": body, "text": "임시 글"}
    ]))
    .await;
    s.run(new("/nav/busy.html")).await;
    for _ in 0..4 {
        s.run(new("/index.html")).await;
    }
    let front = page(&s.run(new("/nav/nav-timing.html")).await).tab;
    let stuck = s.ref_of("link", "멈춘 페이지 열기 (60초)").await;

    s.act(json!({"tab": first, "steps": [{"do": "click", "ref": alert}], "observe": "none"}))
        .await;
    let left = s
        .act(json!({"tab": front, "steps": [{"do": "click", "ref": stuck}]}))
        .await
        .ok();
    assert_eq!((page(&left).tab, page(&left).tabs), (front, 8), "{left:#?}");
    let behind = s
        .snapshot(json!({"tab": first, "max_chars": MIN_MAX_CHARS}))
        .await
        .ok();
    assert!(behind.page.dialog.is_some(), "{behind:#?}");
    drop(s);

    let s = Session::open("/index.html").await;
    // `open` checked that one tab is left, on the page asked for, with no dialog.
    assert!(s.tab().0 > front.0, "{} is not a new tab", s.tab());
    s.sees("budeul-browser fixture 사이트").await;
}

/// A page that closes the batch's own tab stops the batch. The steps left were
/// written for that page; they go to no other tab, and their text is not echoed.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_tab_its_page_closes_leaves_the_steps_after_it_not_run() {
    let s = Session::open("/nav/popup.html").await;
    let opened = s.click("button", "새 창 열기 (window.open)").await;
    let found = popups(&opened);
    assert_eq!(found.len(), 1, "{opened:#?}");
    let (popup, _) = found[0];
    s.run(json!([{"do": "tab", "op": "focus", "id": popup}]))
        .await;
    let close = s.ref_of("button", "이 창 닫기").await;
    let message = s.ref_of("textbox", "보낼 메시지").await;
    let write = s.ref_of("button", "부모 창에 쓰기").await;
    let sent = "닫힌 창에서 보낸 메시지";

    let reply = s
        .steps(json!([
            {"do": "click", "ref": close},
            {"do": "fill", "ref": message, "text": sent},
            {"do": "click", "ref": write},
        ]))
        .await;
    let error = reply.failed(ErrorCode::NotFound);
    assert_eq!(
        error.message,
        format!("tab {popup} closed during the call, and the steps left were for its page")
    );
    let data = reply.data();
    let statuses: Vec<StepStatus> = data.steps.iter().map(|step| step.status).collect();
    assert_eq!(
        statuses,
        [StepStatus::Ok, StepStatus::NotRun, StepStatus::NotRun],
        "{}",
        reply.text()
    );
    assert!(
        data.events.contains(&PageEvent::TabClosed { tab: popup }),
        "{}",
        reply.text()
    );
    for part in [
        "1 of 3 steps ok",
        "steps 2-3 not run",
        "[stopped] not_found",
    ] {
        assert!(
            reply.text().contains(part),
            "no {part:?}:\n{}",
            reply.text()
        );
    }
    assert!(
        !reply.raw.to_string().contains(sent),
        "a step that did not run echoes its text:\n{:#}",
        reply.raw
    );

    // Nothing reached the opener: the write was never clicked anywhere.
    let back = s
        .run(json!([{"do": "tab", "op": "focus", "id": s.tab()}]))
        .await;
    assert_eq!(page(&back).tabs, 1);
    s.sees("새 창을 열었습니다").await;
    s.lacks("자식 창 메시지 1개").await;
}
