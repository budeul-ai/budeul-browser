"""Loopback checks for same-document category counts and sequential map details."""


def check_places(tool, fixture):
    requests = fixture.requests
    reads = requests.count("/place/list")
    fixture.delay_map_field = True
    try:
        limited = tool("navermap", "search", "categories", "--limit", "3")
    finally:
        fixture.delay_map_field = False
    assert limited["ads_skipped"] == 1
    assert [row["label"] for row in limited["items"]] == ["라멘 주점", "가 식당", "나 식당"]
    assert limited["category_counts"] == [{"category": "이자카야", "count": 1}, {"category": "일식", "count": 2}]
    partial = tool("navermap", "search", "categories", "--limit", "10")
    assert partial["status"] == "partial" and partial["verified_by"] == "verified_same_document", (
        partial["status"], partial["verified_by"], partial.get("category_counts"))
    assert partial["category_counts"] == [{"category": "이자카야", "count": 1}, {"category": "일식", "count": 3}]
    assert requests.count("/place/list") == reads + 1
    assert requests.count("/qa-rows-ready") == requests.count("/qa-slot-ready") == 1
    print("PASS late categories after ads in one search, including partial and capped lists", flush=True)

    start = len(requests)
    result = tool("navermap", "search", "nearby", "--limit", "7")
    assert result["status"] == "ok" and len(result["items"]) == 7
    assert result["category_counts"] == [{"category": "일식", "count": 7}]
    for branch, item in enumerate(result["items"], 410):
        assert item["label"] == f"샘플 {branch}호점" and item["category"] == "일식"
        verified = branch in (410, 411)
        detail = tool("navermap", "detail", item["item_id"], ok=None)
        assert detail["status"] == ("ok" if verified else "detail_mismatch"), (branch, detail)
        if verified:
            assert all(detail.get(k) == item[k] for k in ("item_id", "label", "category")), detail
            assert detail["verified_by"] == "place_path_frame_match"
            assert detail["address"] == f"예시로 {branch}" and detail["hours"] == "오늘 11시부터", detail
            assert detail["group_seating"] is None
        else:
            assert detail == {"status": "detail_mismatch"}, (branch, detail)
        assert requests[start:].count(f"/place/{branch}/home") == 1, branch
    assert requests[start:].count("/place/list") == 1
    assert requests[start:].count("/qa-field-ready") == 2
    print("PASS one search, delayed hours and address, five mismatches withheld, one click per place", flush=True)


def check_visits(tool, fixture, replay=None):
    """Check source requests as well as answers, including withheld fields."""
    first = len(fixture.requests)
    data = tool("navermap", "search", "visits", "--limit", "9")
    ids = [r["item_id"] for r in data["items"]]
    assert len(ids) == 9
    # Invalidating even the final entry must prevent *all* clicks.
    stale = tool("navermap", "detail", ids[0], "place_unknown", ok=False)
    assert stale == {"status": "stale_result"}, stale
    assert "/place/520/home" not in fixture.requests[first:]

    call = "compare-menu-and-walk"
    result = tool("navermap", "detail", *ids[:2], "--menu", "--walk-from", "봄역", "--call-id", call)
    assert result["status"] == "ok" and len(result["items"]) == 2, result
    for number, item in enumerate(result["items"], 520):
        assert item["item_id"] == ids[number - 520] and item["label"] == f"나무 {number}호점"
        assert item["address"] == f"단풍로 {number}" and item["verified_by"] == "place_path_frame_match"
        assert item["menu"] == [
            {"name": f"잔치국수 {number}", "price_krw": number * 20},
            {"name": "비빔면", "price_krw": 8500},
        ], item
        route = item["walk"]
        assert route["from"] == "봄역 신선" and route["to"] == item["label"], route
        assert route["distance_m"] == number and route["duration_min"] == 5, route
        assert route["steps"] == ["봄역 2번 출구 · 20m", f"단풍로 {number} 방향으로 직진"], route
        assert route["verified_by"] == "walking_route" and not route["truncated"]
    if replay:
        replay({"item_ids": ids[:2], "menu": True, "walk_from": "봄역"}, call, result)
    again = tool("navermap", "detail", *ids[:2], "--menu", "--walk-from", "봄역", "--call-id", call)
    assert again == result
    conflict = tool("navermap", "detail", *ids[:2], "--menu", "--call-id", call, ok=False)
    assert conflict == {"status": "call_conflict"}
    reads = fixture.requests[first:]
    assert reads.count("/place/list") == 1 and reads.count("/audit/start") == 1, reads
    assert reads.count("/qa-panel-move") == 1, reads
    assert reads.count("/qa-origin-ready") == 1 and "/audit/early-end" not in reads, reads
    for n in (520, 521):
        assert reads.count(f"/audit/fill-end/{n}") == 1, reads
        for path in [f"/place/{n}/home", f"/place/{n}/menu", f"/audit/end/{n}", f"/audit/more/{n}"]:
            assert reads.count(path) == 1, (path, reads)
    print("PASS two menus and walks, one origin, delayed tab and stale prices and route, replay and conflict", flush=True)
    covered = tool("navermap", "detail", ids[5], "--menu", ok=False)
    assert covered == {"status": "not_interactable", "reason": "obscured"}, covered
    assert "/place/525/menu" not in fixture.requests[first:]
    print("PASS delayed panel opened once, permanently covered menu never clicked", flush=True)
    missing = tool("navermap", "detail", ids[2], "--menu", "--walk-from", "겹역")
    assert missing["status"] == "partial" and missing["address"] == "단풍로 522"
    assert missing["menu"] is None and missing["menu_reason"] == "not_listed"
    assert missing["walk"] is None and missing["walk_reason"] == "origin_unconfirmed"
    assert fixture.requests[first:].count("/audit/start") == 1
    for number, option in [(3, ("--menu",)), (4, ("--menu",)), (5, ("--walk-from", "봄역 신선"))]:
        wrong = tool("navermap", "detail", ids[number], *option, ok=False)
        assert wrong == {"status": "detail_mismatch"}, (number, wrong)
    assert fixture.requests[first:].count("/place/520/menu") == 1
    assert fixture.requests[first:].count("/audit/fill-end/525") == 1
    assert "/audit/more/525" not in fixture.requests[first:]
    print("PASS delayed focus, one Hangul commit per destination and no-autofocus fallback", flush=True)
    offset = len(fixture.requests)
    prior_delay = fixture.origin_delay
    try:
        fixture.origin_delay = 0.9
        late = tool("navermap", "detail", ids[2], "--walk-from", "봄역")
    finally:
        fixture.origin_delay = prior_delay
    assert late["status"] == "ok" and late["walk"]["distance_m"] == 522, late
    seen = fixture.requests[offset:]
    assert seen.count("/map") == 1 and seen.count("/qa-origin-ready") == 1
    assert "/audit/early-end" not in seen
    assert seen.count("/audit/fill-end/522") == seen.count("/audit/end/522") == 1
    print("PASS pending origin fetch delayed first focus by 900ms without an early fill", flush=True)
    print("PASS absent menu, ambiguous station and wrong menu link, title or route withheld", flush=True)
    offset = len(fixture.requests)
    mixed = tool("navermap", "detail", *ids[6:], "--menu", "--walk-from", "봄역 신선")
    assert mixed["status"] == "partial", mixed
    outside, custom, incomplete = mixed["items"]
    for number, item in enumerate(mixed["items"], 526):
        assert item["item_id"] == ids[number - 520] and item["label"] == f"나무 {number}호점"
        assert item["walk"]["distance_m"] == number and item["walk"]["to"] == item["label"]
    for item in (outside, incomplete):
        reason = "unsupported_provider" if item is outside and "scan" in data else "unconfirmed"
        assert item["status"] == "partial" and item["menu"] is None and item["menu_reason"] == reason, item
    assert custom["status"] == "ok" and custom["menu"] == [
        {"name": "들깨죽", "price_krw": 6500}, {"name": "단호박죽", "price_krw": 7500}
    ], custom
    seen = fixture.requests[offset:]
    assert "/audit/order" not in seen and "/audit/category" not in seen
    assert seen.count("/audit/start") == 1
    assert seen.count("/place/527/menu") == seen.count("/place/528/menu") == 1
    print("PASS no external order click, counted dishes only, three verified walking routes", flush=True)
    if "scan" in data:
        check_expansion(tool, fixture)
    # The same form would submit on Enter even if focus left the input.
    for term in ("focus-moved", "field-renamed", "second-field"):
        reads = len(fixture.requests)
        moved = tool("navermap", "search", term, ok=False)
        assert moved == {"status": "stale_result"}, moved
        assert f"/p/search/{term}" not in fixture.requests[reads:]
    print("PASS no submission after focus moves, a field is renamed or a second match appears", flush=True)

def check_expansion(tool, fixture):
    offset = len(fixture.requests)
    result = tool("navermap", "search", "expanded", "--category", "한식", "--limit", "3")
    assert result["scan"] == {"observed": 4, "scrolls": 1, "stop": "limit"}, result
    assert result["ads_skipped"] == 1 and [t["label"] for t in result["items"]] == ["샘플 731", "샘플 732", "샘플 733"]
    a, b, c = [t["item_id"] for t in result["items"]]
    item = tool("navermap", "detail", a, "--menu", "--menu-limit", "1")
    assert item["menu"] == [{"name": "들깨죽", "price_krw": 6500}] and item["menu_source"] == "pickup", item
    missing = tool("navermap", "detail", b, "--menu")
    assert missing["menu"] is None and missing["menu_reason"] == "channel_unconfirmed", missing
    wrong = tool("navermap", "detail", c, "--menu", ok=False)
    assert wrong == {"status": "detail_mismatch"}, wrong
    assert "/audit/product" not in fixture.requests[offset:]
    print("PASS expanded list, category, verified pickup price, channel and merchant checks, no item clicks", flush=True)
