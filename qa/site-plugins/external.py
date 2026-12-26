"""Run an independent company Git repository against a synthetic authenticated ERP."""

import argparse
import contextlib
import http.client
import json
import math
import os
import secrets
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from html import escape
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import ClassVar
from urllib.parse import parse_qs, urlsplit

HERE = Path(__file__).resolve().parent
HOST = "127.0.0.1"
SEARCH = "acme_erp_search_orders"
DETAIL = "acme_erp_get_order"
NATIVE = ["snapshot", "act", "find", "extract", "request_help"]
CANARY = "never-return-this-synthetic-column"
SESSION = "test-login=private-synthetic-cookie"


class Orders(BaseHTTPRequestHandler):
    searches: ClassVar[list[str]] = []
    attempted: ClassVar[list[str]] = []
    blocked = threading.Event()
    release = threading.Event()

    def log_message(self, *args):
        pass

    def do_GET(self):
        url = urlsplit(self.path)
        args = parse_qs(url.query)
        term = args.get("query", [""])[0]
        order = args.get("order_id", [""])[0]
        if url.path == "/order" and order == "redirect":
            self.send_response(302)
            self.send_header("Location", f"http://localhost:{self.server.server_port}/escape")
            self.end_headers()
            return
        self.send_response(200)
        if url.path == "/session":
            self.send_header("Set-Cookie", SESSION + "; Path=/; HttpOnly")
            body = "<h1>Signed in</h1>"
        elif url.path == "/escape":
            body = f"<h1>{CANARY}</h1>"
        elif SESSION not in self.headers.get("Cookie", ""):
            body = "<label>Sign in<input type=password></label>"
        elif url.path == "/orders" and not term:
            body = """<form action="/orders"><input aria-label="주문 검색" name="query">
            <button type="submit">검색</button></form>"""
        elif url.path in ("/orders", "/order"):
            if term:
                self.searches.append(term)
            if order == "blocked":
                self.blocked.set()
                self.release.wait(10)
            title = "주문 목록" if term else "주문 상세"
            customer = escape(term or "김예시")
            amount = "12800"
            header = {"duplicate": "고객명", "wrong-header": "비공개"}.get(order, "금액")
            body = f"""<button>로그아웃</button><table aria-label="{title}">
            <thead><tr><th>주문번호</th><th>고객명</th><th>{header}</th><th>주문상태</th><th>내부값</th></tr></thead>
            <tbody><tr><td>{escape(order or "ORD-77")}</td><td>{customer}</td>
            <td>{amount}</td><td>배송 준비</td><td>{CANARY}</td></tr></tbody></table>"""
            if order == "ambiguous":
                body += body
            if order == "stale":
                body += "<script>history.replaceState(null,'','/order?order_id=other')</script>"
        elif url.path == "/record":
            body = """<section role="region" aria-label="직원 정보">
            <p>부서: 제품팀</p><p>직급: 매니저</p></section>"""
        elif url.path == "/options":
            body = """<select aria-label="부서" onchange="document.querySelector('p').textContent='선택: '+this.value">
            <option>개발팀</option><option>제품팀</option></select>
            <section role="region" aria-label="부서 선택"><p>선택: 개발팀</p></section>"""
        elif url.path == "/foreign-form":
            body = f'<form action="http://localhost:{self.server.server_port}/forbidden"><button>검색</button></form>'
        elif url.path == "/approve":
            body = '<form action="/forbidden"><button type=submit>결제하기</button></form>'
        elif url.path == "/off-origin":
            body = f'<a href="http://localhost:{self.server.server_port}/forbidden">이동</a>'
        elif url.path == "/forbidden":
            self.attempted.append(url.path)
            body = "unexpected"
        else:
            body = ""
        self.send_header("Content-Type", "text/html;charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(("<!doctype html><title>Company</title>" + body).encode())


def git(repo, *args):
    return subprocess.check_output(
        [
            "git",
            "-C",
            repo,
            "-c",
            "user.name=Local QA",
            "-c",
            "user.email=qa@example.test",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgSign=false",
            *args,
        ],
        text=True,
        timeout=15,
    ).strip()


def company(root, origin, template):
    repo = root / "company-repo"
    package = repo / "internal/erp"
    shutil.copytree(template, package)
    for path in package.rglob("*.json"):
        path.write_text(path.read_text().replace("https://erp.example.com", origin))
    # A non-executable file in a repository must never run during install.
    (repo / "install.sh").write_text(f"touch '{root / 'should-not-exist'}'\n")
    (repo / "install.sh").chmod(0o755)
    git(repo, "init", "-q", "--initial-branch=main")
    git(repo, "add", ".")
    git(repo, "commit", "-qm", "ERP tools")
    git(repo, "tag", "v1.0.0")
    return repo


def free_port():
    with socket.socket() as sock:
        sock.bind((HOST, 0))
        return sock.getsockname()[1]


def measure(label, elapsed):
    samples = sorted(elapsed)
    p95 = samples[math.ceil(len(samples) * 0.95) - 1]
    print(
        f"timing {label} n={len(samples)} median={statistics.median(samples):.1f}ms p95={p95:.1f}ms",
        flush=True,
    )


def extra_workflows(root, origin, cli, manager, local):
    # A second independent provider uses inline actions and a different namespace.
    directory = root / "policy"
    directory.mkdir()
    permissions = {
        "session": "authenticated",
        "origins": [origin],
        "actions": ["read", "navigate", "click", "fill", "press", "select"],
    }
    record = {
        "do": "extract",
        "role": "region",
        "name": "직원 정보",
        "fields": {"team": "부서", "level": "직급"},
    }

    def action(name, path, *steps):
        return {
            "name": name,
            "description": "Synthetic integration test",
            "inputSchema": {"type": "object", "properties": {}},
            "steps": [{"do": "goto", "url": origin + path}, *steps],
        }

    packet = {
        "id": "company-checks",
        "engine_api": 1,
        "version": "1.0.0",
        "permissions": permissions,
        "tools": [
            action("observe", "/record", record),
            action(
                "choose",
                "/options",
                {"do": "select", "role": "combobox", "name": "부서", "value": "제품팀"},
                {"do": "extract", "role": "region", "name": "부서 선택", "fields": {"chosen": "선택"}},
            ),
            action(
                "keyboard",
                "/orders",
                {"do": "fill", "role": "textbox", "name": "주문 검색", "value": "ABC"},
                {"do": "press", "role": "textbox", "name": "주문 검색", "key": "Enter"},
                {
                    "do": "extract",
                    "role": "table",
                    "name": "주문 목록",
                    "query": {"query": "ABC"},
                    "fields": {"id": "주문번호"},
                },
            ),
            action("guard", "/approve", {"do": "click", "role": "button", "name": "결제하기"}, record),
            action("link", "/off-origin", {"do": "click", "role": "link", "name": "이동"}, record),
            action("form", "/foreign-form", {"do": "click", "role": "button", "name": "검색"}, record),
        ],
    }
    file = directory / "plugin.json"
    file.write_text(json.dumps(packet))
    cli("plugin", "install", directory)
    workspace = cli(*manager, "ensure", "--thread-id", "other-package")["workspace"]
    cli(*manager, "open", workspace, "--plugins", "company-checks")

    def invoke(name, ok=True):
        result = cli(*local, "--workspace", workspace, "plugin", "run", "company-checks", name, ok=ok)["data"]
        print("policy check", name, result["status"], flush=True)
        return result

    assert invoke("observe")["fields"] == {"team": "제품팀", "level": "매니저"}
    assert invoke("choose")["fields"] == {"chosen": "제품팀"}
    assert invoke("keyboard")["items"] == [{"id": "ORD-77"}]
    assert invoke("guard", False) == {"status": "approval_required"}
    for action_name in ("link", "form"):
        assert invoke(action_name, False)["status"] in ("forbidden", "origin_denied")
    assert not Orders.attempted
    cli(*manager, "close", workspace)
    cli("plugin", "uninstall", "company-checks")
    permissions["session"] = "public"
    file.write_text(json.dumps(packet))
    cli("plugin", "install", directory)
    cli(*manager, "open", workspace)
    # A public-capable tool uses this profile's existing login, too.
    assert invoke("keyboard")["items"] == [{"id": "ORD-77"}]
    cli(*manager, "close", workspace)
    cli("plugin", "uninstall", "company-checks")
    print(
        "PASS record fields, select, Enter, approval gate, denied foreign form and link, session kind",
        flush=True,
    )


def exercise(root, binary, env, local, origin, template, rounds, client, app):
    repo = company(root, origin, template)
    install = ("plugin", "install", repo.as_uri(), "--package", "internal/erp", "--ref", "v1.0.0")

    def cli(*args, ok=True):
        r = subprocess.run(
            [binary, "--json", *args], env=env, text=True, capture_output=True, timeout=75, check=False
        )
        assert CANARY not in (r.stdout + r.stderr) and SESSION not in (r.stdout + r.stderr)
        if (r.returncode == 0) != ok:
            raise AssertionError((args[:5], r.returncode, r.stderr[:220], r.stdout[:500]))
        return json.loads(r.stdout) if r.stdout else None

    manage = (*local, "workspace")
    old = cli(*manage, "ensure", "--thread-id", "already-running")["workspace"]
    cli(*manage, "open", old)
    initial = (*local, "--workspace", old)
    assert cli(*initial, "plugin", "tools") == {"tools": []}
    start = time.perf_counter()
    item = cli(*install)["plugins"][0]
    print(f"timing install {(time.perf_counter() - start) * 1000:.1f}ms", flush=True)
    assert item["commit"] == git(repo, "rev-parse", "HEAD")
    assert item["tools"] == [SEARCH, DETAIL] and not item["official"]
    assert not (root / "should-not-exist").exists()
    assert cli("plugin", "inspect", "acme-erp")["plugins"][0]["sha256"] == item["sha256"]
    cli("plugin", "install", repo.as_uri(), "--package", "../erp", ok=False)
    cli("plugin", "install", repo.as_uri(), "--ref", "--help", ok=False)
    bad = repo / "unsafe"
    bad.mkdir()
    (bad / "plugin.json").symlink_to("../internal/erp/plugin.json")
    git(repo, "add", "unsafe")
    git(repo, "commit", "-qm", "symlink")
    cli("plugin", "install", repo.as_uri(), "--package", "unsafe", ok=False)
    # The package must still work without any contact with its repository.
    moved = repo.rename(root / "private-offline")
    print(
        "PASS independent Git tag, subdirectory, two action files, no scripts, symlink rejection", flush=True
    )
    # Running conversations keep their original grants, even on an idempotent open.
    cli(*manage, "open", old)
    assert cli(*initial, "plugin", "tools") == {"tools": []}
    cli(*initial, "plugin", "run", SEARCH, "--args", '{"query":"blocked"}', ok=False)
    cli(*manage, "close", old)
    cli(*manage, "open", old, "--tools", "none")
    assert cli(*initial, "plugin", "tools") == {"tools": []}
    cli(*manage, "close", old)
    ws = cli(*manage, "ensure", "--thread-id", "erp-user")["workspace"]
    other = cli(*manage, "ensure", "--thread-id", "erp-other")["workspace"]
    token = secrets.token_hex(32)
    token_file = root / "mcp-token"
    with os.fdopen(os.open(token_file, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "w") as out:
        out.write(token + "\n")
    port = free_port()
    cli(*manage, "open", ws, "--tools", "nonexistent_tool", ok=False)
    opened = cli(
        *manage,
        "open",
        ws,
        "--mcp-port",
        str(port),
        "--mcp-token-file",
        str(token_file),
    )
    assert opened["available_tools"] == item["tools"]
    assert cli(*manage, "open", ws)["available_tools"] == item["tools"]
    print(
        "PASS existing workspace unchanged, explicit opt-out and automatic tools for new conversations",
        flush=True,
    )
    cli(*manage, "open", other, "--tools", SEARCH)
    scope = (*local, "--workspace", ws)
    limited = (*local, "--workspace", other)

    def stdio(method, params, where=scope):
        with subprocess.Popen(
            [binary, *where, "mcp"], env=env, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE
        ) as proc:
            proc.stdin.write(
                json.dumps({"jsonrpc": "2.0", "method": method, "id": 1, "params": params}) + "\n"
            )
            proc.stdin.flush()
            raw = proc.stdout.readline()
            assert token not in raw and CANARY not in raw and SESSION not in raw
            response = json.loads(raw)
            proc.stdin.close()
            assert proc.wait(timeout=5) == 0
            return response["result"]

    def http_rpc(method, params, modern=False):
        headers = {
            "Authorization": "Bearer " + token,
            "Content-Type": "application/json",
            "MCP-Protocol-Version": "2025-11-25",
        }
        if modern:
            version = "2026-07-28"
            headers.update({"MCP-Protocol-Version": version, "Mcp-Method": method})
            params = dict(
                params,
                _meta={
                    "io.modelcontextprotocol/protocolVersion": version,
                    "io.modelcontextprotocol/clientCapabilities": {},
                },
            )
            if "name" in params:
                headers["Mcp-Name"] = params["name"]
        with contextlib.closing(http.client.HTTPConnection(HOST, port, timeout=25)) as connection:
            connection.request(
                "POST",
                "/mcp",
                json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
                headers,
            )
            reply = connection.getresponse()
            raw = reply.read().decode()
            assert reply.status == 200 and token not in raw and CANARY not in raw and SESSION not in raw
            return json.loads(raw)["result"]

    def detail(order, ok=True):
        return cli(
            *scope, "plugin", "run", "acme-erp", "get_order", "--args", json.dumps({"order_id": order}), ok=ok
        )["data"]

    def search(query, *extra):
        return cli(*scope, "plugin", "run", SEARCH, "--args", json.dumps({"query": query}), *extra)["data"]

    tools = http_rpc("tools/list", {})["tools"]
    assert tools == stdio("tools/list", {})["tools"]
    assert [t["name"] for t in tools] == [*NATIVE, SEARCH, DETAIL]
    assert tools[-2:] == item["specs"]
    assert cli(*scope, "plugin", "tools")["tools"] == tools[-2:]
    assert cli(*limited, "plugin", "tools")["tools"] == [tools[-2]]
    assert cli(*limited, "plugin", "tools", SEARCH) == tools[-2]
    cli(*limited, "plugin", "tools", DETAIL, ok=False)
    assert [t["name"] for t in stdio("tools/list", {}, limited)["tools"]] == [*NATIVE, SEARCH]
    private = http_rpc("tools/list", {}, True)
    assert private["ttlMs"] == 0 and private["cacheScope"] == "private"
    assert private["tools"] == tools
    assert stdio("tools/call", {"name": DETAIL, "arguments": {"order_id": "X"}}, limited)["isError"]
    cli(*limited, "plugin", "run", DETAIL, "--args", '{"order_id":"X"}', ok=False)
    assert http_rpc("tools/call", {"name": SEARCH, "arguments": {"query": 42}})["isError"]
    assert http_rpc("tools/call", {"name": SEARCH, "arguments": {"query": "x", "unknown": "v"}})["isError"]
    print(
        "PASS native tools, dynamic CLI, stdio and HTTP catalog, private cache, grant and schema rejection",
        flush=True,
    )
    assert detail("ORD-77", False)["status"] == "needs_user"
    # Simulate an existing account login in a different workspace in the same profile.
    cli(*limited, "act", "goto", origin + "/session")
    if app:
        app.desktop("create", "isolated", "--agent-instance-id", "other-user")
        separate = ("--profile", "isolated")
        isolated = cli(*separate, "workspace", "ensure", "--thread-id", "erp-user")["workspace"]
        cli(*separate, "workspace", "open", isolated)
        anonymous = cli(
            *separate,
            "--workspace",
            isolated,
            "plugin",
            "run",
            DETAIL,
            "--args",
            '{"order_id":"ORD-77"}',
            ok=False,
        )
        assert anonymous["data"]["status"] == "needs_user"
        cli(*separate, "workspace", "close", isolated)
        print("PASS different profiles have different login sessions for the same plugin", flush=True)
    term = "김예시 A+B & 100%"
    result = search(term, "--call-id", "company-test")
    assert result["items"] == [{"order_id": "ORD-77", "customer": term, "status": "배송 준비"}], result
    # The ordinary snapshot includes the synthetic column intentionally
    # omitted by the plugin. A folded row must not trigger a login hint.
    ordinary = subprocess.run(
        [binary, "--json", *scope, "snapshot"],
        env=env,
        text=True,
        capture_output=True,
        timeout=75,
        check=True,
    )
    assert SESSION not in ordinary.stdout + ordinary.stderr and token not in ordinary.stdout + ordinary.stderr
    page = json.loads(ordinary.stdout)["text"]
    assert "ORD-77" in page and CANARY in page and "request_help" not in page
    replay = {
        "name": SEARCH,
        "arguments": {"query": term},
        "_meta": {"ai.budeul.browser/callId": "company-test"},
    }
    assert stdio("tools/call", replay)["structuredContent"] == result
    assert http_rpc("tools/call", replay)["structuredContent"] == result
    assert Orders.searches == [term]
    changed = dict(replay, arguments={"query": "other"})
    assert http_rpc("tools/call", changed)["structuredContent"] == {"status": "call_conflict"}
    args = {"name": DETAIL, "arguments": {"order_id": "ORD-77"}}
    data = stdio("tools/call", args)["structuredContent"]
    assert data["items"][0]["amount"] == "12800" and data["items"][0]["order_id"] == "ORD-77", data
    assert http_rpc("tools/call", args, True)["structuredContent"] == data
    print(
        "PASS sign-in stop, existing HttpOnly session, UTF-8 query, field projection, cross-transport replay",
        flush=True,
    )
    if client:
        subprocess.run(
            [client, "--erp", str(port)],
            cwd=root,
            check=True,
            timeout=75,
            env={"NO_PROXY": HOST, "no_proxy": HOST},
        )
    for kind, expected in [
        ("duplicate", "ambiguous"),
        ("ambiguous", "ambiguous"),
        ("wrong-header", "layout_changed"),
        ("stale", "unverified_query"),
        ("redirect", "origin_denied"),
    ]:
        failure = detail(kind, False)
        assert failure["status"] == expected and "items" not in failure, (kind, failure)
    print("PASS duplicate columns, duplicate table, stale and foreign documents denied", flush=True)
    for label, action in [
        ("erp-cli-search", lambda i: search(f"Example {i}")),
        (
            "erp-http-detail",
            lambda i: http_rpc("tools/call", {"name": DETAIL, "arguments": {"order_id": f"Q{i}"}})[
                "structuredContent"
            ],
        ),
    ]:
        elapsed = []
        for i in range(rounds):
            start = time.perf_counter()
            data = action(i)
            elapsed.append((time.perf_counter() - start) * 1000)
            assert data["status"] == "ok"
            row = data["items"][0]
            assert (
                row["customer"] == f"Example {i}" if label.endswith("search") else row["order_id"] == f"Q{i}"
            )
        if elapsed:
            measure(label, elapsed)
    extra_workflows(root, origin, cli, manage, local)
    native = None
    if app:
        from installed import Workspace

        native = Workspace(
            next(
                host
                for host in app.desktop("hosts")
                if host["profile"] == "company" and host["workspace"] == ws
            )
        )
    with ThreadPoolExecutor(max_workers=1) as pool:
        pending = pool.submit(detail, "blocked", False)
        try:
            assert Orders.blocked.wait(12)
            if native:
                assert native.read().get("activity") == "plugin.run"
                print(
                    "PASS native activity omits the private package, operation name and arguments", flush=True
                )
            cli("plugin", "disable", "acme-erp")
        finally:
            Orders.release.set()
        assert pending.result(timeout=15) == {"status": "plugin_disabled"}
    assert len(http_rpc("tools/list", {})["tools"]) == 5
    assert cli(*scope, "plugin", "tools")["tools"] == []
    cli("plugin", "enable", "acme-erp")
    assert detail("ORD-77")["status"] == "ok"
    cli("plugin", "uninstall", "acme-erp")
    moved.rename(repo)
    cli(*install)
    assert len(http_rpc("tools/list", {})["tools"]) == 5
    assert cli(*scope, "plugin", "tools")["tools"] == []
    assert http_rpc("tools/call", args)["isError"]
    cli(*manage, "close", ws)
    cli(*manage, "open", ws)
    # Closing the conversation that established the session leaves the
    # cookie jar intact in its sibling.
    cli(*manage, "close", other)
    assert detail("ORD-77")["status"] == "ok"
    cli(*manage, "close", ws)
    print(
        "PASS immediate disable, re-enable, uninstall and reinstall require fresh workspace grants",
        flush=True,
    )


def run(binary, env, local, root, template, rounds, client=None, app=None):
    with ThreadingHTTPServer((HOST, 0), Orders) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            exercise(
                root, binary, env, local, f"http://{HOST}:{server.server_port}", template, rounds, client, app
            )
        finally:
            server.shutdown()


def container(image, rounds, template):
    name = "budeul-browser-qa-erp-" + secrets.token_hex(6)

    def pod(*args, **kwargs):
        return subprocess.run(["podman", *args], check=True, **kwargs)

    pod(
        "run",
        "--pull=never",
        "--network",
        "none",
        "--detach",
        "--name",
        name,
        "--volume",
        "/data",
        "--env",
        "BUDEUL_BROWSER_MULTI_WORKSPACE=1",
        "--env",
        "BUDEUL_BROWSER_ALLOW_LOOPBACK=1",
        "--env",
        "BUDEUL_BROWSER_STEP_TIMEOUT=3",
        image,
    )
    try:
        for _ in range(75):
            probe = subprocess.run(
                ["podman", "exec", name, "budeul-browser", "health", "--ready"],
                capture_output=True,
                check=False,
            )
            if not probe.returncode:
                break
            time.sleep(0.3)
        else:
            raise RuntimeError("not ready")
        pod("cp", str(Path(__file__).resolve()), name + ":/opt/external.py")
        pod("cp", str(template), name + ":/opt/erp")
        pod("exec", "--user", "root", name, "chmod", "-R", "a+rX", "/opt/erp", "/opt/external.py")
        pod(
            "exec",
            "--user",
            "1000:1000",
            name,
            "python3",
            "-IBu",
            "/opt/external.py",
            "--inside",
            "--rounds",
            str(rounds),
        )
    finally:
        pod("rm", "--force", "--volumes", name)


def main():
    parser = argparse.ArgumentParser()
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--bin-dir", type=Path)
    target.add_argument("--image")
    target.add_argument("--inside", action="store_true")
    parser.add_argument("--stonetread", type=Path)
    parser.add_argument("--rounds", type=int, default=0)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="budeul-erp-") as folder:
        root = Path(folder).resolve()
        if args.stonetread and not args.bin_dir:
            parser.error("--stonetread needs the installed desktop app")
        if args.inside:
            run(
                "budeul-browser",
                os.environ,
                ("--run-dir", "/run/budeul-browser"),
                root,
                Path("/opt/erp"),
                args.rounds,
            )
            return
        from fixture import official_dir

        template = official_dir() / "examples/erp"
        if args.image:
            container(args.image, args.rounds, template)
            return
        sys.path.insert(0, str(HERE.parent / "desktop"))
        from installed import InstalledApp

        client = None
        if args.stonetread:
            sys.path.insert(0, str(HERE.parent / "stonetread"))
            from run import build

            client = build(args.stonetread, root)
        env = {k: v for k, v in os.environ.items() if not k.startswith(("BUDEUL_BROWSER_", "ELECTRON_"))}
        env.update(
            BUDEUL_BROWSER_DESKTOP_HOME=str(root / "private"),
            BUDEUL_BROWSER_ALLOW_LOOPBACK="1",
            BUDEUL_BROWSER_STEP_TIMEOUT="3",
        )
        with InstalledApp(args.bin_dir, env) as app:
            app.desktop("create", "company", "--agent-instance-id", "user-x")
            run(
                app.binaries / "budeul-browser",
                env,
                ("--profile", "company"),
                root,
                template,
                args.rounds,
                client,
                app,
            )
            app.check_background()


if __name__ == "__main__":
    main()
