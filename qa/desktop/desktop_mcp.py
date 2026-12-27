"""Exercise a desktop profile's opt-in loopback MCP endpoint as an independent client."""
import base64
from concurrent.futures import ThreadPoolExecutor
import contextlib
import errno
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import select
import socket
import subprocess
import sys
import time
from urllib.parse import urlsplit


HOST = "127.0.0.1"
VERSION = "2025-11-25"


def check_brand(info):
    assert info["name"] == "budeul-browser" and info["title"] == "budeul Browser"
    [icon] = info["icons"]
    assert icon["mimeType"] == "image/png" and icon["sizes"] == ["32x32"]
    prefix = "data:image/png;base64,"
    assert icon["src"].startswith(prefix)
    source = Path(__file__).resolve().parents[2] / "packaging/desktop/icon-32.png"
    assert base64.b64decode(icon["src"][len(prefix):], validate=True) == source.read_bytes()


@contextlib.contextmanager
def owner_mcp(command, *, desktop=False, env=None):
    """Connect to an explicit local owner process. Never grant it to a page or agent."""
    with subprocess.Popen([*command, "mcp", "--management"], env=env, text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        def rpc(method, params):
            proc.stdin.write(json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params)) + "\n")
            proc.stdin.flush()
            if not select.select([proc.stdout], [], [], 20)[0]:
                raise RuntimeError("owner MCP did not respond")
            response = json.loads(proc.stdout.readline())
            assert response["id"] == 1 and "result" in response, response
            return response["result"]

        def tool(name, *, denied=False, **params):
            result = rpc("tools/call", {"name": name, "arguments": params})
            assert result["isError"] is denied, result
            if not denied:
                assert json.loads(result["content"][0]["text"]) == result["structuredContent"]
                return result["structuredContent"]

        try:
            init = rpc("initialize", {"protocolVersion": VERSION, "capabilities": {},
                                      "clientInfo": {"name": "owner-test", "version": "1"}})
            assert "Owner management" in init["instructions"]
            proc.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
            expected = {"workspace_list", "workspace_delete", "workspace_delete_closed"}
            if desktop:
                expected.add("profile_delete")
            listed = rpc("tools/list", {})["tools"]
            assert {t["name"] for t in listed} == expected
            assert all(not t["inputSchema"]["additionalProperties"] for t in listed)
            tool("snapshot", denied=True)
            tool("workspace_delete_closed", denied=True, profile="other")
            tool("workspace_delete_closed", denied=True, yes=True)
            tool("workspace_delete", denied=True, workspace="default")
            yield tool
            proc.stdin.close()
            assert proc.wait(timeout=10) == 0
        finally:
            if proc.poll() is None:
                proc.kill()


def mcp_snapshot(cli, env, profile, workspace=None):
    messages = [
        {"id": 1, "method": "initialize", "params": {"protocolVersion": VERSION, "capabilities": {},
                                                     "clientInfo": {"name": "desktop-smoke", "version": "1"}}},
        {"method": "notifications/initialized"},
        {"id": 2, "method": "tools/call", "params": {"name": "snapshot", "arguments": {}}},
    ]
    target = ["--profile", profile]
    if workspace is not None:
        target.extend(["--workspace", workspace])
    with subprocess.Popen([cli, *target, "mcp"], env=env, text=True, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as proc:
        try:
            for message in messages:
                proc.stdin.write(json.dumps(dict(jsonrpc="2.0", **message)) + "\n")
                proc.stdin.flush()
                if "id" in message:
                    if not select.select([proc.stdout], [], [], 35)[0]:
                        raise RuntimeError("the stdio MCP server did not respond")
                    reply = json.loads(proc.stdout.readline())
                    assert reply["id"] == message["id"]
                    if message["method"] == "initialize":
                        check_brand(reply["result"]["serverInfo"])
            proc.stdin.close()
            assert proc.wait(timeout=10) == 0
            return reply["result"]
        finally:
            if proc.poll() is None:
                proc.kill()


def check_listener(run, port):
    # Check the actual listen address without contacting a non-loopback interface.
    if sys.platform == "darwin":
        names = run("lsof", "-nP", f"-iTCP:{port}", "-sTCP:LISTEN", "-Fn").stdout.splitlines()
        assert [row for row in names if row.startswith("n")] == [f"n{HOST}:{port}"], names
    else:
        addresses = []
        for table in (Path("/proc/net/tcp"), Path("/proc/net/tcp6")):
            if table.exists():
                for row in table.read_text().splitlines()[1:]:
                    fields = row.split()
                    address, number = fields[1].split(":")
                    if fields[3] == "0A" and int(number, 16) == port:
                        addresses.append(address)
        assert addresses == ["0100007F"], addresses


def private_token(root, name):
    token = secrets.token_hex(32)
    token_file = root.resolve() / name
    with os.fdopen(os.open(token_file, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "w") as stream:
        stream.write(token + "\n")
    return token, token_file


def free_port():
    with socket.socket() as reservation:
        reservation.bind((HOST, 0))
        return reservation.getsockname()[1]


def open_shared(run, helper, token_file, workspace=None, *, profile="work"):
    for _ in range(4):
        port = free_port()
        args = [helper, "open", profile, "--mcp-port", str(port), "--mcp-token-file", token_file]
        if workspace is not None:
            args.extend(["--workspace", workspace])
        opened = run(*args, check=False)
        if opened.returncode == 0:
            return port, args
        # Retry only if another process claimed this port between bind and launch.
        with socket.socket() as probe:
            try:
                probe.bind((HOST, port))
            except OSError as exc:
                if exc.errno == errno.EADDRINUSE:
                    continue
                raise
        raise RuntimeError("the desktop helper could not start the MCP session")
    raise RuntimeError("could not reserve an unused desktop MCP port")


def connect_mcp(port, token, origin, *, other_token=None):
    def exchange(body, expected=200, bearer=token, browser_origin=False, path="/mcp"):
        headers = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
        if bearer:
            headers["Authorization"] = "Bearer " + bearer
        if browser_origin:
            headers["Origin"] = origin
        if body and body.get("method") != "initialize":
            headers["Mcp-Protocol-Version"] = VERSION
        with contextlib.closing(http.client.HTTPConnection(HOST, port, timeout=30)) as client:
            if body is None:
                client.request("GET", path, headers=headers)
            else:
                client.request("POST", path, json.dumps(body), headers)
            response = client.getresponse()
            data = response.read()
            assert response.status == expected, (path, response.status, expected)
            assert token.encode() not in data
            if expected == 200:
                answer = json.loads(data)
                assert answer["id"] == body["id"]
                return answer["result"]

    init = {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": VERSION, "capabilities": {},
        "clientInfo": {"name": "desktop-smoke", "version": "1"},
    }}
    if other_token is not None:
        exchange(init, 401, bearer=other_token)
        exchange({"jsonrpc": "2.0", "id": "other", "method": "tools/call",
                  "params": {"name": "snapshot", "arguments": {}}}, 401, bearer=other_token)
    exchange(init, 401, bearer=None)
    exchange(init, 401, bearer=secrets.token_hex(32))
    exchange(init, 403, browser_origin=True)
    for path in ("/healthz", "/v1/info", "/v1/desktop/native", "/v1/desktop/preview", "/v1/desktop/frame",
                 "/v1/screenshot", "/live/"):
        exchange(None, 404, path=path)
    for path in ("/v1/control/take", "/v1/tools/snapshot", "/v1/desktop/input", "/v1/workspaces/delete"):
        exchange({}, 404, path=path)
    result = exchange(init)
    assert result["protocolVersion"] == VERSION
    check_brand(result["serverInfo"])
    exchange({"jsonrpc": "2.0", "method": "notifications/initialized"}, 202)
    listed = exchange({"jsonrpc": "2.0", "id": "list", "method": "tools/list", "params": {}})
    assert sorted(tool["name"] for tool in listed["tools"]) == ["act", "extract", "find", "request_help", "snapshot"]

    def tool(name, args, *, denied=False):
        result = exchange({"jsonrpc": "2.0", "id": name, "method": "tools/call",
                           "params": {"name": name, "arguments": args}})
        if denied is None:  # In a race only the pair has a fixed expected outcome.
            return result["isError"], result["content"][0]["text"]
        assert result["isError"] is denied, name
        return result["content"][0]["text"]

    return tool


def verify_client(port, token, desktop, call, origin, workspace):
    tool = connect_mcp(port, token, origin)
    work = workspace("work")
    assert work.read()["mcp_port"] == port and workspace("default").read()["mcp_port"] is None
    call("work", "act", "--until-load", "goto", origin + "/shared")
    current = work.page(origin + "/shared")
    # A private native poll can observe a real MCP step while the agent is waiting.
    with ThreadPoolExecutor(max_workers=1) as worker:
        pending = worker.submit(tool, "act", {"steps": [{"do": "wait", "ms": 1200}]})
        while not pending.done() and work.read().get("activity") != "act.wait":
            time.sleep(.05)
        assert work.read().get("activity") == "act.wait"
        assert workspace("default").read().get("activity") != "act.wait"
        pending.result()
    page = tool("snapshot", {})
    assert "Shared workspace" in page and f'[browser] tab {current["id"]} ' in page
    button = re.search(r'button "Update" \[ref=(e\d+)\]', page)
    assert button, "MCP did not receive the work profile's button"
    assert "1 match" in tool("find", {"ref": button[1], "role": "button", "text": "Update"})
    assert "no match" in tool("find", {"ref": button[1], "role": "heading"})
    assert "Update" in tool("act", {"steps": [{"do": "wait", "role": "button", "name": "Update"}]})
    tool("act", {"steps": [{"do": "click", "ref": button[1]}], "until": {"text": "MCP changed"}})
    assert "MCP changed" in call("work", "snapshot").stdout
    changed = work.page(origin + "/shared", tab=current["id"])
    assert (current["target"], current["document"]) == (changed["target"], changed["document"])
    assert "MCP changed" not in call(None, "snapshot").stdout
    desktop("take", "work")
    try:
        assert "activity" not in work.read()
        assert "human_in_control" in tool("snapshot", {}, denied=True)
    finally:
        desktop("release", "work")
    assert "MCP changed" in tool("snapshot", {})


def listener_closed(port):
    with socket.socket() as probe:
        probe.settimeout(1)
        return probe.connect_ex((HOST, port)) == errno.ECONNREFUSED


def check_desktop_mcp(root, run, helper, desktop, call, wait, origin, workspace):
    token, token_file = private_token(root, "mcp-token")
    desktop("quit", "work")
    # A port already in use must not produce a silently unshared session or
    # leave the profile locked. The fixture owns this loopback port.
    occupied = str(urlsplit(origin).port)
    collision = run(helper, "open", "work", "--mcp-port", occupied, "--mcp-token-file", token_file, check=False)
    assert collision.returncode and not desktop("state", "work")["open"]
    assert token not in collision.stdout + collision.stderr
    port, args = open_shared(run, helper, token_file)
    try:
        check_listener(run, port)
        shared = {row["profile"]: row["mcp_port"] for row in desktop("workspaces") if "mcp_port" in row}
        assert shared == {"work": port}
        duplicate = run(*args, check=False)
        assert duplicate.returncode and "already open" in duplicate.stderr
        assert token not in duplicate.stdout + duplicate.stderr
        verify_client(port, token, desktop, call, origin, workspace)
    finally:
        desktop("quit", "work")

    wait(lambda: listener_closed(port), "desktop MCP socket to close", seconds=10)
    desktop("open", "work")
    assert listener_closed(port), "a normal profile launch inherited the previous listener"
    assert workspace("work").read()["mcp_port"] is None
    assert not any("mcp_port" in row for row in desktop("workspaces"))
    assert run(*args, check=False).returncode, "an open session accepted a new MCP listener"
    assert listener_closed(port)
    print("Only the opted-in profile served authenticated MCP for one session", flush=True)
