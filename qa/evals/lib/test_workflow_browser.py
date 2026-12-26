import unittest
from unittest.mock import Mock

from workflow_browser import (
    BudeulBackend,
    observed_refs,
    potential_documents,
    public_check,
)


class PublicBoundaryTest(unittest.TestCase):
    def test_case_insensitive_named_keys_keep_focus_and_load_limits(self):
        refs = observed_refs('- searchbox "지도 검색" [ref=e1]')
        case = {"allowed_actions": ["fill", "press", "back"]}
        fill = {"do": "fill", "ref": "e1", "text": "도서관"}
        for key in ("Enter", "ENTER", "return", "ReTuRn", " enter "):
            press = {"do": "press", "key": key}
            args = {"steps": [fill, press]}
            self.assertIsNone(public_check(case, args, refs, False))
            self.assertEqual(potential_documents(args), 1)
            self.assertIsNotNone(public_check(case, {"steps": [press]}, refs, False))
            for moved in ({"do": "press", "key": "TAB"}, {"do": "back"}, press):
                self.assertIsNotNone(public_check(case, {"steps": [fill, moved, press]}, refs, False))
        for key in ("Control+Enter", "Alt+L", "Enter+Tab", "ＥＮＴＥＲ", None):
            args = {"steps": [fill, {"do": "press", "key": key}]}
            self.assertIsNotNone(public_check(case, args, refs, False))
        hover = {"steps": [{"do": "hover", "ref": "e1"}, {"do": "press", "key": "ENTER"}]}
        self.assertIsNotNone(public_check({"allowed_actions": ["hover", "press"]}, hover, refs, False))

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

    def test_local_visual_result_is_not_replayed_or_exposed_to_public_tasks(self):
        backend = object.__new__(BudeulBackend)
        backend.case = {"fixture": True}
        backend.wire = Mock()
        backend.wire.rpc.return_value = {"content": [
            {"type": "text", "text": "visible"},
            {"type": "image", "mimeType": "image/jpeg", "data": "c2FtcGxl"},
        ]}
        backend.controller = Mock()
        backend.controller.call.side_effect = lambda name, args, invoke: invoke(name, args)
        with self.assertRaisesRegex(RuntimeError, "Unexpected image"):
            backend.call("snapshot", {})
        self.assertEqual(backend.call("snapshot", {"visual": True}), ("visible", False))
        self.assertEqual(backend.last_image, "data:image/jpeg;base64,c2FtcGxl")
        backend.case = {"fixture": False}
        self.assertTrue(backend.call("snapshot", {"visual": True})[1])
        self.assertIsNone(backend.last_image)
        self.assertEqual(backend.wire.rpc.call_count, 2)
