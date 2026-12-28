"""Isolated Chromium server smoke test. Public mode is explicit, single-query and read-only."""

import argparse
import json
import secrets
import subprocess
import tempfile
import threading
import time
from http.server import ThreadingHTTPServer
from pathlib import Path

from fixture import Fixture, Mirror, fixture_digest
from map_cases import BY_QUERY
from public_cases import CASES, check_detail, compare_places, limit, selected

BIN = "budeul-browser"
HOST = "127.0.0.1"
WS = ("--run-dir", "/run/budeul-browser")
SITE_TOOLS = "navermap_search,navermap_detail,navershopping_search,navershopping_detail"
FIXTURE_PORT = 19327


def inside(public, bench, kind, update, compare):
    server = None
    if not public:
        server = ThreadingHTTPServer((HOST, FIXTURE_PORT), Fixture)
        threading.Thread(target=server.serve_forever, daemon=True).start()
    try:

        def cli(*args, ok=True):
            result = subprocess.run(
                [BIN, "--json", *args], check=False, capture_output=True, text=True, timeout=65
            )
            if ok is not None and (result.returncode == 0) != ok:
                raise AssertionError((args[:3], result.stderr[:175], result.stdout[:200]))
            if result.stdout:
                return json.loads(result.stdout)

        if bench and kind == "generic":
            from benchmark import measure

            measure(cli, f"http://{HOST}:{FIXTURE_PORT}", "generic", bench)
            return
        if kind == "regular":
            before = cli(*WS, "workspace", "ensure", "--thread-id", "before-install")["workspace"]
            cli(*WS, "workspace", "open", before)
        if not public:
            cli(
                "plugin", "registry", "--source", "/opt/qa/registry", "--root", "/opt/qa/registry/1.root.json"
            )
        for package in ("navermap", "navershopping"):
            scope = [] if public else ["--approve-scope", fixture_digest("/opt/qa/registry", package)]
            cli("plugin", "install", package + "@latest", *scope)
        if kind == "regular":
            if bench:
                from benchmark import measure

                ws = cli(*WS, "workspace", "ensure", "--thread-id", "bench")["workspace"]
                opened = cli(*WS, "workspace", "open", ws)
                assert opened["available_tools"] == SITE_TOOLS.split(",")
                target = (*WS, "--workspace", ws)
                measure(lambda *a: cli(*target, *a), f"http://{HOST}:{FIXTURE_PORT}", "site", bench)
            else:
                automatic_conversations(cli, before)
            return
        if update:
            name = public[0]
            prior = cli("plugin", "describe", name)["plugins"][0]["version"]
            cli(
                "plugin", "registry", "--source", "/opt/qa/registry", "--root", "/opt/qa/registry/1.root.json"
            )
            active = cli(
                "plugin", "update", name, "--approve-scope", fixture_digest("/opt/qa/registry", name)
            )["plugins"][0]["version"]
            print("signed rule update", name, prior, "→", active, flush=True)
        cli("snapshot", ok=False)
        ws = cli(*WS, "workspace", "ensure", "--thread-id", "thread-qa")["workspace"]
        cli(*WS, "workspace", "open", ws, ok=False)
        cli(*WS, "workspace", "open", ws, "--tools", "act", ok=False)
        started = cli(*WS, "workspace", "open", ws, "--tools", SITE_TOOLS)
        assert started["tools"] == SITE_TOOLS.split(",") and started["available_tools"] == started["tools"]
        prefix = (*WS, "--workspace", ws)
        cli(*prefix, "snapshot", ok=False)
        cli(*prefix, "act", "goto", "about:blank", ok=False)
        print("PASS closed default and generic tools, explicitly opened all four actions", flush=True)

        if bench:
            from benchmark import measure

            measure(lambda *a: cli(*prefix, *a), f"http://{HOST}:{FIXTURE_PORT}", "site", bench)
            return
        if public:
            site, q = public
            data = cli(*prefix, site, "search", q, "--limit", limit(q), ok=None)["data"]
            print(
                "PUBLIC",
                site,
                q,
                data["status"],
                data.get("reason"),
                data.get("verified_by"),
                len(data.get("items", [])),
                data.get("ads_skipped"),
                flush=True,
            )
            if data["status"] not in ("ok", "partial") or not data["items"]:
                from urllib.parse import urlsplit

                state = cli(*prefix, "state")
                for item in state.get("tabs", []):
                    u = urlsplit(item["url"])
                    print(
                        "status",
                        u.hostname
                        if u.hostname in ("map.naver.com", "shopping.naver.com", "search.shopping.naver.com")
                        else "other",
                        u.path
                        if u.path in ("/", "/p", "/p/", "/ns/home", "/ns/search")
                        else "result"
                        if u.path.startswith("/p/search/")
                        else "other",
                    )
                raise SystemExit(3)
            if compare:
                return compare_places(data["items"], lambda *a: cli(*prefix, *a, ok=None)["data"], q)
            for item in selected(q, data["items"]):
                detail = cli(*prefix, site, "detail", item["item_id"], ok=None)["data"]
                print(
                    "PUBLIC detail",
                    detail["status"],
                    detail.get("reason"),
                    detail.get("verified_by"),
                    "same_id",
                    detail.get("item_id") == item["item_id"],
                    "same_label",
                    detail.get("label") == item["label"],
                    flush=True,
                )
                check_detail(site, item, detail)
            return
        from places import check_places, check_visits
        from shopping import check_offers

        def tool(*args, ok=True):
            return cli(*prefix, *args, ok=ok)["data"]

        for site, q in (("navermap", "정자역 회식"), ("navershopping", "무선 마우스")):
            result = cli(*prefix, site, "search", q, "--limit", "1")["data"]
            assert len(result["items"]) == 1 and result["ads_skipped"] == 1, result
            repeat = cli(*prefix, site, "search", q, "--limit", "1")["data"]
            assert repeat["verified_by"] == "verified_same_document"
            item = repeat["items"][0]
            detail = cli(*prefix, site, "detail", item["item_id"])["data"]
            assert detail["label"] == item["label"] and detail["item_id"] == item["item_id"]
            print("PASS", site, "verified fresh and repeated search, selected detail", flush=True)
            if site == "navermap":
                # Same-document reuse requires the map tab to still be active.
                check_places(tool, Fixture)
                check_visits(tool, Fixture)
        default = cli(*prefix, "navermap", "search", "default-limit", "--call-id", "retry-default")
        implicit = cli(
            *prefix,
            "plugin",
            "run",
            "navermap_search",
            "--args",
            '{"query":"default-limit"}',
            "--call-id",
            "retry-default",
            ok=None,
        )
        assert implicit["data"] == default["data"], implicit["data"]["status"]
        print("PASS implicit and explicit defaults share a journal entry", flush=True)
        check_offers(tool, Fixture.requests)
        # Initial search, categories, nearby, visits, five directions tabs,
        # three input changes and the default-limit search each open the map.
        before_close = len(Fixture.visits)
        assert before_close == 13 + int("scan" in default["data"]), f"unexpected map visit count before close: {before_close}"
        assert Fixture.visits == [""] + ["visitor=qa"] * (before_close - 1), "unexpected cookie in the first session"
        cli(*WS, "workspace", "close", ws)
        second = cli(*WS, "workspace", "open", ws, "--tools", "navermap_search")
        assert started["generation"] != second["generation"]
        cli(*prefix, "navermap", "search", "again", "--limit", "1")
        assert Fixture.visits[before_close:] == [""], "reopened visitor should make one clean map request"
        print(f"PASS first session opened the map {before_close} times, reopened session started without a cookie", flush=True)
        cli(*prefix, "navershopping", "search", "test", ok=False)
        print("PASS visitor storage reset and policy narrowing after close", flush=True)
        cli(*WS, "workspace", "close", ws)
        public_extension(cli, ws, prefix)
    finally:
        if server:
            server.shutdown()


def automatic_conversations(cli, before):
    origin = f"http://{HOST}:{FIXTURE_PORT}"
    first = (*WS, "--workspace", before)
    cli(*WS, "workspace", "open", before)
    assert cli(*first, "plugin", "tools") == {"tools": []}
    assert cli(*WS, "plugin", "tools") == {"tools": []}
    cli(*first, "act", "goto", origin + "/owner")
    current = cli(*WS, "workspace", "ensure", "--thread-id", "after-install")["workspace"]
    second = (*WS, "--workspace", current)
    opened = cli(*WS, "workspace", "open", current)
    assert opened["available_tools"] == SITE_TOOLS.split(",")
    assert cli(*WS, "workspace", "open", current)["generation"] == opened["generation"]
    cli(*second, "act", "goto", origin + "/bulletin")

    def lookup(site, query):
        reply = cli(*second, site, "search", query, "--limit", "1")
        assert "owner=fixture" not in json.dumps(reply)
        return reply["data"]["items"][0]["item_id"]

    def tabs():
        return {t["id"]: t["url"] for t in cli(*second, "state")["tabs"]}

    lookup("navermap", "signed-in")
    assert "owner=fixture" in Fixture.visits[-1]
    assert origin + "/bulletin" in tabs().values()
    cli(*WS, "workspace", "close", before)
    lookup("navermap", "still signed in")
    assert "owner=fixture" in Fixture.visits[-1]
    assert len(tabs()) == 2, "unchanged plugin tabs should be reused"
    print(
        "PASS new conversations inherit tools and login, old grants and unrelated tabs stay intact",
        flush=True,
    )

    product = lookup("navershopping", "mouse")
    cli(*second, "navershopping", "detail", product)
    cli(*second, "act", "goto", origin + "/draft")
    cli(*second, "act", "fill", "--role", "textbox", "--name", "메모", "draft in popup")
    draft = next(tab for tab, url in tabs().items() if url == origin + "/draft")
    lookup("navershopping", "new query")
    assert "draft in popup" in cli(*second, "snapshot", "--tab", draft)["text"]
    listing = next(tab for tab, url in tabs().items() if "/ns/search?" in url)
    cli(
        *second,
        "act",
        "--tab",
        listing,
        "fill",
        "--role",
        "textbox",
        "--name",
        "검색어 입력",
        "manually edited",
    )
    lookup("navershopping", "third query")
    assert "manually edited" in cli(*second, "snapshot", "--tab", listing)["text"]
    print(
        "PASS generic navigation and editing release ownership of a plugin popup and search tab", flush=True
    )
    cli(*WS, "workspace", "close", current)


def public_extension(cli, ws, prefix):
    # Author a third provider from scratch. The signed mirror remains attached.
    origin = f"http://{HOST}:{FIXTURE_PORT}"
    manifest = {
        "id": "city-guide",
        "version": "1.0.0",
        "engine_api": 1,
        "permissions": {"session": "public", "origins": [origin], "actions": ["navigate", "read"]},
        "tools": [
            {
                "name": "notices",
                "description": "Read the city bulletin",
                "inputSchema": {"type": "object", "properties": {"n": {"type": "integer", "default": 3}}},
                "steps": [
                    {"do": "goto", "url": origin + "/bulletin", "query": {"n": "${n}"}},
                    {
                        "do": "extract",
                        "role": "table",
                        "name": "Public notices",
                        "query": {"n": "${n}"},
                        "fields": {"title": "Title"},
                    },
                ],
            }
        ],
    }
    with tempfile.TemporaryDirectory() as package:
        (Path(package) / "plugin.json").write_text(json.dumps(manifest))
        cli("plugin", "install", package)
    granted = cli(*WS, "workspace", "open", ws, "--plugins", "city-guide")
    assert granted["available_tools"] == ["city_guide_notices"]
    args = (*prefix, "plugin", "run", "city_guide_notices", "--call-id", "notice")
    first = cli(*args)["data"]
    assert first["items"] == [{"title": "New opening"}]
    assert cli(*args, "--args", '{"n":3}')["data"] == first
    assert cli(*args, "--args", '{"n":4}', ok=False)["data"] == {"status": "call_conflict"}
    assert Fixture.requests.count("/bulletin") == 1
    cli(*prefix, "snapshot", ok=False)
    cli(*prefix, "navermap", "search", "test", ok=False)
    print(
        "PASS new public plugin, no source at runtime, default arguments and narrow permissions", flush=True
    )


def host(image, public, bench, kind, update=False, compare=False):
    def run(*command, **options):
        return subprocess.run(["podman", *command], check=True, **options)

    def quiet(*args):
        run(*args, stdout=subprocess.DEVNULL)

    name = "budeul-browser-qa-sites-" + secrets.token_hex(7)
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp) / "qa"
        folder.mkdir()
        here = Path(__file__).resolve().parent
        for filename in ["server.py", "fixture.py", "benchmark.py", "public_cases.py", "map_cases.py",
                         "shopping.py", "places.py", "visit_pages.py"]:
            (folder / filename).write_bytes((here / filename).read_bytes())
        opts = [
            "--env",
            "BUDEUL_BROWSER_PROFILE_KIND=public_search",
            "--env",
            "BUDEUL_BROWSER_MULTI_WORKSPACE=1",
        ]
        if public:
            opts.extend(
                ["--env", "BUDEUL_BROWSER_STEP_TIMEOUT=25", "--env", "BUDEUL_BROWSER_BATCH_TIMEOUT=75"]
            )
        if kind in ("generic", "regular"):
            opts = ["--env", "BUDEUL_BROWSER_MULTI_WORKSPACE=1"]
        if not public:
            opts.extend(["--network", "none", "--env", "BUDEUL_BROWSER_ALLOW_LOOPBACK=1"])
            if not bench:
                opts.extend(["--env", "BUDEUL_BROWSER_STEP_TIMEOUT=2"])
        quiet("run", "--pull=never", "--detach", "--name", name, "--volume", "/data", *opts, image)
        try:
            for _ in range(60):
                if (
                    subprocess.run(
                        ["podman", "exec", name, BIN, "health", "--ready"], check=False, capture_output=True
                    ).returncode
                    == 0
                ):
                    break
                time.sleep(0.3)
            else:
                raise RuntimeError("server not ready")
            # Podman's VM may have slept while the host was awake. Sign only the
            # disposable test index using the client's clock, never alter either clock.
            if update or not public:
                stamp = int(run("exec", name, "date", "+%s", capture_output=True, text=True).stdout)
                mirror = Mirror(
                    folder / "registry",
                    None if update else f"http://{HOST}:{FIXTURE_PORT}",
                    clock=lambda: stamp,
                )
                if update:
                    for package in ("navermap", "navershopping"):
                        mirror.current_package(package)
                    mirror.publish()
            quiet("cp", str(folder), name + ":/opt/")
            quiet("exec", "--user", "root", name, "chmod", "-R", "a+rX", "/opt/qa")
            run(
                "exec",
                "--user",
                "1000:1000",
                name,
                "python3",
                "-EBu",
                "/opt/qa/server.py",
                "--inside",
                "--kind",
                kind,
                "--benchmark",
                str(bench),
                *(["--public", *public] if public else []),
                *(["--rule-update"] if update else []),
                *(["--compare"] if compare else []),
            )
        finally:
            logs = subprocess.run(["podman", "logs", name], text=True, check=False, capture_output=True)
            for line in (logs.stderr + logs.stdout).splitlines():
                if "public site " in line:
                    import re

                    print(
                        "check",
                        re.findall(
                            r"(?:same_[a-z_]+|code|download)=[a-zA-Z]+", re.sub(r"\x1b\[[0-9;]+m", "", line)
                        ),
                    )
            quiet("rm", "--force", "--time", "10", "--volumes", name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--inside", action="store_true")
    parser.add_argument("--image", default="localhost/budeul-browser:dev")
    parser.add_argument("--public", nargs=2)
    parser.add_argument("--compare", action="store_true")
    parser.add_argument(
        "--rule-update", action="store_true", help="use the repository rules from a temporary signed mirror"
    )
    parser.add_argument("--benchmark", type=int, choices=[0, 1, 5], default=0)
    parser.add_argument("--kind", choices=["generic", "site", "regular"], default="site")
    args = parser.parse_args()
    if args.compare and not (args.public and args.public[0] == "navermap" and args.public[1] in BY_QUERY):
        parser.error("--compare requires the public Map comparison case")
    if args.rule_update and not args.public:
        parser.error("--rule-update requires a public scenario")
    if args.public and (args.benchmark or args.kind == "generic"):
        parser.error("public QA cannot use fixture options")
    if args.public and args.public[1] not in CASES.get(args.public[0], ()):
        parser.error("unsupported public QA request")
    if args.inside:
        inside(args.public, args.benchmark, args.kind, args.rule_update, args.compare)
    else:
        if args.benchmark:
            from fixture import packages

            Mirror.bundles = packages()
            host(args.image, None, args.benchmark, "generic")
        if not args.public and not args.benchmark:
            host(args.image, None, 0, "regular")
        host(
            args.image, args.public, args.benchmark, "regular" if args.benchmark else "site", args.rule_update, args.compare
        )
