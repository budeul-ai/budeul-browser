#!/usr/bin/env python3
"""Runs an MCP stdio server and records every line in both directions.

    mcp_tap.py LOG -- COMMAND [ARG...]

The client (Claude Code) talks to this process as if it were the server. Each JSON-RPC line
is passed through unchanged and also appended to LOG as one JSON object:
{"t": seconds since start, "dir": "c2s" | "s2c" | "stderr", "line": "<the raw line>"}.
Used for the handshake proof (which protocol revision the client speaks). MCP carries no
tokens here; the log holds page text the tools return, nothing else.
"""
import json
import subprocess
import sys
import threading
import time


def main() -> int:
    if len(sys.argv) < 4 or sys.argv[2] != "--":
        print(__doc__, file=sys.stderr)
        return 2
    log_path, command = sys.argv[1], sys.argv[3:]
    start = time.monotonic()
    lock = threading.Lock()
    log = open(log_path, "a", encoding="utf-8")

    def record(direction: str, raw: bytes) -> None:
        line = raw.decode("utf-8", "replace").rstrip("\n")
        with lock:
            log.write(json.dumps({"t": round(time.monotonic() - start, 3), "dir": direction,
                                  "line": line}, ensure_ascii=False) + "\n")
            log.flush()

    child = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE)

    def client_to_server() -> None:
        for raw in sys.stdin.buffer:
            record("c2s", raw)
            try:
                child.stdin.write(raw)
                child.stdin.flush()
            except BrokenPipeError:
                break
        try:
            child.stdin.close()
        except BrokenPipeError:
            pass

    def server_stderr() -> None:
        for raw in child.stderr:
            record("stderr", raw)
            sys.stderr.buffer.write(raw)
            sys.stderr.buffer.flush()

    threading.Thread(target=client_to_server, daemon=True).start()
    errors = threading.Thread(target=server_stderr, daemon=True)
    errors.start()
    for raw in child.stdout:
        record("s2c", raw)
        sys.stdout.buffer.write(raw)
        sys.stdout.buffer.flush()
    code = child.wait()
    errors.join(timeout=2)
    record("stderr", f"[tap] server exited with {code}\n".encode())
    return code


if __name__ == "__main__":
    sys.exit(main())
