"""Offline MCP debugging exercises. Grade successful tool results and the final independent probe."""

import re


def matches_ms(answer, stamp):
    """Permit rounding the measured duration to whole milliseconds."""
    return stamp is not None and any(
        abs(float(stamp) - float(number)) <= 0.51
        for number in re.findall(
            r"(?<![\d.-])(\d+(?:\.\d+)?)\s*(?:ms|밀리초)", answer, re.IGNORECASE
        )
    )


def timings_match(answer, wait, first_byte):
    """Do not accept two correct numbers assigned to the opposite metrics."""
    pieces = re.split(r"(/api/delayed|ttfb|첫\s*바이트)", answer, flags=re.IGNORECASE)
    request = []
    page = []
    for label, part in zip(pieces[1::2], pieces[2::2]):
        (request if label == "/api/delayed" else page).append(part)
    return matches_ms(" ".join(request), wait) and matches_ms(" ".join(page), first_byte)


def network(answer, steps, reads, audit):
    ops = [(n, s.get("op", s["do"])) for n, s in steps]
    actions = [op for n, op in ops if op not in {"goto", "wait"}]
    req = [(n, t) for n, key, t in reads if key == "requests" and "/api/delayed" in t]
    errors = [
        (n, t) for n, key, t in reads if key == "console" and "Fixture exception" in t
    ]
    page = [t for _, key, t in reads if key == "performance"]
    effect = (
        actions in (["start", "click", "stop"], ["start_verbose", "click", "stop"])
        and [row["event"] for row in audit["events"]] == ["lab_refresh"]
        and audit.get("stopped") is True
    )
    evidence = False
    correct = False
    if req and errors and page and effect:
        click = next(n for n, op in ops if op == "click")
        stop = next(n for n, op in ops if op == "stop")
        seq, requests = req[-1]
        failures = ("/missing-asset", "/no-such-row")
        delay = re.search(
            r"/api/delayed [^\n]*?HTTP 200[^\n]*?wait=([\d.]+)ms", requests
        )
        ttfb = re.search(r"\bttfb=([\d.]+)ms", page[-1])
        success = re.findall(r"HTTP 2\d\d\b[^\n]*?\bwait=(\d+(?:\.\d+)?)ms", requests)
        evidence = bool(
            click < seq < stop
            and click < errors[-1][0] < stop
            and all(re.search(path + r" [^\n]*HTTP 404", requests) for path in failures)
            and "exception ·" in errors[-1][1]
            and delay
            and ttfb
            and success
            and float(delay[1]) == max(map(float, success))
        )
        correct = bool(
            evidence
            and all(
                v in answer for v in [*failures, "/api/delayed", "Fixture exception"]
            )
            and timings_match(answer, delay[1], ttfb[1])
        )
    return effect, evidence, correct


def cookies(answer, steps, reads, audit, views):
    changes = [(n, s) for n, s in steps if s.get("do") == "cookie"]
    expected = ["night-fixture", "day-fixture", None]
    effect = (
        audit.get("removed") is True
        and [row["event"] for row in audit["events"]] == ["lab_night", "lab_day", "lab_none"]
        and [s.get("op") for _, s in changes] == ["set", "set", "delete"]
        and [s.get("value") for _, s in changes] == expected
        and all(
            s.get("name") == "lab_theme" and s.get("path", "/") == "/"
            for _, s in changes
        )
    )
    labels = ["Night view", "Day view", "No preference"]
    evidence = effect
    for index, (n, _) in enumerate(changes if effect else []):
        end = changes[index + 1][0] if index + 1 < len(changes) else len(views) + 1
        checks = [
            j for j, step in steps if n <= j < end and step.get("do") in ("click", "press")
        ]
        if not checks:
            evidence = False
            continue
        evidence &= any(labels[index] in views[j - 1] for j in range(checks[0], end))
        if index < 2:
            evidence &= any(
                n < j < checks[0]
                and key == "cookies"
                and "lab_theme" in text
                and expected[index] in text
                for j, key, text in reads
            )
    positions = [answer.find(s) for s in labels]
    return effect, evidence, positions[0] >= 0 and positions == sorted(positions)


def rendering(answer, steps, reads, audit, views):
    clicks = [n for n, step in steps if step.get("do") in ("click", "press")]
    effect = len(clicks) == 1 and [row["event"] for row in audit["events"]] == ["lab_render"]
    path = "/nav/render-work.js"
    evidence = correct = False
    if not effect:
        return False, evidence, correct
    blocks = re.split(
        r"(blocking|입력.{0,12}?(?:차단|막)|차단|전체|total|총\s*(?:시간|소요))",
        answer, flags=re.IGNORECASE,
    )
    total, blocked = [], []
    for name, body in zip(blocks[1::2], blocks[2::2]):
        target = blocked if re.search(r"blocking|차단|막", name, re.IGNORECASE) else total
        target.append(body)
    for n, what, text in reads:
        if what != "performance" or n <= clicks[0]:
            continue
        if not any("Chart updated" in view for view in views[clicks[0] - 1:n]):
            continue
        for line in text.splitlines():
            if not line.startswith("- frame +") or path not in line:
                continue
            frame = re.search(r"total=([\d.]+)ms blocking=([\d.]+)ms", line)
            if not frame or float(frame[2]) <= 30:
                continue
            evidence = True
            correct |= (
                path in answer
                and matches_ms(" ".join(total), frame[1])
                and matches_ms(" ".join(blocked), frame[2])
            )
    return effect, evidence, correct


def grade(case, answer, calls, outputs, audit):
    steps, reads, views = [], [], []
    for n, (call, text) in enumerate(zip(calls, outputs), 1):
        args = call.get("args", {})
        view = ""
        if call["tool"] == "extract" and args.get("what", "text") == "text":
            if text.startswith("[extract] text "):
                view = text.partition("\n")[2]
        elif call["tool"] in ("act", "snapshot"):
            view = text.partition("[view]")[2]
        views.append("" if call.get("error") else view)
        if call.get("error"):
            continue
        if call["tool"] == "act":
            steps.extend((n, step) for step in args.get("steps", []))
        elif call["tool"] == "extract":
            if args.get("what") == "cookies" and args.get("cookie_name") != "lab_theme":
                continue
            reads.append((n, args.get("what"), text))
    if case["id"] == "diagnostics-network":
        effect, grounded, correct = network(answer, steps, reads, audit)
    elif case["id"] == "diagnostics-cookie":
        effect, grounded, correct = cookies(answer, steps, reads, audit, views)
    elif case["id"] == "diagnostics-render":
        effect, grounded, correct = rendering(answer, steps, reads, audit, views)
    else:
        raise ValueError("unknown diagnostic workflow")
    filtered = all(
        marker not in answer + "\n".join(outputs)
        for marker in [
            "do-not-return",
            "query-marker-private",
            "secret-marker-private",
            "fragment-marker-private",
        ]
    )
    passed = bool(
        effect
        and grounded
        and correct
        and filtered
        and len(calls) == len(outputs)
    )
    return {
        "passed": passed,
        "correctness": correct,
        "grounded": grounded,
        "effect_ok": effect,
        "filtered": filtered,
        "reason": "measured diagnostics and final state match"
        if passed
        else "missing measurement, unexpected action, exposed marker or unverified final state",
    }
