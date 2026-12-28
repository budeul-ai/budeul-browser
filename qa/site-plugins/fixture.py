"""Local, non-transactional site surfaces and an ephemeral signed test mirror."""

import base64
import hashlib
import json
import os
import time
from html import escape
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from typing import ClassVar
from urllib.parse import parse_qs, quote, unquote, urlsplit


class Fixture(BaseHTTPRequestHandler):
    requests: ClassVar[list[str]] = []
    visits: ClassVar[list[str]] = []
    delay_map_field = False
    origin_delay = 0.24

    def log_message(self, *args):
        pass

    def do_GET(self):
        u = urlsplit(self.path)
        self.requests.append(u.path)
        # In a hidden Mac window a 420 ms page timer can fire more than a
        # second late. Schedule this response on the fixture server so the
        # simulated field arrives within the documented one-second wait.
        # The origin audit is fire-and-forget. Return no body so an unread
        # response cannot keep the network wait alive in the focus tests.
        delays = {
            "/audit/start": 0,
            "/qa-field-ready": 0.420,
            "/qa-rows-ready": 0.420,
            "/qa-slot-ready": 0.045,
            "/qa-panel-move": 0.75,
            "/qa-origin-ready": self.origin_delay,
        }
        if u.path in delays:
            if delays[u.path]:
                time.sleep(delays[u.path])
            self.send_response(204)
            self.end_headers()
            return
        if u.path == "/map":
            self.visits.append(self.headers.get("Cookie", ""))
        html = self.content(u)
        if u.path in ("/map", "/shop") and "owner=fixture" in self.headers.get("Cookie", ""):
            html += "<button>로그아웃</button>"
        self.send_response(200)
        self.send_header("Content-Type", "text/html;charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        if u.path == "/owner":
            self.send_header("Set-Cookie", "owner=fixture; Path=/; HttpOnly")
        if u.path == "/map":
            self.send_header("Set-Cookie", "visitor=qa; Path=/; HttpOnly")
        self.end_headers()
        self.wfile.write(("<!doctype html><meta charset=utf-8><title>Fixture</title>" + html).encode())

    @staticmethod
    def content(u):
        query = parse_qs(u.query).get("query", [""])[0]
        if u.path == "/p/search/expanded":
            return """<iframe title="Naver Place Search" width=440 height=410 src="/place/list?query=expanded"></iframe>
            <script>onmessage=e=>{
              if(e.origin!==location.origin || !/^73[123]$/.test(e.data))return;
              history.replaceState(null,'','/p/search/expanded/place/'+e.data);
              const frame=document.getElementById('panel') || document.createElement('iframe');
              frame.title='Naver Place Entry';frame.id='panel';frame.width=480;frame.height=410;
              frame.src='/place/'+e.data+'/home';document.body.append(frame);
            }</script>"""
        if u.path == "/place/list" and query == "expanded":
            return """<div style="height:145px;overflow-y:auto" id="results">
              <ul id="rows">
                <li><button>광고</button><button>광고 식당 · 한식</button></li>
                <li style="height:240px"><button>다른 업종 · 식품</button></li>
              </ul></div>
              <script>results.onscroll=()=>{
                if(!results.scrollTop)return;
                results.onscroll=null;
                for (const id of [731,732,733]) {
                  const li=document.createElement('li'),b=document.createElement('button');
                  b.textContent='샘플 '+id+' · 한식';b.onclick=()=>parent.postMessage(String(id),location.origin);
                  li.append(b);rows.append(li);
                }
              }</script>"""
        if u.path in ("/place/731/home", "/place/732/home", "/place/733/home"):
            number = u.path.split("/")[2]
            target = f"/order/bizes/847/items/{number}?theme=place"
            return f"""<h1>샘플 {number}</h1><p>샘플 {number} · 한식</p>
               <div role="tablist"><a role="tab" href="{target}">메뉴</a></div>
               <p>주소</p><button>가람길 {number}</button><p>영업시간</p><button>영업 종료</button>"""
        if u.path.startswith("/order/bizes/847/items/"):
            number = u.path.split("/")[-1]
            title = "다른 지점" if number == "733" else f"샘플 {number}"
            selected = "true" if number == "731" else "false"
            return f"""<header><h1>{title}</h1><div role="tablist"><span role="tab">메뉴</span></div></header>
              <div role="tablist" aria-label="주문 유형 선택">
                <span role=tab aria-selected="{selected}">포장</span><span role=tab aria-selected="false">매장</span>
              </div>
              <p>혜택 15,000원 이상 1,500원 할인</p>
              <ul onclick="fetch('/audit/product')">
                <li><a href="/order/bizes/999/items/{number}">다른 매장 · 500원</a></li>
                <li><a href="#a">대표 · 들깨죽 · 6,500원 · 주문 9 섬네일</a></li>
                <li><a href="#b">호박죽 · 7,000원 섬네일</a></li>
              </ul>"""
        if u.path.startswith(("/p/directions/", "/p/search/visits", "/place/52")) or query == "visits":
            from visit_pages import content

            rendered = content(u)
            if rendered is not None:
                return rendered
        if u.path == "/owner":
            return "<h1>시험 계정</h1>"
        if u.path == "/draft":
            return '<input aria-label="메모">'
        if u.path == "/bulletin":
            return """<table aria-label="Public notices">
            <tr><th>Title</th><th>Number</th></tr><tr><td>New opening</td><td>3</td></tr></table>"""
        if u.path == "/map":
            form = """<form onsubmit="event.preventDefault(); location.href='/p/search/'+encodeURIComponent(this.q.value)">
            <input name=q role=combobox aria-label="네이버지도 검색"
              oninput="if(this.value==='visits'){
                         history.replaceState(null,'','/map?c=centred');
                         this.removeAttribute('aria-label');
                       }
                       if(this.value==='field-renamed')this.setAttribute('aria-label','다른 작업');
                       if(this.value==='second-field'){
                         this.after(this.cloneNode(false));
                         this.removeAttribute('aria-label');
                       }
                       if(this.value==='focus-moved')this.nextElementSibling.focus()">
            <button type=submit>검색</button></form>
            <nav><button onclick="location.href='/p/directions/-/-/-/transit'">길찾기</button></nav>"""
            if Fixture.delay_map_field:
                # The document is loaded before the control is present.
                return f"""<template id="entry">{form}</template><script>
                setTimeout(()=>document.body.append(document.getElementById('entry').content), 600)
                </script>"""
            return form
        if u.path.startswith("/p/search/"):
            text = unquote(u.path.split("/")[3])
            q = quote(text, safe="")
            args = "query=" + q
            if text == "nearby":
                # A single search and a persistent listing. The previous detail
                # remains visible briefly while the next place is selected.
                return f"""<iframe width=570 height=430 title="Naver Place Search" src="/place/list?{args}"></iframe>
                <script>onmessage=e=>{{
                  if(e.origin!==location.origin || !/^41[0-6]$/.test(e.data))return;
                  const id=e.data==='416'?'999':e.data;
                  history.replaceState(null,'','/p/search/nearby/place/'+id);
                  setTimeout(()=>{{
                    let f=document.getElementById('entry') || document.createElement('iframe');
                    f.id='entry'; f.width=480; f.height=420; f.title='Naver Place Entry';
                    f.src='/place/'+e.data+'/home';
                    if(!f.isConnected)document.body.append(f);
                  }},400);
                }}</script>"""
            if text == "stale":
                args = "query=old"
            if text == "duplicate":
                args += "&query=" + q
            return f"""<iframe width=570 height=430 title="Naver Place Search" src="/place/list?{args}"></iframe>
            <script>onmessage=e=>{{
              if(e.origin!==location.origin || e.data!=='open')return;
              history.pushState(null,'',location.pathname+'/place/334');
              let frame=document.createElement('iframe');
              frame.width=480;frame.height=420;frame.title='Naver Place Entry';frame.src='/place/334/home';document.body.append(frame);
            }}</script>"""
        if u.path == "/place/list":
            if query == "categories":
                return """<ul id="rows">
                <li><button>광고</button><button>광고 식당 · 일식</button></li>
                </ul><template id="organic">
                <li><button>라멘 주점 · 이자카야</button></li>
                <li id="slot"><button>사라질 매장 · 한식</button></li>
                <li><button>가 식당 · 일식</button></li>
                <li><button>나 식당 · 일식</button></li>
                <li><button>다 식당 · 일식</button></li></template>
                <script>fetch('/qa-rows-ready').then(()=>{
                  document.getElementById('rows').append(document.getElementById('organic').content);
                  return fetch('/qa-slot-ready');
                }).then(()=>document.getElementById('slot').remove())</script>"""
            if query == "nearby":
                return "<ul>" + "".join(
                    f"""<li><a href="#" role="button" onclick="parent.postMessage('{i}',location.origin);return false">샘플 {i}호점 · 일식</a></li>"""
                    for i in range(410, 417)
                ) + "</ul>"
            if query == "login":
                return "<label>로그인<input type=password></label>"
            if query == "empty":
                return "<p>검색 결과 없음</p>"
            if query == "blocked":
                return "<p>접속이 일시적으로 제한되었습니다</p>"
            row = """<li><a href="#" role="button" onclick="parent.postMessage('open',location.origin);return false">모의 식당 · 한식</a></li>"""
            if query == "twins":
                row += row
            if query == "onlyads":
                row = ""
            return "<ul><li><button>광고</button><button>다른 식당 · 한식</button></li>" + row + "</ul>"
        if u.path == "/place/334/home":
            return """<h1>모의 식당</h1><p>모의 식당 · 한식</p><p>주소</p><button>예시로 10</button><p>단체 이용 가능</p>"""
        if u.path in {f"/place/{i}/home" for i in range(410, 417)}:
            branch = u.path.split("/")[2]
            name = f"샘플 {branch}호점"
            title = "샘플 다른지점" if branch == "412" else name
            category = "일식당" if branch == "413" else "일식"
            # Use real layout gaps. A literal middle dot in a review is not
            # evidence of a separately rendered label preceding the name.
            header = (f'<button aria-label="매장 정보"><span>매장 안내</span>'
                      f'<span style="margin-left:20px">{name}</span>'
                      f'<span style="margin-left:20px">{category}</span></button>')
            if branch == "411":
                header = f"<p>{name} · {category}</p>"
            if branch == "414":
                header = "<h2>다른 추천</h2>" + header
            if branch == "415":
                header = f"<p>후기 · {name} · {category}</p>"
            address = f"<p>주소</p><button>예시로 {branch}</button>"
            hours = "<p>영업시간</p><button>오늘 11시부터</button>"
            if branch in ("410", "411"):
                # A matching heading can precede either field. Never fill a
                # gap with data in the next section or click the place twice.
                early, late = (address, hours) if branch == "410" else (hours, address)
                return (f"<h1>{title}</h1>{header}{early}<template id='late'>{late}</template>"
                        "<h2>관련 매장</h2><p>주소</p><button>다른 주소</button>"
                        "<p>영업시간</p><button>다른 매장 시간</button>"
                        "<script>fetch('/qa-field-ready').then(()=>{const t=document.getElementById('late');"
                        "t.replaceWith(t.content)})</script>")
            return (f"<h1>{title}</h1>{header}{address}{hours}"
                    "<h2>관련 매장</h2><p>주소</p><button>다른 매장 주소</button><p>단체석</p>")
        if u.path in ("/shop", "/ns/search"):
            form = f'<form action="/ns/search"><input name=query aria-label="검색어 입력" value="{escape(query)}"></form>'
            if u.path == "/shop":
                return form
            product = {
                "seller-mismatch": "124",
                "delayed-offer": "125",
                "replaced-offer": "126",
                "title-mismatch": "127",
                "id-mismatch": "128",
                "no-price": "129",
            }.get(query, "123")
            promotions = ""
            if query == "delayed-offer":
                promotions = """
                  <li><a href="/shop/products/994">슈퍼적립 모의점 새 창에서 열림</a>
                  <button>광고 상품 찜하기</button><button>슈퍼적립 광고</button>
                  <a href="/shop">모의 상점 · 인증 · 새 창에서 열림</a></li>
                  <li><a href="/shop/products/995">플러스세일 광고 모의점 새 창에서 열림</a>
                  <button>다른 상품 찜하기</button>
                  <a href="/shop">모의 상점 · 인증 · 새 창에서 열림</a></li>"""
            return (
                form
                + f"""<h2>{escape(query)} 검색결과</h2><h3>상품목록</h3><ul>
            <li><a href="/shop/products/999">광고 새 창에서 열림</a></li>{promotions}
            <li><a href="/shop/products/{product}" target="_blank" rel="opener">무선 마우스 M 새 창에서 열림</a>
            <button>무선 마우스 M 찜하기</button>
            <a href="/shop">모의 상점 · 인증 · 새 창에서 열림</a><p>무선 마우스 M12,300원 무료배송</p>
            <ul><li>검정</li><li>흰색</li></ul></li></ul>"""
            )
        if u.path == "/shop/products/124":
            return """<p>모의 상점</p><a href="/shop">다른 판매자</a>
            <h1>무선 마우스 M</h1><p>판매가 9,900원</p>"""
        if u.path in ("/shop/products/125", "/shop/products/126"):
            # Render an identified store and product shell first, then a visible offer.
            change = 'document.querySelector("a").textContent = "다른 판매자";' if u.path.endswith("126") else ""
            return f"""<h1><a href="/shop">모의 상점</a></h1><h3>무선 마우스 M</h3>
            <p>평점 4.9</p><div id="offer"></div>
            <script>
            function render() {{
              if (document.hidden) return;
              document.removeEventListener("visibilitychange", render);
              setTimeout(() => {{
                {change}
                document.getElementById("offer").innerHTML =
                  "<p>상품 가격 12,800원</p><p>&#8203;배송비 무료배송 적립 최대 적립 포인트 3,000원</p><p>색상 블랙</p>";
              }}, 900);
            }}
            document.addEventListener("visibilitychange", render);
            render();
            </script>"""
        if u.path == "/shop/products/127":
            return """<a href="/shop">모의 상점</a><h1>무선 마우스 L</h1><p>판매가 8,000원</p>
            <h3>무선 마우스 M</h3><p>판매가 900원</p>"""
        if u.path == "/shop/products/128":
            return """<script>history.replaceState(null, "", "/shop/products/888")</script>
            <a href="/shop">모의 상점</a><h1>무선 마우스 M</h1><p>판매가 8,000원</p>"""
        if u.path == "/shop/products/129":
            return """<a href="/shop">모의 상점</a><h1>무선 마우스 M</h1>
            <p>최대 적립 포인트 3,000원</p><h3>함께 본 상품</h3><p>판매가 990원</p>"""
        if u.path == "/shop/products/123":
            return """<a href="/shop">모의 상점</a><h1>무선 마우스 M</h1><p>판매가 12,500원</p><p>무료배송</p><p>선택한 옵션 블랙</p><p>재고 있음</p>"""
        return ""


def b64(data):
    return base64.b64encode(data).decode()


def sign(role, payload, keys):
    value = json.dumps(payload, sort_keys=True, separators=(",", ":"))
    signatures = [b64(key.sign(("budeul-" + role + "-v1\n" + value).encode())) for key in keys]
    return json.dumps({"payload": value, "signatures": signatures})


def official_dir():
    # A separate checkout supplies exactly the same files a Git install reads.
    source = os.environ.get("BUDEUL_BROWSER_OFFICIAL_PLUGINS_DIR")
    root = Path(source) if source else Path(__file__).resolve().parents[3] / "budeul-browser-plugins"
    if not root.is_dir():
        raise RuntimeError("clone budeul-ai/budeul-browser-plugins or set BUDEUL_BROWSER_OFFICIAL_PLUGINS_DIR")
    return root.resolve()


# Snapshot sources once. Long-running comparisons must use the same data at both ends.
def package_file(name):
    return official_dir() / name / "plugin.json"


def packages():
    return {
        name: package_file(name).read_bytes()
        for name in ("navermap", "navershopping")
    }


def fixture_digest(directory, package):
    """Read only the known package in the disposable, locally generated test mirror."""
    index = json.loads(json.loads((Path(directory) / "index.json").read_text())["payload"])
    matches = [item["sha256"] for item in index["releases"] if item["id"] == package]
    assert len(matches) == 1
    return matches[0]


class Mirror:
    bundles = None

    def __init__(self, directory, origin, *, clock=time.time):
        from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

        self.clock = clock
        self.generate = Ed25519PrivateKey.generate
        self.root = directory
        directory.mkdir()
        self.origin = origin
        self.releases = []
        self.disabled = []
        self.revoked = []
        self.serial = 0
        self.version = 0
        self.keys = []
        self.rotate()
        if self.origin:
            self.release("navermap")
            self.release("navershopping")
        self.publish()

    def rotate(self, count=2):
        self.version += 1
        previous = self.keys
        self.keys = [self.generate() for _ in range(3)]
        self.index_key = self.generate()
        self.package_key = self.generate()

        def public(key):
            return b64(key.public_key().public_bytes_raw())

        root = {
            "version": self.version,
            "expires": int(self.clock()) + 36000,
            "keys": list(map(public, self.keys)),
            "index_key": public(self.index_key),
            "package_key": public(self.package_key),
        }
        signed = sign("root", root, previous[:count] + self.keys[:2])
        (self.root / f"{self.version}.root.json").write_text(signed)

    def current_package(self, name):
        payload = package_file(name).read_bytes()
        digest = hashlib.sha256(payload).hexdigest()
        (self.root / (digest + ".json")).write_bytes(payload)
        self.releases.append(
            {"id": name, "version": json.loads(payload)["version"], "engine_api": json.loads(payload)["engine_api"], "sha256": digest}
        )

    def release(self, name, version="1.1.0", transform=None):
        rules = json.loads((self.bundles or packages())[name])
        rules["start"] = self.origin + ("/map" if name == "navermap" else "/shop")
        rules.pop("landing_paths", None)
        rules["search"]["origin"] = self.origin
        rules["detail"]["origins"] = [self.origin]
        if "order_menu" in rules.get("visit", {}):
            rules["visit"]["order_menu"]["origin"] = self.origin
        # A loopback placeholder cannot be an approved public merchant.
        rules["detail"].pop("brand_routes", None)
        rules["search"]["empty_labels"] = ["검색 결과 없음"]
        rules["version"] = version
        if transform:
            transform(rules)
        payload = json.dumps(rules).encode()
        digest = hashlib.sha256(payload).hexdigest()
        (self.root / (digest + ".json")).write_bytes(payload)
        self.releases.append({"id": name, "version": version, "engine_api": rules["engine_api"], "sha256": digest})
        return digest

    def publish(self, *, expires=3600):
        self.serial += 1
        for r in self.releases:
            message = "budeul-package-v1\n{id}\n{version}\n{engine_api}\n{sha256}".format(**r)
            r["signature"] = b64(self.package_key.sign(message.encode()))
        now = int(self.clock())
        index = {
            "root_version": self.version,
            "serial": self.serial,
            "issued": now,
            "expires": now + expires,
            "releases": self.releases,
            "revoked": self.revoked,
            "disabled": self.disabled,
        }
        (self.root / "index.json").write_text(sign("index", index, [self.index_key]))
