"""Rejudge saved search/default-wait evidence, separately from the off-clock witness."""
import argparse
import collections
import hashlib
import json
import re
import statistics
from pathlib import Path

from ego_benchmark_tasks import TASKS, observed_page_text, search_result_details, search_result_fields
from ego_nodeul_benchmark import grade
from ego_nodeul_summary import standard_estimate


def readiness(text, task):
    text = observed_page_text(text)
    if task == "busy":
        present = [key for key, term in (("ready", "버튼을 눌렀습니다"), ("initial", "움직이는 중")) if term in text]
    else:
        present = [key for key, pattern in (
            ("ready", r"서쪽\s*정원|검색\s*완료"), ("loading", r"찾는 중"), ("initial", r"검색을 기다립니다")
        ) if re.search(pattern, text)]
    if len(present) > 1:
        return "mixed-inspect-trace"
    return present[0] if present else "undetermined"


def nodeul_trigger_step(task, args, output, previous):
    for i, step in enumerate(args.get("steps", []), 1):
        op, ref = step.get("do"), step.get("ref", "")
        line = next((line for line in previous.splitlines()
                     if ref and f"[ref={ref}]" in line and "button" in line), "")
        intended = ("눌러 보기" if task == "busy" else "검색") in line
        submit = (op == "click" and intended) or (
            task != "busy" and op == "press" and str(step.get("key", "")).lower() in ("enter", "return"))
        if submit and re.search(rf"^{i} {op}\b[^\n]*?\bok\b", output, re.M):
            return i
    return None


def trigger(task, call, output, previous):
    name, args = call["tool"], call["args"]
    if name == "act":
        return nodeul_trigger_step(task, args, output, previous) is not None
    if name != "ego_nodejs" or call.get("review", {}).get("decision") != "approve":
        return False
    source = args.get("code", "")
    clicking = re.search(r"\.(?:click|dblclick)\s*\(", source) is not None
    enter = re.search(r"\.(?:press|type)\s*\([^)]*['\"](?:Enter|Return)['\"]", source, re.I) is not None
    if not clicking and not enter:
        return False
    # The isolated action tasks each have one trigger, except the busy page's named stop
    # button. A click whose only explicit target is the search input is not submission.
    if clicking and not enter and "search" in task:
        selectors = re.findall(r"\.click\s*\(\s*['\"]([^'\"]+)['\"]", source)
        input_refs = set(re.findall(r"(?:searchbox|textbox|input) \[ref=(\d+)", previous))
        if selectors and all("input" in sel.lower() or sel in ("#query", "#searchbox")
                             or (sel.startswith("@") and sel[1:] in input_refs) for sel in selectors):
            return False
    return (not call["error"] or readiness(output, task) in ("ready", "loading")
            or bool(re.search(r"waitFor(?:Function|Selector) (?:timed out|timeout)", output, re.I)))


def observation(task, call, output, same):
    if call['error'] and not output.strip():
        return False
    if call['tool'] == "act":
        return "[view]" in output or readiness(output, task) == "ready"
    if call['tool'] in ("find", "extract", "snapshot"):
        return bool(output.strip())
    if call['tool'] == "ego_nodejs":
        code = call["args"].get("code", "")
        if same:
            actions = list(re.finditer(r"\.(?:click|press|type)\s*\(", code))
            if actions:
                code = code[actions[-1].start():]
        return bool(output.strip()) and (readiness(output, task) == "ready"
                                         or re.search(r"\.(?:snapshot|evaluate|waitForFunction|waitForSelector)\s*\(", code) is not None)
    return False


def first_read(task, record, outputs):
    calls = record["calls"]
    result = {"trigger_call": None, "first_post_action_read": None, "first_read_state": None,
              "first_ready_read": None, "action_tool_s": None, "trigger_call_state": None,
              "trigger_origin": None, "explicit_until": False, "nodeul_wait_step": False,
              "ego_wait_api": False, "ego_fixed_sleep": False, "receipts": [],
              "first_read_nodeul_until": False, "first_read_fixed_wait": False,
              "first_read_condition_wait": False}
    for call in calls:
        args = call["args"]
        if call["tool"] == "act":
            result["explicit_until"] |= args.get("until") is not None
            result["nodeul_wait_step"] |= any(s.get("do") == "wait" for s in args.get("steps", []))
        else:
            code = args.get("code", "")
            result["ego_wait_api"] |= bool(re.search(r"\.waitFor(?:Function|Selector|URL|LoadState|Timeout)\s*\(", code))
            result["ego_fixed_sleep"] |= "setTimeout" in code or ".waitForTimeout(" in code
    if task != "busy" and not task.startswith("search-"):
        return result
    previous = ""
    held = 0.0
    trigger_start = None
    for i, (call, text) in enumerate(zip(calls, outputs), 1):
        net_start = call["start_s"] - held
        held += call.get("review_wait_s", 0)
        if result["trigger_call"] is None and trigger(task, call, text, previous):
            trigger_start = net_start
            if call["tool"] == "act":
                result["trigger_step"] = nodeul_trigger_step(task, call["args"], text, previous)
            result.update(trigger_call=i, trigger_origin="action", action_tool_s=call['wall_s'],
                          trigger_call_state=readiness(text, task))
        if result["trigger_call"] is not None and observation(task, call, text, i == result["trigger_call"]):
            state = readiness(text, task)
            if result["first_post_action_read"] is None:
                # Only waits between the triggering call and the first read are prohibited
                # by the first-read control. A later recovery wait stays in the global flags.
                for offset, between in enumerate(calls[result["trigger_call"] - 1:i]):
                    args = between["args"]
                    if between["tool"] == "act":
                        result["first_read_nodeul_until"] |= bool(args.get("until"))
                        steps = args.get("steps", [])
                        if offset == 0:
                            steps = steps[result.get("trigger_step", 1) - 1:]
                        for step in steps:
                            if step.get("do") == "wait":
                                result["first_read_fixed_wait"] |= "ms" in step
                                result["first_read_condition_wait"] |= "ms" not in step
                    elif between["tool"] == "ego_nodejs":
                        code = args.get("code", "")
                        if offset == 0:
                            clicks = list(re.finditer(r"\.(?:click|press|type)\s*\(", code))
                            if clicks:
                                code = code[clicks[-1].start():]
                        result["first_read_fixed_wait"] |= bool(re.search(r"setTimeout|\.waitForTimeout\s*\(", code))
                        result["first_read_condition_wait"] |= bool(re.search(
                            r"\.waitFor(?:Function|Selector|URL|LoadState)\s*\(|new MutationObserver|requestAnimationFrame|setInterval", code))
                visible = observed_page_text(text)
                complete = ("버튼을 눌렀습니다" in visible if task == "busy"
                            else all(search_result_fields(visible)))
                if task.startswith("search-"):
                    name, count, full_list = search_result_details(visible)
                    result.update(first_read_has_name=name, first_read_has_count=count,
                                  first_read_has_all_names=full_list)
                result.update(first_post_action_read=i, first_read_state=state, first_read_contains_answer=complete,
                              trigger_start_to_first_read_s=round(net_start + call["wall_s"] - trigger_start, 4))
            if state == "ready" and result["first_ready_read"] is None:
                result["first_ready_read"] = i
                result["trigger_start_to_first_ready_s"] = round(net_start + call["wall_s"] - trigger_start, 4)
        if call["tool"] == "act":
            result["receipts"] += [line for line in text.splitlines() if re.match(r"^\d+ ", line)][:16]
        previous += "\n" + text
    if result["first_post_action_read"] is not None:
        result["later_tool_calls"] = len(calls) - result["first_post_action_read"]
        if result["first_ready_read"] is not None:
            result["calls_between_first_read_and_ready"] = result["first_ready_read"] - result["first_post_action_read"]
    return result


def load(root):
    rows = []
    for variant in ("baseline", "ego", "candidate"):
        ledger = root / variant / "runs.jsonl"
        if not ledger.exists():
            continue
        for r in map(json.loads, ledger.open()):
            trace = json.loads((ledger.parent / (r["run_id"] + ".json")).read_text())
            task = TASKS[r["task"]]
            verdict = grade(task, r, trace, r.get("audit", {}))
            case = {"variant": variant, "task": r["task"], "model": r["requested_model"], "rep": r["repeat"],
                    "run_id": r["run_id"], "status": r["status"], "passed": verdict["passed"],
                    "correctness": verdict["correctness"], "grounded": verdict["grounded"],
                    "reason": verdict["reason"], "seconds": r.get("wall_s"), "tool_s": r.get("tool_wait_s"),
                    "calls": len(r["calls"]), "rounds": r.get("model_rounds"), "review_s": r.get("review_wait_s"),
                    "result_chars": r.get("result_chars"), "usage": r["usage"],
                    "standard_estimate_usd": standard_estimate(r["requested_model"], r["usage"]),
                    "terminal_state": (readiness(trace["witness"], r["task"]) if
                                       r["task"] == "busy" or r["task"].startswith("search-") else None)}
            first_goto = next((c for c in r["calls"] if (
                any(step.get("do") == "goto" for step in c["args"].get("steps", [])) or
                ".goto(" in c["args"].get("code", "")) and not c["error"]), None)
            case["goto_tool_s"] = first_goto["wall_s"] if first_goto else None
            case["other_wall_s"] = r.get("other_wall_s")
            versions = r.get("versions", {})
            case["image_id"] = versions.get("container_image_full", versions.get("image_id"))
            case["copied_fixture_sha256"] = versions.get("search_fixture_sha256")
            case["guide_sha256"] = (r.get("guide") or {}).get("sha256")
            case["prompt_sha256"] = hashlib.sha256(r["prompt"].encode()).hexdigest()
            case["model_matches"] = r.get("model_reported") == r["requested_model"] and not r.get("rerouted_to")
            case["effort"] = r.get("effort")
            case["saved_pass"] = r.get("verdict", {}).get("passed")
            case.update(first_read(r["task"], r, trace["outputs"]))
            rows.append(case)
    return rows


def summarize(rows):
    def median(key):
        values = [r[key] for r in rows if r.get(key) is not None]
        return round(statistics.median(values), 4) if values else None
    success = sum(r["passed"] for r in rows)
    estimates = [r["standard_estimate_usd"] for r in rows]
    charge = sum(estimates) if all(x is not None for x in estimates) else None
    scans = [r for r in rows if r["task"] == "busy" or r["task"].startswith("search-")]
    same_call = [r for r in scans if r["trigger_call"] is not None and r["first_post_action_read"] == r["trigger_call"]]
    eligible = [r for r in same_call if
                not any(r[k] for k in ("first_read_nodeul_until", "first_read_fixed_wait", "first_read_condition_wait"))]
    return {"runs": len(rows), "passed": success, "median_session_s": median("seconds"),
            "median_tool_s": median("tool_s"), "median_calls": median("calls"),
            "median_goto_tool_s": median("goto_tool_s"), "median_trigger_tool_s": median("action_tool_s"),
            "median_from_trigger_start_to_first_read_s": median("trigger_start_to_first_read_s"),
            "median_other_wall_s": median("other_wall_s"),
            "median_model_rounds": median("rounds"), "estimated_usd_sum": charge,
            "estimated_usd_per_pass": charge / success if success and charge is not None else None,
            "first_observations": dict(collections.Counter(r["first_read_state"] or "no-read" for r in scans)),
            "same_call_observations": len(same_call),
            "same_call_ready_signal": sum(r["first_read_state"] == "ready" for r in same_call),
            "same_call_complete_answer": sum(bool(r.get("first_read_contains_answer")) for r in same_call),
            "later_recovery_from_nonready": sum(r["first_read_state"] in ("initial", "loading", "undetermined")
                                               and bool(r["first_ready_read"]) for r in scans),
            "default_same_call": len(eligible),
            "default_same_call_ready_signal": sum(r["first_read_state"] == "ready" for r in eligible),
            "default_same_call_with_answer": sum(bool(r.get("first_read_contains_answer")) for r in eligible),
            "explicit_until_on_first_read": sum(r["first_read_nodeul_until"] for r in scans),
            "fixed_wait_on_first_read": sum(r["first_read_fixed_wait"] for r in scans),
            "condition_wait_on_first_read": sum(r["first_read_condition_wait"] for r in scans)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--write", action="store_true", help="save recomputed rows in the experiment directory")
    parser.add_argument("--all", action="store_true", help="process primary, first-read and generalization ledgers")
    args = parser.parse_args()
    overview = []
    checks = []
    for phase, base in ([("primary", args.out), ("first-read", args.out / "first-read"),
                         ("generalization", args.out / "generalization")] if args.all else [("selected", args.out)]):
        if not base.is_dir():
            continue
        rows = load(base)
        if args.write:
            audit_keys = ("variant", "run_id", "task", "model", "rep", "model_matches", "effort", "status",
                          "image_id", "copied_fixture_sha256", "guide_sha256", "prompt_sha256", "saved_pass")
            checks.extend({"phase": phase, **{k: row[k] for k in audit_keys}, "rejudged_pass": row["passed"]}
                          for row in rows)
            (base / "metrics.jsonl").write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows))
        for variant in ("baseline", "ego", "candidate"):
            cases = [r for r in rows if r["variant"] == variant]
            if not cases:
                continue
            stats = summarize(cases)
            print(phase, variant, f'{stats["passed"]}/{stats["runs"]}', "wall median",
                  stats["median_session_s"], "first state", stats["first_observations"])
            overview.append({"phase": phase, "variant": variant, **stats,
                             "by_task": {t: summarize([r for r in cases if r["task"] == t])
                                         for t in sorted({r["task"] for r in cases})},
                             "by_model": {m: summarize([r for r in cases if r["model"] == m])
                                          for m in sorted({r["model"] for r in cases})}})
    if args.write and args.all:
        (args.out / "summary.json").write_text(json.dumps(overview, ensure_ascii=False, indent=2) + "\n")
        groups = collections.defaultdict(set)
        for check in checks:
            groups[check["phase"], check["task"]].add(check["prompt_sha256"])
        audit = {"count": len(checks),
                 "unique_cells": len({(r["phase"], r["variant"], r["task"], r["model"], r["rep"]) for r in checks}),
                 "unique_ids": len({r["run_id"] for r in checks}),
                 "model_and_effort_mismatch": [r["run_id"] for r in checks if not r["model_matches"] or r["effort"] != "medium"],
                 "changed_verdict": [r["run_id"] for r in checks if r["saved_pass"] != r["rejudged_pass"]],
                 "mixed_prompts_per_task_and_phase": [f"{phase}/{task}" for (phase, task), h in groups.items() if len(h) > 1],
                 "runs": checks}
        (args.out / "audit.json").write_text(json.dumps(audit, ensure_ascii=False, indent=2) + "\n")


if __name__ == "__main__":
    main()
