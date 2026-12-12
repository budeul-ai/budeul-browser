# Requests on the agent socket that the daemon must refuse with a JSON error body. Run with
# `python3 -c` by http.rs as nobody, the user an agent in the container runs as. Each argument
# names one request; prints one JSON line per request: name, HTTP status, body, seconds taken.
import json
import socket
import sys
import time

SOCKET = "/run/budeul-browser/agent.sock"
MIB = 1024 * 1024


def head(method, path, length=None):
    lines = [method + " " + path + " HTTP/1.1", "Host: localhost", "Connection: close"]
    if length is not None:
        lines += ["Content-Type: application/json", "Content-Length: " + str(length)]
    return ("\r\n".join(lines) + "\r\n\r\n").encode()


REQUESTS = {
    "request_help": lambda: head("POST", "/v1/tools/request_help", 2) + b"{}",
    "state": lambda: head("GET", "/v1/state"),
    "take": lambda: head("POST", "/v1/control/take", 2) + b"{}",
    "live_tokens": lambda: head("POST", "/v1/live-tokens", 2) + b"{}",
    "approvals": lambda: head("POST", "/v1/approvals", 2) + b"{}",
    "events": lambda: head("GET", "/v1/events"),
    "screenshot": lambda: head("GET", "/v1/screenshot"),
    "live": lambda: head("GET", "/v1/live?token=" + "0" * 64),
    "live_page": lambda: head("GET", "/live/"),
    "no_such_tool": lambda: head("POST", "/v1/tools/nowhere", 2) + b"{}",
    "not_a_tool": lambda: head("POST", "/v1/nowhere", 2) + b"{}",
    "get_act": lambda: head("GET", "/v1/tools/act"),
    "not_json": lambda: head("POST", "/v1/tools/act", 1) + b"{",
    # 2 MB, sent whole: the daemon may answer before it has read it all.
    "too_large": lambda: head("POST", "/v1/tools/act", 2 * MIB) + b" " * (2 * MIB),
    # A body of 100 bytes of which 10 come, then nothing.
    "half_body": lambda: head("POST", "/v1/tools/act", 100) + b'{"call_id"',
}


def exchange(request):
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sock.settimeout(30)
    sock.connect(SOCKET)
    try:
        sock.sendall(request)
    except (BrokenPipeError, ConnectionResetError):
        pass  # the answer came first; it is still there to read
    answer = b""
    while True:
        try:
            chunk = sock.recv(65536)
        except ConnectionResetError:
            break  # a close with our request unread: what came before it is the answer
        if not chunk:
            break
        answer += chunk
    sock.close()
    return answer


for name in sys.argv[1:]:
    began = time.monotonic()
    answer = exchange(REQUESTS[name]())
    took = round(time.monotonic() - began, 2)
    top, _, body = answer.partition(b"\r\n\r\n")
    status_line = top.split(b"\r\n", 1)[0].decode("latin-1")
    parts = status_line.split(" ")
    status = int(parts[1]) if len(parts) > 1 and parts[1].isdigit() else 0
    if b"transfer-encoding: chunked" in top.lower():
        # One chunk is all an error body takes; drop the framing.
        size, _, rest = body.partition(b"\r\n")
        body = rest[: int(size, 16)] if size.strip() else b""
    print(json.dumps({"name": name, "status": status, "body": body.decode("utf-8", "replace"), "seconds": took}))
