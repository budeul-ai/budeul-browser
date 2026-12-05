"""Summarize measured browser runs, preserving failures, repetitions and model identities."""
import argparse
from collections import defaultdict
import json
from pathlib import Path
from statistics import median


# Short-context Standard USD per million text tokens on the official model pages,
# checked 2026-12-04: (uncached input, cache reads, output). Actual Codex bills are unavailable.
STANDARD = {"gpt-6.1-terra": (1.00, 0.05, 5.00), "gpt-6-luna": (0.10, 0.01, 0.50)}


def standard_estimate(model, usage):
    if not usage or usage.get("cacheWriteInputTokens", 0):
        return None
    uncached, cached, output = STANDARD[model]
    reads = usage["cachedInputTokens"]
    return ((usage["inputTokens"] - reads) * uncached + reads * cached +
            usage["outputTokens"] * output) / 1_000_000


def ledger(paths, excluded=()):
    rows = []
    ids = set()
    for path in paths:
        for line in path.read_text().splitlines():
            if not line:
                continue
            r = json.loads(line)
            if r["run_id"] in ids:
                raise ValueError(f"Repeated run ID {r['run_id']}")
            ids.add(r["run_id"])
            if r["run_id"] in excluded:
                continue
            if r["status"] == "completed" and r.get("model_reported") != r["requested_model"]:
                raise ValueError(f"Unverified model for {r['run_id']}")
            usage = r.get("usage") or {}
            verdict = r.get("verdict") or {}
            rows.append({
                "id": r["run_id"], "group": r["group"], "scenario": r["task"],
                "arm": r["arm"], "model": r["requested_model"], "rep": r["repeat"],
                "status": r["status"], "pass": verdict.get("passed") is True,
                "reason": verdict.get("reason", r.get("error", "")),
                "seconds": r.get("wall_s"), "tool_seconds": r.get("tool_wait_s"),
                "review_seconds": r.get("review_wait_s", 0), "model_rounds": r["model_rounds"],
                "calls": len(r["calls"]), "tool_errors": sum(bool(c.get("error")) for c in r["calls"]),
                "result_chars": r.get("result_chars"), "input": usage.get("inputTokens"),
                "cached_input": usage.get("cachedInputTokens"), "output": usage.get("outputTokens"),
                "standard_usd": standard_estimate(r["requested_model"], usage),
            })
    return rows


def exclusions(paths):
    rows = {}
    for folder in {path.parent for path in paths}:
        manifest = folder / "instrumentation-exclusions.jsonl"
        if manifest.exists():
            for line in manifest.read_text().splitlines():
                if line.strip():
                    item = json.loads(line)
                    rows[item["run_id"]] = item
    return rows


def aggregate(rows):
    groups = defaultdict(list)
    for row in rows:
        groups[(row["group"], row["model"], row["arm"])].append(row)
    result = []
    for (scope, model, arm), group in sorted(groups.items()):
        done = [r for r in group if r["status"] == "completed"]
        passed = sum(r["pass"] for r in group)
        item = {"group": scope, "model": model, "arm": arm, "attempts": len(group),
                "completed": len(done), "passed": passed}
        for key in ("seconds", "tool_seconds", "calls", "model_rounds", "result_chars"):
            values = [r[key] for r in done if r[key] is not None]
            item["median_" + key] = round(median(values), 3) if values else None
        elapsed = [r["seconds"] for r in group]
        item["seconds_per_success"] = (round(sum(elapsed) / passed, 3)
                                       if passed and None not in elapsed else None)
        for key in ("input", "cached_input", "output"):
            # A missing bill for an interrupted attempt is unknown, not free.
            values = [r[key] for r in group]
            item["total_" + key] = sum(values) if all(v is not None for v in values) else None
        charged = [item["total_input"], item["total_output"]]
        item["tokens_per_success"] = (round(sum(charged) / passed)
                                      if passed and None not in charged else None)
        estimates = [r["standard_usd"] for r in group]
        item["standard_usd_per_success"] = (round(sum(estimates) / passed, 5)
                                            if passed and None not in estimates else None)
        input_rate, _, output_rate = STANDARD[model]
        item["no_cache_usd_per_success"] = (
            round((item["total_input"] * input_rate + item["total_output"] * output_rate)
                  / 1_000_000 / passed, 5) if passed and None not in charged else None)
        result.append(item)
    return result


def pairs(rows, surface):
    arm = {"guided": "ego-guided", "native": "ego-native", "batch": "ego"}[surface]
    def key(r):
        return r["group"], r["scenario"], r["model"], r["rep"]
    matched = {key(r) for r in rows if r["arm"] == arm} & {
        key(r) for r in rows if r["arm"] == "nodeul"
    }
    return [r for r in rows if r["arm"] in {"nodeul", arm} and key(r) in matched]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", nargs="+", type=Path)
    parser.add_argument("--include-ledger", action="store_true",
                        help="include one row per attempt, with its verdict and metrics")
    parser.add_argument("--surface", choices=("all", "guided", "native", "batch"), default="all",
                        help="compare only the same model, task and repetition on both surfaces")
    options = parser.parse_args()
    omitted = exclusions(options.runs)
    all_rows = ledger(options.runs, omitted)
    selected = all_rows if options.surface == "all" else pairs(all_rows, options.surface)
    report = {"groups": aggregate(selected), "instrumentation_exclusions": list(omitted.values())}
    if options.include_ledger:
        report["runs"] = selected
    print(json.dumps(report, indent=2, ensure_ascii=False))
