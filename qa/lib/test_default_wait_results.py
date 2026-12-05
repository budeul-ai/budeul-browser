import unittest

from default_wait_results import first_read
from ego_benchmark_tasks import TASKS, judge


class ReadAfterActionTest(unittest.TestCase):
    @staticmethod
    def call(tool, args, start=0):
        return {"tool": tool, "args": args, "start_s": start, "wall_s": .2, "error": False,
                "review": {"decision": "approve"}}

    def test_later_read_does_not_replace_stale_action_output(self):
        args = [{"steps": [{"do": "goto", "url": TASKS["search-silent"]["url"]}]},
                {"steps": [{"do": "click", "ref": "e4"}]}, {}]
        record = {"calls": [self.call(n, a, i) for i, (n, a) in enumerate(zip(("act", "act", "snapshot"), args))]}
        outputs = ['[view] 0-713\n- button "검색" [ref=e4]',
                   '1 click e4 ok\n[view] 0-713\n- status "검색을 기다립니다"',
                   '[view] 0-713\n- status "검색 완료 · 3건"\n- listitem 서쪽 정원']
        r = first_read("search-silent", record, outputs)
        self.assertEqual((r["trigger_call"], r["first_post_action_read"], r["first_ready_read"]), (2, 2, 3))
        self.assertEqual(r["first_read_state"], "initial")
        self.assertFalse(r["first_read_contains_answer"])
        self.assertFalse(r["first_read_nodeul_until"])

    def test_ready_signal_without_the_first_item_is_not_a_complete_read(self):
        calls = [self.call("act", {"steps": [{"do": "press", "key": "Enter"}]})]
        outputs = ['1 press Enter ok\n[browser] tab t1\n[view] 0-713\n- status "검색 완료 · 3건"']
        r = first_read("search-silent", {"calls": calls}, outputs)
        self.assertEqual(r["first_read_state"], "ready")
        self.assertFalse(r["first_read_contains_answer"])

    def test_predicate_quoted_in_failed_receipt_is_not_page_evidence(self):
        calls = [self.call("act", {"steps": [{"do": "press", "key": "Enter"}], "until": {"text": "검색 완료"}})]
        outputs = ['1 press Enter ok\n[until] failed: timeout: 검색 완료\n'
                   '[browser] tab t1\n[view] 0-713\n- status "검색을 기다립니다"']
        r = first_read("search-silent", {"calls": calls}, outputs)
        self.assertEqual(r["first_read_state"], "initial")
        self.assertTrue(r["first_read_nodeul_until"])

    def test_find_query_and_failed_receipt_do_not_ground_the_answer(self):
        outputs = ['[find] 0 matches for "서쪽 정원 3건"', '[act] failed waiting for 서쪽 정원 3건',
                   '[judge witness]\n검색 완료 · 3건 서쪽 정원']
        self.assertFalse(judge(TASKS["search-silent"], '서쪽 정원, 총 3건', [], outputs)["grounded"])

    def test_count_can_be_grounded_by_a_complete_model_visible_list(self):
        outputs = ['- listitem 서쪽 정원\n- listitem 물빛 책방\n- listitem 저녁 마루',
                   '[judge witness]\n검색 완료 · 3건 서쪽 정원']
        self.assertTrue(judge(TASKS["search-silent"], '서쪽 정원, 세 곳입니다.', [], outputs)["passed"])
        self.assertFalse(judge(TASKS["search-silent"], '서쪽 정원', [], outputs)["passed"])

    def test_witness_cannot_ground_unread_search_answer(self):
        viewed = ['검색을 기다립니다', '[judge witness]\n검색 완료 · 3건 서쪽 정원']
        self.assertFalse(judge(TASKS["search-silent"], '서쪽 정원, 총 3건', [], viewed)["passed"])

    def test_a_read_before_the_click_is_not_the_first_post_action_read(self):
        calls = [self.call("ego_nodejs", {"code": "console.log(await page.snapshot()); await page.click('button')"}),
                 self.call("ego_nodejs", {"code": "console.log(await page.snapshot())"}, 1)]
        r = first_read("search-silent", {"calls": calls},
                       ["검색을 기다립니다", "검색 완료 · 3건 서쪽 정원"])
        self.assertEqual((r["trigger_call"], r["first_post_action_read"], r["first_read_state"]), (1, 2, "ready"))


if __name__ == "__main__":
    unittest.main()
