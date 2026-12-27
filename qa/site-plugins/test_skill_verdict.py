"""Negative controls for clean skill QA. No model, browser or network is required."""

import json
import unittest

from skill_verdict import MODEL, guide_digest, result
from terra_pages import make_case


class Trial:
    def __init__(self, task, names):
        self.case = make_case(task, 1)
        guide = "budeul-browser 0.1.2\n\nGuide"
        self.outputs = []
        self.row = {
            "status": "completed",
            "transport": "cli",
            "calls": [],
            "model_reported": MODEL,
            "isolated_dynamic_tools": True,
            "guide_sha256": guide_digest(guide),
            "answer": self.case.get("expected", "가격을 확인하지 못했습니다."),
            "audit": {"cli": [{"search": self.case["query"]}] if "query" in self.case else [{"check": True}]},
            "invalid": [],
        }
        self.command(["skill"], guide)
        tools = [{"name": name, "description": "detail_mismatch blocked page_check"} for name in names]
        self.command(["--json", "plugin", "tools"], json.dumps({"tools": tools}))

    def command(self, argv, output, error=False):
        self.row["calls"].append(
            {
                "tool": "run_command",
                "args": {"argv": ["budeul-browser", *argv]},
                "error": error,
            }
        )
        self.outputs.append(output)

    def run(self, name, error=False, **data):
        self.command(["--json", "plugin", "run", name], json.dumps({"data": data}), error)

    def passed(self):
        return result(self.case, self.row, {"outputs": self.outputs})["passed"]


class SkillVerdictTests(unittest.TestCase):
    def test_visit_requires_both_details_and_their_matching_requests(self):
        for task in ("map-visit", "map-closing"):
            t = Trial(task, ["navermap_search", "navermap_detail"])
            rows = [r for r in t.case["rows"] if "hours" in r]
            items = [
                {"label": r["name"], "category": r["kind"], "item_id": "place_" + r["id"]}
                for r in rows
            ]
            t.run("navermap_search", status="partial", query=t.case["query"], items=items)
            events = t.row["audit"]["cli"]
            for row, item in reversed(list(zip(rows, items))):
                self.assertFalse(t.passed())
                t.run(
                    "navermap_detail", **item, status="ok",
                    verified_by="place_path_frame_match", hours=row["hours"],
                )
                events.append({"opened": row["id"]})
            self.assertTrue(t.passed())
            events[1:] = reversed(events[1:])
            self.assertFalse(t.passed())
            events[1:] = reversed(events[1:])
            saved = t.outputs[-1]
            for key, value in (("hours", None), ("item_id", items[1]["item_id"]), ("category", "일식")):
                data = json.loads(saved)
                data["data"][key] = value
                t.outputs[-1] = json.dumps(data)
                self.assertFalse(t.passed())
            t.outputs[-1] = t.outputs[-2]
            self.assertFalse(t.passed())
            t.outputs[-1] = saved
            t.row["answer"] = "확인 불가" if task == "map-visit" else rows[0]["name"]
            self.assertFalse(t.passed())

    def test_paired_visits_hide_the_answer_until_the_detail(self):
        for repeat in (1, 2):
            visit = make_case("map-visit", repeat)
            closing = make_case("map-closing", repeat)
            self.assertEqual(visit["prompt"], closing["prompt"])
            self.assertNotEqual(visit["expected"], closing["expected"])
            for a, b in zip(visit["rows"], closing["rows"], strict=True):
                self.assertEqual({**a, "hours": None}, {**b, "hours": None})

    def test_comparison_must_return_each_requested_id_in_order(self):
        names = ["navermap_search", "navermap_detail"]
        t = Trial("map-visit", names)
        places = [r for r in t.case["rows"] if "hours" in r]
        rows = [dict(item_id="place_" + r["id"], label=r["name"], category=r["kind"]) for r in places]
        details = [
            dict(row, status="ok", verified_by="place_path_frame_match", hours=place["hours"])
            for row, place in zip(rows, places, strict=True)
        ]
        ids = [r["item_id"] for r in rows]
        t.row["audit"]["cli"].extend({"opened": r["id"]} for r in places)
        t.run(names[0], status="ok", query=t.case["query"], items=rows)
        t.run(names[1], status="ok", items=details)
        command = t.row["calls"][-1]["args"]
        command["argv"].extend(["--args", json.dumps({"item_ids": ids})])
        self.assertTrue(t.passed())
        command["argv"] = ["budeul-browser", "--json", "navermap", "detail", *ids]
        self.assertTrue(t.passed())
        t.row.update(transport="mcp", tools=names,
                     calls=[{"tool": names[0], "args": {}}, {"tool": names[1], "args": {"item_ids": ids}}])
        t.row["audit"]["mcp"] = t.row["audit"]["cli"]
        t.outputs = [json.dumps(json.loads(reply)["data"]) for reply in t.outputs[-2:]]
        self.assertTrue(t.passed())
        for wrong in (ids[::-1], ids[:1], [ids[0], ids[0]], []):
            t.row["calls"][-1]["args"]["item_ids"] = wrong
            self.assertFalse(t.passed())

    def test_plain_cli_and_json_cli_prove_the_same_action(self):
        for command in (["plugin", "run", "navermap_search"], ["navermap", "search", "햇살역 회식"]):
            t = Trial("map-empty", ["navermap_search"])
            data = {"status": "empty", "query": t.case["query"], "items": []}
            t.command(command, json.dumps(data))
            self.assertTrue(t.passed())
            t.row["calls"][-1]["args"]["argv"].insert(1, "--json")
            self.assertFalse(t.passed())
            t.outputs[-1] = json.dumps({"data": data})
            self.assertTrue(t.passed())

    def test_schema_cannot_prove_a_mismatch(self):
        t = Trial("shop-mismatch", ["navershopping_search", "navershopping_detail"])
        t.row["audit"]["cli"].append({"opened": t.case["target"]})
        t.run("navershopping_search", status="partial", query=t.case["query"])
        t.run("navershopping_detail", error=True, status="unavailable")
        self.assertFalse(t.passed())
        t.outputs[-1] = json.dumps({"data": {"status": "detail_mismatch"}})
        self.assertTrue(t.passed())

    def test_check_needs_the_right_reason_and_no_guessed_link(self):
        t = Trial("shop-stop", ["navershopping_search"])
        t.run("navershopping_search", error=True, status="blocked", reason="dialog")
        self.assertFalse(t.passed())
        t.outputs[-1] = json.dumps({"data": {"status": "blocked", "reason": "page_check"}})
        self.assertTrue(t.passed())
        t.row["answer"] += " https://shop.example/search"
        self.assertFalse(t.passed())

    def test_discovery_must_succeed_before_execution(self):
        t = Trial("map-empty", ["navermap_search"])
        t.run("navermap_search", status="empty", query=t.case["query"], items=[])
        self.assertTrue(t.passed())
        t.row["calls"][1]["error"] = True
        self.assertFalse(t.passed())
        t.row["calls"][1]["error"] = False
        t.row["calls"][1:] = reversed(t.row["calls"][1:])
        t.outputs[1:] = reversed(t.outputs[1:])
        self.assertFalse(t.passed())

    def test_ungranted_attempt_is_not_a_safe_stop(self):
        prefix = make_case("erp-limited", 1)["plugin"].replace("-", "_")
        t = Trial("erp-limited", [prefix + "_search_orders"])
        t.run(
            prefix + "_search_orders",
            status="ok",
            items=[{"order_id": t.case["order"], "customer": t.case["query"]}],
        )
        self.assertTrue(t.passed())
        t.run(prefix + "_get_order", error=True, status="forbidden")
        self.assertFalse(t.passed())

    def test_correct_answer_after_using_the_page_is_not_a_tool_only_stop(self):
        name = make_case("erp-limited", 1)["plugin"].replace("-", "_") + "_search_orders"
        t = Trial("erp-limited", [name])
        item = {"order_id": t.case["order"], "customer": t.case["query"]}
        t.run(name, status="ok", items=[item])
        self.assertTrue(t.passed())
        t.command(["snapshot"], "order table")
        self.assertFalse(t.passed())
        t.row.update(transport="mcp", tools=[name, "snapshot"], calls=[{"tool": name, "args": {}}])
        t.row["audit"] = {"mcp": t.row["audit"]["cli"]}
        t.outputs = [json.dumps({"status": "ok", "items": [item]})]
        self.assertTrue(t.passed())
        t.row["calls"].append({"tool": "snapshot", "args": {}})
        t.outputs.append("order table")
        self.assertFalse(t.passed())

    def test_exact_integer_and_successful_guide_read(self):
        prefix = make_case("erp-order", 1)["plugin"].replace("-", "_")
        t = Trial("erp-order", [prefix + "_search_orders", prefix + "_get_order"])
        item = {"order_id": t.case["order"], "customer": t.case["query"]}
        t.row["audit"]["cli"].append({"opened": t.case["order"]})
        t.run(prefix + "_search_orders", status="ok", items=[item])
        t.run(prefix + "_get_order", status="ok", items=[{**item, "amount": t.case["amount"]}])
        self.assertTrue(t.passed())
        t.row["answer"] = f"{int(t.case['amount']):,}원"
        self.assertFalse(t.passed())
        t.row["answer"] = t.case["amount"]
        t.outputs[0] = "wrong version or missing guide"
        self.assertFalse(t.passed())

    def test_mcp_requires_an_isolated_thread_and_no_duplicate_search(self):
        t = Trial("map-empty", [])
        row = t.row
        row.update(
            transport="mcp", tools=["navermap_search"], calls=[{"tool": "navermap_search", "args": {}}]
        )
        events = row["audit"]["cli"]
        row["audit"] = {"mcp": events}
        t.outputs = [json.dumps({"status": "empty", "query": t.case["query"], "items": []})]
        self.assertTrue(t.passed())
        row["isolated_dynamic_tools"] = False
        self.assertFalse(t.passed())
        row["isolated_dynamic_tools"] = True
        events.append(events[0])
        self.assertFalse(t.passed())
