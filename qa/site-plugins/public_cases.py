"""Explicit public smoke cases. No free-form actions or fallback clicks."""

BRAND_QUERY = "로지텍 G PRO X3 SUPERSTRIKE"
CASES = {
    "navermap": ("노들섬", "정자역 회식", "강남역 카페"),
    "navershopping": ("무선 마우스", "로지텍 무선 마우스", "휴대용 선풍기", BRAND_QUERY),
}


def limit(query):
    return "10" if query == BRAND_QUERY else "3"


def selected(query, rows):
    if query in ("노들섬", "로지텍 무선 마우스"):
        return rows[0]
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
        return matches[0]
    return None


def check_detail(site, item, detail):
    """A store shell with an unknown price is not a passing public price check."""
    if detail.get("status") != "ok" or item["item_id"] != detail.get("item_id"):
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
