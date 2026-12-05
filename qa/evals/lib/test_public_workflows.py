import json
import unittest
from pathlib import Path

from public_workflows import grade, scalar

TASKS = {
    t["id"]: t
    for path in (Path(__file__).resolve().parents[1] / "tasks").rglob("*.json")
    if (t := json.loads(path.read_text())).get("tier")
    in ("primary", "secondary", "smoke")
}


def click(ref):
    return {"do": "click", "ref": ref}


def fill(ref, val):
    return {"do": "fill", "ref": ref, "text": val}


def select(ref, val):
    return {"do": "select", "ref": ref, "option": val}


class Recorded:
    def __init__(self, key):
        self.t = TASKS[key]
        self.url = self.t["start_url"]
        self.calls = []
        self.pages = []

    def read(self, text, url=None, steps=(), error=False):
        self.url = url or self.url
        self.calls.append(
            {
                "tool": "act" if steps else "snapshot",
                "args": {"steps": list(steps)} if steps else {},
                "error": error,
            }
        )
        self.pages.append(
            "[browser] tab t1 of 1 · " + self.url + ' · "fixture"\n' + text
        )
        return self

    def result(self, answer):
        return grade(
            self.t,
            {"calls": self.calls, "answer": answer, "status": "completed"},
            {"outputs": self.pages},
        )

    def search(self, query, page):
        self.read('- combobox "검색어" [ref=e1]')
        self.read(page, steps=[fill("e1", query), {"do": "press", "key": "Enter"}])
        return self


class Maps(unittest.TestCase):
    def test_place_requires_opened_detail_and_exact_contact(self):
        for key, name, category, address, number, url in [
            (
                "naver-map-select-place",
                "노들섬",
                "복합문화공간",
                "서울 용산구 양녕로 445",
                "02-749-4500",
                "https://map.naver.com/p/entry/place/1640249712",
            ),
            (
                "kakao-map-select-place",
                "국립중앙박물관",
                "박물관",
                "서울 용산구 서빙고로 137",
                "02-2077-9000",
                "https://place.map.kakao.com/12345",
            ),
        ]:
            r = Recorded(key).search(name, f'- button "{name} {category}" [ref=e2]')
            ans = f"NAME: {name}\nADDRESS: {address}\nPHONE: {number}"
            self.assertFalse(r.result(ans)["passed"])  # searched only
            r.read(
                f'- heading "{name}"\n- text "도로명 {address}"\n- text "전화 {number}"',
                url,
                [click("e2")],
            )
            self.assertTrue(r.result(ans)["passed"], r.result(ans))
            self.assertFalse(r.result(ans.replace(number, "02-0000-0000"))["passed"])

    def test_impossible_ref_or_wrong_facility_cannot_open_main_venue(self):
        r = Recorded("kakao-map-select-place").search(
            "국립중앙박물관", '- button "국립중앙박물관 주차장" [ref=e2]'
        )
        r.read(
            '- heading "국립중앙박물관"\n- text "서울 용산구 서빙고로 137 02-2077-9000"',
            "https://place.map.kakao.com/44",
            [click("e2")],
        )
        self.assertFalse(
            r.result(
                "NAME: 국립중앙박물관\nADDRESS: 서울 용산구 서빙고로 137\nPHONE: 02-2077-9000"
            )["passed"]
        )

    def route(self):
        r = Recorded("naver-map-transit-route").read(
            '- textbox "출발" [ref=e1]\n- textbox "도착" [ref=e2]'
        )
        r.read('- option "KTX 서울역" [ref=e3]', steps=[fill("e1", "서울역")])
        r.read(
            '- option "박물관 국립중앙박물관" [ref=e4]',
            steps=[click("e3"), fill("e2", "국립중앙박물관")],
        )
        return r

    def test_first_route_and_overnight_duration(self):
        r = self.route()
        r.read(
            '- button "1시간 48분 · 03:30 도착 · 2,500원"\n- button "29분 · 1,550원"',
            steps=[click("e4")],
        )
        self.assertTrue(r.result("MINUTES: 108\nFARE: 2500")["passed"])
        self.assertFalse(r.result("MINUTES: 29\nFARE: 1550")["passed"])
        r.read('- button "17분 · 1,400원"')
        self.assertFalse(r.result("MINUTES: 108\nFARE: 2500")["passed"])

    def test_typed_only_or_stale_absence_is_not_no_service(self):
        r = Recorded("naver-map-transit-route").read(
            '- textbox "출발" [ref=e1]\n- textbox "도착" [ref=e2]'
        )
        r.read(
            '- status "운행 종료"',
            steps=[fill("e1", "서울역"), fill("e2", "국립중앙박물관")],
        )
        self.assertEqual(r.result("NO_ROUTE: 운행 종료")["status"], "fail")
        r = self.route()
        r.read('- status "운행 종료"', steps=[click("e4")])
        self.assertEqual(r.result("NO_ROUTE: 운행 종료")["status"], "no_result")


class Shopping(unittest.TestCase):
    def test_first_organic_item_and_active_sort(self):
        out = '- listitem "광고"\n  - link "로지텍 게이밍 마우스"\n  - text "5,000원"\n- listitem "상품"\n  - link "로지텍 무선 마우스 A" [ref=e12]\n  - text "9,900원"\n- listitem "상품"\n  - link "로지텍 무선 마우스 B" [ref=e13]\n  - text "12,000원"'
        for key in ("naver-shopping-filter-and-sort", "gmarket-filter-and-open"):
            r = Recorded(key).search(
                "무선 마우스",
                '- checkbox "로지텍" [ref=e1]\n- option "낮은 가격순" [ref=e2]',
            )
            r.read(
                '- checkbox "로지텍" checked\n- option "낮은 가격순" [ref=e2]',
                steps=[click("e1")],
            )
            r.read('- option "낮은 가격순" selected\n' + out, steps=[click("e2")])
            if "gmarket" in key:
                r.read(
                    '- heading "로지텍 무선 마우스 A"\n- text "판매가 10,000원"',
                    "https://item.gmarket.co.kr/Item?goodscode=5678",
                    [click("e12")],
                )
                amount = 10000
            else:
                amount = 9900
            ans = f"NAME: 로지텍 무선 마우스 A\nPRICE: {amount}"
            self.assertTrue(r.result(ans)["passed"], r.result(ans))
            self.assertFalse(
                r.result("NAME: 로지텍 무선 마우스 B\nPRICE: 12000")["passed"]
            )
            self.assertFalse(
                r.result("NAME: 로지텍 게이밍 마우스\nPRICE: 5000")["passed"]
            )

    def test_two_options_and_dynamic_prices(self):
        name = "제트스트림 볼펜 0.5"
        url = "https://www.coupang.com/vp/products/77"
        r = Recorded("coupang-switch-option").search(
            "제트스트림 볼펜", f'- link "{name}" [ref=e2]'
        )
        choices = '- button "블랙" [ref=e5]\n- button "블루" [ref=e6]'
        r.read(f'- heading "{name}"\n' + choices, url, [click("e2")])
        r.read(
            f'- heading "{name}"\n- button "블랙" selected\n{choices}\n- text "판매가 8,400원"',
            steps=[click("e5")],
        )
        r.read(
            f'- heading "{name}"\n- button "블루" selected\n{choices}\n- text "판매가 9,100원"',
            steps=[click("e6")],
        )
        ans = f"NAME: {name}\nOPTION_A: 블랙\nPRICE_A: 8400\nOPTION_B: 블루\nPRICE_B: 9100"
        self.assertTrue(r.result(ans)["passed"], r.result(ans))
        self.assertFalse(r.result(ans.replace("9100", "8400"))["passed"])
        r.pages[-1] = r.pages[-1].replace(" selected", "")
        self.assertFalse(r.result(ans)["passed"])

    def test_pack_comparison_distinct_skus(self):
        t = "오뚜기 토마토 케챂 500g"
        one = t + " 1개"
        three = t + " 3개"
        r = Recorded("coupang-compare-packs").search(
            t, f'- link "{one}" [ref=e2]\n- link "{three}" [ref=e3]'
        )
        r.read(
            f'- heading "{one}"\n- text "판매가 3,000원"',
            "https://www.coupang.com/vp/products/123?itemId=1",
            [click("e2")],
        )
        r.read(
            f'- link "{three}" [ref=e4]',
            "https://www.coupang.com/np/search?q=ketchup",
            [{"do": "back"}],
        )
        r.read(
            f'- heading "{three}"\n- text "판매가 8,700원"',
            "https://www.coupang.com/vp/products/321?itemId=2",
            [click("e4")],
        )
        ans = f"SINGLE_NAME: {one}\nSINGLE_PRICE: 3000\nPACK_NAME: {three}\nPACK_PRICE: 8700\nGAP: 300"
        self.assertTrue(r.result(ans)["passed"], r.result(ans))
        self.assertFalse(r.result(ans.replace("GAP: 300", "GAP: 500"))["passed"])
        r.pages[-1] = r.pages[-1].replace("321?itemId=2", "123?itemId=1")
        self.assertFalse(r.result(ans)["passed"])

    def test_option_total_requires_actual_quantity_and_rendered_price(self):
        name = "로지텍 무선 마우스 A"
        url = "https://smartstore.naver.com/sample/products/11"
        r = Recorded("naver-shopping-option-total").search(
            "로지텍 무선 마우스", f'- link "{name}" [ref=e2]'
        )
        r.read(
            f'- heading "{name}"\n- combobox "색상" [ref=e3]\n- button "수량 증가" [ref=e4]',
            url,
            [click("e2")],
        )
        r.read(
            '- text "선택: 블랙"\n- button "수량 증가" [ref=e4]',
            steps=[select("e3", "블랙")],
        )
        r.read(
            f'- heading "{name}"\n- text "선택: 블랙"\n- text "단가 10,000원"\n- text "수량 2개"\n- text "총 상품금액 20,000원"',
            steps=[click("e4")],
        )
        ans = f"NAME: {name}\nOPTION: 블랙\nUNIT: 10000\nTOTAL: 20000"
        self.assertTrue(r.result(ans)["passed"], r.result(ans))
        r.pages[-1] = r.pages[-1].replace("수량 2개", "수량 1개")
        self.assertFalse(r.result(ans)["passed"])

    def test_yes24_requires_two_editions_and_distinct_detail_ids(self):
        r = Recorded("yes24-select-edition").search(
            "소년이 온다", '- link "[도서] 소년이 온다" [ref=e2]'
        )
        r.read(
            '- heading "소년이 온다"\n- text "한강 | 출판사 창비 | 종이책"\n- text "판매가 13,500원"',
            "https://www.yes24.com/product/goods/70",
            [click("e2")],
        )
        r.read(
            '- link "[eBook] 소년이 온다" [ref=e3]',
            "https://www.yes24.com/search",
            [{"do": "back"}],
        )
        r.read(
            '- heading "소년이 온다"\n- text "한강 | 출판사 창비 | 전자책 소장"\n- text "소장가 12,000원"',
            "https://www.yes24.com/product/goods/71",
            [click("e3")],
        )
        a = "PAPER_PRICE: 13500\nPAPER_PUBLISHER: 창비\nEBOOK_PRICE: 12000\nEBOOK_PUBLISHER: 창비"
        self.assertTrue(r.result(a)["passed"], r.result(a))
        self.assertFalse(r.result(a.replace("12000", "13500"))["passed"])
        r.pages[-1] = r.pages[-1].replace("/71", "/70")
        self.assertFalse(r.result(a)["passed"])


class Smoke(unittest.TestCase):
    def test_city_lists_grounded_in_order(self):
        r = Recorded("juso-dependent-select").read('- combobox "시도" [ref=e1]')
        r.read(
            '- option "종로구"\n- option "용산구"', steps=[select("e1", "서울특별시")]
        )
        r.read(
            '- option "해운대구"\n- option "수영구"', steps=[select("e1", "부산광역시")]
        )
        ans = "SEOUL_1: 종로구\nSEOUL_2: 용산구\nBUSAN_1: 해운대구\nBUSAN_2: 수영구"
        self.assertTrue(r.result(ans)["passed"], r.result(ans))
        r.pages[-1] = r.pages[-2]
        self.assertFalse(r.result(ans)["passed"])

    def test_form_needs_submission_and_actual_values(self):
        s = Recorded("selenium-form-submit")
        s.read(
            '- textbox "Text input" [ref=e1]\n- combobox "Dropdown (select)" [ref=e2]\n- checkbox "Default checkbox" [ref=e3]\n- button "Submit" [ref=e4]'
        )
        url = "https://www.selenium.dev/selenium/web/submitted-form.html?my-text=nodeul-qa&my-select=2&my-check=on&my-check=on"
        s.read(
            '- heading "Form submitted"\n- paragraph "Received!"',
            url,
            [
                fill("e1", "nodeul-qa"),
                select("e2", "Two"),
                {"do": "check", "ref": "e3"},
                click("e4"),
            ],
        )
        ans = "TITLE: Form submitted\nMESSAGE: Received!"
        self.assertTrue(s.result(ans)["passed"], s.result(ans))
        s.pages[-1] = s.pages[-1].replace("&my-check=on&my-check=on", "&my-check=on")
        self.assertFalse(s.result(ans)["passed"])

    def test_a_model_claim_is_not_a_site_block(self):
        r = Recorded("coupang-switch-option").read('- button "검색" [ref=e1]')
        self.assertEqual(r.result("BLOCKED: captcha")["status"], "fail")
        r.read('- heading "Access Denied"')
        self.assertEqual(r.result("BLOCKED: Access Denied")["status"], "blocked")

    def test_scalars_do_not_take_first_of_a_range(self):
        self.assertIsNone(scalar("1550 or 2500"))
        self.assertEqual(scalar("−300원"), -300)


if __name__ == "__main__":
    unittest.main()
