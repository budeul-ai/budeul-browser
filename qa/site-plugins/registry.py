"""Tamper, rollback, compatibility, scope expansion and rotation exercises, entirely local."""

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from fixture import Mirror, fixture_digest, official_dir, sign


def publisher(binary, root):
    import time

    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    from fixture import b64

    directory = root / "published"
    keys = []
    paths = []
    for number in range(5):
        key = Ed25519PrivateKey.generate()
        keys.append(b64(key.public_key().public_bytes_raw()))
        path = root / f"temp-{number}.pem"
        with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as pem:
            pem.write(
                key.private_bytes(
                    serialization.Encoding.PEM,
                    serialization.PrivateFormat.PKCS8,
                    serialization.NoEncryption(),
                )
            )
        paths.append(path)
    desc = root / "root-description.json"
    desc.write_text(
        json.dumps(
            {
                "version": 1,
                "keys": keys[:3],
                "index_key": keys[3],
                "package_key": keys[4],
                "expires": int(time.time()) + 86400,
            }
        )
    )
    repo = Path(__file__).resolve().parents[2]
    release = [sys.executable, repo / "scripts/plugin-release.py", "--out", directory]
    subprocess.run([*release, "root", desc, "--sign-key", paths[0], "--sign-key", paths[1]], check=True)
    first = directory / "1.root.json"
    subprocess.run(
        [
            *release,
            "index",
            "--root",
            first,
            "--index-key",
            paths[3],
            "--package-key",
            paths[4],
            "--cli",
            binary,
            "--serial",
            "1",
            official_dir() / "navermap/plugin.json",
            official_dir() / "navershopping/plugin.json",
            official_dir() / "examples/erp",
        ],
        check=True,
    )
    env = {k: v for k, v in os.environ.items() if not k.startswith("BUDEUL_BROWSER_")}
    env["BUDEUL_BROWSER_DESKTOP_HOME"] = str(root / "client")

    def cli(*args):
        return json.loads(subprocess.check_output([binary, "--json", "plugin", *args], env=env))

    assert cli("registry", "--source", directory, "--root", first)["root_version"] == 1
    for site in ["navermap", "navershopping"]:
        assert cli("install", site + "@latest")["plugins"][0]["search"] == "enabled"
    erp = cli("install", "acme-erp", "--approve-scope", fixture_digest(directory, "acme-erp"))["plugins"][0]
    assert erp["tools"] == ["acme_erp_search_orders", "acme_erp_get_order"]
    assert erp["permissions"]["session"] == "authenticated"
    packed = (directory / (erp["sha256"] + ".json")).read_bytes()
    assert b'"action":' not in packed and b'"steps":' in packed
    assert not any(p.suffix == ".pem" for p in directory.iterdir())
    print("PASS production publisher → fresh signed registry → install official packages and a bundled ERP workflow", flush=True)


def test(binary, root):
    env = {k: v for k, v in os.environ.items() if not k.startswith("BUDEUL_BROWSER_")}
    env.update(BUDEUL_BROWSER_DESKTOP_HOME=str(root / "desktop"), BUDEUL_BROWSER_ALLOW_LOOPBACK="1")
    mirror = Mirror(root / "mirror", "http://127.0.0.1:19327")
    index = mirror.root / "index.json"
    original = index.read_bytes()

    def cmd(*args, ok=True):
        reply = subprocess.run(
            [binary, "--json", "plugin", *args],
            env=env,
            check=False,
            capture_output=True,
            text=True,
            timeout=10,
        )
        assert (reply.returncode == 0) == ok, (args, reply.stderr[:140], reply.stdout[:100])
        return json.loads(reply.stdout) if ok else None

    def describe():
        return cmd("describe", "navermap")["plugins"][0]

    def registry(ok):
        cmd("registry", "--source", mirror.root, "--root", mirror.root / "1.root.json", ok=ok)

    def tamper():
        data = json.loads(original)
        data["payload"] += " "
        index.write_text(json.dumps(data))

    tamper()
    registry(False)
    index.write_bytes(original)
    registry(True)
    registry(False)
    cmd("install", "navermap@latest", ok=False)
    cmd("install", "navermap@latest", "--approve-scope", fixture_digest(mirror.root, "navermap"))
    assert describe()["version"] == "1.1.0"
    cmd("install", "navershopping@latest", "--approve-scope", fixture_digest(mirror.root, "navershopping"))
    print("PASS signature verification, trust-once and scope expansion", flush=True)
    tamper()
    cmd("refresh", ok=False)
    mirror.publish(expires=-1)
    cmd("refresh", ok=False)
    mirror.publish(expires=2 * 86400 + 1)
    cmd("refresh", ok=False)
    mirror.publish()
    cmd("refresh")
    index.write_bytes(original)
    cmd("refresh", ok=False)
    assert describe()["search"] == "enabled"
    mirror.publish()
    cmd("refresh")
    same = json.loads(json.loads(index.read_text())["payload"])
    same["disabled"] = ["navermap_search"]
    index.write_text(sign("index", same, [mirror.index_key]))
    cmd("refresh", ok=False)
    print("PASS expiry, stale serial and conflicting same-serial index", flush=True)
    newer = mirror.release("navermap", "1.2.0")
    artifact = mirror.root / (newer + ".json")
    valid = artifact.read_bytes()
    artifact.write_bytes(valid + b"!")
    mirror.publish()
    cmd("refresh")
    assert describe()["version"] == "1.1.0" and describe()["latest"] == "1.2.0"
    cmd("update", "navermap", ok=False)
    artifact.write_bytes(valid)
    cmd("update", "navermap")
    assert describe()["version"] == "1.2.0"
    cmd("rollback", "navermap")
    assert describe()["version"] == "1.1.0"
    cmd("update", "navermap")
    mirror.revoked.append(mirror.releases[0]["sha256"])
    mirror.publish()
    cmd("rollback", "navermap", ok=False)
    assert describe()["version"] == "1.2.0"
    mirror.revoked = []
    mirror.publish()
    cmd("refresh", ok=False)
    mirror.revoked.append(mirror.releases[0]["sha256"])
    print("PASS no auto-install, corrupt body rejection, rollback, sticky revocation", flush=True)
    mirror.release("navermap", "1.3.0", lambda r: r.update(engine_api=9))
    mirror.releases[-1]["engine_api"] = 9
    mirror.publish()
    cmd("update", "navermap")
    assert describe()["version"] == "1.2.0" and describe()["update"] == "requires_app"
    mirror.release("navermap", "1.4.0", lambda r: r["detail"].update(binding="browser_eval"))
    mirror.publish()
    cmd("update", "navermap", ok=False)
    assert describe()["version"] == "1.2.0"
    mirror.releases.pop()
    saved = list(mirror.releases)
    mirror.releases = [r for r in saved if r["sha256"] != newer]
    mirror.release("navermap", "1.2.0", lambda r: r["search"].update(input_names=["renamed"]))
    mirror.publish()
    cmd("refresh", ok=False)
    mirror.releases = saved
    print("PASS compatible latest, unrecognized binding, immutable release version", flush=True)
    mirror.rotate()
    mirror.publish()
    root2 = mirror.root / "2.root.json"
    correct = root2.read_bytes()
    root2.unlink()
    cmd("refresh", ok=False)
    bad = json.loads(correct)
    bad["signatures"][1] = bad["signatures"][0]
    root2.write_text(json.dumps(bad))
    cmd("refresh", ok=False)
    root2.write_bytes(correct)
    assert cmd("refresh")["root_version"] == 2
    mirror.rotate()
    mirror.rotate()
    mirror.publish()
    assert cmd("refresh")["root_version"] == 4
    assert describe()["search"] == "enabled"
    print(
        "PASS missing intermediate, duplicate signature, two-sided root quorum, multiple rotations",
        flush=True,
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        test(Path(sys.argv[1]).resolve(), Path(temp))
        publisher(Path(sys.argv[1]).resolve(), Path(temp))
