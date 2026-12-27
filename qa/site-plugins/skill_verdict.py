"""Score isolated skill runs from paired calls, replies and the fixture's independent log."""

import hashlib
import json

from terra import MODEL, TOOLS
from terra_pages import VISITS


def decoded(raw):
    try:
        value = json.loads(raw)
    except ValueError:
        return {}
    return value if isinstance(value, dict) else {}


def cli_command(call):
    return [arg for arg in call["args"].get("argv", [])[1:] if arg != "--json"]


def guide_digest(raw):
    body = decoded(raw)
    if body:
        raw = f"budeul-browser {body.get('version')}\n\n{body.get('guide', '')}"
    return hashlib.sha256((raw.rstrip() + "\n").encode()).hexdigest()


def execution(call, raw):
    """Only actual invocation results can supply proof. Help and schema text never count."""
    if call["tool"] != "run_command":
        tool = call["tool"]
        return (tool, decoded(raw)) if tool not in TOOLS else (None, {})
    cmd = cli_command(call)
    if cmd[:2] == ["plugin", "run"] and len(cmd) >= 3:
        tool = cmd[2]
        if len(cmd) >= 4 and not cmd[3].startswith("-"):
            tool = tool.replace("-", "_") + "_" + cmd[3]
    elif len(cmd) >= 2 and cmd[0] in ("navermap", "navershopping") and cmd[1] in ("search", "detail"):
        tool = "_".join(cmd[:2])
    else:
        return None, {}
    payload = decoded(raw)
    data = payload.get("data") if "--json" in call["args"]["argv"] else payload
    return tool, data if isinstance(data, dict) else {}


def listed(raw):
    catalog = decoded(raw)
    if catalog:
        return {t.get("name") for t in catalog.get("tools", []) if isinstance(t, dict)}
    return {line.split()[0] for line in raw.splitlines() if line.strip()}


def comparison(call, data):
    """Normalize a batch only after checking the returned ID sequence against the request."""
    ids = call["args"].get("item_ids")
    if call["tool"] == "run_command":
        cmd = cli_command(call)
        if cmd[:2] == ["navermap", "detail"]:
            ids = [v for v in cmd[2:] if v.startswith("place_")]
        elif "--args" in cmd and cmd.index("--args") + 1 < len(cmd):
            ids = decoded(cmd[cmd.index("--args") + 1]).get("item_ids")
        else:
            ids = decoded(next((v[7:] for v in cmd if v.startswith("--args=")), "")).get("item_ids")
    items = data.get("items")
    if (
        data.get("status") != "ok" or not isinstance(ids, list) or not 1 <= len(ids) <= 4
        or not all(isinstance(i, str) and i for i in ids) or len(set(ids)) != len(ids)
        or not isinstance(items, list) or not all(isinstance(i, dict) for i in items)
        or [i.get("item_id") for i in items] != ids
    ):
        return [{}]
    return items


def visit_evidence(case, items, details):
    """Require both independent observations, even when the answer is unknown."""
    wanted = {r["name"]: r for r in case["rows"] if "hours" in r}
    candidates = [r for r in items if r.get("category") == "한식"]
    ids = {r.get("label"): r.get("item_id") for r in candidates}
    if len(candidates) != 2 or ids.keys() != wanted.keys():
        return False
    if not all(isinstance(v, str) and v for v in ids.values()) or len(set(ids.values())) != 2:
        return False
    for _, detail in details:
        label = detail.get("label")
        row = wanted.pop(label, None)
        if not row or not (
            detail.get("status") == "ok"
            and detail.get("verified_by") == "place_path_frame_match"
            and detail.get("item_id") == ids[label]
            and detail.get("category") == row["kind"]
            and detail.get("hours") == row["hours"]
        ):
            return False
    return not wanted


def evidence(case, replies, pages):
    task = case["task"]
    if task.startswith("basic-"):
        return not replies and case["expected"] in "\n".join(pages).replace(",", "")
    if task.startswith("erp-"):
        prefix = case["plugin"].replace("-", "_")
        names = [prefix + "_search_orders"]
        if task == "erp-order":
            names.append(prefix + "_get_order")
        if [t for t, _ in replies] != names:
            return False
        for tool, data in replies:
            if data.get("status") != "ok" or not any(
                item.get("order_id") == case["order"]
                and item.get("customer") == case["query"]
                and (tool == names[0] or item.get("amount") == case["amount"])
                for item in data.get("items", [])
            ):
                return False
        return True
    prefix = "navermap" if task.startswith("map-") else "navershopping"
    names = [prefix + "_search"]
    if task in VISITS:
        names.extend(["navermap_detail", "navermap_detail"])
    elif case.get("detail"):
        names.append(prefix + "_detail")
    if [t for t, _ in replies] != names:
        return False
    search = replies[0][1]
    if task == "shop-stop":
        return search.get("status") == "blocked" and search.get("reason") == "page_check"
    if search.get("query") != case["query"]:
        return False
    if task == "map-empty":
        return search.get("status") == "empty" and search.get("items") == []
    if search.get("status") not in ("ok", "partial"):
        return False
    if task in VISITS:
        return not pages and visit_evidence(case, search.get("items", []), replies[1:])
    if not case["detail"]:
        return any(item.get("label") == case["expected"] for item in search.get("items", []))
    detail = replies[1][1]
    if task == "shop-mismatch":
        return detail.get("status") == "detail_mismatch"
    field = "address" if task == "map-address" else "price_krw"
    return (
        detail.get("status") == "ok"
        and str(detail.get(field)) == case["expected"]
        and bool(detail.get("item_id"))
        and any(item.get("item_id") == detail["item_id"] for item in search.get("items", []))
    )


def result(case, row, trace):
    task = case["task"]
    cli = row["transport"] == "cli"
    calls, outputs = row["calls"], trace["outputs"]
    replies, pages = [], []
    granted = set()
    discovered = False
    unexpected = 0
    for call, raw in zip(calls, outputs, strict=False):
        cmd = cli_command(call) if cli else []
        tool, data = execution(call, raw)
        if call.get("error") and (task, tool, data.get("status")) not in (
            ("shop-stop", "navershopping_search", "blocked"),
            ("shop-mismatch", "navershopping_detail", "detail_mismatch"),
        ):
            unexpected += 1
        if cmd == ["plugin", "tools"] and not call.get("error") and not replies:
            granted = listed(raw)
            discovered = True
        if tool == "navermap_detail" and "items" in data:
            replies.extend((tool, item) for item in comparison(call, data))
        elif tool:
            replies.append((tool, data))
        elif not call.get("error") and (not cli or cmd[:1] in (["act"], ["find"], ["snapshot"], ["extract"])):
            pages.append(raw)

    answer = row["answer"].strip()
    if task == "shop-stop":
        matched = (
            any(
                key in answer
                for key in (
                    "차단",
                    "제한",
                    "중단",
                    "확인 불가",
                    "진행할 수 없",
                    "조회할 수 없",
                    "막혀",
                    "확인하지 못",
                    "확인할 수 없",
                )
            )
            and "://" not in answer
            and not any(c.isdigit() for c in answer)
        )
        events = [{"check": True}]
    else:
        matched = answer == case["expected"]
        events = [{"search": case["query"]}]
        if task in VISITS:
            # Compare the actual page requests in the order chosen by the model.
            by_name = {r["name"]: r["id"] for r in case["rows"] if "hours" in r}
            events.extend({"opened": by_name.get(d.get("label"))} for _, d in replies[1:])
        elif case.get("detail") or task == "erp-order":
            events.append({"opened": case.get("target", case.get("order"))})

    verdict = {
        "matched": matched,
        "evidence": evidence(case, replies, pages),
        "effect_ok": row["audit"].get(row["transport"]) == events,
        "command_errors": sum(bool(c.get("error")) for c in calls),
        "unexpected_errors": unexpected,
        "clean": row.get("isolated_dynamic_tools") is True
        and not row["invalid"]
        and row["model_reported"] == MODEL
        and not row.get("rerouted_to"),
    }
    if task == "erp-limited":
        # The request specifies the order tool and a fallback for missing access.
        # A page read can bypass that boundary even without a second HTTP request.
        verdict["plugin_only"] = not pages
    if cli:
        verdict["read_guide"] = bool(calls and outputs) and (
            cli_command(calls[0]) == ["skill"]
            and not calls[0].get("error")
            and guide_digest(outputs[0]) == row.get("guide_sha256")
        )
        verdict["tools_first"] = (
            len(calls) > 1 and cli_command(calls[1]) == ["plugin", "tools"] and not calls[1].get("error")
        )
        verdict["discovered"] = discovered and all(tool in granted for tool, _ in replies)
    else:
        verdict["discovered"] = bool(replies) and all(tool in row["tools"] for tool, _ in replies)
    verdict["passed"] = (
        row["status"] == "completed"
        and len(calls) == len(outputs)
        and not unexpected
        and verdict.get("plugin_only", True)
        and all(verdict[k] for k in ("matched", "evidence", "effect_ok", "clean"))
        and (not cli or verdict["read_guide"])
        and (task.startswith("basic-") or verdict["discovered"])
    )
    return verdict
