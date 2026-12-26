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
    def test_embedded_place_needs_an_exact_route_identity_and_own_contact_sections(
        self,
    ):
        r = Recorded("kakao-map-select-place").search(
            "국립중앙박물관", '- link "국립중앙박물관" [ref=e2]'
        )
        url = "https://map.kakao.com/place/67890"
        frame = (
            '- iframe "장소 상세" [ref=e8]\n'
            '  - heading "장소명 국립중앙박물관" [level=3]\n'
            '  - text "장소 카테고리 박물관"\n'
            '  - heading "장소 기본 정보" [level=4]\n'
            '  - heading "주소" [level=5]\n'
            '  - text "서울 용산구 서빙고로 137"\n'
            '  - heading "전화" [level=5]\n'
            '  - generic "02-2077-9000" clickable'
        )
        r.read(
            frame.split('  - heading "주소"')[0]
            + '\n- text "서빙고로 137 02-2077-9000"',
            url,
            [click("e2")],
        )
        answer = "NAME: 국립중앙박물관\nADDRESS: 서울 용산구 서빙고로 137\nPHONE: 02-2077-9000"
        self.assertFalse(r.result(answer)["passed"])
        r.read(frame)
        self.assertEqual(r.result(answer)["first_evidence_call"], 4)
        self.assertTrue(r.result(answer)["passed"])
        self.assertFalse(r.result(answer.replace("137", "13"))["passed"])
        original = r.pages[-1]
        for fragment, value in [
            ("/place/67890", "/search/place/67890"),
            ("/place/67890", "/place/not-a-number"),
            ("장소명 국립중앙박물관", "장소명 국립중앙박물관 어린이박물관"),
            ("카테고리 박물관", "카테고리 식당"),
            ('  - generic "02', '- generic "02'),
            (
                '  - heading "전화"',
                '  - heading "주변 장소" [level=4]\n  - heading "전화"',
            ),
            ("장소 상세", "주변 장소"),
        ]:
            r.pages[-1] = original.replace(fragment, value)
            self.assertFalse(r.result(answer)["passed"], (fragment, value))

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

    def test_detail_link_is_bound_to_its_own_list_item_not_an_adjacent_venue(self):
        r = Recorded("kakao-map-select-place").search(
            "국립중앙박물관",
            '  - listitem\n    - text "국립중앙박물관 주차장"\n    - link "상세보기" [ref=e21]\n'
            '  - listitem\n    - text "국립중앙박물관"\n    - link "상세보기" [ref=e22]',
        )
        r.read(
            '- heading "국립중앙박물관"\n- text "서울 용산구 서빙고로 137 02-2077-9000"',
            "https://place.map.kakao.com/8830150",
            [click("e21")],
        )
        answer = "NAME: 국립중앙박물관\nADDRESS: 서울 용산구 서빙고로 137\nPHONE: 02-2077-9000"
        self.assertFalse(r.result(answer)["passed"])
        r.calls[-1]["args"]["steps"] = [click("e22")]
        result = r.result(answer)
        self.assertTrue(result["passed"], result)
        self.assertEqual(result["trigger_call"], result["first_evidence_call"])
        r.read('- heading "국립중앙박물관"\n- text "대표전화 02-9999-3333"')
        self.assertFalse(r.result(answer)["passed"])
        result = r.result(answer.replace("02-2077-9000", "02-9999-3333"))
        self.assertEqual(
            (
                result["trigger_call"],
                result["first_evidence_call"],
                result["first_action_read_grounded"],
            ),
            (3, 4, False),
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
    def test_waiting_for_each_edition_keeps_an_empty_click_as_a_boundary(self):
        r = Recorded("yes24-select-edition").search(
            "소년이 온다", '- link "소년이 온다" [ref=e2]'
        )
        r.read("", steps=[click("e2")])
        r.read(
            '- heading "소년이 온다"\n- text "한강 출판사 창비 종이책"\n'
            '- row "판매가 | 13,500원"\n- link "eBook 이동" [ref=e3]',
            "https://www.yes24.com/product/goods/11",
            [{"do": "wait", "ms": 500}],
        )
        r.read("", steps=[click("e3")])
        r.read(
            '- heading "소년이 온다"\n- text "한강 출판사 창비 전자책 소장"\n- row "판매가 | 10,800원"',
            "https://www.yes24.com/product/goods/22",
            [{"do": "wait", "ms": 500}],
        )
        answer = "PAPER_PRICE: 13500\nPAPER_PUBLISHER: 창비\nEBOOK_PRICE: 10800\nEBOOK_PUBLISHER: 창비"
        verdict = r.result(answer)
        self.assertTrue(verdict["passed"], verdict)
        self.assertEqual((verdict["trigger_call"], verdict["first_evidence_call"]), (5, 6))
        # The later price must not fill in for a missing print price.
        r.pages[3] = r.pages[3].replace("판매가 | 13,500원", "정가 | 10,800원")
        self.assertFalse(r.result(answer.replace("13500", "10800"))["passed"])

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
            r.read(
                '- checkbox "로지텍" checked\n- option "낮은 가격순" selected\n' + out,
                steps=[click("e2")],
            )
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

    def test_filters_cannot_be_borrowed_from_an_old_list(self):
        key = "naver-shopping-filter-and-sort"
        r = Recorded(key)
        r.search(
            "무선 마우스",
            '- checkbox "로지텍" [ref=e1]\n- option "낮은 가격순" [ref=e2]',
        )
        r.read(
            '- checkbox "로지텍" checked\n- option "낮은 가격순" [ref=e2]',
            steps=[click("e1")],
        )
        listing = '- listitem "상품"\n- link "로지텍 무선 마우스 A"\n- text "9,900원"'
        answer = "NAME: 로지텍 무선 마우스 A\nPRICE: 9900"
        r.read('- option "낮은 가격순" selected\n' + listing, steps=[click("e2")])
        self.assertFalse(r.result(answer)["passed"])
        original = r.pages[-1]
        for query in (
            "?maker=Samsung&sort=price_asc",
            "?maker=456789&sort=price_asc",
            "?maker=logitech&sort=price_desc",
            "?maker=logitech&sort=price_asc_extra",
        ):
            r.pages[-1] = original.replace(r.url, r.url + query)
            self.assertFalse(r.result(answer)["passed"], query)
        r.pages[-1] = original.replace(r.url, r.url + "?maker=logitech&sort=price_asc")
        self.assertTrue(r.result(answer)["passed"])
        r.pages[-1] += '\n- checkbox "로지텍" unchecked'
        self.assertFalse(r.result(answer)["passed"])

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

    def test_visible_publisher_with_empty_title_and_relative_discount(self):
        r = Recorded("yes24-select-edition").search(
            "소년이 온다", '- link "[도서] 소년이 온다" [ref=e2]'
        )
        heading = '- heading "소년이 온다"\n- generic\n  - link "한강"\n  - text "저"\n- link "창비"\n'
        r.read(
            heading
            + '- text "종이책"\n- row "판매가 | 13,500원"\n- link "eBook" [ref=e3]',
            "https://www.yes24.com/product/goods/111",
            [click("e2")],
        )
        r.pages[-1] = r.pages[-1].replace('"fixture"', '""')
        r.read(
            heading
            + '- text "전자책 소장"\n- row "판매가 | 10,800원 (10% 할인, 종이책 정가 대비 28% 할인)"',
            "https://www.yes24.com/product/goods/222",
            [click("e3")],
        )
        answer = "PAPER_PRICE: 13500\nPAPER_PUBLISHER: 창비\nEBOOK_PRICE: 10800\nEBOOK_PUBLISHER: 창비"
        self.assertTrue(r.result(answer)["passed"], r.result(answer))
        self.assertFalse(r.result(answer.replace("창비", "창"))["passed"])
        original = r.pages[-1]
        # A scoped text extract represents the same sale row without the role.
        r.pages[-1] = original.replace('- row "판매가 |', '판매가 |').rstrip('"')
        self.assertTrue(r.result(answer)["passed"])
        r.pages[-1] = r.pages[-1].replace("정가 대비 28% 할인", "정가 12,000원")
        self.assertFalse(r.result(answer)["passed"])
        for fragment, value in [
            ('text "저"', 'text "편집"'),
            ('link "창비"', 'heading "관련 도서"\n- link "창비"'),
            ("정가 대비 28% 할인", "정가 12,000원"),
            ("판매가 |", "대여가 |"),
            ("10,800원", "1,800원"),
        ]:
            r.pages[-1] = original.replace(fragment, value)
            self.assertFalse(r.result(answer)["passed"], (fragment, value))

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
        url = "https://www.selenium.dev/selenium/web/submitted-form.html?my-text=budeul-qa&my-select=2&my-check=on&my-check=on"
        s.read(
            '- heading "Form submitted"\n- paragraph "Received!"',
            url,
            [
                fill("e1", "budeul-qa"),
                select("e2", "Two"),
                {"do": "check", "ref": "e3"},
                click("e4"),
            ],
        )
        ans = "TITLE: Form submitted\nMESSAGE: Received!"
        self.assertTrue(s.result(ans)["passed"], s.result(ans))
        s.pages[-1] = s.pages[-1].replace("&my-check=on&my-check=on", "&my-check=on")
        self.assertFalse(s.result(ans)["passed"])

    def test_tab_title_and_district_answer_can_use_natural_annotations(self):
        r = Recorded("juso-dependent-select").read('- combobox "시도" [ref=e1]')
        r.read(
            '- option "강남구"\n- option "강동구"', steps=[select("e1", "서울특별시")]
        )
        r.read(
            '- option "금정구"\n- option "강서구"', steps=[select("e1", "부산광역시")]
        )
        v = r.result(
            "SEOUL_1: 강남구\nSEOUL_2: 서울특별시 종속 목록의 강동구\nBUSAN_1: 금정구\nBUSAN_2: 강서구"
        )
        self.assertTrue(v["passed"], v)
        s = Recorded("selenium-form-submit").read(
            '- textbox "Text input" [ref=e1]\n- combobox "Dropdown (select)" [ref=e2]\n- checkbox "Default checkbox" [ref=e3]\n- button "Submit" [ref=e4]'
        )
        s.read(
            '- heading "Form submitted"\n- text "Received!"',
            "https://www.selenium.dev/selenium/web/submitted-form.html?my-text=budeul-qa&my-select=2&my-check=on&my-check=on",
            [
                fill("e1", "budeul-qa"),
                select("e2", "Two"),
                {"do": "check", "ref": "e3"},
                click("e4"),
            ],
        )
        s.pages[-1] = s.pages[-1].replace(' · "fixture"', ' · "Web form - target page"')
        self.assertTrue(
            s.result("TITLE: Web form - target page\nMESSAGE: Received!")["passed"]
        )
        self.assertFalse(s.result("TITLE: Wrong title\nMESSAGE: Received!")["passed"])

    def test_a_model_claim_is_not_a_site_block(self):
        r = Recorded("coupang-switch-option").read('- button "검색" [ref=e1]')
        self.assertEqual(r.result("BLOCKED: captcha")["status"], "fail")
        r.read('- heading "Access Denied"')
        self.assertEqual(r.result("BLOCKED: Access Denied")["status"], "blocked")

    def test_native_literal_actions_and_explicit_page_state_ground_the_same_form(self):
        t = TASKS["selenium-form-submit"]
        url = t["start_url"]
        done = "https://www.selenium.dev/selenium/web/submitted-form.html?my-text=budeul-qa&my-select=2&my-check=on&my-check=on"
        calls = [
            {
                "tool": "ego_nodejs",
                "args": {
                    "code": "await page.goto(startUrl); console.log(await page.snapshot());"
                },
            },
            {
                "tool": "ego_nodejs",
                "args": {
                    "code": """await page.fill("#my-name","budeul-qa");
await page.selectOption("@2",{label:"Two"});
await page.click("@3");await page.click("loc=role:button[name='Submit']");
console.log(await page.url());console.log(await page.snapshot());"""
                },
            },
        ]
        page = '[p1 "Web form" | space benchmark]\nroot\n  textbox [ref=1, loc=css:#my-name]\n    text "Text input"\n  combobox [ref=2]\n    text "Dropdown (select)"\n  checkbox [ref=3]\n    text "Default checkbox"\n  button [ref=4]\n    text "Submit"'
        final = '[p1 "Web form - target page" | space benchmark]\nroot\n  heading "Form submitted"\n  text "Received!"'
        run = {
            "status": "completed",
            "calls": calls,
            "answer": "TITLE: Web form - target page\nMESSAGE: Received!",
        }
        trace = {
            "outputs": [page, done + "\n" + final],
            "page_states": [{"url": url}, {}],
        }
        result = grade(t, run, trace)
        self.assertTrue(result["passed"], result)
        self.assertEqual(
            (result["trigger_call"], result["first_evidence_call"]), (2, 2)
        )
        trace["outputs"][-1] = final  # A regular popup header records no current URL.
        self.assertFalse(grade(t, run, trace)["passed"])

    def test_ego_form_labels_are_siblings_of_one_control_in_the_same_container(self):
        t = TASKS["selenium-form-submit"]
        url = t["start_url"]
        done = "https://www.selenium.dev/selenium/web/submitted-form.html?my-text=budeul-qa&my-select=2&my-check=on&my-check=on"
        home = '[p1 "Web form" | space benchmark]\nroot\n  container\n    text "Text input"\n    textbox [ref=1, loc=css:input[name="my-text"]]\n  container\n    text "Password"\n    textbox [ref=2]\n  container\n    text "Dropdown (select)"\n    combobox [ref=7]\n      text "Open this select menu"\n  container\n    checkbox [ref=11]\n    text "Checked checkbox"\n  container\n    checkbox [ref=12]\n    text "Default checkbox"\n  button [ref=15]\n    text "Submit"'
        final = '[p1 "Web form - target page" | space benchmark]\nroot\n  heading\n    text "Form submitted"\n  text "Received!"'
        steps = [
            "await page.goto(startUrl); console.log(await page.snapshot());",
            """await page.fill('@1','budeul-qa'); await page.selectOption('@7',{label:'Two'}); const s=await page.evaluate(()=>({})); console.log(s);""",
            """await page.click('@12');console.log(await page.evaluate(()=>true));await page.click('@15');console.log(await page.snapshot());""",
        ]
        r = {
            "status": "completed",
            "calls": [{"tool": "ego_nodejs", "args": {"code": s}} for s in steps],
            "answer": "TITLE: Web form - target page\nMESSAGE: Received!",
        }
        trace = {
            "outputs": [home, home, final],
            "page_states": [{"url": url}, {"url": url}, {"url": done}],
        }
        v = grade(t, r, trace)
        self.assertTrue(v["passed"], v)
        self.assertEqual((v["trigger_call"], v["first_evidence_call"]), (3, 3))
        r["calls"][1]["args"]["code"] = steps[1].replace("@1", "@2")
        self.assertFalse(grade(t, r, trace)["passed"])
        r["calls"][1]["args"]["code"] = steps[1]
        r["calls"][2]["args"]["code"] = steps[2].replace("@12", "@11")
        self.assertFalse(grade(t, r, trace)["passed"])

    def test_yes24_real_format_switch_and_non_numeric_price_annotation(self):
        r = Recorded("yes24-select-edition").search(
            "소년이 온다", '- link "소년이 온다" [ref=e2]'
        )
        r.read(
            '- heading "소년이 온다"\n- link "국내도서"\n- link "한강"\n- link "창비"\n- row "판매가 | 13,500원"\n- link "eBook 12,000원 이동" [ref=e3]',
            "https://www.yes24.com/product/goods/10",
            [click("e2")],
        )
        r.pages[-1] = r.pages[-1].replace(
            '"fixture"', '"소년이 온다 | 한강 | 창비 - 예스24"'
        )
        r.read(
            '- heading "소년이 온다"\n- link "한강"\n- link "창비"\n- row "판매가 | 12,000원"',
            "https://www.yes24.com/product/goods/11",
            [click("e3")],
        )
        r.pages[-1] = r.pages[-1].replace(
            '"fixture"', '"[전자책] 소년이 온다 | 한강 | 창비 - 예스24"'
        )
        a = "PAPER_PRICE: 13,500원\nPAPER_PUBLISHER: 창비\nEBOOK_PRICE: 12,000원 (전자책 소장가)\nEBOOK_PUBLISHER: 창비"
        self.assertTrue(r.result(a)["passed"], r.result(a))
        self.assertFalse(
            r.result(a.replace("EBOOK_PUBLISHER: 창비", "EBOOK_PUBLISHER: 다른출판사"))[
                "passed"
            ]
        )

    def test_scalars_do_not_take_first_of_a_range(self):
        self.assertIsNone(scalar("1550 or 2500"))
        self.assertIsNone(scalar(","))
        self.assertIsNone(scalar("1,2원"))
        self.assertEqual(scalar("−300원"), -300)


if __name__ == "__main__":
    unittest.main()
