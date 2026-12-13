"""Exercise a desktop profile's opt-in loopback MCP endpoint as an independent client."""
import contextlib
import errno
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import socket
import sys
from urllib.parse import urlsplit


HOST = "127.0.0.1"
VERSION = "2025-11-25"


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


def open_shared(run, helper, token_file):
    for _ in range(4):
        with socket.socket() as reservation:
            reservation.bind((HOST, 0))
            port = reservation.getsockname()[1]
        args = [helper, "open", "work", "--mcp-port", str(port), "--mcp-token-file", token_file]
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


def verify_client(port, token, desktop, call, origin, workspace):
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
    exchange(init, 401, bearer=None)
    exchange(init, 401, bearer=secrets.token_hex(32))
    exchange(init, 403, browser_origin=True)
    for path in ("/healthz", "/v1/info", "/v1/desktop/native", "/v1/desktop/preview", "/v1/desktop/frame",
                 "/v1/screenshot", "/live/"):
        exchange(None, 404, path=path)
    for path in ("/v1/control/take", "/v1/tools/snapshot", "/v1/desktop/input"):
        exchange({}, 404, path=path)
    result = exchange(init)
    assert result["protocolVersion"] == VERSION
    exchange({"jsonrpc": "2.0", "method": "notifications/initialized"}, 202)
    listed = exchange({"jsonrpc": "2.0", "id": "list", "method": "tools/list", "params": {}})
    assert sorted(tool["name"] for tool in listed["tools"]) == ["act", "extract", "find", "request_help", "snapshot"]

    def tool(name, args, *, denied=False):
        result = exchange({"jsonrpc": "2.0", "id": name, "method": "tools/call",
                           "params": {"name": name, "arguments": args}})
        assert result["isError"] is denied, name
        return result["content"][0]["text"]

    work = workspace("work")
    assert work.read()["mcp_port"] == port and workspace("default").read()["mcp_port"] is None
    call("work", "act", "goto", origin + "/shared")
    current = work.page(origin + "/shared")
    page = tool("snapshot", {})
    assert "Shared workspace" in page and f'[browser] tab {current["id"]} ' in page
    button = re.search(r'button "Update" \[ref=(e\d+)\]', page)
    assert button, "MCP did not receive the work profile's button"
    tool("act", {"steps": [{"do": "click", "ref": button[1]}], "until": {"text": "MCP changed"}})
    assert "MCP changed" in call("work", "snapshot").stdout
    changed = work.page(origin + "/shared", tab=current["id"])
    assert (current["target"], current["document"]) == (changed["target"], changed["document"])
    assert "MCP changed" not in call(None, "snapshot").stdout
    desktop("take", "work")
    try:
        assert "human_in_control" in tool("snapshot", {}, denied=True)
    finally:
        desktop("release", "work")
    assert "MCP changed" in tool("snapshot", {})


def check_desktop_mcp(root, run, helper, desktop, call, wait, origin, workspace):
    token = secrets.token_hex(32)
    token_file = root.resolve() / "mcp-token"
    with os.fdopen(os.open(token_file, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "w") as stream:
        stream.write(token + "\n")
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

    def closed():
        with socket.socket() as probe:
            probe.settimeout(1)
            return probe.connect_ex((HOST, port)) == errno.ECONNREFUSED

    wait(closed, "desktop MCP socket to close", seconds=10)
    desktop("open", "work")
    assert closed(), "a normal profile launch inherited the previous listener"
    assert workspace("work").read()["mcp_port"] is None
    assert not any("mcp_port" in row for row in desktop("workspaces"))
    assert run(*args, check=False).returncode, "an open session accepted a new MCP listener"
    assert closed()
    print("Only the opted-in profile served authenticated MCP for one session", flush=True)
