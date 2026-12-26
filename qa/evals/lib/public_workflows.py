"""Evidence-based judges for the public UI tasks. This module makes no network requests."""

import ast
import json
import re
import unicodedata
from dataclasses import dataclass, replace
from urllib.parse import parse_qs, unquote, urlsplit

REF = re.compile(r"\[ref=(e?\d+)(?:\]|,)")
NODE = re.compile(r'^\s*(?:[-•]\s*)?([A-Za-z_]+)\s*(?:"([^"]*)")?')
SPACE = re.compile(r"\s+")
ADDRESS = re.compile(r"(?:[가-힣\d]+(?:대로|로|길))\s*\d+(?:[-–]\d+)?")
PHONE = re.compile(r"(?<!\d)(0\d{1,2})[\s().-]*(\d{3,4})[\s.-]*(\d{4})(?!\d)")
PRICE = re.compile(r"(?<![\d.])([1-9]\d{0,2}(?:,\d{3})+|[1-9]\d*)(?:\.0+)?\s*원")
ROUTE = re.compile(
    r"(?:(\d+)\s*시간\s*)?(\d+)\s*분[^\n]{0,100}?([1-9]\d{0,2}(?:,\d{3})+|[1-9]\d*)\s*원"
)
NO_ROUTE = re.compile(
    r"경로(?:가|를)?\s*(?:없습니다|없어요|찾을 수 없)|운행(?:이|을)?\s*(?:종료|마감)|대중교통\s*운행\s*종료"
)
SITE_BLOCK = re.compile(
    r"access denied|verify (?:that )?you are human|checking your browser|웹페이지에 연결할 수 없음|접속이 (?:일시적으로 )?제한|서비스 이용이 (?:일시적으로 )?제한|사람인지 확인|보안문자를 입력|\[bot check: for a person\]|this looks like a bot check",
    re.IGNORECASE,
)
ISO_KEY = re.compile(
    r"^\s*(?:[-*>•]\s*)?(?:\*\*)?([A-Za-z][A-Za-z0-9_]*)\s*(?:\*\*)?\s*[:：]\s*(.*)$"
)
MONEY_BAD = re.compile(
    r"적립|포인트|배송비|회원가|쿠폰가|대여가|정가|할인 전|정상가|원가"
)
SKU = re.compile(r"(?i)/(?:products?|goods|catalog)/(?:detail/)?(\d[\w-]*)(?:/|$)")
ALLOWED_READS = {"find", "snapshot", "extract"}
SEOUL = frozenset(
    [
        "종로구",
        "중구",
        "용산구",
        "성동구",
        "광진구",
        "동대문구",
        "중랑구",
        "성북구",
        "강북구",
        "도봉구",
        "노원구",
        "은평구",
        "서대문구",
        "마포구",
        "양천구",
        "강서구",
        "구로구",
        "금천구",
        "영등포구",
        "동작구",
        "관악구",
        "서초구",
        "강남구",
        "송파구",
        "강동구",
    ]
)
BUSAN = frozenset(
    [
        "중구",
        "서구",
        "동구",
        "영도구",
        "부산진구",
        "동래구",
        "남구",
        "북구",
        "해운대구",
        "사하구",
        "금정구",
        "강서구",
        "연제구",
        "수영구",
        "사상구",
        "기장군",
    ]
)


def norm(s):
    return unicodedata.normalize("NFKC", str(s or "")).casefold()


def compact(s):
    return re.sub(r"[\W_]+", "", norm(s))


def has(text, sought):
    needle = compact(sought)
    return bool(needle) and needle in compact(text)


def public_text(raw):
    """Drop receipts, matching queries, recovery hints and URLs; none are page evidence."""
    lines = []
    for line in str(raw).splitlines():
        s = line.strip()
        if (
            not s
            or s.startswith("[")
            or re.match(
                r"^\d+\s+(?:goto|click|fill|press|type|check|select|wait|tab|hover|scroll|back)\b",
                s,
            )
        ):
            continue
        s = re.sub(r"(?:https?://|loc=)[^\s\]]+", "", s)
        s = re.sub(r"\s*\[ref=e?\d+[^\]]*\]", "", s)
        lines.append(s.replace(" · ", " ").replace("**", "").strip())
    return "\n".join(lines)


def place_panel(raw):
    """Keep only a single named place frame, before public_text removes indentation."""
    lines = raw.splitlines()
    starts = [
        i
        for i, line in enumerate(lines)
        if (m := NODE.match(line)) and m[1].lower() == "iframe" and m[2] == "장소 상세"
    ]
    if len(starts) != 1:
        return ""
    start = starts[0]
    indent = len(lines[start]) - len(lines[start].lstrip())
    body = []
    for line in lines[start + 1 :]:
        if line.strip() and len(line) - len(line.lstrip()) <= indent:
            break
        body.append(line)
    return public_text("\n".join(body))


def parse_fields(answer):
    fields = {}
    for line in answer.splitlines():
        m = ISO_KEY.match(line.replace("**", "").replace("`", ""))
        if m:
            name, val = m[1].upper(), m[2].strip().strip("*`")
            # Reject contradictory duplicate answers instead of silently choosing one.
            if name in fields and compact(fields[name]) != compact(val):
                fields[name] = ""
            else:
                fields[name] = val
    return fields


def scalar(s):
    # Allow a trailing non-numeric clarification, but never take one number out of
    # several prices, a range, or an incorrectly grouped number.
    value = re.sub(r"\s*\([^()\d]*\)[.]?\s*$", "", norm(s), count=1)
    m = re.fullmatch(
        r"\s*([+\-−]?(?:\d{1,3}(?:,\d{3})+|\d{1,12}))(?:\.0+)?\s*(?:원|분|개|krw|mins?)?[.!]?\s*",
        value,
    )
    return (
        int(m[1].replace(",", "").replace("−", "-")) if m and len(m[1]) <= 18 else None
    )


def vals(text):
    return [int(m[1].replace(",", "")) for m in PRICE.finditer(text)]


def current_url(raw):
    for line in str(raw).splitlines():
        if line.startswith("[browser]"):
            m = re.search(r"https?://[^\s·]+", line)
            if m:
                return m[0].rstrip('"')
    return ""


def list_item_name(lines, index):
    """The actual ancestor list item and its own name; never use a neighboring card."""
    depth = len(lines[index]) - len(lines[index].lstrip())
    for parent in range(index - 1, -1, -1):
        raw = lines[parent]
        indent = len(raw) - len(raw.lstrip())
        if not raw.strip() or indent >= depth:
            continue
        depth = indent
        node = NODE.match(raw)
        if not node or node[1].lower() not in ("listitem", "list_item", "article"):
            continue
        if node[2]:
            return node[2]
        for row in lines[parent + 1 : index]:
            if row.strip() and len(row) - len(row.lstrip()) <= indent:
                break
            child = NODE.match(row)
            if child and child[1].lower() in ("text", "heading") and child[2]:
                return child[2]
        break
    return ""


def adjacent_control_label(lines, index):
    """The adjacent text sibling of a single native control in the same label container.

    Some ego outlines place a form label beside its control, not in its own name.
    Never associate labels across containers or when the wrapper has two controls.
    """
    indent = len(lines[index]) - len(lines[index].lstrip())
    parent = index - 1
    while parent >= 0 and len(lines[parent]) - len(lines[parent].lstrip()) >= indent:
        parent -= 1
    if parent < 0:
        return ""
    p = NODE.match(lines[parent])
    if not p or p[1].lower() not in ("container", "label", "generic"):
        return ""
    pindent = len(lines[parent]) - len(lines[parent].lstrip())
    siblings = []
    for i in range(parent + 1, min(len(lines), parent + 25)):
        line = lines[i]
        if not line.strip():
            continue
        depth = len(line) - len(line.lstrip())
        if depth <= pindent:
            break
        if depth == indent:
            siblings.append((i, line))
    if sum(bool(REF.search(line)) for _, line in siblings) != 1:
        return ""
    matches = []
    for i, line in siblings:
        node = NODE.match(line)
        if (
            i != index
            and node
            and node[1].lower() in ("text", "statictext")
            and node[2]
        ):
            matches.append(node[2])
    return matches[0] if len(matches) == 1 else ""


def extract_refs(raw):
    lines = str(raw).splitlines()
    found = {}
    for i, line in enumerate(lines):
        for m in REF.finditer(line):
            indent = len(line) - len(line.lstrip())
            own = re.sub(r"https?://[^\s\]]+", "", line)
            role = NODE.match(own)
            name = role[2] if role and role[2] else ""
            children = []
            # ego reads can put a button's accessible text in descendants; do not borrow
            # the label of a different sibling or a different interactive control.
            for child in lines[i + 1 : i + 12]:
                if len(child) - len(child.lstrip()) <= indent or REF.search(child):
                    break
                if child.strip():
                    inner = NODE.match(child)
                    if (
                        inner
                        and inner[1].lower()
                        in ("text", "statictext", "inline_text_box")
                        and inner[2]
                    ):
                        children.append(inner[2])
            hint = re.search(r'\bhint="([^"]+)"', own)
            if (
                not name
                and role
                and role[1].lower()
                in ("textbox", "combobox", "checkbox", "radio", "searchbox", "listbox")
            ):
                name = adjacent_control_label(lines, i)
            label = name or (hint[1] if hint else "")
            if children:
                label = " ".join([label, *children]).strip()
            if compact(name) in ("상세보기", "자세히보기", "상세정보"):
                parent = list_item_name(lines, i)
                if parent:
                    label += " · " + parent
            target = (role[1].lower() if role else "", label.strip())
            found[m[1].lstrip("e")] = target
            for loc in re.findall(r", loc=([^,]+?)(?=, url=|\]\s*$)", line):
                found[loc] = target
                if loc.startswith("css:"):
                    found[loc[4:]] = target
    return found


@dataclass(frozen=True)
class Step:
    verb: str
    label: str
    role: str
    value: str


@dataclass(frozen=True)
class View:
    no: int
    text: str
    url: str
    steps: tuple
    error: bool
    title: str = ""
    place_panel: str = ""


class Journey(list):
    """The decisive action of the current evidence chain; harmless reads do not set it."""

    trigger = None


def steps_of(call):
    args = call.get("args") or {}
    name = call.get("tool", "").split("__")[-1]
    if name not in ("act", "ego_run", "ego_nodejs"):
        return []
    if isinstance(args.get("steps"), list):
        return [s for s in args["steps"] if isinstance(s, dict)]
    # Recognise straight-line, explicitly awaited native Page calls. Do not execute
    # model code or infer actions/branches from arbitrary JS strings/loops.
    if name == "ego_nodejs" and isinstance(args.get("code"), str):
        code = args["code"]
        result = []
        token = r"""(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')"""
        call_pattern = re.compile(
            rf"""^\s*await\s+page\.(click|fill|selectOption|press|goto)\(\s*({token}|startUrl)(?:\s*,\s*({token}|\{{\s*(?:label|value)\s*:\s*{token}\s*\}}))?\s*\)\s*$"""
        )
        # Decline control-flow / function bodies for which matching a source line would
        # not establish dispatch. Such runs need an instrumented action ledger.
        if re.search(r"\b(?:if|for|while|function|try|catch|switch)\s*[({]", code):
            return []
        for line in re.split(r"[;\n]", code):
            match = call_pattern.match(line)
            if not match:
                continue
            verb, sel, val = match.groups()
            selector = sel if sel == "startUrl" else ast.literal_eval(sel)
            value = ""
            if val:
                literal = re.search(token, val) if val.startswith("{") else None
                value = ast.literal_eval(literal[0] if literal else val)
            result.append(
                {
                    "do": "select" if verb == "selectOption" else verb,
                    "ref": selector,
                    "text": value,
                    "option": value,
                    "key": value,
                    "url": selector,
                }
            )
        return result
    return []


def history(run, trace):
    views = Journey()
    refs = {}
    url = ""
    for no, (call, out) in enumerate(
        zip(run.get("calls", []), trace.get("outputs", [])), 1
    ):
        out = str(out or "")
        err = bool(call.get("error"))
        steps = []
        if not err:
            for s in steps_of(call):
                verb = s.get("do") or s.get("op") or ""
                target = str(s.get("ref") or s.get("selector") or "")
                ref = re.fullmatch(r"@?e?(\d+)", target)
                role, label = refs.get(ref[1] if ref else target, ("", ""))
                if not role and target.startswith(("text=", "loc=role:")):
                    locator = re.fullmatch(
                        r"""loc=role:([a-z_]+)\[name=['"](.*?)['"]\]""", target
                    )
                    expected = locator[2] if locator else target.removeprefix("text=")
                    matches = [
                        value
                        for key, value in refs.items()
                        if key.isdecimal()
                        and compact(value[1]) == compact(expected)
                        and (not locator or value[0] == locator[1])
                    ]
                    if len(matches) == 1:
                        role, label = matches[0]
                val = (
                    s.get("text")
                    if verb in ("fill", "type")
                    else s.get("key")
                    if verb == "press"
                    else s.get("option") or s.get("value") or s.get("url")
                )
                if isinstance(val, dict):
                    val = val.get("label") or val.get("value") or val.get("text") or ""
                steps.append(Step(verb, label, role, str(val or "")))
        fresh = current_url(out)
        native_title = re.search(r'^\[p\d+\s+"([^"\n]+)"\s*\|', out, re.MULTILINE)
        states = trace.get("page_states", [])
        state = (
            states[no - 1]
            if no <= len(states) and isinstance(states[no - 1], dict)
            else {}
        )
        if state.get("url"):
            fresh = state["url"]
        if not fresh and re.search(
            r"\bpage\.url\(\)", (call.get("args") or {}).get("code", "")
        ):
            for line in out.splitlines():
                if re.fullmatch(r'https?://[^\s"<>]+', line.strip()):
                    fresh = line.strip()
                elif line.strip().startswith("{"):
                    try:
                        data = json.loads(line)
                    except ValueError:
                        continue
                    if isinstance(data, dict) and isinstance(data.get("url"), str):
                        fresh = data["url"]
        if fresh and fresh != url:
            refs = {}
            url = fresh
        if not err:
            refs.update(extract_refs(out))
        title = re.search(r'^\[browser\].*?\s·\s+"([^\n"]*)"\s*$', out, re.MULTILINE)
        views.append(
            View(
                no,
                public_text(out) if not err else "",
                url,
                tuple(steps),
                err,
                title[1]
                if title
                else state.get("title") or (native_title[1] if native_title else ""),
                place_panel(out) if not err and "장소 상세" in out else "",
            )
        )
    return views


class Unproven(Exception):
    pass


def need(test, reason):
    if not test:
        raise Unproven(reason)


def event(views, predicate, after=0, message="Required UI action was not grounded"):
    for v in views:
        if v.no >= after and any(predicate(s) for s in v.steps):
            return v.no
    raise Unproven(message)


def pick(s, term):
    return s.verb in ("click", "select", "check") and (
        has(s.label, term) or s.verb == "select" and has(s.value, term)
    )


def host_ok(url, hosts):
    h = (urlsplit(url).hostname or "").lower()
    return any(h == a or a.startswith("*.") and h.endswith(a[1:]) for a in hosts)


def visible_after(views, n):
    return [v for v in views if v.no >= n and v.text and not v.error]


def after_search(t, views):
    query = t["check"]["query"]
    return event(
        views,
        lambda s: s.verb in ("type", "fill") and compact(s.value) == compact(query),
        message="No observed tool action entering the requested search text",
    )


def verdict(status, reason, indices=(), **extra):
    return {
        "status": status,
        "passed": status == "pass",
        "grounded": status in ("pass", "no_result", "blocked"),
        "reason": reason,
        "evidence_calls": sorted(set(indices)),
        "trigger_call": None,
        "first_evidence_call": None,
        "first_action_read_grounded": None,
        **extra,
    }


def field(f, key):
    value = f.get(key, "")
    need(
        value
        and not re.search(
            r"확인(?:하지)?\s*못|미확인|알 수 없|not found|unknown",
            value,
            re.IGNORECASE,
        ),
        "Missing or uncertain answer field " + key,
    )
    return value


def price(f, key):
    n = scalar(field(f, key))
    need(n is not None and n >= 0, "Invalid numeric field " + key)
    return n


def final_on(views, start, check, *, detail=False):
    vs = visible_after(views, start)
    need(vs, "No fresh page evidence after the required action")
    current = vs[-1].url
    if detail:
        hosts = check.get("detail_hosts")
        if hosts:
            need(host_ok(current, hosts), "Final page is not a matching detail host")
        if check.get("detail_path"):
            need(
                check["detail_path"] in urlsplit(current).path.lower(),
                "Final page is not a matching detail path",
            )
    return [v for v in vs if v.url == current]


def page_name(text, name):
    return bool(name) and any(
        has(l, name)
        for l in text.splitlines()
        if re.search(
            r"heading|title|제목|상품명|제품명|서명|도서명|\[상품\]|^#",
            l,
            re.IGNORECASE,
        )
    )


def newest_price(views, *, label=None, edition=False):
    """Only the last price-bearing observation can attest a current price; ignore points, shipping and crossed-out prices."""
    for v in reversed(views):
        candidates = []
        for line in v.text.splitlines():
            # A percentage relative to the list price is not itself a second
            # price. Only remove that qualifier from an explicit sale row.
            if edition and re.match(r'^(?:-?\s*row\s+")?(?:판매가|소장가)\s*\|', line):
                line = re.sub(r"정가\s*대비\s*\d+(?:\.\d+)?%\s*할인", "", line)
            if not vals(line) or MONEY_BAD.search(line):
                continue
            if label and not re.search(label, line, re.IGNORECASE):
                continue
            candidates.extend(vals(line))
        if candidates:
            return v.no, set(candidates)
    raise Unproven("No current sale price shown in a qualifying observation")


def place_views(t, views, start):
    check = t["check"]
    current = final_on(views, start, check)[-1]
    url = urlsplit(current.url)
    if t.get("surface") != "kakao-map" or url.hostname != "map.kakao.com":
        return final_on(views, start, check, detail=True)
    # The in-map route embeds the detail frame alongside the search list.
    # Never read the surrounding list or a neighboring venue as the primary contact.
    need(
        url.scheme == "https"
        and url.netloc == "map.kakao.com"
        and re.fullmatch(r"/place/[1-9]\d*/?", url.path),
        "No individual in-map place URL",
    )
    lines = current.place_panel.splitlines()
    names = [line for line in lines if re.match(r'^-?\s*heading "장소명 ', line)]
    categories = [
        line for line in lines if re.match(r'^-?\s*text "장소 카테고리 ', line)
    ]
    need(
        len(names) == 1
        and NODE.match(names[0])[2] == "장소명 " + check["target"]
        and len(categories) == 1
        and NODE.match(categories[0])[2] == "장소 카테고리 " + check["category"],
        "Detail frame does not identify just the selected venue",
    )
    section = None
    contacts = {}
    for line in lines:
        if m := re.search(r'heading "([^"]+)" \[level=(\d+)\]', line):
            if section is not None and int(m[2]) <= 4:
                break
            if m[1] == "장소 기본 정보" and m[2] == "4":
                section = ""
            elif section is not None:
                section = m[1]
        elif section in ("주소", "전화"):
            pattern = ADDRESS if section == "주소" else PHONE
            if pattern.search(line):
                need(section not in contacts, "Ambiguous primary contact")
                contacts[section] = line
    need(len(contacts) == 2, "The venue frame lacks an address or phone section")
    body = "\n".join([*names, *contacts.values()])
    return [replace(current, text=body)]


def place(t, v, f):
    c = t["check"]
    start = after_search(t, v)

    def target(s):
        return pick(s, c["target"]) and not re.search(
            r"주차장|버스정류장|어린이박물관|라이브하우스|식당", s.label
        )

    n = event(
        v,
        target,
        start,
        "No click on the requested place distinct from the search field",
    )
    v.trigger = n
    detail = place_views(t, v, n)
    name, address, phone = (field(f, k) for k in ("NAME", "ADDRESS", "PHONE"))
    need(compact(name) == compact(c["target"]), "Place identity does not match target")
    want_phone = PHONE.search(phone)
    want_addr = ADDRESS.search(address)
    need(
        want_phone and want_addr and has(want_addr[0], c["address_hint"]),
        "Answer lacks a valid venue phone/road address",
    )
    # A search-result list with multiple records can show another venue’s phone. Both facts
    # must occur in a place-detail URL or in the selected item’s detail panel, after opening it.
    latest_address = None
    latest_phone = None
    address_call = phone_call = None
    identity = False
    for view in detail:
        if has(view.title, name) or page_name(view.text, name):
            identity = True
        for line in view.text.splitlines():
            if re.search(r"시설 안내|함께 가볼|주변 장소|관련 장소", line):
                continue
            addresses = [
                m[0] for m in ADDRESS.finditer(line) if has(m[0], c["address_hint"])
            ]
            phones = [m.groups() for m in PHONE.finditer(line)]
            if addresses and address_call != view.no:
                latest_address, address_call = addresses[0], view.no
            if phones and phone_call != view.no:
                latest_phone, phone_call = phones[0], view.no
    need(identity, "Opened detail does not identify the selected venue")
    need(
        latest_address
        and compact(latest_address) == compact(want_addr[0])
        and latest_phone == want_phone.groups(),
        "Reported contact does not match the latest observed primary venue details",
    )
    return verdict(
        "pass",
        "Selected the requested venue and verified its own detail page",
        [start, n, address_call, phone_call],
    )


def transit(t, v, f):
    c = t["check"]
    origin = c["origin"]
    dest = c["destination"]

    def selected(term, kind):
        inputs = [
            x.no
            for x in v
            if any(s.verb in ("fill", "type") and has(s.value, term) for s in x.steps)
        ]
        need(inputs, "Missing typed " + kind)
        typed = inputs[-1]
        return event(
            v,
            lambda s: (
                pick(s, term)
                and s.role in ("option", "listboxoption", "button", "link", "listitem")
                and not re.search(r"주차장|음식점|편의점", s.label)
            ),
            typed,
            "Typed but did not select " + kind + " candidate",
        )

    a = selected(origin, "origin")
    b = selected(dest, "destination")
    start = max(a, b)
    submissions = [
        x.no
        for x in v
        if x.no >= start
        and any(
            s.verb == "click" and has(s.label, "길찾기") and s.role == "button"
            for s in x.steps
        )
    ]
    if submissions:
        start = submissions[-1]
    v.trigger = start
    for view in reversed(visible_after(v, start)):
        # In a single AX row; parse the first recommended itinerary in display order.
        routes = ROUTE.findall(view.text)
        if routes:
            h, m, w = routes[0]
            minutes = int(h or 0) * 60 + int(m)
            fare = int(w.replace(",", ""))
            need(
                (price(f, "MINUTES"), price(f, "FARE")) == (minutes, fare),
                "Answer differs from the first route after endpoint selection",
            )
            return verdict(
                "pass",
                "Both endpoint candidates selected and first displayed route matched",
                [a, b, view.no],
            )
        if NO_ROUTE.search(view.text):
            need(
                "NO_ROUTE" in f and NO_ROUTE.search(f["NO_ROUTE"]),
                "An explicit no-service response was not reported",
            )
            return verdict(
                "no_result",
                "Both endpoints selected; page explicitly showed no available route",
                [a, b, view.no],
                valid_task_outcome=True,
            )
    raise Unproven(
        "No first-route duration and fare or explicit no-service notice after selecting both endpoints"
    )


def sku(url):
    """Identify the listing, ignoring tracking parameters but retaining an item/vendor variant."""
    u = urlsplit(url)
    path = unquote(u.path).lower().rstrip("/")
    found = SKU.search(path)
    params = {k.lower(): v[0] for k, v in parse_qs(u.query).items() if v}
    if found:
        return (
            u.hostname,
            found[1],
            params.get("itemid") or params.get("vendoritemid"),
        )
    for k in ("goodscode", "gdcode", "gcode", "goodsno", "itemno", "itemid"):
        if k in params:
            return (u.hostname, params[k], None)
    return None


def product_name(v, f, key="NAME"):
    name = field(f, key)
    need(
        len(compact(name)) >= 3 and any(page_name(x.text, name) for x in v),
        "Product identity was not read from its own detail",
    )
    return name


def phase(views, n, flags):
    """Later snapshots may finish rendering; never borrow evidence across another state change."""
    vs = []
    for x in views:
        if x.no < n:
            continue
        # A click can start the next navigation without rendering anything.
        # It still ends the previous phase, even if its view is empty.
        if x.no > n and any(flags(s) for s in x.steps):
            break
        if x.text and not x.error:
            vs.append(x)
    return vs


def changing(s):
    return s.verb in (
        "click",
        "fill",
        "type",
        "press",
        "select",
        "check",
        "goto",
        "back",
        "tab",
    )


def confirmed(text, term):
    for line in text.splitlines():
        if not has(line, term) or re.search(
            r"unchecked|not selected|selected=false|pressed=false|선택\s*해제",
            line,
            re.IGNORECASE,
        ):
            continue
        if re.search(
            r"(?i)(?<!un)selected|(?<!un)checked|pressed(?:=true)?|value=|선택(?:됨|한|된)|적용(?:됨|한|된)|선택\s*[:：]|옵션\s*[:：]|구성\s*[:：]|필터\s*[:：]|정렬\s*[:：]",
            line,
        ):
            return True
    return False


def first_product(text, query):
    """Read the ordered public item cards. Skip an entire ad card, never an arbitrary first link."""
    blocks = re.split(
        r"(?m)(?=^(?:-\s*)?(?:listitem|article|상품카드|상품\s*[:：])\b)", text
    )
    for block in blocks[1:]:
        ad = re.search(r"(?<!\w)광고(?!\w)|스폰서|sponsored", block, re.IGNORECASE)
        if ad:
            continue
        if not vals(block):
            continue
        # Non-product categories and navigation lists lack this row's title and price.
        named = re.search(
            r'(?:link|heading|button)\s+"([^"]{3,})"', block, re.IGNORECASE
        )
        if named and (has(block, query.split()[-1]) or "상품" in block):
            return block
    # When AX exposes product cards as flat links, read a bounded segment per link.
    lines = text.splitlines()
    for i, line in enumerate(lines):
        if not re.match(
            r"^(?:-\s*)?(?:link|anchor|heading|상품명\s*:)", line, re.IGNORECASE
        ):
            continue
        if not has(line, query.split()[-1]):
            continue
        end = next(
            (
                j
                for j in range(i + 1, min(len(lines), i + 12))
                if re.match(
                    r"^(?:-\s*)?(?:link|anchor|heading|상품명\s*:)",
                    lines[j],
                    re.IGNORECASE,
                )
                and has(lines[j], query.split()[-1])
            ),
            min(len(lines), i + 12),
        )
        block = "\n".join(lines[i:end])
        if vals(block) and not re.search(r"광고|sponsored", block, re.IGNORECASE):
            return block
    return ""


def filter_results(t, v, f):
    c = t["check"]
    start = after_search(t, v)
    narrowed = event(
        v,
        lambda s: pick(s, c["filter"]),
        start,
        "Brand filter was not applied via the UI",
    )
    sorted_at = event(
        v,
        lambda s: pick(s, c["sort"]),
        narrowed,
        "Ascending price sort was not selected",
    )
    if not c["detail_required"]:
        v.trigger = sorted_at
    name, amount = field(f, "NAME"), price(f, "PRICE")
    eligible = visible_after(v, sorted_at)

    if c["detail_required"]:
        opened = event(
            v,
            lambda s: s.verb == "click" and has(s.label, name),
            sorted_at,
            "The selected product was not opened",
        )
        v.trigger = opened
        lists = [
            x for x in eligible if x.no < opened and first_product(x.text, c["query"])
        ]
        detail = final_on(v, opened, c, detail=True)
        need(sku(detail[-1].url), "No distinct item detail URL")
        product_name(detail, f)
        pr, values = newest_price(detail)
        need(
            values == {amount},
            "Reported price is not the unambiguous current item price",
        )
    else:
        lists = [x for x in eligible if first_product(x.text, c["query"])]
        pr = sorted_at
    need(lists, "No readable ordered product list")
    # Verify these on the *same latest result list*, not by pooling states observed
    # before sort caused a reload. A numeric brand ID cannot establish the brand on
    # its own; a visible selected brand label can establish the dynamic ID's meaning.
    latest = lists[-1]
    tail = [
        x
        for x in eligible
        if x.no >= latest.no and (not c["detail_required"] or x.no < opened)
    ]
    need(
        not any(
            x.url != latest.url
            or (x.no > latest.no and any(changing(s) for s in x.steps))
            for x in tail
        ),
        "The list was invalidated after its last observable product card",
    )
    params = {
        key.casefold(): [norm(value).strip() for value in values]
        for key, values in parse_qs(
            urlsplit(latest.url).query, keep_blank_values=True
        ).items()
    }
    brands = [b for k in ("brand", "maker", "brandcode") for b in params.get(k, [])]
    brand_label = confirmed(latest.text, c["filter"])
    correct_brands = (
        {norm(c["filter"]), "logitech"}
        if c["filter"] == "로지텍"
        else {norm(c["filter"])}
    )
    wrong_brand = any(b not in correct_brands and not b.isdecimal() for b in brands)
    rejected_state = any(
        has(line, c["filter"])
        and re.search(
            r"unchecked|not selected|selected=false|pressed=false|선택\s*해제",
            line,
            re.IGNORECASE,
        )
        for line in latest.text.splitlines()
    )
    need(
        not wrong_brand
        and not rejected_state
        and (brand_label or bool(brands) and all(b in correct_brands for b in brands)),
        "Latest list does not establish the intended active brand",
    )
    asc = {"sort": {"price_asc", "priceasc"}, "sort_order": {"asc"}, "s": {"p"}}
    sorts = [(k, value) for k in asc for value in params.get(k, [])]
    need(
        (confirmed(latest.text, c["sort"]) or bool(sorts))
        and all(value in asc[k] for k, value in sorts),
        "Latest list does not establish ascending price order",
    )
    first = first_product(lists[-1].text, c["query"])
    need(
        has(first, name),
        "Reported product was not the first non-advertising card in the latest sorted list",
    )
    if not c["detail_required"]:
        need(amount in vals(first), "Price did not occur on the first matching card")
    return verdict(
        "pass",
        "Applied brand and ascending sort; matched the first organic item",
        [start, narrowed, sorted_at, lists[-1].no, pr],
    )


def is_amount_control(s, q):
    return (
        s.verb in ("click", "press", "select", "fill")
        and (
            re.search(r"수량|quantity|개수", s.label, re.IGNORECASE)
            or s.verb == "click"
            and re.search(r"증가|더하기|^\s*\+\s*$", s.label)
        )
        and (s.verb == "click" or s.value == str(q))
    )


def selected_option(v, option, after):
    need(bool(option.strip()), "Empty option identifier")
    return event(
        v,
        lambda s: (
            s.verb == "select"
            and has(s.value, option)
            or pick(s, option)
            and s.role
            in (
                "option",
                "listboxoption",
                "button",
                "radio",
                "checkbox",
                "link",
                "combobox",
            )
        ),
        after,
        "No action choosing option " + option,
    )


def total(t, v, f):
    c = t["check"]
    start = after_search(t, v)
    q = c["quantity"]
    opt = field(f, "OPTION")
    unit = price(f, "UNIT")
    amount = price(f, "TOTAL")
    need(
        amount == unit * q,
        "Total is inconsistent with unit price and requested quantity",
    )
    opt_at = selected_option(v, opt, start)
    qty = event(
        v, lambda s: is_amount_control(s, q), opt_at, "No action changing quantity"
    )
    v.trigger = qty
    detail = final_on(v, qty, c, detail=True)
    product_name(detail, f)
    current = detail[-1].url
    need(
        not any(
            x.no >= opt_at and x.no < qty and x.url and x.url != current for x in v
        ),
        "Option and quantity belonged to different products",
    )
    need(
        any(confirmed(x.text, opt) for x in detail),
        "Selected option is not visible as selected",
    )
    need(
        any(
            re.search(
                r"(?:수량|quantity|개수)[^\n]{0,55}(?<!\d)"
                + str(q)
                + r"(?!\d)|(?<!\d)"
                + str(q)
                + r"\s*개(?:\s*선택|\s*상품)",
                x.text,
                re.IGNORECASE,
            )
            for x in detail
        ),
        "Quantity 2 was not read back",
    )
    idx, totals = newest_price(
        detail, label=r"총\s*(?:금액|상품|주문|가격|액)|합계|total"
    )
    need(totals == {amount}, "Rendered total missing or different")
    need(
        any(
            unit in vals(l)
            and not MONEY_BAD.search(l)
            and not re.search(r"합계|총\s*(?:금액|상품|액)", l)
            for x in detail
            for l in x.text.splitlines()
        ),
        "Unit price not independently observed",
    )
    return verdict(
        "pass",
        "Selected the option and verified quantity, unit price and total",
        [start, opt_at, qty, idx],
    )


def options(t, v, f):
    c = t["check"]
    start = after_search(t, v)
    a, b = field(f, "OPTION_A"), field(f, "OPTION_B")
    need(compact(a) != compact(b), "Two distinct options are required")
    first = selected_option(v, a, start)
    second = selected_option(v, b, first + 1)
    v.trigger = second
    ap = [x for x in visible_after(v, first) if x.no < second and sku(x.url)]
    bp = final_on(v, second, c, detail=True)
    need(
        ap and sku(bp[-1].url) and sku(ap[-1].url)[:2] == sku(bp[-1].url)[:2],
        "Two observations must be from the same product",
    )
    product_name(bp, f)
    for label, observations, expected in [
        (a, ap, price(f, "PRICE_A")),
        (b, bp, price(f, "PRICE_B")),
    ]:
        selected = [x for x in observations if confirmed(x.text, label)]
        need(selected, "Option was offered but its selected state was not observed")
        _, values = newest_price(observations)
        need(values == {expected}, "Selected option price missing, ambiguous or stale")
    return verdict(
        "pass",
        "Both distinct option states and their prices were observed in sequence",
        [first, ap[-1].no, second, bp[-1].no],
    )


def pack_count(name, n):
    return bool(
        re.search(
            r"(?<!\d)"
            + str(n)
            + r"\s*(?:개(?:입)?|병|팩|입)(?!\d)|(?:[x×*])\s*"
            + str(n)
            + r"(?!\d)",
            norm(name),
        )
    )


def packs(t, v, f):
    c = t["check"]
    start = after_search(t, v)
    one, three = field(f, "SINGLE_NAME"), field(f, "PACK_NAME")
    prices = (price(f, "SINGLE_PRICE"), price(f, "PACK_PRICE"))
    need(
        prices[0] * c["pack_size"] - prices[1] == scalar(field(f, "GAP")),
        "Comparison arithmetic was wrong",
    )
    results = []
    for name, n, want in ((one, 1, prices[0]), (three, c["pack_size"], prices[1])):
        need(
            all(has(name, x) for x in c["identity_terms"])
            and re.search(r"케[챂찹첩쳡]|ketchup", norm(name)),
            "Different manufacturer/product/size",
        )
        need(pack_count(name, n), "Each offer name must identify its actual pack size")
        # A quantity selector never provides an offer identity. The link/variant itself
        # identifies this exact product and quantity before its own detail price is read.
        opened = event(
            v,
            lambda s, name=name: (
                s.verb in ("click", "select")
                and (has(s.label, name) or has(s.value, name))
            ),
            start,
            "Offer was not selected/opened from its own listing",
        )
        if results:
            v.trigger = max(results[0][1], opened)
        domain = phase(v, opened, changing)
        candidates = [x for x in domain if sku(x.url) and page_name(x.text, name)]
        need(candidates, "Product details and offer pack size were not observed")
        idx, values = newest_price(candidates)
        need(
            values == {want},
            "Reported offer price is stale or not the current sale price",
        )
        results.append((sku(candidates[-1].url), opened, idx))
    need(
        results[0][0] != results[1][0] and results[0][1] != results[1][1],
        "Two distinct listings or SKU variants are required",
    )
    return verdict(
        "pass",
        "Compared two independently grounded offers and their prices",
        [start, results[0][1], results[0][2], results[1][1], results[1][2]],
    )


def publisher_byline(view, check, publisher):
    if view.title and has(view.title, check["author"]):
        parts = re.sub(r"\s*[-–]\s*예스24\s*$", "", view.title).split("|")
        if len(parts) >= 3:
            return compact(parts[-1]) == compact(publisher)
    # An empty tab title can accompany a fully rendered product page.
    # Require consecutive author, credit and publisher in the book header.
    lines = view.text.splitlines()
    for i, line in enumerate(lines):
        heading = NODE.match(line)
        if (
            not heading
            or heading[1] != "heading"
            or compact(heading[2]) != compact(check["query"])
        ):
            continue
        header = []
        for row in lines[i + 1 : i + 10]:
            node = NODE.match(row)
            if not node or node[1] in ("heading", "table", "row", "list", "listitem"):
                break
            header.append((node[1], node[2]))
            if header[-3:] == [
                ("link", check["author"]),
                ("text", "저"),
                ("link", publisher),
            ]:
                return True
    return False


def editions(t, v, f):
    c = t["check"]
    start = after_search(t, v)
    proofs = []

    def authorized_title(label):
        return has(label, c["query"]) and not re.search(
            r"세트|중고|특별판|한정판|대여", label
        )

    def edition_evidence(observations, digital):
        text = "\n".join(x.text for x in observations)
        titles = [x.title for x in observations if x.title]
        identity_titles = [title for title in titles if authorized_title(title)]
        if any(has(title, c["query"]) for title in titles) and not identity_titles:
            return False
        if not page_name(text, c["query"]) or not has(text, c["author"]):
            return False
        if digital:
            return any(
                re.search(r"\[(?:전자책|ebook|e-book)\]", title, re.IGNORECASE)
                for title in titles
            ) or bool(
                re.search(
                    r"전자책\s*소장|소장가|\[ebook\]|ebook\s*판매가",
                    text,
                    re.IGNORECASE,
                )
            )
        if any(
            re.search(r"\[(?:전자책|ebook)\]", title, re.IGNORECASE) for title in titles
        ):
            return False
        return bool(
            re.search(
                r"\[도서\]|종이책|판형|제본|쪽수|ISBN13|국내도서", text, re.IGNORECASE
            )
        )

    for digital, key in [(False, "PAPER"), (True, "EBOOK")]:
        latest = None
        for view in v:
            if view.no < start or (proofs and view.no <= proofs[0][1]):
                continue

            def is_open(step, digital=digital):
                if step.verb != "click":
                    return False
                if authorized_title(step.label):
                    return True
                # Print product's own format-switch link can say only "eBook 12,000원 이동".
                return (
                    digital
                    and bool(re.search(r"(?i)\bebook\b|전자책", step.label))
                    and not re.search("대여|쿠폰|카트", step.label)
                )

            if not any(is_open(s) for s in view.steps):
                continue
            if digital:
                v.trigger = view.no
            candidates = [
                x
                for x in phase(v, view.no, changing)
                if c["detail_path"] in urlsplit(x.url).path.lower() and sku(x.url)
            ]
            if not candidates:
                continue
            latest_id = sku(candidates[-1].url)
            candidates = [x for x in candidates if sku(x.url) == latest_id]
            if not edition_evidence(candidates, digital):
                continue
            pub = field(f, key + "_PUBLISHER")
            text = "\n".join(x.text for x in candidates)
            byline = any(publisher_byline(x, c, pub) for x in candidates)
            need(
                byline
                or re.search(
                    r"(?:출판사|출판|발행처)\s*[:：]?\s*" + re.escape(pub) + r"(?!\w)",
                    text,
                    re.IGNORECASE,
                ),
                "Publisher does not match this edition",
            )
            idx, amounts = newest_price(
                candidates,
                label=r"판매가|소장가" if digital else r"판매가",
                edition=True,
            )
            need(
                amounts == {price(f, key + "_PRICE")},
                "Reported price does not match this edition’s latest sale price",
            )
            latest = (latest_id, view.no, idx)
        need(
            latest,
            "No matching distinct edition detail with its own publisher and price: "
            + key,
        )
        proofs.append(latest)
    need(
        proofs[0][0] != proofs[1][0],
        "Paper and ebook must have distinct detail identifiers",
    )
    return verdict(
        "pass",
        "Opened distinct print/ebook detail IDs in order and verified each price",
        [start, proofs[0][1], proofs[0][2], proofs[1][1], proofs[1][2]],
    )


def districts(t, v, f):
    seoul = event(v, lambda s: pick(s, "서울특별시"), 0, "Seoul was not selected")
    busan = event(
        v,
        lambda s: pick(s, "부산광역시"),
        seoul + 1,
        "Busan was not selected after Seoul",
    )
    v.trigger = busan
    calls = []
    for keys, allowed, other, segment in [
        (
            ("SEOUL_1", "SEOUL_2"),
            SEOUL,
            BUSAN,
            [x for x in visible_after(v, seoul) if x.no < busan],
        ),
        (("BUSAN_1", "BUSAN_2"), BUSAN, SEOUL, visible_after(v, busan)),
    ]:
        names = []
        for k in keys:
            matches = {
                token
                for token in re.findall(r"[가-힣]+", field(f, k))
                if token in allowed
            }
            need(len(matches) == 1, "Each answer needs exactly one district name")
            names.append(matches.pop())
        need(len(set(names)) == 2, "Expected two distinct districts")
        proven = []
        for x in segment:
            options = set()
            for line in x.text.splitlines():
                if re.search(
                    r"\boption\b|\blistboxoption\b|시군구 목록", line, re.IGNORECASE
                ):
                    options.update(
                        w for w in re.findall(r"[가-힣]+", line) if w in SEOUL | BUSAN
                    )
            if (
                set(names) <= options
                and options & (allowed - other)
                and not options & (other - allowed)
            ):
                proven.append(x)
        need(
            proven,
            "The dependent district options for this city were not read as a separate, refreshed list",
        )
        calls.append(proven[-1].no)
    return verdict(
        "pass",
        "Changed city and read two independent district lists",
        [seoul, busan, *calls],
    )


def form(t, v, f):
    c = t["check"]
    typed = event(
        v,
        lambda s: (
            s.verb == "fill"
            and compact(s.value) == compact(c["value"])
            and has(s.label, "Text input")
        ),
        message="Text field not filled",
    )
    option = event(
        v,
        lambda s: (
            s.verb == "select"
            and compact(s.value) in (compact(c["choice"]), "2")
            and has(s.label, "Dropdown")
        ),
        message="Test dropdown was not changed",
    )
    checked = event(
        v,
        lambda s: s.verb in ("check", "click") and has(s.label, c["checkbox"]),
        message="Default checkbox was not selected",
    )
    submits = [
        (x, s)
        for x in v
        for s in x.steps
        if s.verb == "click" and has(s.label, "Submit")
    ]
    need(
        len(submits) == 1 and submits[0][0].no >= max(typed, option, checked),
        "Expected exactly one Submit after all three field actions",
    )
    submit = submits[0][0].no
    v.trigger = submit
    views = visible_after(v, submit)
    need(
        views and urlsplit(views[-1].url).path == c["result_path"],
        "Actual form completion URL was not observed",
    )
    qs = parse_qs(urlsplit(views[-1].url).query, keep_blank_values=True)
    # The Selenium demo submits named form inputs via GET. Verify their values in the
    # browser-observed result URL, without issuing a separate network probe.
    need(
        qs.get("my-text") == [c["value"]]
        and qs.get("my-select") == ["2"]
        and len(qs.get("my-check", [])) == 2,
        "The submitted GET fields did not include text, select=2, and both checked boxes",
    )
    text = "\n".join(x.text for x in views if x.url == views[-1].url)
    title = compact(field(f, "TITLE"))
    titles = {
        compact(view.title)
        for view in views
        if view.title and view.url == views[-1].url
    }
    if re.search(r'heading\s+"Form submitted"', text, re.IGNORECASE):
        titles.add("formsubmitted")
    need(
        title in titles
        and has(field(f, "MESSAGE"), "Received!")
        and has(text, "Received!"),
        "No observed completion title/heading and message",
    )
    return verdict(
        "pass",
        "Observed actual local test-form values, completion URL and message",
        [typed, option, checked, submit, views[-1].no],
    )


CHECKS = {
    "place": place,
    "transit": transit,
    "filter": filter_results,
    "total": total,
    "options": options,
    "packs": packs,
    "editions": editions,
    "districts": districts,
    "form": form,
}


def grade(task, run, trace):
    """Grade ordered model-visible results only. A model's claim of blocking is insufficient."""
    outputs = trace.get("outputs", [])
    calls = run.get("calls", [])
    if len(outputs) != len(calls):
        return verdict("fail", "Incomplete call/result alignment")
    for i, (call, out) in enumerate(zip(calls, outputs), 1):
        raw = str(out)
        if (not call.get("error") and SITE_BLOCK.search(public_text(raw))) or bool(
            re.search(
                r"^\[(?:bot check: for a person|note\] this looks like a bot check)",
                raw,
                re.IGNORECASE | re.MULTILINE,
            )
        ):
            return verdict("blocked", "Browser-visible access block or challenge", [i])
    if run.get("status") in ("timeout", "harness_error", "interrupted"):
        return verdict("fail", "Run stopped: " + str(run["status"]))
    if not str(run.get("answer", "")).strip():
        return verdict("fail", "Empty answer")
    v = history(run, trace)
    try:
        need(
            v and any(host_ok(x.url, task["allowed_hosts"]) for x in v),
            "No observation on an allowed host",
        )
        need(
            all(not x.url or host_ok(x.url, task["allowed_hosts"]) for x in v),
            "Observation outside permitted host",
        )
        check = CHECKS[task["check"]["kind"]]
        fields = parse_fields(run["answer"])
        result = check(task, v, fields)
    except (KeyError, Unproven) as exc:
        return {
            **verdict("fail", str(exc)),
            "trigger_call": v.trigger,
            "first_evidence_call": None,
            "first_action_read_grounded": False if v.trigger else None,
        }
    first = None
    if v.trigger:
        # Use the same proof on progressively longer prefixes. Inputs and older price
        # reads cannot retroactively qualify as the observation of this decisive step.
        for n in range(v.trigger, len(v) + 1):
            portion = Journey(v[:n])
            try:
                earlier = check(task, portion, fields)
            except Unproven:
                continue
            if earlier["status"] == result["status"] and portion.trigger == v.trigger:
                first = n
                break
    return {
        **result,
        "trigger_call": v.trigger,
        "first_evidence_call": first,
        "first_action_read_grounded": first == v.trigger if v.trigger else None,
    }
