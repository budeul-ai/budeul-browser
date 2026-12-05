"""Measure default waits on offline fixtures. Every verdict uses the act's own observation."""
import argparse
import hashlib
import json
import math
from pathlib import Path
import re
import statistics
import subprocess
import sys
import time
import uuid


# Import the shared container harness when run directly from the checkout.
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "evals" / "lib"))

import qa

ROOT = "http://127.0.0.1:18080"
CONTROL = re.compile(r'\b(?:button|textbox|searchbox) "([^"]+)" \[ref=(e\d+)\]')
SCENARIOS = {
    "spinner": "/nav/busy.html",
    "immediate": "/nav/search-ready.html?case=a",
    "silent470": "/nav/search-ready.html?case=b",
    "loading470": "/nav/search-ready.html?case=c",
    "request900": "/nav/search-ready.html?case=d",
}
PRIMARY = tuple(SCENARIOS)
SHADOW = {
    "shadow-card": ("상품 카드 불러오기", "상품 카드 준비됨", "장바구니 담기"),
    "shadow-widget": ("배송 위젯 불러오기", "배송 위젯 준비됨", "배송지 변경"),
}
for variant in SHADOW:
    SCENARIOS[variant] = "/outline/late-shadow.html?trial=" + variant


def act(browser, steps, **options):
    started = time.monotonic()
    proc = subprocess.run([browser.podman, "exec", "-i", "--user", "65534:65534",
                           browser.container, "nodeul-browser", "--json", "act", "-"],
                          input=json.dumps({"steps": steps, **options}), capture_output=True,
                          text=True, timeout=35)
    if proc.returncode:
        raise RuntimeError(proc.stderr[-600:] or proc.stdout[-600:])
    result = json.loads(proc.stdout)
    if not result["ok"]:
        raise RuntimeError(result["text"])
    return result, round((time.monotonic() - started) * 1000, 2)


def measure(browser, case, rep):
    opened, open_wall = act(browser, [{"do": "goto", "url": ROOT + SCENARIOS[case]}])
    refs = dict(CONTROL.findall(opened["text"]))
    if case == "spinner":
        button = refs["눌러 보기"]
        initial, markers = "움직이는 중", ["버튼을 눌렀습니다"]
    elif case in SHADOW:
        trigger, done, action = SHADOW[case]
        button = refs[trigger]
        initial, markers = "늦게 붙는 shadow root", [done, f'button "{action}" [ref=']
    else:
        # This separate call prepares the input. The measured click uses the refs
        # from the fresh navigation, and its own result is the only success evidence.
        act(browser, [{"do": "fill", "ref": refs["검색어"], "text": "노을"}], observe="none")
        button = refs["검색"]
        initial, markers = "검색을 기다립니다", ["검색 완료", "3건", "서쪽 정원", "물빛 책방", "저녁 마루"]
    clicked, click_wall = act(browser, [{"do": "click", "ref": button}])
    row = {"case": case, "repeat": rep, "goto_ms": opened["data"]["elapsed_ms"],
            "goto_wall_ms": open_wall, "goto_correct": initial in opened["text"],
            "goto_receipts": opened["data"]["steps"][0].get("receipts", []),
            "click_ms": clicked["data"]["elapsed_ms"], "click_wall_ms": click_wall,
            "click_correct": all(m in clicked["text"] for m in markers),
            "click_receipts": clicked["data"]["steps"][0].get("receipts", [])}
    if case in SHADOW:
        row["ready_text_in_first_observation"] = markers[0] in clicked["text"]
        row["final_button_in_first_observation"] = markers[1] in clicked["text"]
        partial = re.search(r"불러오는 중 \d+/10", clicked["text"])
        row["intermediate_text"] = partial.group() if partial else None
    return row


def summary(rows):
    out = {}
    for case in dict.fromkeys(r["case"] for r in rows):
        sample = [r for r in rows if r["case"] == case]
        stats = {"n": len(sample)}
        for phase in ("goto", "click"):
            values = sorted(r[phase + "_ms"] for r in sample)
            stats[phase] = {"correct": sum(r[phase + "_correct"] for r in sample),
                            "p50_ms": statistics.median(values),
                            "p95_ms": values[math.ceil(.95 * len(values)) - 1]}
        out[case] = stats
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--n", type=int, default=30)
    parser.add_argument("--case", action="append", choices=SCENARIOS)
    args = parser.parse_args()
    if args.n < 1:
        parser.error("--n must be positive")
    args.out.mkdir(parents=True, exist_ok=True)
    podman = qa.which("podman")
    args.target = qa.container_target(podman)
    cleanup = qa.Cleanup(podman)
    browser = qa.NodeulBrowser(podman, cleanup, args)
    rows = []
    try:
        with (args.out / "samples.jsonl").open("x") as ledger:
            versions = browser.start("wait-probe-" + uuid.uuid4().hex[:8], {"fixture": True})
            fixture_files = ["nav/busy.html", "nav/search-ready.html"]
            if any(case in SHADOW for case in args.case or PRIMARY):
                fixture_files.append("outline/late-shadow.html")
            versions["fixture_sha256"] = {name: hashlib.sha256(
                (Path(qa.QA_DIR) / "fixtures" / "site" / name).read_bytes()).hexdigest()
                for name in fixture_files}
            (args.out / "versions.json").write_text(json.dumps(versions, indent=2) + "\n")
            for rep in range(1, args.n + 1):
                for case in args.case or PRIMARY:
                    row = measure(browser, case, rep)
                    rows.append(row)
                    print(json.dumps(row, ensure_ascii=False), file=ledger, flush=True)
                if rep == 1 or rep % 5 == 0 or rep == args.n:
                    print(f"Completed {rep}/{args.n} rounds", flush=True)
    finally:
        cleanup.all()
    stats = summary(rows)
    (args.out / "summary.json").write_text(json.dumps(stats, indent=2) + "\n")
    print(json.dumps(stats, indent=2))


if __name__ == "__main__":
    main()
