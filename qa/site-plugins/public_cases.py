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
