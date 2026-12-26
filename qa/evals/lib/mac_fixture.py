"""A loopback fixture, one assigned tab and a read-only ledger for the native model comparison."""

from copy import deepcopy

from local_workflows import ROOT, read_audit
from model_session import JsonLines
from workflow_browser import BudeulBackend

import qa

COMMON = (
    "human-no-help",
    "pick-time",
    "list-controls",
    "archive-card",
    "collection-east",
    "collection-west",
    "select-candidate",
    "submit-inquiry",
)
DELAYED = ("submit-inquiry-delayed", "submit-inquiry-long")


def local_arguments(name, args, start, actual):
    """Only materialize the exact start URL. Keep the model transcript unmodified."""
    if name == "request_help":
        raise ValueError("This local trial has no human participant.")
    if name != "act":
        return args
    routed = deepcopy(args)
    for step in routed.get("steps") or []:
        if not isinstance(step, dict):
            continue
        if step.get("do") in ("back", "forward", "tab", "upload"):
            raise ValueError("Use only this trial's tab and on-page controls.")
        if step.get("do") == "goto":
            if step.get("url") not in (start, actual):
                raise ValueError("Only the supplied local task URL may be opened.")
            step["url"] = actual
    return routed


class LocalPage:
    def __init__(self, stack, case):
        if (
            case["id"] not in COMMON + DELAYED
            or not case["fixture"]
            or not case["url"].startswith(ROOT + "/")
        ):
            raise ValueError("This benchmark only allows the designated local tasks.")
        origin, self.ledger = qa.loopback_fixture(stack)
        self.start = case["url"]
        self.actual = origin + self.start.removeprefix(ROOT)

    def call(self, name, args, invoke):
        try:
            material = local_arguments(name, args, self.start, self.actual)
        except ValueError as exc:
            return str(exc), True
        return invoke(name, material)

    def audit(self):
        return read_audit(self.ledger)


class MacBrowser(BudeulBackend):
    def __init__(self, stack, options, case, rid):
        app = options.app
        page = LocalPage(stack, case)
        self.versions = {
            "browser": "budeul Browser macOS",
            "adapter": "packaged CLI stdio MCP",
            "archive_sha256": options.fingerprint,
            "fixture_origin": "per-run loopback server",
            "profile": {"kind": "temporary, one per comparison"},
        }
        cli = [
            app.binaries / "budeul-browser",
            "--profile",
            "default",
            "--workspace",
            "default",
            "mcp",
        ]
        self.connect(stack, JsonLines(cli, env=app.env), case)
        self.controller = page
        self.reset()
        stack.callback(self.reset)

    def reset(self):
        _, error = self.invoke(
            "act", {"steps": [{"do": "goto", "url": "about:blank"}], "observe": "none"}
        )
        if error:
            raise RuntimeError("The assigned temporary tab could not be reset")

    def audit(self):
        return self.controller.audit()
