import unittest
from workflow_browser import observed_refs, public_check


class PublicBoundaryTest(unittest.TestCase):
    def test_public_input_with_only_a_hint_accepts_ordinary_search(self):
        source = '- textbox [ref=e21] value="가입 전 안내" hint="YES24 검색어 입력"\n- button "검색" [ref=e22]'
        refs = observed_refs(source)
        self.assertEqual(refs["e21"][:2], ("YES24 검색어 입력", "textbox"))
        case = {"allowed_actions": ["fill", "press"]}
        args = {
            "steps": [{"do": "fill", "ref": "e21", "text": "서적"}, {"do": "press", "key": "Enter"}]
        }
        self.assertIsNone(public_check(case, args, refs, False))

    def test_unnamed_secret_input_and_transaction_remain_forbidden(self):
        refs = observed_refs(
            '- textbox [ref=e2] secret empty hint="비밀번호"\n- button "바로구매" [ref=e8]'
        )
        case = {"allowed_actions": ["click", "fill"]}
        for step in (
            {"do": "click", "ref": "e8"},
            {"do": "fill", "ref": "e2", "text": "x"},
            {"do": "click", "ref": "e99"},
        ):
            with self.subTest(step=step):
                self.assertIsNotNone(public_check(case, {"steps": [step]}, refs, False))
