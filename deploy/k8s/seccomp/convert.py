#!/usr/bin/env python3
"""Writes the Localhost seccomp profiles of deploy/k8s from podman's default profile.

    python3 -I deploy/k8s/seccomp/convert.py SOURCE.json deploy/k8s/seccomp

SOURCE is /usr/share/containers/seccomp.json of containers-common (Apache-2.0); the profiles
here came from 0.67.0 (Fedora 43, the podman machine of 2026-12-04), under which Chromium's
namespace sandbox works (crates/nb-e2e/tests/e2e/image.rs checks it). That file is in
Docker's format: rules that depend on the container's capabilities and architecture. The
kubelet hands a Localhost profile to the runtime as it is, in the OCI format, so this
resolves the rules for one architecture and for a container that keeps no capability (the
pod drops them all), and then makes the profile what design section 10 asks for: the
runtime's default plus what Chromium's sandbox needs, and nothing that only nested
containers need.

- Kept from containers-common: `clone`, `clone3` and `unshare` with any flags (the sandbox
  makes user, PID and network namespaces).
- Added: `chroot`, which the source allows only with CAP_SYS_CHROOT (the sandbox moves into
  an empty directory inside its own user namespace).
- Taken out of the allowed list, as the runtime default has them for a container without
  CAP_SYS_ADMIN: `mount`, `umount`, `umount2`, `pivot_root`, `setns` and the new mount API
  (`fsopen`, `fsconfig`, `fsmount`, `move_mount`, `open_tree`, `mount_setattr`).

Standard library only. Exits 1 when a call would end up both allowed and refused.
"""

import json
import sys
from pathlib import Path

# Docker's architecture names, as `includes.arches` uses them, and the seccomp architectures
# each profile covers (the native one and the ones its kernel also runs).
TARGETS = {
    "amd64": ("amd64", ["SCMP_ARCH_X86_64", "SCMP_ARCH_X86", "SCMP_ARCH_X32"]),
    "arm64": ("arm64", ["SCMP_ARCH_AARCH64", "SCMP_ARCH_ARM"]),
}
ADDED = {"chroot"}
TAKEN_OUT = {
    "mount",
    "umount",
    "umount2",
    "pivot_root",
    "setns",
    "fsopen",
    "fsconfig",
    "fsmount",
    "move_mount",
    "open_tree",
    "mount_setattr",
}
ALLOW = "SCMP_ACT_ALLOW"


def applies(rule, arch):
    """Whether a rule of the source holds for a container with no capability on `arch`."""
    includes = rule.get("includes") or {}
    excludes = rule.get("excludes") or {}
    if includes.get("caps"):
        return False
    if includes.get("arches") and arch not in includes["arches"]:
        return False
    if arch in (excludes.get("arches") or []):
        return False
    # `excludes.caps` leaves a rule out for a container that has one of them: this one has none.
    return True


def profile(source, arch, architectures):
    rules = []
    for rule in source["syscalls"]:
        if not applies(rule, arch):
            continue
        names = [name for name in rule["names"] if not (rule["action"] == ALLOW and name in TAKEN_OUT)]
        if rule["action"] != ALLOW and not rule.get("args"):
            names = [name for name in names if name not in ADDED]
        if not names:
            continue
        out = {"names": names, "action": rule["action"]}
        if "errnoRet" in rule:
            out["errnoRet"] = rule["errnoRet"]
        if rule.get("args"):
            out["args"] = rule["args"]
        rules.append(out)
    rules.append({"names": sorted(ADDED), "action": ALLOW})
    plain = {}
    for rule in rules:
        if rule.get("args"):
            continue
        for name in rule["names"]:
            if plain.setdefault(name, rule["action"]) != rule["action"]:
                sys.exit(f"{arch}: {name} is both {plain[name]} and {rule['action']}")
    return {
        "defaultAction": source["defaultAction"],
        "defaultErrnoRet": source["defaultErrnoRet"],
        "architectures": architectures,
        "syscalls": rules,
    }


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__.split("\n\n")[1])
    source = json.loads(Path(sys.argv[1]).read_text())
    for name, (arch, architectures) in TARGETS.items():
        path = Path(sys.argv[2]) / f"nodeul-browser-{name}.json"
        path.write_text(json.dumps(profile(source, arch, architectures), indent=2) + "\n")
        print(path)


if __name__ == "__main__":
    main()
