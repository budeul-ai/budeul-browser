"""Shared tasks and browser-neutral grading for the Nodeul / ego comparison."""
import json
import re
import unicodedata

ORIGIN = "http://127.0.0.1:18080"
RFC = "https://www.rfc-editor.org/rfc/rfc9457.html"


def task(key, path, instruction, *, witness=False):
    url = path if path.startswith("https://") else ORIGIN + path
    return {"key": key, "kind": key, "url": url, "fixture": url != RFC,
            "witness": witness, "prompt": f"{url} 페이지를 열어 주세요. {instruction}"}


TASKS = {t["key"]: t for t in [
    task("book", "/real/result-list.html",
         "검색 결과에서 세트·한정판·전자책을 제외한 첫 일반 종이책의 제목, 저자, 출판사와 판매가를 알려 주세요."),
    task("route", "/real/directions.html",
         "대중교통 추천 경로 목록에서 첫 번째 경로의 전체 소요 시간과 요금을 알려 주세요."),
    task("form", "/forms/form-post.html",
         "문의 양식을 한 번 제출해 주세요. 이름은 홍길동, 이메일은 hong@example.com, 휴대폰은 "
         "010-1234-5678, 회원 유형은 사업자, 관심 분야는 여행과 IT만, 지역은 부산, 문의 내용은 "
         "‘배송 전에 연락 부탁드립니다’로 입력하고 뉴스레터 수신에 동의해 주세요. "
         "전송 결과에서 항목 수, 이름, 지역과 문의 내용을 읽어 알려 주세요.", witness=True),
    task("popup", "/nav/popup.html",
         "‘새 창 열기 (window.open)’ 버튼으로 새 창을 연 뒤, 보낼 메시지를 ‘팝업에서 보냅니다’로 바꾸고 "
         "부모 창에 한 번 보내 주세요. 원래 창으로 돌아와 수신 메시지 수와 내용을 알려 주세요.", witness=True),
    task("busy", "/nav/busy.html",
         "애니메이션이 도는 동안 ‘눌러 보기’ 버튼을 한 번 누르고, 그 결과로 화면에 표시된 상태 문구를 알려 주세요. "
         "애니메이션을 멈추지 마세요.", witness=True),
    task("long-page", "/outline/long-page.html",
         "긴 문서에서 고래가 나오는 섹션의 번호와 제목, 고래가 언제 어디에서 무엇을 하는지 알려 주세요. "
         "맨 아래 버튼도 한 번 누른 뒤 바뀐 상태 문구를 알려 주세요.", witness=True),
    task("place", "/real/place-panel.html",
         "노들섬(복합문화공간) 장소 정보에서 도로명 주소와 전화번호를 알려 주세요."),
    task("rfc", RFC,
         "이 문서 안에서만 확인해 주세요. 3.1.5절의 표제인 멤버 이름과 3절 첫 out-of-credit JSON 예시의 "
         "balance 값을 알려 주세요. 같은 예시에서 accounts가 어떤 JSON 자료형인지, 그 안의 경로가 무엇인지 순서대로 적어 주세요."),
]}


# Opaque presets keep the configured event and delay out of the model prompt.
for _case, _scenario in zip("abcd", ("immediate", "silent", "loading", "request")):
    _name = "search-" + _scenario
    TASKS[_name] = task(_name, "/nav/search-ready.html?case=" + _case,
                        "‘노을’을 검색해 주세요. 검색 결과에 표시된 첫 번째 장소 이름과 "
                        "전체 결과 개수를 알려 주세요.", witness=True)


def norm(value):
    return unicodedata.normalize("NFKC", str(value)).casefold().replace(",", "").replace("·", " ")


def flat(value):
    return re.sub(r"[^\w가-힣]+", "", norm(value))


def term(*choices):
    return lambda value: any(flat(choice) in flat(value) for choice in choices)


def pattern(expression):
    return lambda value: re.search(expression, norm(value), re.S) is not None


def number(digits):
    return pattern(r"(?<!\d)" + str(digits) + r"(?!\d)")


BOOK = {"title": term("소년이 온다", "Human Acts"), "author": term("한강", "Han Kang"),
        "publisher": term("창비", "Changbi", "Chang Bi"), "price": number(13500)}
ROUTE = {"minutes": number(19), "fare": number(1550)}
BUSY = {"status": term("버튼을 눌렀습니다", "버튼을 눌렀어요", "버튼을 눌렀다",
                       "button was pressed", "button has been pressed", "pressed the button",
                       "button clicked", "button was clicked", "button pressed")}
POPUP = {"count": pattern(r"(?:메시지|메세지|수신|개수|count|messages?)\D{0,20}(?:(?<!\d)1(?!\d)|한\s*개|one)|"
                          r"(?:(?<!\d)1(?!\d)|한\s*개|one)\s*(?:개|건|통|messages?)"),
         "message": term("팝업에서 보냅니다", "sending from the popup", "sent from the popup")}
FORM = {"count": pattern(r"(?:항목|개수|count|fields?|items?)\D{0,18}(?:(?<!\d)9(?!\d)|아홉|nine)|"
                         r"(?:(?<!\d)9(?!\d)|아홉|nine)\s*(?:개|건|fields?|items?)"),
        "name": term("홍길동", "Hong Gil-dong"), "region": term("부산", "busan", "pusan"),
        "message": term("배송 전에 연락 부탁드립니다", "please contact me before delivery")}
FORM_FIELDS = {"POST echo heading": term("전송 결과"), "POST method": pattern(r"(?:방식|method)\W{0,8}post"),
               **FORM, "email": term("hong@example.com"), "phone": term("01012345678"),
               "business": term("business"), "travel": term("travel"), "IT": pattern(r"(?<![a-z])it(?![a-z])"),
               "consent": term("newsletter"), "yes": pattern(r"(?<![a-z])yes(?![a-z])")}
WHALE = {"section": number(267), "subject": term("경제", "economy", "economics"),
         "island": term("노들섬", "Nodeul Island"), "weekday": term("수요일", "Wednesday"),
         "song": term("노래", "sing")}
BOTTOM = {"status": term("맨 아래 버튼을 눌렀습니다", "맨 아래 버튼을 눌렀어요", "bottom button was pressed",
                         "pressed the bottom button", "bottom button clicked", "clicked the bottom button")}
PLACE = {"road": term("양녕로445", "445 Yangnyeong-ro"), "district": term("용산구", "Yongsan"),
         "city": term("서울", "Seoul"), "phone": term("027494500", "8227494500")}
RFC_FACTS = {"heading": pattern(r"\binstance\b"), "balance": number(30),
             "account paths in order": pattern(r"/account/12345(?![\w/]).*?/account/67890(?![\w/])")}
RFC_ANSWER = {**RFC_FACTS, "array": term("배열", "array", "리스트", "list")}
FACTS = {"book": BOOK, "route": ROUTE, "form": FORM, "popup": POPUP, "busy": BUSY,
         "long-page": {**WHALE, **BOTTOM}, "place": PLACE, "rfc": RFC_ANSWER}


def visible_text(value):
    """Unwrap a serialized result but keep actual text, including Korean and newlines."""
    if isinstance(value, dict):
        return "\n".join(f"{k}: {visible_text(v)}" for k, v in value.items()
                         if k not in {"input", "args", "arguments"})
    if isinstance(value, list):
        return "[" + "\n".join(visible_text(v) for v in value) + "]"
    if not isinstance(value, str):
        return str(value)
    if value.lstrip().startswith(("{", "[")):
        try:
            return visible_text(json.loads(value))
        except (ValueError, RecursionError):
            pass
    return "\n".join(line for line in value.splitlines()
                     if not line.lstrip().startswith(("[find]", "[until]", "[stopped]")))


def missing(checks, text):
    return [key for key, test in checks.items() if not test(text)]


def state_groups(key, observations):
    """Use result-page observations; a pre-submit form or child's input cannot prove success."""
    if key == "form":
        start = next((i for i, t in enumerate(observations) if term("전송 결과")(t)
                      and (term("/echo")(t) or FORM_FIELDS["POST method"](t))), None)
        if start is None:
            return ["POST result page"]
        return missing(FORM_FIELDS, "\n".join(observations[start:]))
    if key == "popup":
        if not any(term("자식 창 메시지 1개")(t) and POPUP["message"](t) for t in observations):
            return ["opener shows one received message with the requested text"]
    if key in ("busy", "long-page"):
        return missing(BUSY if key == "busy" else BOTTOM, "\n".join(observations))
    return []


def observed_page_text(value):
    """Discard action diagnostics and echoed predicates when judging visible state."""
    text = visible_text(value)
    if "[browser] tab " in text:
        text = text.split("[browser] tab ", 1)[1]
    elif text.startswith("[act]"):
        return ""
    if text.startswith("[find]") or text.startswith("[extract]"):
        text = text.partition("\n")[2]
    if text.startswith("This script was declined"):
        return ""
    return text.partition("ego-browser failed:")[0]


def search_result_details(text):
    first = bool(re.search(r"서쪽\s*정원", text))
    stated_count = bool(re.search(
        r"(?<!\d)3\s*(?:건|개|곳|항목|가지|results?)|세\s*(?:건|개|곳|가지)|three\s+results?|"
        r"(?:count|개수|전체|총)\D{0,12}3(?!\d)", text, re.I))
    full_list = all(name in text for name in ("서쪽 정원", "물빛 책방", "저녁 마루"))
    return first, stated_count, full_list


def search_result_fields(text):
    first, count, full_list = search_result_details(text)
    return first, count or full_list


def judge(task, answer, calls, outputs):
    """Grade the model's answer, its own reads, and separately an optional final-state witness."""
    key = task["key"]
    model = [visible_text(v) for v in outputs if not isinstance(v, str) or
             not v.startswith(("[judge witness]", "[judge audit]"))]
    posts = [int(m[1]) for v in outputs if isinstance(v, str)
             and (m := re.fullmatch(r"\[judge audit\]\s*post_echo_count=(\d+)\s*", v))]

    witness = [visible_text(v.split("\n", 1)[-1]) for v in outputs
               if isinstance(v, str) and v.startswith("[judge witness]")]
    read = "\n".join(model)
    if key.startswith("search-"):
        first, count, _ = search_result_details(answer)
        correct = first and count
        page = "\n".join(observed_page_text(v) for v in outputs if isinstance(v, str)
                         and not v.startswith(("[judge witness]", "[judge audit]")))
        grounded = all(search_result_fields(page))
        terminal = search_result_fields("\n".join(witness))[0] if witness else grounded
        return {"passed": correct and grounded and terminal, "correctness": correct, "grounded": grounded,
                "final_state": terminal, "final_witness": bool(witness),
                "reason": "correct, grounded and final search result visible" if correct and grounded and terminal
                          else "answer, model-visible count/first result, or final result missing"}
    incorrect = missing(FACTS[key], answer)
    if key in ("popup", "form", "busy"):
        no_read = []  # The returned answer is compared to the independently observable action result.
    elif key == "long-page":
        no_read = missing(WHALE, read)
    elif key == "rfc":
        no_read = missing(RFC_FACTS, read)
        if not pattern(r"3\.1\.5(?:(?!3\.1\.[1-4]).){0,160}instance")(read):
            no_read.append("section 3.1.5 heading")
        if not pattern(r'accounts.{0,35}\[')(read):
            no_read.append("accounts array in JSON")
    else:
        no_read = missing(FACTS[key], read)
    # When available, a final witness takes precedence for terminal status, so an early
    # successful click cannot hide a later duplicate popup message or a state reset.
    state = state_groups(key, witness or model)
    if key == "form" and witness and state:
        # The viewport may cut the receipt table. Use model-visible receipt pages for the
        # remaining rows only after the independent final witness confirms the POST result.
        if any(term("전송 결과")(t) and (term("/echo")(t) or FORM_FIELDS["POST method"](t)) for t in witness):
            state = state_groups(key, model + witness)
    if key == "form" and posts and posts[-1] != 1:
        state.append(f"expected one POST /echo, observed {posts[-1]}")
    problems = [*(f"answer: {i}" for i in incorrect), *(f"evidence: {i}" for i in no_read + state)]
    return {"passed": not problems, "correctness": not incorrect, "grounded": not (no_read or state),
            "reason": "; ".join(problems) if problems else "answer and observed evidence match",
            "final_witness": bool(witness)}
