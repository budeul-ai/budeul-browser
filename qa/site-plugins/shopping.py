"""Exercise the same selling-panel transitions in Chromium and Electron."""

from time import monotonic


def check_offers(tool, requests):
    def open_offer(term, product, ok):
        before = len(requests)
        data = tool("navershopping", "search", term, "--limit", "1")
        assert data["ads_skipped"] == (3 if term == "delayed-offer" else 1), data
        chosen, = data["items"]
        assert chosen["label"] == "무선 마우스 M" and chosen["price_krw"] == 12300
        start = monotonic()
        detail = tool("navershopping", "detail", chosen["item_id"], ok=ok)
        elapsed = monotonic() - start
        opened = [p for p in requests[before:] if p.startswith("/shop/products/")]
        assert opened == [f"/shop/products/{product}"], opened
        if ok:
            assert detail["item_id"] == chosen["item_id"] and detail["status"] == "ok", detail
        else:
            assert detail == {"status": "detail_mismatch"}, detail
        return detail, elapsed

    price, _ = open_offer("delayed-offer", "125", True)
    assert (price["price_krw"], price["shipping_krw"], price["option"]) == (12800, 0, "블랙"), price
    open_offer("replaced-offer", "126", False)
    for term, product in (("seller-mismatch", "124"), ("title-mismatch", "127"), ("id-mismatch", "128")):
        _, elapsed = open_offer(term, product, False)
        # Both runners use a 2 s step timeout. A full timeout after the click would exceed it.
        assert elapsed < 2, (term, elapsed)
        print(f"PASS {term} stopped in {elapsed:.3f}s", flush=True)
    missing, _ = open_offer("no-price", "129", True)
    assert missing["price_krw"] is None, missing
    print("PASS compound ad labels, delayed offer, changed seller, no fallback price or reclick", flush=True)
