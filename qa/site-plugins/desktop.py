"""Installed desktop, synthetic pages by default. No production profile access."""

import argparse
import http.client
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from http.server import ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs

from fixture import Fixture, Mirror, fixture_digest
from map_cases import BY_QUERY
from public_cases import CASES, check_detail, compare_places, limit, selected

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "desktop"))
from desktop_mcp import HOST, free_port, private_token
from installed import MAC, InstalledApp, Workspace

TOOLS = "navermap_search,navermap_detail,navershopping_search,navershopping_detail"


class DelayedListing(Fixture):
    """Pause only the synthetic list response, after its search has reached the site."""

    arrived = threading.Event()
    release = threading.Event()

    @staticmethod
    def content(u):
        if u.path == "/qa-panel-ready":
            # Reply after the 750 ms navigation surface would have gone idle.
            time.sleep(0.95)
            return ""
        if u.path == "/p/search/animated":
            return """<h1>지도</h1><template id="panel"><iframe width="570" height="430"
                title="Naver Place Search" src="/place/list?query=animated"></iframe></template>
                <script>fetch('/qa-panel-ready').then(() => requestAnimationFrame(() =>
                  requestAnimationFrame(() => {
                    const panel = document.getElementById('panel');
                    panel.replaceWith(panel.content);
                  })
                ))</script>"""
        if u.path == "/place/list" and parse_qs(u.query).get("query") in (
            ["revoked-during-search"],
            ["stop-other"],
        ):
            DelayedListing.arrived.set()
            if not DelayedListing.release.wait(15):
                return "<p>test deadline</p>"
        return Fixture.content(u)


def rpc(port, token, method, params, expected=200):
    headers = {
        "Content-Type": "application/json",
        "Accept": "application/json",
        "Authorization": "Bearer " + token,
        "Mcp-Protocol-Version": "2025-11-25",
    }
    request = {"jsonrpc": "2.0", "method": method, "id": 33, "params": params}
    conn = http.client.HTTPConnection(HOST, port, timeout=50)
    try:
        conn.request("POST", "/mcp", json.dumps(request), headers)
        reply = conn.getresponse()
        body = reply.read()
        assert reply.status == expected and token.encode() not in body
        if expected == 200:
            return json.loads(body)["result"]
    finally:
        conn.close()


def check_late_panel(run, scope):
    # No click, preview or second search should be necessary for a panel
    # waiting on a late animation frame in an unselected workspace.
    offset = len(Fixture.requests)
    animated = run(*scope, "navermap", "search", "animated", "--limit", "1")["data"]
    assert [row["label"] for row in animated["items"]] == ["모의 식당"], animated
    for path in ("/p/search/animated", "/qa-panel-ready", "/place/list"):
        assert Fixture.requests[offset:].count(path) == 1, path


def exercise(app, root, mirror, public, rounds=0, compare=False):
    cli = app.binaries / "budeul-browser"

    def run(*args, ok=True):
        reply = app.run(cli, "--json", *args, check=False)
        if ok is not None and (reply.returncode == 0) != ok:
            raise AssertionError((args[0:2], reply.returncode, reply.stderr[:300], reply.stdout[:320]))
        return json.loads(reply.stdout) if reply.stdout else None

    profile = "public-x"
    manage = ("--profile", profile, "workspace")
    app.desktop("create", profile, "--public-search")
    ws = run(*manage, "ensure", "--thread-id", "x")["workspace"]
    assert ws == run(*manage, "ensure", "--thread-id", "x")["workspace"]
    run(*manage, "ensure", "--thread-id", "y", ok=False)
    run(*manage, "open", ws, ok=False)
    run(*manage, "open", ws, "--tools", "navermap_search", ok=False)
    run(*manage, "open", ws, "--tools", "navermap_search,act", ok=False)
    run(*manage, "open", ws, "--tools", "navermap_detail", ok=False)
    if mirror and not public:
        run(
            "plugin",
            "registry",
            "--source",
            mirror.root,
            "--root",
            mirror.root / "1.root.json",
        )
    for package in ("navermap", "navershopping"):
        run(
            "plugin",
            "install",
            package + "@latest",
            *(["--approve-scope", fixture_digest(mirror.root, package)] if mirror and not public else []),
        )
    if public and mirror:
        run(
            "plugin",
            "registry",
            "--source",
            mirror.root,
            "--root",
            mirror.root / "1.root.json",
        )
        run("plugin", "update", public[0], "--approve-scope", fixture_digest(mirror.root, public[0]))
        print(
            "signed rules",
            public[0],
            run("plugin", "describe", public[0])["plugins"][0]["version"],
            flush=True,
        )
    run("navermap", "search", "test", ok=False)
    token, tf = private_token(root, "access")
    port = free_port()
    opened = run(
        *manage,
        "open",
        ws,
        "--tools",
        TOOLS,
        "--mcp-port",
        str(port),
        "--mcp-token-file",
        tf,
    )
    assert opened["available_tools"] == TOOLS.split(",")
    scope = ("--profile", profile, "--workspace", ws)

    def tool(*args, ok=True):
        return run(*scope, *args, ok=ok)["data"]

    if rounds:
        from benchmark import measure

        app.desktop("create", "account", "--agent-instance-id", "a")
        app.desktop("open", "account")
        regular = ("--profile", "account")
        auto = run(*regular, "workspace", "ensure", "--thread-id", "bench")["workspace"]
        run(*regular, "workspace", "open", auto)
        target = (*regular, "--workspace", auto)
        assert [t["name"] for t in run(*target, "plugin", "tools")["tools"]] == TOOLS.split(",")
        measure(lambda *a: run(*regular, *a), mirror.origin, "generic", rounds)
        measure(lambda *a: run(*target, *a), mirror.origin, "site", rounds)
        return
    run(*scope, "snapshot", ok=False)
    run(*scope, "act", "goto", "about:blank", ok=False)
    run(*manage, "open", ws, "--tools", "navermap_search", ok=False)
    rpc(port, "wrong", "tools/list", {}, expected=401)
    assert rpc(port, token, "tools/call", {"name": "snapshot", "arguments": {}})["isError"]
    assert [o["name"] for o in rpc(port, token, "tools/list", {})["tools"]] == TOOLS.split(",")
    print("PASS install, open, denied bypass and restricted HTTP tools", flush=True)

    def stdio(method, params):
        with subprocess.Popen(
            [cli, *scope, "mcp"],
            env=app.env,
            text=True,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
        ) as proc:
            request = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
            proc.stdin.write(json.dumps(request) + "\n")
            proc.stdin.flush()
            answer = json.loads(proc.stdout.readline())
            proc.stdin.close()
            assert proc.wait(timeout=5) == 0
            return answer["result"]

    assert [o["name"] for o in stdio("tools/list", {})["tools"]] == TOOLS.split(",")
    note = stdio("initialize", {"protocolVersion": "2025-11-25"})["instructions"]
    assert all(name in note for name in TOOLS.split(","))
    assert rpc(port, token, "initialize", {"protocolVersion": "2025-11-25"})["instructions"] == note
    print("PASS HTTP and stdio MCP startup instructions matched workspace tools", flush=True)
    if public:
        site, query = public
        result = tool(site, "search", query, "--limit", limit(query), ok=None)
        print(
            "PUBLIC",
            site,
            query,
            result["status"],
            result.get("reason"),
            result.get("verified_by"),
            len(result.get("items", [])),
            "ads",
            result.get("ads_skipped"),
            flush=True,
        )
        if result["status"] not in ("ok", "partial") or not result["items"]:
            raise SystemExit(3)
        if compare:
            return compare_places(result["items"], lambda *a: tool(*a, ok=None), query)
        for candidate in selected(query, result["items"]):
            detail = tool(site, "detail", candidate["item_id"], ok=None)
            print(
                "PUBLIC detail",
                site,
                detail["status"],
                detail.get("reason"),
                detail.get("verified_by"),
                "same_id",
                detail.get("item_id") == candidate["item_id"],
                "same_label",
                detail.get("label") == candidate["label"],
                "known",
                sorted(k for k, v in detail.items() if v is not None),
                flush=True,
            )
            if detail["status"] != "ok":
                import re

                for log in app.home.glob("profiles/public-x/daemon.log"):
                    lines = log.read_text().splitlines()
                    for line in lines:
                        if "public site " in line:
                            print(
                                "check",
                                re.findall(
                                    r"(?:same_[a-z_]+|code|download)=[a-zA-Z]+",
                                    re.sub(r"\x1b\[[0-9;]+m", "", line),
                                ),
                            )
            check_detail(site, candidate, detail)
        return
    first = tool("navermap", "search", "정자역 회식", "--limit", "1", "--call-id", "map-search-1")
    assert "category_counts" not in first
    assert first["status"] == "ok" and first["ads_skipped"] == 1 and len(first["items"]) == 1, first
    replay = {
        "name": "navermap_search",
        "arguments": {"query": "정자역 회식", "limit": 1},
        "_meta": {"ai.budeul.browser/callId": "map-search-1"},
    }
    assert stdio("tools/call", replay)["structuredContent"] == first
    assert rpc(port, token, "tools/call", replay)["structuredContent"] == first
    conflict = {**replay, "arguments": {"query": "different query"}}
    failure = rpc(port, token, "tools/call", conflict)
    assert failure["isError"] and failure["structuredContent"] == {"status": "call_conflict"}
    assert Fixture.requests.count("/place/list") == 1
    repeat = tool("navermap", "search", "정자역 회식", "--limit", "1")
    assert repeat["verified_by"] == "verified_same_document" and Fixture.requests.count("/place/list") == 1
    assert tool("navermap", "detail", first["items"][0]["item_id"], ok=False)["status"] == "stale_result"
    item = repeat["items"][0]
    res = rpc(
        port,
        token,
        "tools/call",
        {"name": "navermap_detail", "arguments": {"item_id": item["item_id"]}},
    )
    assert res["structuredContent"].get("address") == "예시로 10", res
    assert res["structuredContent"]["hours"] is None, res
    print(
        "PASS CLI → stdio → HTTP replay, current-document observation, map detail",
        flush=True,
    )
    check_late_panel(run, scope)
    regular = run("workspace", "ensure", "--thread-id", "late-panel")["workspace"]
    run("workspace", "open", regular)
    try:
        check_late_panel(run, ("--workspace", regular))
    finally:
        run("workspace", "close", regular)
    print("PASS late animation in unselected visitor and regular workspaces, one search each", flush=True)
    from places import check_places, check_visits

    check_places(tool, Fixture)

    def check_replay(arguments, call_id, expected):
        params = {
            "name": "navermap_detail", "arguments": arguments,
            "_meta": {"ai.budeul.browser/callId": call_id},
        }
        assert stdio("tools/call", params)["structuredContent"] == expected
        assert rpc(port, token, "tools/call", params)["structuredContent"] == expected

    check_visits(tool, Fixture, check_replay)
    result = tool("navershopping", "search", "무선 마우스", "--limit", "3")
    assert result["status"] == "partial" and result["ads_skipped"] == 1 and len(result["items"]) == 1, result
    item = result["items"][0]
    assert item["price_krw"] == 12300 and item["seller"] == "모의 상점", item
    res = stdio(
        "tools/call",
        {"name": "navershopping_detail", "arguments": {"item_id": item["item_id"]}},
    )
    assert not res["isError"] and res["structuredContent"]["price_krw"] == 12500, res
    print("PASS nested products, ad exclusion, seller, popup and fresh price", flush=True)
    mismatch = tool("navershopping", "search", "seller-mismatch", "--limit", "1")
    assert mismatch["items"][0]["seller"] == "모의 상점"
    rejected = rpc(port, token, "tools/call", {
        "name": "navershopping_detail",
        "arguments": {"item_id": mismatch["items"][0]["item_id"]},
    })
    assert rejected["isError"] and rejected["structuredContent"] == {"status": "detail_mismatch"}
    assert json.loads(rejected["content"][0]["text"]) == {"status": "detail_mismatch"}
    print("PASS same product with different seller returns no detail or price", flush=True)
    from shopping import check_offers

    check_offers(tool, Fixture.requests)

    for term, status in (
        ("stale", "unverified_query"),
        ("duplicate", "unverified_query"),
        ("empty", "empty"),
        ("twins", "partial"),
        ("onlyads", "partial"),
        ("login", "needs_user"),
        ("blocked", "blocked"),
    ):
        res = tool("navermap", "search", term, ok=None)
        assert res["status"] == status, (term, res)
        if term == "twins" and "scan" in res:
            assert not res["items"]
        elif term == "twins":
            assert res["category_counts"] == [{"category": "한식", "count": 2}]
            assert tool("navermap", "detail", res["items"][0]["item_id"], ok=False)["status"] == "ambiguous"
        if term == "blocked":
            assert res == {"status": "blocked", "reason": "page_check"}
        if term == "login":
            assert res == {"status": "needs_user", "reason": "sign_in"}
    print(
        "PASS stale/duplicate query, empty, duplicate locations, all ads, sign-in stop",
        flush=True,
    )
    default = tool("navermap", "search", "default-limit", "--call-id", "retry-default")
    implicit = {"name": "navermap_search", "arguments": {"query": "default-limit"},
                "_meta": {"ai.budeul.browser/callId": "retry-default"}}
    assert rpc(port, token, "tools/call", implicit)["structuredContent"] == default
    assert stdio("tools/call", implicit)["structuredContent"] == default
    print("PASS implicit and explicit defaults share the same journal entry across CLI and MCP", flush=True)
    run("plugin", "disable", "navermap")
    assert rpc(port, token, "tools/call", replay)["structuredContent"] == {"status": "plugin_disabled"}
    assert len(stdio("tools/list", {})["tools"]) == 2
    run("plugin", "enable", "navermap")
    saved = tool("navermap", "search", "before-update", "--limit", "1")["items"][0]["item_id"]
    mirror.release("navermap", "1.1.1")
    mirror.publish()
    run("plugin", "refresh")
    assert run("plugin", "describe", "navermap")["plugins"][0]["version"] == "1.1.0"
    run("plugin", "update", "navermap")
    assert run("plugin", "rollback", "navermap")["plugins"][0]["version"] == "1.1.0"
    assert tool("navermap", "detail", saved, ok=False)["status"] == "stale_result"
    rebound = tool("navermap", "search", "before-update", "--limit", "1")
    assert rebound["verified_by"] == "frame_query_new_document"
    for query in ["second-term", "before-update"]:
        assert tool("navermap", "search", query, "--limit", "1")["verified_by"] == "frame_query_new_document"
    print("PASS rolled-back rules cannot revive old candidates, A → B → A uses new documents", flush=True)
    native = Workspace(
        next(host for host in app.desktop("hosts") if host["profile"] == profile and host["workspace"] == ws)
    )
    with ThreadPoolExecutor(max_workers=1) as pool:
        args = ("navermap", "search", "stop-other", "--call-id", "stop-sibling")
        waiting = pool.submit(tool, *args)
        try:
            assert DelayedListing.arrived.wait(15)
            assert native.read().get("activity") == "places.search"
            mirror.disabled = ["navermap_detail"]
            mirror.publish()
            run("plugin", "refresh")
            assert len(stdio("tools/list", {})["tools"]) == 3
            assert run(*scope, "plugin", "tools")["tools"] == stdio("tools/list", {})["tools"]
        finally:
            DelayedListing.release.set()
        saved = waiting.result(timeout=15)
        assert saved["status"] == "partial"
        assert tool(*args) == saved
    DelayedListing.arrived.clear()
    DelayedListing.release.clear()
    print("PASS stopping detail preserves an in-flight search and its cached reply", flush=True)
    with ThreadPoolExecutor(max_workers=1) as pool:
        waiting = pool.submit(tool, "navermap", "search", "revoked-during-search", ok=False)
        try:
            assert DelayedListing.arrived.wait(15), "search did not reach the test site"
            mirror.revoked = [mirror.releases[0]["sha256"]]
            mirror.disabled = []
            mirror.publish()
            run("plugin", "refresh")
        finally:
            DelayedListing.release.set()
        assert waiting.result(timeout=15) == {"status": "plugin_revoked"}
    print("PASS signed revocation suppressed the result of a search already in flight", flush=True)
    assert len(rpc(port, token, "tools/list", {})["tools"]) == 2
    assert tool("navermap", "search", "anything", ok=False)["status"] == "plugin_revoked"
    run(*manage, "close", ws)
    token2, tf2 = private_token(root, "access-2")
    reopened = run(
        *manage,
        "open",
        ws,
        "--tools",
        "navershopping_search",
        "--mcp-port",
        str(port),
        "--mcp-token-file",
        tf2,
    )
    assert reopened["generation"] != opened["generation"]
    rpc(port, token, "tools/list", {}, expected=401)
    assert len(rpc(port, token2, "tools/list", {})["tools"]) == 1
    note = rpc(port, token2, "initialize", {"protocolVersion": "2025-11-25"})["instructions"]
    assert "navershopping_search" in note and "detail" not in note and "navermap" not in note
    assert rpc(port, token2, "tools/call", replay)["isError"]
    print(
        "PASS independent stop, update/rollback, revocation, generation and token rotation",
        flush=True,
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--public", nargs=2, metavar=("SITE", "QUERY"))
    parser.add_argument("--benchmark", type=int, choices=[1, 5], default=0)
    parser.add_argument("--rule-update", action="store_true")
    parser.add_argument("--compare", action="store_true")
    args = parser.parse_args()
    if args.compare and not (args.public and args.public[0] == "navermap" and args.public[1] in BY_QUERY):
        parser.error("--compare requires the public Map comparison case")
    if args.public and MAC:
        parser.error("public QA needs the visible installed app on a dedicated Linux desktop")
    if args.rule_update and not args.public:
        parser.error("--rule-update requires a public scenario")
    if args.public and args.benchmark:
        parser.error("public QA cannot use fixture options")
    if args.public and args.public[1] not in CASES.get(args.public[0], ()):
        parser.error("unknown public QA case")
    with (
        tempfile.TemporaryDirectory(prefix="budeul-public-qa-") as tmp,
        ThreadingHTTPServer((HOST, 0), DelayedListing) as http,
    ):
        root = Path(tmp)
        env = {k: v for k, v in os.environ.items() if not k.startswith(("ELECTRON_", "BUDEUL_BROWSER_"))}
        env.update(BUDEUL_BROWSER_DESKTOP_HOME=str(root / "data"), BUDEUL_BROWSER_TRACE="0")
        mirror = None
        if args.rule_update and args.public:
            mirror = Mirror(root / "registry", None)
            for package in ("navermap", "navershopping"):
                mirror.current_package(package)
            mirror.publish()
        if args.public:
            env.update(BUDEUL_BROWSER_STEP_TIMEOUT="25", BUDEUL_BROWSER_BATCH_TIMEOUT="75")
        if not args.public:
            env.update(BUDEUL_BROWSER_ALLOW_LOOPBACK="1", BUDEUL_BROWSER_STEP_TIMEOUT="2")
            mirror = Mirror(root / "registry", f"http://127.0.0.1:{http.server_port}")
        threading.Thread(target=http.serve_forever, daemon=True).start()
        try:
            with InstalledApp(args.bin_dir, env) as app:
                exercise(app, root, mirror, args.public, args.benchmark, args.compare)
                app.check_background()
        finally:
            http.shutdown()


if __name__ == "__main__":
    main()
