"""Paired script-level measurements on the offline QA pages. Never touches a public site.

This measures browser/tool overhead, not model quality, tokens or the completion
rate for real sites. Every invocation of the generic baseline starts at the same
home page and uses only the five ordinary tools. No model API key is needed.
"""

import json
import math
import re
import statistics
import time
from pathlib import Path

TERMS = (
    "정자역 회식",
    "강남 카페",
    "노들섬",
    "마우스 M",
    "케이블 USB-C",
    "abc 123",
    "A+B",
    "a & b",
    "station #1",
    "Seoul 회식",
    "case MIX",
    "A/B",
    "테스트 (1)",
    "100%",
    "굿즈 - 세트",
    "홈 오피스",
    "A_B",
    "한 글 자",
    "테이블 8인",
    "weekday 19",
)
SITES = ("navermap", "navershopping")


def one(call, site, q, detail, origin, kind):
    count = size = 0
    cleanup = None

    def ask(*args):
        nonlocal count, size
        count += 1
        result = call(*args)
        size += len(result["text"])
        assert result["ok"]
        return result

    start = time.monotonic_ns()
    if kind == "site":
        result = ask("plugin", "run", f"{site}_search", "--args", json.dumps({"query": q, "limit": 1}))["data"]
        assert result["status"] == "ok" and result["query"] == q and result["ads_skipped"] == 1
        first = result["items"][0]
        assert first["label"] == ("모의 식당" if site == "navermap" else "무선 마우스 M")
        if detail:
            answer = ask("plugin", "run", f"{site}_detail", "--args", json.dumps({"item_id": first["item_id"]}))["data"]
            assert answer["item_id"] == first["item_id"] and answer["label"] == first["label"]
            if site == "navermap":
                assert answer["address"] == "예시로 10"
            else:
                assert answer["price_krw"] == 12500 and answer["seller"] == "모의 상점"
    else:
        is_map = site == "navermap"
        role, field, path = (
            ("combobox", "네이버지도 검색", "/map") if is_map else ("textbox", "검색어 입력", "/shop")
        )
        name = "모의 식당 · 한식" if is_map else "무선 마우스 M 새 창에서 열림"
        expected = "예시로 10" if is_map else "12,500원"
        page = ask("act", "goto", origin + path)
        assert field in page["text"]
        steps = [{"do": "fill", "role": role, "name": field, "text": q}, {"do": "press", "key": "Enter"}]
        results = ask("act", "--observe", "full", "--until-text", name, json.dumps(steps))["text"]
        assert name in results and "광고" in results
        if detail:
            row = re.search(r'(?:button|link) "' + re.escape(name) + r'" \[ref=(e\d+)\]', results)
            assert row
            detail_reply = ask("act", "--observe", "full", "--until-text", expected, "click", row[1])
            detail_text = detail_reply["text"]
            if not is_map:
                cleanup = next(e["tab"] for e in detail_reply["data"]["events"] if e["type"] == "popup")
                detail_text = ask("snapshot", "--mode", "full", "--tab", cleanup)["text"]
                assert "모의 상점" in detail_text
            assert expected in detail_text
    ms = round((time.monotonic_ns() - start) / 1e6, 1)
    if cleanup:
        call("act", "tab", "close", cleanup)
    return {"ok": True, "ms": ms, "calls": count, "chars": size}


def measure(call, origin, kind, rounds):
    for site in SITES:
        for repeat in range(rounds):
            for index, q in enumerate(TERMS):
                start = time.monotonic()
                try:
                    result = one(call, site, q, index % 2 == 1, origin, kind)
                except (AssertionError, ValueError, KeyError, StopIteration, TypeError) as e:
                    result = {
                        "ok": False,
                        "failure": type(e).__name__,
                        "ms": round(1000 * (time.monotonic() - start), 1),
                    }
                    if repeat == 0 and index < 2:
                        import traceback

                        traceback.print_exc(limit=2)
                print(json.dumps(dict(kind=kind, site=site, repeat=repeat, case=index, **result)), flush=True)


def summarize(path):
    samples = [json.loads(row) for row in Path(path).read_text().splitlines() if row.startswith('{"kind"')]
    for site in SITES:
        all_results = {}
        for kind in ("generic", "site"):
            rows = [r for r in samples if r["kind"] == kind and r["site"] == site]
            good = [r for r in rows if r["ok"]]
            if not good:
                raise RuntimeError(f"no successful sample for {site}/{kind}")
            times = sorted(r["ms"] for r in rows)
            data = {"n": len(rows), "ok": len(good), "ms_p95": times[math.ceil(0.95 * len(times)) - 1]}
            for field in ["calls", "chars", "ms"]:
                data[field] = statistics.median(r[field] for r in good)
            all_results[kind] = data
        print(site, json.dumps(all_results))


if __name__ == "__main__":
    import sys

    summarize(sys.argv[1])
