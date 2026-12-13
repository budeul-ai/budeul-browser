#!/usr/bin/env python3
"""Records what Chromium says about a fixture page, as test data for nb-driver.

For the page the dev container's first tab shows, this writes pages/NAME.json: the targets of
the tab, each session's frame tree, one DOMSnapshot.captureSnapshot per session and one
Accessibility.getFullAXTree per frame, taken through the daemon's development endpoint
(scripts/run.sh --dev-cdp --allow-loopback, then scripts/fixture.sh). The accessibility nodes
are cut down to the fields nb-cdp reads; everything else is as Chromium sent it.

    record.py NAME URL      for example: record.py form-post http://127.0.0.1:18080/forms/form-post.html

The control token is read from .dev-tokens.env and is never printed.
"""
import json
import pathlib
import sys
import time
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[2]
BASE = "http://127.0.0.1:17310"
STYLES = [
    "overflow-x", "overflow-y", "position", "cursor", "visibility",
    "-webkit-text-security", "opacity", "clip-path", "clip",
]


def token():
    for line in (ROOT / ".dev-tokens.env").read_text().splitlines():
        if line.startswith("BUDEUL_BROWSER_CONTROL_TOKEN="):
            return line.split("=", 1)[1].strip()
    sys.exit("no control token in .dev-tokens.env")


TOKEN = token()


def cdp(method, params=None, session=None):
    body = {"method": method, "params": params or {}}
    if session:
        body["session_id"] = session
    request = urllib.request.Request(
        BASE + "/v1/dev/cdp",
        method="POST",
        data=json.dumps(body).encode(),
        headers={"Authorization": "Bearer " + TOKEN, "Content-Type": "application/json"},
    )
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        raise RuntimeError(f"{method}: {error.code} {error.read().decode()}") from None


def value(v):
    if v is None:
        return None
    out = {}
    if "value" in v:
        out["value"] = v["value"]
    if "relatedNodes" in v:
        out["relatedNodes"] = [
            {"backendDOMNodeId": n["backendDOMNodeId"]} for n in v["relatedNodes"] if "backendDOMNodeId" in n
        ]
    return out


def slim(node):
    out = {"nodeId": node["nodeId"], "ignored": node.get("ignored", False)}
    for key in ("role", "name", "value"):
        if key in node:
            out[key] = value(node[key])
    if node.get("properties"):
        out["properties"] = [{"name": p["name"], "value": value(p["value"])} for p in node["properties"]]
    if node.get("childIds"):
        out["childIds"] = node["childIds"]
    if "backendDOMNodeId" in node:
        out["backendDOMNodeId"] = node["backendDOMNodeId"]
    return out


def frames_of(tree):
    yield tree["frame"]
    for child in tree.get("childFrames", []):
        yield from frames_of(child)


def main():
    name, url = sys.argv[1], sys.argv[2]
    targets = cdp("Target.getTargets")["targetInfos"]
    page = next(t for t in targets if t["type"] == "page")
    session = cdp("Target.attachToTarget", {"targetId": page["targetId"], "flatten": True})["sessionId"]
    cdp("Page.navigate", {"url": url}, session)
    time.sleep(2.0)

    targets = cdp("Target.getTargets")["targetInfos"]
    page = next(t for t in targets if t["targetId"] == page["targetId"])
    sessions = {"page": session}
    trees = {"page": cdp("Page.getFrameTree", None, session)["frameTree"]}
    iframes = []
    # Out-of-process frames, parents before children: a frame's parent is the session that
    # knows the element that holds it.
    waiting = [t for t in targets if t["type"] == "iframe"]
    while waiting:
        progressed = False
        for target in list(waiting):
            for label, parent in list(sessions.items()):
                try:
                    owner = cdp("DOM.getFrameOwner", {"frameId": target["targetId"]}, parent)
                except RuntimeError:
                    continue
                label_of = f"frame{len(iframes) + 1}"
                own = cdp("Target.attachToTarget", {"targetId": target["targetId"], "flatten": True})["sessionId"]
                sessions[label_of] = own
                trees[label_of] = cdp("Page.getFrameTree", None, own)["frameTree"]
                iframes.append(
                    {"session": label_of, "parent": label, "target": target, "owner": owner["backendNodeId"]}
                )
                waiting.remove(target)
                progressed = True
                break
        if not progressed:
            break  # frames of other tabs

    recorded = {}
    for label, own in sessions.items():
        ax = {}
        for frame in frames_of(trees[label]):
            nodes = cdp("Accessibility.getFullAXTree", {"frameId": frame["id"]}, own)["nodes"]
            ax[frame["id"]] = {"nodes": [slim(node) for node in nodes]}
        recorded[label] = {
            "frameTree": trees[label],
            "snapshot": cdp("DOMSnapshot.captureSnapshot", {"computedStyles": STYLES}, own),
            "ax": ax,
        }
    out = {
        "url": url,
        "browser": cdp("Browser.getVersion")["product"],
        "page": page,
        "iframes": iframes,
        "sessions": recorded,
    }
    for own in sessions.values():
        cdp("Target.detachFromTarget", {"sessionId": own})
    path = HERE / "pages" / f"{name}.json"
    path.write_text(json.dumps(out, ensure_ascii=False, separators=(",", ":")) + "\n")
    print(f"{path.relative_to(ROOT)}: {path.stat().st_size} bytes, {len(sessions)} sessions")


main()
