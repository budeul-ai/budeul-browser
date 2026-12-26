#!/usr/bin/env python3
"""Prepare signed static files locally. No network calls, key generation, or publishing.

Use separate, owner-only Ed25519 PEM files outside the mirror. For offline signing
provide previously collected signatures with --signature instead of --sign-key.
"""

import argparse
import base64
import hashlib
import json
import os
import stat
import subprocess
import tempfile
import time
from pathlib import Path

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.serialization import load_pem_private_key


def require(condition, reason):
    if not condition:
        raise SystemExit(reason)


def key(path):
    info = path.lstat()
    require(
        stat.S_ISREG(info.st_mode) and not info.st_mode & 0o077 and info.st_uid == os.geteuid(),
        "signing keys must be private regular files owned by this operator",
    )
    private = load_pem_private_key(path.read_bytes(), password=None)
    require(isinstance(private, Ed25519PrivateKey), "an Ed25519 PEM key is required")
    return private


def encoded(raw):
    return base64.b64encode(raw).decode("ascii")


def envelope(role, payload, signers, signatures=()):
    text = json.dumps(payload, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    signed = [encoded(k.sign(f"budeul-{role}-v1\n{text}".encode())) for k in signers]
    signed.extend(signatures)
    return json.dumps({"payload": text, "signatures": signed}, separators=(",", ":")).encode()


def write(directory, name, payload, immutable):
    dest = directory / name
    if immutable and dest.exists():
        require(dest.read_bytes() == payload, f"existing {name} is immutable")
        return
    with tempfile.NamedTemporaryFile(dir=directory, delete=False) as f:
        f.write(payload)
        f.flush()
        os.fsync(f.fileno())
    os.replace(f.name, dest)


def root(args):
    spec = json.loads(args.description.read_text())
    require(
        set(spec) == {"version", "expires", "keys", "index_key", "package_key"}
        and isinstance(spec["version"], int)
        and spec["version"] > 0
        and len(spec["keys"]) == 3,
        "invalid root description",
    )
    raw = envelope("root", spec, [key(p) for p in args.sign_key], args.signature)
    require(len(set(json.loads(raw)["signatures"])) >= 2, "collect two distinct signatures")
    write(args.out, f"{spec['version']}.root.json", raw, True)


def release(args):
    root_info = json.loads(json.loads(args.root.read_bytes())["payload"])
    index_key = key(args.index_key)
    package_key = key(args.package_key)
    require(encoded(index_key.public_key().public_bytes_raw()) == root_info["index_key"], "wrong index key")
    require(
        encoded(package_key.public_key().public_bytes_raw()) == root_info["package_key"], "wrong package key"
    )
    require(root_info["package_key"] != root_info["index_key"], "role keys must differ")
    now = int(time.time())
    require(root_info["expires"] > now and 1 <= args.hours <= 48, "expired root or invalid index lifetime")
    old = args.out / "index.json"
    prior = json.loads(json.loads(old.read_bytes())["payload"]) if old.exists() else {}
    require(args.serial > prior.get("serial", 0), "increment the index serial")
    hashes = {(r["id"], r["version"]): r["sha256"] for r in prior.get("releases", [])}
    releases = []
    seen = set()
    tools = set(prior.get("disabled", []))
    for file in args.packages:
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "package.json"
            checked = json.loads(subprocess.check_output(
                [args.cli, "--json", "plugin", "pack", str(file), "--out", str(output)]
            ))
            data = output.read_bytes()
        digest = hashlib.sha256(data).hexdigest()
        tools.update(checked["tools"])
        name = checked["id"], checked["version"]
        require(
            name not in seen
            and hashes.get(name, digest) == digest
            and digest == checked["sha256"]
            and all(origin.startswith("https://") for origin in checked["permissions"]["origins"]),
            "changed, duplicate or non-production package",
        )
        seen.add(name)
        text = f"budeul-package-v1\n{name[0]}\n{name[1]}\n{checked['engine_api']}\n{digest}"
        releases.append(
            {
                "id": name[0],
                "version": name[1],
                "engine_api": checked["engine_api"],
                "sha256": digest,
                "signature": encoded(package_key.sign(text.encode())),
            }
        )
        write(args.out, digest + ".json", data, True)
    revoked = sorted(set(prior.get("revoked", [])) | set(args.revoke))
    require(
        all(len(v) == 64 and set(v) <= set("0123456789abcdef") for v in revoked), "invalid revocation digest"
    )
    require(set(args.disable + args.enable) <= tools, "unknown plugin tool in --disable or --enable")
    disabled = sorted((set(prior.get("disabled", [])) | set(args.disable)) - set(args.enable))
    payload = {
        "root_version": root_info["version"],
        "serial": args.serial,
        "issued": now,
        "expires": now + 3600 * args.hours,
        "disabled": disabled,
        "revoked": revoked,
        "releases": releases,
    }
    write(args.out, "index.json", envelope("index", payload, [index_key]), False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    sub = parser.add_subparsers(dest="action", required=True)
    roots = sub.add_parser("root")
    roots.add_argument("description", type=Path)
    roots.add_argument("--sign-key", action="append", type=Path, default=[])
    roots.add_argument("--signature", action="append", default=[])
    releases = sub.add_parser("index")
    releases.add_argument("--root", required=True, type=Path)
    releases.add_argument("--index-key", required=True, type=Path)
    releases.add_argument("--package-key", required=True, type=Path)
    releases.add_argument("--cli", default="budeul-browser")
    releases.add_argument("--serial", required=True, type=int)
    releases.add_argument("--hours", type=int, default=48)
    releases.add_argument("--revoke", action="append", default=[])
    for option in ["--disable", "--enable"]:
        releases.add_argument(option, action="append", default=[])
    releases.add_argument("packages", nargs="+", type=Path)
    args = parser.parse_args()
    directory = args.out.resolve()
    args.out.mkdir(exist_ok=True, parents=True)
    for path in getattr(args, "sign_key", []) + [
        getattr(args, "index_key", None),
        getattr(args, "package_key", None),
    ]:
        require(
            path is None or directory not in path.resolve().parents,
            "signing keys must stay outside the mirror",
        )
    if args.action == "root":
        root(args)
    else:
        release(args)


if __name__ == "__main__":
    main()
