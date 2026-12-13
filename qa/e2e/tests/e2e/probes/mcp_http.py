"""Independent MCP client on the host. No project libraries; credentials never enter argv."""
import http.client
import json
import os
import re
from pathlib import Path

address = os.environ["BUDEUL_BROWSER_E2E_URL"]
tokens = dict(line.split("=", 1) for line in Path(os.environ["BUDEUL_BROWSER_E2E_TOKENS"]).read_text().splitlines())
token = tokens["BUDEUL_BROWSER_AGENT_TOKEN"]
legacy = "2025-11-25"
modern = "2026-07-28"


def exchange(method, message, headers, expected):
    conn = http.client.HTTPConnection(address, timeout=30)
    try:
        conn.request(method, "/mcp", json.dumps(message), headers)
        response = conn.getresponse()
        body = response.read()
        assert response.status == expected, (response.status, expected, body[:300])
        if expected == 202:
            assert not body
        if expected == 401:
            assert response.getheader("WWW-Authenticate") == "Bearer"
        return json.loads(body) if body else None
    finally:
        conn.close()


base = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
auth = dict(base, Authorization="Bearer " + token)
init = {"jsonrpc": "2.0", "id": "init", "method": "initialize", "params": {
    "protocolVersion": legacy, "capabilities": {}, "clientInfo": {"name": "independent-e2e", "version": "1"}
}}
exchange("POST", init, base, 401)
exchange("POST", init, dict(base, Authorization="Bearer invalid"), 401)
exchange("POST", init, dict(auth, Origin="https://example.invalid"), 403)
exchange("GET", {}, auth, 405)
exchange("POST", init, dict(auth, Accept="text/event-stream"), 406)
assert exchange("POST", init, auth, 200)["result"]["protocolVersion"] == legacy
old = dict(auth, **{"MCP-Protocol-Version": legacy})
exchange("POST", {"jsonrpc": "2.0", "method": "notifications/initialized"}, old, 202)
listed = exchange("POST", {"jsonrpc": "2.0", "id": 1, "method": "tools/list"}, old, 200)
assert {t["name"] for t in listed["result"]["tools"]} == {"act", "extract", "find", "snapshot", "request_help"}


def modern_request(method, params, *, wrong=None, status=200):
    meta = {"io.modelcontextprotocol/protocolVersion": modern, "io.modelcontextprotocol/clientCapabilities": {}}
    msg = {"jsonrpc": "2.0", "id": "client-1", "method": method, "params": dict(params, _meta=meta)}
    headers = dict(auth, **{"Mcp-Protocol-Version": modern, "Mcp-Method": method})
    if "name" in params:
        headers["Mcp-Name"] = params["name"]
    headers.update(wrong or {})
    reply = exchange("POST", msg, headers, status)
    assert reply["id"] == msg["id"]
    return reply


discover = modern_request("server/discover", {})
assert modern in discover["result"]["supportedVersions"]
reply = modern_request("tools/call", {"name": "snapshot"}, wrong={"Mcp-Name": "act"}, status=400)
assert reply["error"]["code"] == -32020
reply = modern_request("control/take", {}, status=404)
assert reply["error"]["code"] == -32601
reply = modern_request("tools/call", {"name": "control/take"})
assert reply["error"]["code"] == -32602


def call(name, args):
    result = modern_request("tools/call", {"name": name, "arguments": args})["result"]
    assert result["isError"] is False, result
    assert result["resultType"] == "complete"
    assert len(result["content"]) == 1 and result["content"][0]["type"] == "text"
    return result["content"][0]["text"]


assert "/guard/search.html" in call("snapshot", {})
picture = modern_request("tools/call", {"name": "snapshot", "arguments": {"visual": True}})["result"]
assert not picture["isError"], picture["content"][0]["text"]
assert picture["content"][1]["mimeType"] == "image/jpeg"
assert picture["content"][1]["data"].startswith("/9j/")
# Resolve an exact name over HTTP before exercising the existing ref path.
call("act", {"steps": [{"do": "click", "role": "button", "name": "결제 내역 조회"}]})
assert "결제 내역을 조회했습니다" in call("extract", {"what": "text"})
# Pick the button using the same advertised tool and ref the agent would use.
found = call("find", {"role": "button", "text": "더보기"})
ref = re.search(r"\be[0-9]+\b", found)
assert ref, found
call("act", {"steps": [{"do": "click", "ref": ref.group()}]})
