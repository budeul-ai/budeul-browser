"""Inside the disposable QA container only."""

import json
import subprocess
import time
from pathlib import Path

if not Path("/run/.containerenv").is_file() or not Path("/opt/erp/plugin.json").is_file():
    raise RuntimeError("Use intranet/run.sh")


def cli(*args, ok=True):
    r = subprocess.run(
        ["budeul-browser", "--json", *args], capture_output=True, text=True, timeout=70, check=False
    )
    if (r.returncode == 0) != ok:
        raise AssertionError((args[:3], r.returncode, r.stderr[:230], r.stdout[:500]))
    return json.loads(r.stdout) if r.stdout else None


for i in range(100):
    if not subprocess.run(
        ["budeul-browser", "health", "--ready"], capture_output=True, check=False
    ).returncode:
        break
    time.sleep(0.2)
else:
    raise RuntimeError("daemon not up")
source = "git+ssh://fixture@127.0.0.1:19329/home/fixture/private.git"
ssh = Path.home() / ".ssh"
(ssh / "id_ed25519").rename(ssh / "withheld")
cli("plugin", "install", source, "--ref", "v1.0.0", "--package", "team", ok=False)
(ssh / "withheld").rename(ssh / "id_ed25519")
p = cli("plugin", "install", source, "--ref", "v1.0.0", "--package", "team")["plugins"][0]
assert p["source"]["reference"] == "v1.0.0" and not p["official"]
print("PASS unauthenticated Git refused, authenticated private Git over SSH installed two tools", p["tools"])
manager = ("--run-dir", "/run/budeul-browser")
for thread, extra in [("normal", ["--tools", "none"]), ("plugin", [])]:
    ws = cli(*manager, "workspace", "ensure", "--thread-id", thread)["workspace"]
    cli(*manager, "workspace", "open", ws, *extra)
    opts = (*manager, "--workspace", ws)
    if thread == "normal":
        r = cli(*opts, "act", "goto", "https://erp.qa.internal:19443/order?order_id=Q-33", ok=False)
        assert r["error"]["code"] == "blocked_url", r
        print("PASS ungranted workspace on the same profile cannot access the internal domain")
    else:
        r = cli(*opts, "plugin", "run", "acme_erp_get_order", "--args", '{"order_id":"Q-33"}')
        assert r["data"]["items"] == [
            {"amount": "31000", "order_id": "Q-33", "customer": "김예시", "status": "접수"}
        ], r
        print(
            "PASS authenticated package read exact projected fields over private HTTPS with normal TLS verification"
        )
        r = cli(*opts, "act", "goto", "https://erp.qa.internal:19444/order", ok=False)
        assert r["error"]["code"] == "blocked_url", r
        print("PASS the same host on another port stays blocked")
    cli(*manager, "workspace", "close", ws)
