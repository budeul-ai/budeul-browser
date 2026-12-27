"""Select checks from a complete Git diff. Only fixed values reach Actions."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys

PRODUCT = {"rust", "node", "desktop", "images", "mac"}
SHARED_QA = {f"qa/desktop/{name}.py" for name in ("desktop_mcp", "installed", "smoke", "workspace_isolation")}


def checks(path):
    # Skills are compiled into the CLI and MCP guidance. The vendored input
    # library's recorded digest is checked by a Rust unit test.
    if path.startswith("skills/"):
        return PRODUCT
    if path == "crates/nb-input/vendor/README.md":
        return {"rust"}
    if (path.startswith("docs/") or path.lower().endswith((".md", ".mdx", ".rst"))
            or path in {".gitignore", "qa/.gitignore"}):
        return set()
    if path.startswith("qa/"):
        tasks = set() if path.endswith((".js", ".mjs", ".cjs")) else {"qa"}
        if path.endswith(".sh"):
            tasks.add("shell")
        if path.endswith((".js", ".mjs", ".cjs")):
            tasks.add("node")
        if path.startswith(("qa/e2e/", "qa/fixtures/", "qa/site-plugins/data/", "qa/secure-input/rules/")):
            tasks.add("rust")
        if path in SHARED_QA or path.startswith("qa/server-workspaces/"):
            tasks.add("images")
        if path in SHARED_QA or path in {"qa/desktop/x11.py", "qa/desktop/overview.js", "qa/run.sh"}:
            tasks.add("desktop")
        return tasks
    if path in {".github/workflows/ci.yml", "scripts/check.sh"} or path.startswith("scripts/ci/"):
        return {"ci", "shell"}
    if path == ".github/workflows/image.yml":
        return {"ci", "images"}
    if path.startswith(".github/"):
        return PRODUCT | {"ci", "qa", "shell"}
    if path.startswith("deploy/k8s/"):
        if path.startswith("deploy/k8s/seccomp/"):
            return {"k8s", "images"}
        if path.endswith("/signin.json"):
            return {"k8s", "rust"}
        return {"k8s"}
    if path.startswith("image/") or path == "scripts/image.sh":
        return {"images", "shell"}
    if path in {"packaging/desktop/Info.plist", "scripts/package-macos.sh"}:
        return {"mac", "shell", "mac_files"}
    if path.startswith("packaging/desktop/debian/") or path in {
        "packaging/desktop/ai.budeul.Browser.desktop", "scripts/package-ubuntu.sh"
    }:
        return {"desktop", "shell"}
    if path.startswith("packaging/desktop/") and not path.endswith(("/icon-32.png", "/icon.svg")):
        return {"desktop", "node", "mac"}
    if path == "scripts/electron.sh":
        return {"desktop", "shell", "mac"}
    if path == "scripts/k8s-check.sh":
        return {"shell", "k8s"}
    if path == "scripts/check-js.sh":
        return {"shell", "node"}
    if path in {"scripts/e2e.sh", "scripts/run.sh", "scripts/live.sh", "scripts/fixture.sh",
                "scripts/plugin-release.py", "scripts/.shellcheckrc"}:
        return {"qa", "shell"}
    if path in {"rustfmt.toml", "clippy.toml", "deny.toml", ".taplo.toml"}:
        return {"rust"}
    if path.startswith("crates/") and ("/tests/" in path or "/testdata/" in path or path.endswith("/tests.rs")):
        return {"node"} if path.endswith((".js", ".mjs", ".cjs")) else {"rust"}
    # Unknown inputs, embedded icons and the plugin registry.
    return PRODUCT | ({"shell"} if path.startswith("scripts/") else set())


def plan(paths, main=False):
    tasks = set()
    for path in paths:
        tasks.update(checks(path))
    if main:
        return {"mac": "mac" in tasks}
    # Both image architectures consume archives from the Linux jobs.
    linux = ["linux-amd64", "linux-arm64"] if tasks & {"desktop", "images"} else []
    return {
        "linux": linux,
        "unit_only": "rust" in tasks and not linux,
        **{k: k in tasks for k in ("qa", "ci", "shell", "node", "k8s", "rust", "desktop", "images", "mac_files")},
    }


def changed_files(base, head, main=False):
    if not all(re.fullmatch(r"[0-9a-f]{40}", rev) for rev in (base, head)):
        raise ValueError("invalid commit ID")
    revisions = [base, head] if main else [f"{base}...{head}"]
    # Include both sides of renames and preserve unusual file names.
    raw = subprocess.check_output(["git", "diff", "--no-renames", "--name-only", "-z", *revisions, "--"])
    return [os.fsdecode(item) for item in raw.split(b"\0") if item]


def main():
    event = os.environ["GITHUB_EVENT_NAME"]
    if event not in ("pull_request", "push"):
        sys.exit("expected a PR or a push to main")
    on_main = event == "push"
    try:
        paths = changed_files(os.environ["BASE_SHA"], os.environ["HEAD_SHA"], on_main)
    except (subprocess.CalledProcessError, ValueError):
        print("::warning::Cannot compare commits. Selecting all product checks.")
        paths = ["unknown"]
    result = plan(paths, on_main)
    lines = [f"{k}={json.dumps(v, separators=(',', ':'))}" for k, v in result.items()]
    print("\n".join(lines))
    with Path(os.environ["GITHUB_OUTPUT"]).open("a") as output:
        print(*lines, sep="\n", file=output)
    with Path(os.environ["GITHUB_STEP_SUMMARY"]).open("a") as summary:
        selected = ", ".join(k for k, v in result.items() if v)
        print("### Selected checks\n", selected or ("No Mac changes" if on_main else "Diff only"), file=summary)


if __name__ == "__main__":
    main()
