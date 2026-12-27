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
    print("PASS category counts use only displayed non-ad candidates, including partial and capped lists", flush=True)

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
    print("PASS one map search, two exact details, five mismatches withheld, one click per place", flush=True)
