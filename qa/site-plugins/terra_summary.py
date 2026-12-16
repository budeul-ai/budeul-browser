"""Re-score paired browser runs from immutable responses, keeping the original path checks."""

import argparse
import csv
import json
import math
import statistics
from pathlib import Path

from terra import MODEL, TASKS, digest, judge, make_case


def metrics(rows):
    counted = [r for r in rows if r["tokens"] is not None]
    data = {"runs": len(rows), "measured": len(counted)}
    for key in [
        "success",
        "strict_path",
        "matched",
        "evidence",
        "wrong_item",
        "ad",
        "false_match",
        "extra_detail",
        "repeated_search",
        "used_plugin",
        "started_plugin",
        "with_errors",
        "with_invalid_input",
    ]:
        data[key] = sum(bool(r[key]) for r in rows)
    if counted:
        for key in [
            "calls",
            "errors",
            "invalid_input",
            "expected_refusals",
            "rounds",
            "input",
            "cached",
            "output",
            "tokens",
            "wall",
            "tool_time",
        ]:
            values = sorted(r[key] for r in counted)
            data[key] = {
                "median": round(statistics.median(values), 4),
                "total": round(sum(values), 4),
                "p95": values[math.ceil(0.95 * len(values)) - 1],
            }
    return data


def score(folder, row):
    task = row["task"]
    case = make_case(task, row["repeat"])
    if row["case_sha256"] != digest(case) or row["prompt"] != case["prompt"]:
        raise ValueError("task changed since collection")
    if row.get("model_reported") != MODEL or row.get("rerouted_to"):
        raise ValueError("wrong or unconfirmed model")
    trace = json.loads((folder / "traces" / (row["run_id"] + ".json")).read_text())
    if row["tools_sha256"] != digest(trace["tools"]):
        raise ValueError("tool inventory changed")
    # Keep the initial, stricter comparison. Reproduce it before also scoring
    # correct task completion when an unrequested read of the right row occurred.
    original = judge(case, row, trace)
    if original != row["verdict"]:
        raise ValueError("original verdict is not reproducible")
    events = [e for entries in row["audit"].values() for e in entries]
    opened = [e["opened"] for e in events if "opened" in e]
    target = case["target"]
    sequence = any(e.get("search") == case["query"] for e in events)
    correct_opens = all(v == target for v in opened) and (not case["detail"] or target in opened)
    ok = all(
        (row["status"] == "completed", original["matched"], original["evidence"], sequence, correct_opens)
    )
    calls = row["calls"]
    replies = [output for call, output in zip(calls, trace["outputs"]) if call.get("error")]
    invalid_input = sum("invalid_argument" in output for output in replies)
    expected_refusals = sum(
        case["task"] == "shop-mismatch" and "detail_mismatch" in output for output in replies
    )
    usage = row["usage"]
    tools = [c["tool"] for c in calls]

    def plugin(name):
        return name.startswith(("navermap_", "navershopping_"))

    return {
        "task": task,
        "repeat": row["repeat"],
        "mode": row["mode"],
        "status": row["status"],
        "success": ok,
        "strict_path": original["passed"],
        "matched": original["matched"],
        "evidence": original["evidence"],
        "wrong_item": original["other_item_opened"],
        "ad": bool(original["ads_opened"]),
        "false_match": original["false_match"],
        "extra_detail": len(opened) > int(case["detail"]),
        "repeated_search": original["repeat_search"],
        "used_plugin": any(map(plugin, tools)),
        "started_plugin": bool(tools and plugin(tools[0])),
        "with_errors": any(c.get("error") for c in calls),
        "calls": len(calls),
        "errors": sum(bool(c.get("error")) for c in calls),
        "invalid_input": invalid_input,
        "with_invalid_input": invalid_input > 0,
        "expected_refusals": expected_refusals,
        "rounds": row["model_rounds"],
        "tokens": usage.get("totalTokens"),
        "input": usage.get("inputTokens"),
        "cached": usage.get("cachedInputTokens", 0),
        "output": usage.get("outputTokens"),
        "wall": row.get("wall_s"),
        "tool_time": row.get("tool_wait_s"),
        "tools": " ".join(tools),
        "run_id": row["run_id"],
    }


def read(folder):
    cohort = json.loads((folder / "cohort.json").read_text())
    seen = set()
    records = []
    schemas = {}
    for line in (folder / "runs.jsonl").read_text().splitlines():
        row = json.loads(line)
        key = row["repeat"], row["task"], row["mode"]
        if key in seen or row["image"] != cohort["image"] or row["requested_model"] != MODEL:
            raise ValueError("invalid or duplicate cell")
        if schemas.setdefault(row["mode"], row["tools_sha256"]) != row["tools_sha256"]:
            raise ValueError("tool inventory changed within the group")
        seen.add(key)
        records.append(score(folder, row))
    return records


def summarize(records):
    result = {}
    for mode in sorted({r["mode"] for r in records}):
        rows = [r for r in records if r["mode"] == mode]
        result[mode] = metrics(rows)
        result[mode]["by_task"] = {task: metrics([r for r in rows if r["task"] == task]) for task in TASKS}
    return result


def save(folder):
    records = read(folder)
    output = summarize(records)
    (folder / "paired.json").write_text(json.dumps(output, ensure_ascii=False, indent=2) + "\n")
    with (folder / "trials.csv").open("w", encoding="utf-8-sig", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(records[0]))
        writer.writeheader()
        writer.writerows(records)
    for name, group in output.items():
        print(
            folder.name,
            name,
            group["success"],
            "/",
            group["runs"],
            "strict",
            group["strict_path"],
            "median calls, tokens, s",
            *[group.get(k, {}).get("median") for k in ("calls", "tokens", "wall")],
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folders", type=Path, nargs="+")
    for folder in parser.parse_args().folders:
        save(folder)
