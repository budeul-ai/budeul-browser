#!/usr/bin/env python3
"""Run two StoneTread conversations in shared or separate profiles, using only loopback."""
import argparse
from http.server import ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(HERE.parent / "desktop"))
from desktop_mcp import HOST, connect_mcp, listener_closed, open_shared, private_token
from installed import DESKTOP_ENTRY, InstalledApp, wait
from smoke import Fixture
from workspace_isolation import Rendezvous, Target

PROFILE = "work"
AGENT = "workspace-probe"
THREADS = {"alpha": "thread-a", "beta": "thread-b"}


def build(sdk, root):
    # Keep the SDK out of the browser's Cargo workspace. Seed an ephemeral
    # project with the consumer's own dependency versions, never changing its lock.
    crate = sdk.resolve() / "crates" / "stonetread"
    if not (crate / "Cargo.toml").is_file():
        raise SystemExit("Set --stonetread to a checkout containing crates/stonetread")
    shutil.copyfile(sdk / "Cargo.lock", root / "Cargo.lock")
    manifest = root / "Cargo.toml"
    manifest.write_text(f"""[workspace]

[package]
name = "budeul-stonetread-qa"
version = "0.1.0"
edition = "2024"
publish = false

[[bin]]
name = "budeul-stonetread-qa"
path = {json.dumps(str(HERE / 'agent.rs'), ensure_ascii=False)}

[dependencies]
stonetread = {{ path = {json.dumps(str(crate), ensure_ascii=False)}, default-features = false, features = ["mcp"] }}
serde_json = "1"
tokio = {{ version = "1", features = ["macros", "rt-multi-thread", "time"] }}

[profile.dev]
debug = false
incremental = false
""", encoding="utf-8")
    target = Path(os.environ.get("CARGO_TARGET_DIR", REPO / "target")).resolve()
    subprocess.run(["cargo", "build", "--manifest-path", manifest, "--target-dir", target], check=True)
    return target / "debug" / "budeul-stonetread-qa"


def ensure(app, profile, thread, name):
    result = app.run(app.binaries / "budeul-browser", "--profile", profile, "--json", "workspace", "ensure",
                     "--thread-id", thread, "--name", name)
    row = json.loads(result.stdout)
    assert (row["profile"], row["thread_id"]) == (profile, thread)
    assert row.get("agent_instance_id") == (AGENT if profile == PROFILE else None)
    return row


def identity(tab):
    return tab["id"], tab["target"], tab["document"]


def exercise(app, root, origin, client, separate_profiles):
    agent = root / "agent"
    agent.mkdir(mode=0o700)
    tokens, ports, targets, before = {}, {}, {}, {}
    app.desktop("create", PROFILE, "--agent-instance-id", AGENT)
    if separate_profiles:
        # The host explicitly provides a second tool connection. It never
        # registers the same agent instance as the owner of both profiles.
        app.desktop("create", "study")
    for name, thread in THREADS.items():
        profile = "study" if separate_profiles and name == "beta" else PROFILE
        workspace = ensure(app, profile, thread, f"대화 {name}")["workspace"]
        tokens[name], credential = private_token(agent, f"{name}.token")
        ports[name], _ = open_shared(app.run, app.binaries / "budeul-browser-desktop", credential, workspace,
                                     profile=profile)
        target = targets[name] = Target(app, profile, workspace)
        row = app.workspaces()[target.live.name]
        assert (row["profile"], row["thread_id"], row["mcp_port"]) == (profile, thread, ports[name])
        before[name] = identity(target.goto(f"{origin}/thread/{name}"))

    alpha, beta = targets["alpha"], targets["beta"]
    pids = {name: target.live.daemon_pid() for name, target in targets.items()}
    assert (pids["alpha"] != pids["beta"]) == separate_profiles
    assert before["alpha"][1] != before["beta"][1]
    assert ("shared_thread=alpha" in beta.call("snapshot").stdout) == (not separate_profiles)
    alpha_tool = connect_mcp(ports["alpha"], tokens["alpha"], origin, other_token=tokens["beta"])
    beta_tool = connect_mcp(ports["beta"], tokens["beta"], origin, other_token=tokens["alpha"])
    print("Two daemons with isolated cookies." if separate_profiles else "One daemon with a shared cookie.",
          "Both cross-workspace tokens returned HTTP 401.", flush=True)

    # The consumer only needs the two listener ports and its token files.
    # Keep the app's environment and any system proxies out of this process.
    args = [client, str(ports["alpha"]), str(ports["beta"])]
    with subprocess.Popen(args, env={"NO_PROXY": HOST, "no_proxy": HOST}, cwd=agent) as runs:
        def awaiting(check, description):
            def pending():
                if runs.poll() is not None:
                    raise RuntimeError(f"StoneTread exited before {description}")
                return check()
            wait(pending, description, seconds=45)

        try:
            awaiting(lambda: alpha.live.read()["control"] == "help_requested", "alpha help request")
            gate = Fixture.rendezvous
            assert gate.arrived == set(THREADS) and not gate.barrier.broken
            print("Both trusted browser clicks reached the barrier before either HTTP response completed.", flush=True)
            assert beta.live.read()["control"] == "agent" and not beta.live.read()["help"]
            alpha.desktop("take")
            assert alpha.live.read()["control"] == "human"
            denied = alpha.call("snapshot", check=False)
            assert denied.returncode and "human_in_control" in denied.stdout + denied.stderr
            assert "human_in_control" in alpha_tool("snapshot", {}, denied=True)
            (agent / "alpha-held").touch()
            awaiting(lambda: (agent / "beta-done").exists(), "beta completion during alpha handoff")
            assert "Advanced beta" in beta.call("extract", "text").stdout
            assert alpha.live.read()["control"] == "human"
            # Release unblocks alpha's run. The runtime starts its next run
            # in thread-b only after both original runs have finished.
            existing = ensure(app, beta.profile, THREADS["beta"], "Another name")
            assert (existing["workspace"], existing["name"]) == (beta.workspace, "대화 beta")
            print(f"Repeated workspace ensure reused {beta.live.name} for thread-b.", flush=True)
            alpha.desktop("release")
            if runs.wait(timeout=40):
                raise RuntimeError("StoneTread failed after handback")
        finally:
            if runs.poll() is None:
                runs.kill()

    for name, target in targets.items():
        tab = target.live.page(f"{origin}/thread/{name}")
        assert target.live.daemon_pid() == pids[name] and identity(tab) == before[name]
        state = target.live.read()
        assert state["control"] == "agent" and not state["help"]
        assert f"Advanced {name}" in target.call("extract", "text").stdout
    alpha.desktop("quit")
    wait(lambda: listener_closed(ports["alpha"]), "alpha listener to close", seconds=10)
    assert beta.live.daemon_pid() == pids["beta"] and "Advanced beta" in beta_tool("snapshot", {})
    print("Both threads changed their own documents. Closing alpha left beta's MCP on the same daemon.")
    return ports["beta"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--desktop-entry", default=DESKTOP_ENTRY)
    parser.add_argument("--stonetread", type=Path, default=REPO.parent / "stonetread")
    parser.add_argument("--separate-profiles", action="store_true",
                        help="give the second conversation a connection to a separate login profile")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="budeul-threads-") as tmp, ThreadingHTTPServer((HOST, 0), Fixture) as server:
        root = Path(tmp)
        client = build(args.stonetread, root)
        env = {k: v for k, v in os.environ.items() if not k.startswith(("BUDEUL_BROWSER_", "ELECTRON_"))}
        env.update(BUDEUL_BROWSER_DESKTOP_HOME=str(root / "data"), BUDEUL_BROWSER_ALLOW_LOOPBACK="1")
        Fixture.rendezvous = Rendezvous()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            with InstalledApp(args.bin_dir, env, args.desktop_entry) as app:
                beta_port = exercise(app, root, f"http://{HOST}:{server.server_port}", client, args.separate_profiles)
            wait(lambda: listener_closed(beta_port), "beta listener to close after app quit", seconds=10)
        finally:
            Fixture.rendezvous.barrier.abort()
            server.shutdown()


if __name__ == "__main__":
    main()
