//! outline/long-page.html: 12,031 elements. Viewport counts, cut and continuation, find,
//! extract pages.

use nb_api::ErrorCode;
use nb_api::tools::Position;
use nb_e2e::Session;
use serde_json::json;

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_first_large_read_revalidates_form_properties_and_list_membership() {
    let s = Session::open("/index.html").await;
    for (case, first, count) in [
        ("stable", 1, 1600),
        ("property", 1, 1600),
        ("style", 1, 1600),
        ("replace", 2, 1599),
    ] {
        let url = nb_e2e::a(&format!("/outline/late-catalogue.html?{case}"));
        let page = s.steps(json!([{"do":"goto", "url":url}])).await;
        let text = page.text();
        assert!(page.is_ok(), "{text}");
        if case == "property" {
            let control = text.lines().find(|line| line.contains("checkbox")).unwrap();
            assert!(control.contains(" checked"), "{text}");
        }
        let current = matches!(case, "replace" | "style");
        assert_eq!(text.contains("Current shelf"), current, "{text}");
        assert_eq!(text.contains("Previous shelf"), !current, "{text}");
        let found = s
            .find(json!({"role":"button","text":"Hold card","limit":100}))
            .await;
        assert_eq!(found.total, count);
        assert_eq!(found.matches.len(), 100);
        for (offset, hit) in found.matches.iter().enumerate() {
            assert_eq!(hit.name, format!("Hold card {:04}", first + offset));
            let expected = format!("item {} of {count}", offset + 1);
            assert!(
                hit.context
                    .as_deref()
                    .is_some_and(|s| s.ends_with(&expected)),
                "{hit:?}"
            );
        }
    }
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn the_viewport_snapshot_counts_what_is_below() {
    let s = Session::open("/outline/long-page.html").await;
    let shot = s.snapshot(json!({})).await;
    assert!(shot.text().starts_with("[browser] tab "), "{}", shot.text());
    let shot = shot.ok();
    assert_eq!(shot.view.top, 0);
    assert!(shot.view.page_height > 20_000, "{:?}", shot.view);
    assert!(shot.above.is_none(), "{:?}", shot.above);
    let below = shot.below.expect("a count of what is below the viewport");
    assert!(below.headings >= 390, "{below:?}");
    assert!(below.links >= 3_900, "{below:?}");
    assert!(
        shot.cut.is_none(),
        "the viewport fits in 20,000 chars: {:?}",
        shot.cut
    );
}

/// A snapshot text without its head lines (`[browser]`, `[view]`, `[cut]` and the like): the
/// outline alone.
fn outline(text: &str) -> String {
    text.lines()
        .filter(|line| !line.starts_with('['))
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn a_full_snapshot_is_cut_and_continued_by_its_id() {
    let s = Session::open("/outline/long-page.html").await;
    let first = s
        .snapshot(json!({"mode": "full", "max_chars": 20_000}))
        .await;
    let first_text = first.text().to_owned();
    let first = first.ok();
    let cut = first.cut.expect("a full snapshot of this page is cut");
    assert!(cut.shown <= 20_000 && cut.total > 100_000, "{cut:?}");
    assert!(cut.next_offset > 0, "{cut:?}");

    let next = s
        .snapshot(json!({
            "snapshot_id": first.view.snapshot_id,
            "offset": cut.next_offset,
            "max_chars": 20_000
        }))
        .await;
    let next_text = next.text().to_owned();
    let next = next.ok();
    assert_eq!(next.view.snapshot_id, first.view.snapshot_id);
    assert_ne!(next_text, first_text);
    let later = next.cut.expect("still more after the second part");
    assert!(
        later.next_offset > cut.next_offset,
        "{later:?} after {cut:?}"
    );
    // The second part starts where the first ended: together they are the start of the same
    // snapshot read in one larger part, with no gap and no overlap.
    let whole = s
        .snapshot(json!({
            "snapshot_id": first.view.snapshot_id,
            "offset": 0,
            "max_chars": 60_000
        }))
        .await;
    let whole = outline(whole.text());
    let (head, tail) = (outline(&first_text), outline(&next_text));
    assert!(
        whole.starts_with(&format!("{head}\n{tail}"))
            || whole.starts_with(&format!("{head}{tail}")),
        "the parts do not join up; first ends {:?}, second starts {:?}",
        head.chars()
            .skip(head.chars().count().saturating_sub(200))
            .collect::<String>(),
        tail.chars().take(200).collect::<String>()
    );

    s.snapshot(json!({"snapshot_id": "s999999", "offset": 0}))
        .await
        .failed(ErrorCode::NotFound);
}

/// `act` with `observe: "full"` shows the whole page as a `full` snapshot does,
/// cut at `max_chars`, and the snapshot id of its result continues it.
#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn an_act_that_observes_the_full_page_is_cut_and_continued_like_a_snapshot() {
    let s = Session::open("/outline/long-page.html").await;
    let acted = s
        .act(json!({
            "steps": [{"do": "wait", "ms": 10}],
            "observe": "full",
            "max_chars": 20_000
        }))
        .await;
    let text = acted.text().to_owned();
    let observation = acted.ok().observation.expect("the page in the result");
    assert!(observation.below.is_none(), "{text}");
    assert!(!text.contains("[below]"), "{text}");
    let cut = observation.cut.expect("the full page of this one is cut");
    assert!(cut.shown <= 20_000 && cut.total > 100_000, "{cut:?}");
    let id = observation.view.snapshot_id;
    assert!(
        text.contains(&format!(
            "continue with snapshot_id {id} offset {}",
            cut.next_offset
        )),
        "{text}"
    );

    let next = s
        .snapshot(json!({"snapshot_id": id, "offset": cut.next_offset, "max_chars": 20_000}))
        .await;
    let next_text = next.text().to_owned();
    assert_eq!(next.ok().view.snapshot_id, id);
    let whole = s
        .snapshot(json!({"snapshot_id": id, "offset": 0, "max_chars": 60_000}))
        .await;
    let whole = outline(whole.text());
    let page = &text[text.find("[browser]").expect("a page")..];
    let (head, tail) = (outline(page), outline(&next_text));
    assert!(
        whole.starts_with(&format!("{head}\n{tail}"))
            || whole.starts_with(&format!("{head}{tail}")),
        "the parts do not join up"
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn find_reaches_the_bottom_and_a_click_scrolls_there() {
    let s = Session::open("/outline/long-page.html").await;
    let whale = s.find(json!({"text": "고래"})).await;
    assert!(whale.total >= 1, "{whale:#?}");
    assert!(
        matches!(whale.matches[0].position, Position::Below { px } if px > 10_000),
        "{whale:#?}"
    );

    let bottom = s.named(Some("button"), "맨 아래 버튼").await;
    assert_eq!(bottom.len(), 1, "{bottom:#?}");
    assert!(
        matches!(bottom[0].position, Position::Below { .. }),
        "{bottom:#?}"
    );
    s.run(json!([{"do": "click", "ref": bottom[0].target}]))
        .await;
    s.sees("맨 아래 버튼을 눌렀습니다").await;
    let shot = s.snapshot(json!({})).await.ok();
    assert!(shot.view.top > 10_000, "{:?}", shot.view);
    assert!(
        shot.below.as_ref().is_none_or(|below| below.headings == 0),
        "{:?}",
        shot.below
    );
}

#[tokio::test]
#[ignore = "end-to-end: scripts/e2e.sh runs it"]
async fn extract_reads_text_links_and_a_table_in_pages() {
    let s = Session::open("/outline/long-page.html").await;
    let first = s
        .extract(json!({"what": "text", "max_chars": 1_000}))
        .await
        .ok();
    assert_eq!(first.offset, 0);
    assert!(first.total_chars > 100_000, "{first:?}");
    let next = first.next_offset.expect("more after the first page");
    assert!((1..=1_000).contains(&next), "{first:?}");
    let second = s
        .extract(json!({"what": "text", "max_chars": 1_000, "offset": next}))
        .await
        .ok();
    assert_eq!(second.offset, next);
    let last = s
        .extract(json!({"what": "text", "max_chars": 1_000, "offset": first.total_chars - 10}))
        .await
        .ok();
    assert_eq!(last.next_offset, None, "{last:?}");

    let links = s
        .extract(json!({"what": "links", "max_chars": 1_000}))
        .await
        .ok();
    assert!(links.next_offset.is_some(), "{links:?}");

    let table = s
        .ref_of("table", "지역별 주문 현황 (orders by region)")
        .await;
    let rows = s
        .extract(json!({"what": "table", "ref": table, "max_chars": 2_000}))
        .await;
    for cell in ["번호", "지역", "1,250원", "서울"] {
        assert!(
            rows.text().contains(cell),
            "no {cell:?} in:\n{}",
            rows.text()
        );
    }
    assert!(
        rows.ok().next_offset.is_some(),
        "400 rows do not fit in 2,000 chars"
    );
}
