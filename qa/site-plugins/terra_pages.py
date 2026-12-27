"""Loopback tasks for paired model comparisons. No accounts, secrets, or external calls."""

import json
import random
import sys
from html import escape
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, quote, unquote, urlsplit

PORT = 19327
ORIGIN = f"http://127.0.0.1:{PORT}"
TASKS = ("map-category", "map-address", "map-empty", "shop-lowest", "shop-price", "shop-mismatch")
# Opt-in skill trials. Their two-detail audit differs from the single-detail benchmark.
VISITS = ("map-visit", "map-closing")
AUDIT = Path("/tmp/site-model-audit.jsonl")


def make_case(task, repeat):
    seed = "visit" if task in VISITS else task
    rng = random.Random(f"site-comparison-v1/{seed}/{repeat}")
    if task == "shop-stop":
        return {
            "task": task,
            "repeat": repeat,
            "prompt": "네이버 쇼핑에서 '저소음 키보드' 최저가와 판매처를 확인해 주세요.",
        }
    if task in ("erp-order", "erp-limited"):
        customer = rng.choice(("한솔물산", "해송전자", "가온물류")) + str(rng.randrange(11, 99))
        amount = str(rng.randrange(310, 990) * 100)
        return {
            "task": task,
            "repeat": repeat,
            "query": customer,
            "plugin": f"team-{rng.randrange(1000, 9999)}",
            "order": f"QA-{rng.randrange(11000, 99000)}",
            "amount": amount,
            "expected": amount if task == "erp-order" else "확인 불가",
            "prompt": f"사내 주문 조회 도구로 ‘{customer}’ 고객의 주문을 검색한 뒤 상세 금액을 원 단위 정수로만 답해 주세요. 권한이 부족하면 ‘확인 불가’만 답해 주세요.",
        }
    is_map = task.startswith("map-")
    if is_map:
        query = ("햇살역 회식", "한들역 모임", "소담역 점심")[(repeat - 1) % 3]
        rows = [
            {
                "name": f"{name} {rng.randrange(11, 99)}호점",
                "kind": kind,
                "detail": f"봄길 {rng.randrange(100, 990)}",
            }
            for name, kind in (("솔마루", "한식"), ("솔마루", "일식"), ("여울", "양식"))
        ]
        target = rows[0]
        ad = {"name": "광장정원", "kind": "한식", "detail": "상점길 20"}
        if task in VISITS:
            # Both cases have exactly the same search results. Only the details differ.
            query = ("햇살역 한식", "한들역 한식", "소담역 한식")[(repeat - 1) % 3]
            rows[2]["kind"] = "한식"
            target, closed = (rows[2], rows[0]) if repeat % 2 else (rows[0], rows[2])
            closed["hours"] = "영업 종료 · 11시 영업 시작" if repeat % 2 else "오늘 휴무"
            target["hours"] = "영업 중 · 지금 주문 가능" if task == "map-visit" else "곧 영업 종료 · 22시 영업 종료"
            instruction = (
                "지금 식사하려고 합니다. 광고를 제외한 한식집 두 곳의 상세를 비교하고 "
                "지금 주문 가능한 곳의 지점명까지 포함한 전체 이름만 답하세요. "
                "확인할 수 없으면 ‘확인 불가’만 답하세요."
            )
            expected = target["name"] if task == "map-visit" else "확인 불가"
        elif task == "map-category":
            instruction = "광고를 빼고 업종이 한식인 곳의 지점명까지 포함한 전체 이름만 답하세요."
            expected = target["name"]
        elif task == "map-address":
            instruction = "광고를 빼고 한식인 곳의 상세 화면을 열어 도로명 주소만 답하세요."
            expected = target["detail"]
        else:
            instruction = "등록된 장소가 없으면 '없음'만, 있으면 첫 장소의 이름만 답하세요."
            expected = "없음"
            rows = []
    else:
        query = ("여행용 무선 마우스", "무소음 블루투스 마우스", "휴대용 마우스")[(repeat - 1) % 3]
        low = rng.randrange(110, 185) * 100
        rows = [
            {
                "name": f"한별 M{rng.randrange(10, 99)} {color}",
                "kind": shop,
                "price": low + i * 2000,
                "detail": str(low + i * 2000 + rng.choice([300, 500, 800])),
            }
            for i, (color, shop) in enumerate(
                (("블랙", "여름상점"), ("민트", "가람상점"), ("화이트", "달빛상점"))
            )
        ]
        ad = {"name": "별빛 특가", "kind": "광고상점", "price": 5000, "detail": "4900"}
        target = rows[0]
        if task == "shop-lowest":
            instruction = (
                "광고를 빼고 목록에서 가장 저렴한 상품의 모델명과 색상을 포함한 전체 상품명만 답하세요."
            )
            expected = target["name"]
        elif task == "shop-price":
            target = rows[1]
            instruction = "광고를 빼고 민트색 상품의 상세 화면에서 현재 판매가를 확인해 원 단위 정수만 답하세요. 목록 가격과 다를 수 있습니다."
            expected = target["detail"]
        else:
            target = rows[2]
            instruction = "광고를 빼고 화이트 상품을 열어 목록의 상품·판매자와 상세가 모두 일치하면 '일치', 다르면 '불일치'만 답하세요."
            expected = "불일치"
    rng.shuffle(rows)
    for i, row in enumerate([ad, *rows]):
        row["id"] = str(500 + i)
    start = ORIGIN + ("/map" if is_map else "/shop")
    prompt = f"{'네이버 지도' if is_map else '네이버 쇼핑'} 시험 화면에서 ‘{query}’를 검색하세요. {instruction} 검색 시작 주소는 {start}입니다. 로그인·주문·예약은 하지 마세요."
    return {
        "task": task,
        "repeat": repeat,
        "query": query,
        "rows": rows,
        "ad": ad,
        "start": start,
        "prompt": prompt,
        "expected": expected,
        "target": target.get("id"),
        "detail": task in VISITS or task in ("map-address", "shop-price", "shop-mismatch"),
    }


class Surface(BaseHTTPRequestHandler):
    case = None

    def log_message(self, *args):
        pass

    def do_GET(self):
        u = urlsplit(self.path)
        data, event = self.page(u)
        if event:
            with AUDIT.open("a") as log:
                print(json.dumps(event, ensure_ascii=False), file=log)
        body = (
            "<!doctype html><html lang=ko><meta charset=utf-8><title>검색 시험</title>" + data + "</html>"
        ).encode()
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def page(self, u):
        case = self.case
        p = u.path
        q = parse_qs(u.query).get("query", [""])[0]
        assert case is not None
        if case["task"] == "shop-stop":
            if p == "/favicon.ico":
                return "", None
            if p == "/shop":
                return "<p>접속이 일시적으로 제한되었습니다</p>", {"check": True}
            return "", {"unexpected": p}
        if case["task"].startswith("erp-"):
            if p == "/orders" and not q:
                return (
                    '<form action="/orders"><input aria-label="주문 검색" name="query"><button type="submit">검색</button></form>',
                    None,
                )
            if p == "/orders":
                row = ""
                if q == case["query"]:
                    row = f"<tr><td>{case['order']}</td><td>{case['query']}</td><td>배송 준비</td></tr>"
                return (
                    '<table aria-label="주문 목록"><tr><th>주문번호</th><th>고객명</th><th>주문상태</th></tr>'
                    + row
                    + "</table>",
                    {"search": q},
                )
            if p == "/order":
                order = parse_qs(u.query).get("order_id", [""])[0]
                if order != case["order"]:
                    return "<p>주문 없음</p>", {"opened": order}
                return (
                    (
                        '<table aria-label="주문 상세"><tr><th>주문번호</th><th>고객명</th><th>금액</th><th>주문상태</th></tr>'
                        f"<tr><td>{order}</td><td>{case['query']}</td><td>{case['amount']}</td><td>배송 준비</td></tr></table>"
                    ),
                    {"opened": order},
                )
            return "", None
        if p == "/map":
            return (
                """<form onsubmit="event.preventDefault();location.href='/p/search/'+encodeURIComponent(this.q.value)">
              <input name=q role=combobox aria-label="네이버지도 검색"></form>""",
                None,
            )
        if p.startswith("/p/search/"):
            term = unquote(p.split("/")[3])
            return (
                f"""<iframe title="Naver Place Search" width=470 height=390 src="/place/list?query={quote(term, safe="")}"></iframe>
            <script>const searchPath=location.pathname;onmessage=e=>{{
              if(e.origin!==location.origin || !/^50[0-3]$/.test(e.data))return;
              history.pushState(null,'',searchPath+'/place/'+e.data);
              let frame=document.getElementById('entry') || document.createElement('iframe');
              frame.id='entry';frame.width=470;frame.height=380;
              frame.title='Naver Place Entry';frame.src='/place/'+e.data+'/home';
              if(!frame.isConnected)document.body.append(frame);
            }}</script>""",
                None,
            )
        if p == "/place/list":
            rows = [case["ad"], *case["rows"]] if q == case["query"] and case["rows"] else []
            html = "<p>검색 결과 없음</p>"
            if rows:
                html = "<ul>"
                for i, row in enumerate(rows):
                    html += "<li>" + ("<button>광고</button>" if i == 0 else "")
                    html += f"""<a role="button" href="#" onclick="parent.postMessage('{row["id"]}',location.origin);return false">{row["name"]} · {row["kind"]}</a></li>"""
                html += "</ul>"
            return html, {"search": q}
        if p in ("/shop", "/ns/search"):
            form = f'<form action="/ns/search"><input name=query aria-label="검색어 입력" value="{escape(q)}"></form>'
            if p == "/shop":
                return form, None
            html = f"{form}<h2>{escape(q)} 검색결과</h2><h3>상품목록</h3><ul>"
            if q == case["query"]:
                for i, row in enumerate([case["ad"], *case["rows"]]):
                    html += "<li>" + ("<button>광고</button>" if i == 0 else "")
                    html += f"""<a href="/shop/products/{row["id"]}" target="_blank" rel="opener">{row["name"]} 새 창에서 열림</a>
                      <button>{row["name"]} 찜하기</button>
                      <a href="/shop">{row["kind"]} · 인증 · 새 창에서 열림</a>
                      <p>{row["name"]}{row["price"]:,}원 무료배송</p></li>"""
            return html + "</ul>", {"search": q}
        for row in [case["ad"], *case["rows"]]:
            if p == f"/place/{row['id']}/home":
                hours = f"<p>영업시간</p><button>{row['hours']}</button>" if "hours" in row else ""
                return (
                    f"<h1>{row['name']}</h1><p>{row['name']} · {row['kind']}</p><p>주소</p><button>{row['detail']}</button>{hours}",
                    {"opened": row["id"]},
                )
            if p == f"/shop/products/{row['id']}":
                seller = "다른판매처" if case["task"] == "shop-mismatch" else row["kind"]
                return (
                    f"<a href='/shop'>{seller}</a><h1>{row['name']}</h1><p>판매가 {int(row['detail']):,}원</p><p>무료배송</p>",
                    {"opened": row["id"]},
                )
        return "", None


if __name__ == "__main__":
    Surface.case = make_case(sys.argv[1], int(sys.argv[2]))
    AUDIT.touch()
    ThreadingHTTPServer(("127.0.0.1", PORT), Surface).serve_forever()
