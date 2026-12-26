"""Verify owner-side plugin selection and cancellation without launching a browser."""

import contextlib
import fcntl
import json
import os
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from fixture import Mirror, official_dir

PACKAGE = "acme-erp"
FIRST = "acme_erp_search_orders"
SECOND = "acme_erp_get_order"


def open_request(runtime, workspace, *, cancel=False, expected=200, **options):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
        client.settimeout(3)
        client.connect(str(runtime / "manager.sock"))
        body = json.dumps({"workspace": workspace, **options}).encode()
        client.sendall(
            b"POST /v1/workspaces/open HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n"
            b"Connection: close\r\nContent-Length: " + str(len(body)).encode() + b"\r\n\r\n" + body
        )
        if cancel:
            client.settimeout(0.3)
            try:
                client.recv(1)
            except TimeoutError:
                return None
            raise AssertionError("expected the owner request to wait for the signed index")
        response = b""
        while chunk := client.recv(8192):
            response += chunk
        assert response.startswith(f"HTTP/1.1 {expected} ".encode()), response[:200]
        return json.loads(response.split(b"\r\n\r\n", 1)[1])


def exercise(bb, path):
    helper = bb.with_name("budeul-browser-desktop")
    daemon = bb.with_name("budeul-browserd")
    home = path / "desktop"
    env = {key: value for key, value in os.environ.items() if not key.startswith("BUDEUL_BROWSER_")}
    env.update(HOME=str(path), BUDEUL_BROWSER_DESKTOP_HOME=str(home))

    def invoke(*args):
        return json.loads(subprocess.check_output(args, env=env, text=True, timeout=20))

    def cli(*args):
        return invoke(bb, "--json", "plugin", *args)

    invoke(helper, "create", "company")
    for workspace in ["waiting", "other", "auto", "strict", "renewed", "wide", "limited"]:
        invoke(helper, "create-workspace", "company", workspace)

    mirror = Mirror(path / "registry", None)
    packed = path / "packed.json"
    sha = cli("pack", official_dir() / "examples/erp", "--out", packed)["sha256"]
    mirror.releases.append({"id": PACKAGE, "version": "1.0.0", "engine_api": 1, "sha256": sha})
    (mirror.root / (sha + ".json")).write_bytes(packed.read_bytes())
    mirror.publish()
    cli("registry", "--source", mirror.root, "--root", mirror.root / "1.root.json")
    cli("install", PACKAGE, "--approve-scope", sha)
    runtime = path / "run"
    profile = home / "profiles/company"
    settings = dict(
        env,
        BUDEUL_BROWSER_DESKTOP="1",
        BUDEUL_BROWSER_DESKTOP_NATIVE="1",
        BUDEUL_BROWSER_DATA_DIR=str(profile),
        BUDEUL_BROWSER_RUN_DIR=str(runtime),
    )
    catalog = home / "plugins/catalog.json"
    lock_file = home / "plugins/updates.lock"

    def due():
        # Make metadata due for renewal without touching the machine clock or the signatures.
        record = json.loads(catalog.read_bytes())
        record["registry"]["checked"] -= 86401
        catalog.write_text(json.dumps(record))
        return record["registry"]["checked"]

    due()
    with lock_file.open("r+b") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        # The first desktop caller should wait before launching a profile.
        with subprocess.Popen(
            [bb, "--profile", "company", "workspace", "open", "waiting", "--plugins", PACKAGE], env=env
        ) as caller:
            time.sleep(0.35)
            assert caller.poll() is None, "initial open must still be waiting"
            caller.terminate()
            caller.wait(timeout=4)
            assert not (profile / "daemon.lock").exists()
    print("PASS first desktop plugin open waits outside the profile lease", flush=True)
    with subprocess.Popen([daemon], env=settings, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE) as proc:
        try:
            for _ in range(120):
                if (runtime / "manager.sock").is_socket():
                    break
                assert proc.poll() is None
                time.sleep(0.025)
            else:
                raise RuntimeError("manager did not start")
            checked = due()
            with lock_file.open("r+b") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX)
                open_request(runtime, "waiting", tools=[FIRST], cancel=True)
                assert open_request(runtime, "other")["open"]
            for _ in range(120):
                if json.loads(catalog.read_bytes())["registry"]["checked"] > checked:
                    break
                time.sleep(0.025)
            else:
                raise AssertionError("refresh did not run")
            # A second open of this ID must succeed. A late grant would conflict.
            assert not (runtime / "ws/waiting/control.sock").exists()
            assert open_request(runtime, "waiting", tools=[FIRST])["tools"] == [FIRST]
            print("PASS waiting for metadata does not block siblings or open a cancelled grant", flush=True)
            mirror.disabled = [SECOND]
            mirror.publish()
            due()
            assert open_request(runtime, "auto", plugins=[PACKAGE])["tools"] == [FIRST]
            open_request(runtime, "strict", tools=[FIRST, SECOND], expected=409)
            open_request(runtime, "strict", tools=[FIRST], plugins=[PACKAGE], expected=409)
            for check in [cli("list"), cli("inspect", PACKAGE)]:
                item = check["plugins"][0]
                assert item["status"] == "partial" and item["available_tools"] == [FIRST]
                assert item["tool_status"] == {FIRST: "enabled", SECOND: "plugin_disabled"}
            mirror.disabled = [FIRST, SECOND]
            mirror.publish()
            cli("refresh")
            mirror.disabled = [FIRST]
            mirror.publish()
            item = cli("enable", PACKAGE)["plugins"][0]
            assert item["status"] == "partial" and item["available_tools"] == [SECOND]
            assert open_request(runtime, "strict", plugins=[PACKAGE])["tools"] == [SECOND]
            mirror.publish(expires=2)
            cli("refresh")
            time.sleep(2.1)
            mirror.publish()
            assert open_request(runtime, "renewed")["available_tools"] == [SECOND]
            print("PASS automatic selection renewed a stale signed index before opening", flush=True)

            # Two full packages and the remaining signed action exceed the explicit list limit.
            for name in ("many-a", "many-b"):
                data = json.loads(packed.read_bytes())
                data["id"] = name
                data["tools"] = [dict(data["tools"][0], name=f"find_{i}") for i in range(32)]
                file = path / f"{name}.json"
                file.write_text(json.dumps(data))
                cli("install", file)
            wide = open_request(runtime, "wide")["available_tools"]
            assert len(wide) == len(set(wide)) == 65
            open_request(runtime, "limited", tools=wide, expected=409)
            assert open_request(runtime, "limited", tools=[])["available_tools"] == []
            print("PASS 65 automatic tools, bounded explicit lists and empty opt-out", flush=True)
            print(
                "PASS refresh then select, strict explicit grants, per-tool status and partial recovery",
                flush=True,
            )
        finally:
            proc.terminate()
            with contextlib.suppress(subprocess.TimeoutExpired):
                proc.wait(timeout=5)
            if proc.poll() is None:
                proc.kill()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as temp:
        exercise(Path(sys.argv[1]).resolve(), Path(temp).resolve())
