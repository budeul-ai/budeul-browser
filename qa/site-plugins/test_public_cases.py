"""Selection and evidence checks for the opt-in public smoke tests."""

from contextlib import redirect_stdout
from io import StringIO
import unittest

from map_cases import BY_KEY, BY_QUERY, CASES
from public_cases import MAP_QUERY, STATION, check_detail, compare_places, limit, selected


class MapCases(unittest.TestCase):
    def setUp(self):
        self.rows = [
            {"item_id": f"place_{i}", "label": f"가게 {i}호점", "category": "일본식라면"}
            for i in range(5)
        ]
        self.decoy = {"item_id": "place_9", "label": "라멘 주점", "category": "이자카야"}

    def test_walk_and_price_must_match_each_place_in_order(self):
        details = [
            dict(row, status="ok", address="길 10", verified_by="place_path_frame_match",
                 walk=dict(verified_by="walking_route", distance_m=230, duration_min=3, truncated=False,
                           steps=["역 1번 출구"], to=row["label"], **{"from": STATION}),
                 menu=[dict(name="소바", price_krw=9000)])
            for row in self.rows[:4]
        ]
        def run(*args):
            self.assertEqual(args[2:6], tuple(r["item_id"] for r in self.rows[:4]))
            self.assertEqual(args[-3:], ("--menu", "--walk-from", STATION))
            return dict(items=details, status="ok")

        with redirect_stdout(StringIO()):
            compare_places(self.rows, run)
            first = details[0]
            for wrong in (details[1], dict(walk=details[1]["walk"]), dict(walk=None), dict(menu=[]),
                          dict(menu=[dict(name="소바", price_krw=True)]), dict(status="partial")):
                details[0] = {**first, **wrong}
                with self.assertRaises(SystemExit):
                    compare_places(self.rows, run)

    def test_category_not_substring_and_at_most_four_details(self):
        self.assertEqual(limit(MAP_QUERY), "10")
        for rows in (self.rows, self.rows[::-1]):
            self.assertEqual(selected(MAP_QUERY, [self.decoy, *rows]), rows[:4])
        self.assertEqual(selected("노들섬", self.rows), self.rows[:1])
        self.assertEqual(selected("정자역 회식", self.rows), [])

    def test_every_comparison_uses_its_own_category_and_full_station(self):
        self.assertEqual(len(CASES), len(BY_KEY))
        self.assertEqual(len(CASES), len(BY_QUERY))
        for case in CASES:
            with self.subTest(case=case.key), redirect_stdout(StringIO()):
                rows = [dict(r, category=case.category) for r in self.rows]
                decoy = dict(self.decoy, category=case.category + "점")
                self.assertEqual(limit(case.query), "10")
                self.assertEqual(selected(case.query, [decoy, *rows]), rows[:4])
                items = [
                    dict(r, status="ok", address="다른시 1", verified_by="place_path_frame_match",
                         walk=dict(verified_by="walking_route", steps=["직진"], to=r["label"],
                                   distance_m=998, duration_min=15, truncated=False, **{"from": case.station}),
                         menu=[dict(name="오늘의 메뉴", price_krw=10000)])
                    for r in rows[:4]
                ]

                def run(*args):
                    self.assertEqual(args[2:6], tuple(r["item_id"] for r in rows[:4]))
                    self.assertEqual(args[-3:], ("--menu", "--walk-from", case.station))
                    return dict(status="ok", items=items)

                compare_places([decoy, *rows], run, case.query)
                items[0]["walk"]["from"] = case.station.split()[0]
                with self.assertRaises(SystemExit):
                    compare_places(rows, run, case.query)

    def test_duplicate_ids_and_too_few_matches_are_inconclusive(self):
        only = self.rows[0]
        for rows in ([only, self.decoy], [only, only], []):
            with self.subTest(rows=rows), redirect_stdout(StringIO()), self.assertRaises(SystemExit):
                selected(MAP_QUERY, rows)

    def test_a_matching_id_alone_cannot_pass_detail_verification(self):
        item = self.rows[0]
        data = dict(item, status="ok", address="예시로 10", verified_by="place_path_frame_match")
        check_detail("navermap", item, data)
        for invalid in (dict(status="detail_mismatch"), dict(item_id="place_1"),
                        dict(label="다른 지점"), dict(category="한식"), dict(address=None), dict(verified_by=None)):
            with self.subTest(invalid=invalid), redirect_stdout(StringIO()), self.assertRaises(SystemExit):
                check_detail("navermap", item, {**data, **invalid})
