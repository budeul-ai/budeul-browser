"""Explicit public smoke cases. No free-form actions or fallback clicks."""

from map_cases import BY_KEY, BY_QUERY

BRAND_QUERY = "로지텍 G PRO X3 SUPERSTRIKE"
MAP_QUERY = BY_KEY["jeongja-ramen"].query
STATION = BY_QUERY[MAP_QUERY].station
CASES = {
    "navermap": ("노들섬", "정자역 회식", "강남역 카페", *BY_QUERY),
    "navershopping": ("무선 마우스", "로지텍 무선 마우스", "휴대용 선풍기", BRAND_QUERY),
}


def limit(query):
    return "10" if query == BRAND_QUERY or query in BY_QUERY else "3"


def selected(query, rows):
    if query in BY_QUERY:
        places = [r for r in rows if r.get("category") == BY_QUERY[query].category]
        if len(places) < 2 or len({r["item_id"] for r in places}) != len(places):
            print("PUBLIC cannot verify distinct places in the selected category", flush=True)
            raise SystemExit(5)
        return places[:4]
    if query in ("노들섬", "로지텍 무선 마우스"):
        return rows[:1]
    if query == BRAND_QUERY:
        matches = [
            row
            for row in rows
            if row["seller"] == "로지텍 공식온라인 공식우수셀러"
            and {"G", "PRO", "X3", "SUPERSTRIKE", "블랙"}
            <= set(row["label"].replace("로지텍G", "G").replace(",", " ").split())
        ]
        if len(matches) != 1:
            print("PUBLIC exact branded candidate count", len(matches), flush=True)
            raise SystemExit(5)
        return matches
    return []


def check_detail(site, item, detail):
    """Require a verified place and address, or a verified seller and price."""
    if detail.get("status") != "ok" or item["item_id"] != detail.get("item_id"):
        raise SystemExit(4)
    if site == "navermap":
        if (detail.get("verified_by") != "place_path_frame_match"
                or any(detail.get(key) != item[key] for key in ("label", "category"))
                or not detail.get("address")):
            print("PUBLIC unconfirmed place or address", flush=True)
            raise SystemExit(4)
    if site == "navershopping":
        price = detail.get("price_krw")
        verified = (
            detail.get("verified_by") == "product_path_seller_match"
            and type(price) is int
            and price > 0
            and detail.get("seller")
            and detail.get("label")
        )
        if not verified:
            print("PUBLIC unconfirmed product, seller or price", flush=True)
            raise SystemExit(4)
        print("PASS confirmed product, seller and detail price", flush=True)


def compare_places(rows, run, query=MAP_QUERY):
    """One read-only comparison, checked from rows of this search only."""
    candidates = selected(query, rows)
    station = BY_QUERY[query].station
    result = run("navermap", "detail", *(r["item_id"] for r in candidates), "--menu", "--walk-from", station)
    details = result.get("items", [])
    if result.get("status") != "ok" or len(candidates) != len(details):
        print("PUBLIC incomplete comparison", result.get("status"), result.get("reason"), flush=True)
        raise SystemExit(4)
    for candidate, item in zip(candidates, details, strict=True):
        check_detail("navermap", candidate, item)
        walk, menu = item.get("walk") or {}, item.get("menu") or []
        if not (
            walk.get("verified_by") == "walking_route"
            and walk.get("from") == station
            and walk.get("to") == candidate["label"]
            and all(type(walk.get(k)) is int and walk[k] > 0 for k in ("distance_m", "duration_min"))
            and isinstance(walk.get("steps"), list) and walk["steps"]
            and all(isinstance(s, str) and s.strip() for s in walk["steps"])
            and walk.get("truncated") is False
            and 1 <= len(menu) <= 6
            and len({m["name"] for m in menu}) == len(menu)
            and all(m["name"] and type(m.get("price_krw")) is int and m["price_krw"] > 0 for m in menu)
        ):
            raise SystemExit(4)
    print("PASS public comparison", len(details), "verified places, menus and walking routes", flush=True)
