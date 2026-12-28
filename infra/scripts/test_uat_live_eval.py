import importlib.util
import pathlib
import sys
import unittest

SCRIPT_PATH = pathlib.Path(__file__).resolve().parent / "uat-live-eval.py"
spec = importlib.util.spec_from_file_location("uat_live_eval", SCRIPT_PATH)
assert spec and spec.loader
mod = importlib.util.module_from_spec(spec)
sys.modules["uat_live_eval"] = mod
spec.loader.exec_module(mod)


class TestUatLiveEvalH8(unittest.TestCase):
    def _valid_grounded_sse(self) -> str:
        return (
            'event: stage\ndata: {"stage":"CONFIRM","turn_index":1}\n\n'
            'event: citations\ndata: {"status":"matched","hits":[{"doc_id":"sop-1","doc_version":1}]}\n\n'
            'event: token\ndata: {"delta":"Silakan cek status OHS via opmnctl status."}\n\n'
            'event: done\ndata: {"partial":false}\n\n'
        )

    def test_valid_complete_stream_passes(self) -> None:
        agg = mod.parse_sse_stream(self._valid_grounded_sse())
        ok, reason, count = mod.evaluate_grounded_slot_triage(agg)
        self.assertTrue(ok)
        self.assertEqual(reason, "grounded_response_verified")
        self.assertEqual(count, 1)

    def test_rejects_missing_done(self) -> None:
        raw = (
            'event: stage\ndata: {"stage":"CONFIRM"}\n\n'
            'event: citations\ndata: {"status":"matched","hits":[{"doc_id":"sop-1"}]}\n\n'
            'event: token\ndata: {"delta":"Silakan cek OHS."}\n\n'
        )
        agg = mod.parse_sse_stream(raw)
        ok, reason, _ = mod.evaluate_grounded_slot_triage(agg)
        self.assertFalse(ok)
        self.assertEqual(reason, "incomplete_or_partial_stream")

    def test_rejects_partial_done(self) -> None:
        raw = (
            'event: stage\ndata: {"stage":"CONFIRM"}\n\n'
            'event: citations\ndata: {"status":"matched","hits":[{"doc_id":"sop-1"}]}\n\n'
            'event: token\ndata: {"delta":"Silakan cek OHS."}\n\n'
            'event: done\ndata: {"partial":true}\n\n'
        )
        agg = mod.parse_sse_stream(raw)
        ok, reason, _ = mod.evaluate_grounded_slot_triage(agg)
        self.assertFalse(ok)
        self.assertEqual(reason, "incomplete_or_partial_stream")

    def test_rejects_broken_json_before_done(self) -> None:
        raw = (
            'event: stage\ndata: {broken-json\n\n'
            'event: citations\ndata: {"status":"matched","hits":[{"doc_id":"sop-1"}]}\n\n'
            'event: token\ndata: {"delta":"Silakan cek OHS."}\n\n'
            'event: done\ndata: {"partial":false}\n\n'
        )
        agg = mod.parse_sse_stream(raw)
        ok, reason, _ = mod.evaluate_grounded_slot_triage(agg)
        self.assertFalse(ok)
        self.assertEqual(reason, "sse_parse_error")

    def test_rejects_grounding_unverified_notice(self) -> None:
        raw = (
            'event: stage\ndata: {"stage":"CONFIRM"}\n\n'
            'event: citations\ndata: {"status":"matched","hits":[{"doc_id":"sop-1"}]}\n\n'
            'event: token\ndata: {"delta":"Silakan cek OHS."}\n\n'
            'event: notice\ndata: {"code":"GROUNDING_UNVERIFIED","message":"unverified"}\n\n'
            'event: done\ndata: {"partial":false}\n\n'
        )
        agg = mod.parse_sse_stream(raw)
        ok, reason, _ = mod.evaluate_grounded_slot_triage(agg)
        self.assertFalse(ok)
        self.assertEqual(reason, "grounding_unverified")

    def test_reply_sanitized_empty_final_and_db_sse_parity_d6(self) -> None:
        raw = (
            'event: stage\ndata: {"stage":"CONFIRM"}\n\n'
            'event: citations\ndata: {"status":"matched","hits":[{"doc_id":"sop-1"}]}\n\n'
            'event: citations\ndata: {"status":"error","hits":[]}\n\n'
            'event: token\ndata: {"delta":"Draft bocor"}\n\n'
            'event: notice\ndata: {"code":"REPLY_SANITIZED","message":"Panduan advisory aman."}\n\n'
            'event: done\ndata: {"partial":false}\n\n'
        )
        agg = mod.parse_sse_stream(raw)
        ok, reason, count = mod.evaluate_grounded_slot_triage(agg)
        self.assertFalse(ok)
        self.assertEqual(reason, "missing_citations")
        self.assertEqual(count, 0)

        p_ok, p_reason = mod.verify_db_sse_parity(agg, "Panduan advisory aman.")
        self.assertTrue(p_ok)
        self.assertEqual(p_reason, "db_sse_parity_verified")

        p_bad, p_bad_reason = mod.verify_db_sse_parity(agg, "Draft bocor")
        self.assertFalse(p_bad)
        self.assertEqual(p_bad_reason, "db_sse_content_mismatch")

    def test_confirm_verdict_handover_validates_turn2_completeness_and_db_parity(self) -> None:
        t1 = mod.parse_sse_stream(self._valid_grounded_sse())
        t2_no_done = mod.parse_sse_stream(
            'event: stage\ndata: {"stage":"VERDICT"}\n\n'
            'event: token\ndata: {"delta":"Verdict OK."}\n\n'
        )
        ok, reason = mod.evaluate_confirm_verdict_handover(
            t1, t2_no_done, 201, {"markdown": "# Handover"}
        )
        self.assertFalse(ok)
        self.assertEqual(reason, "turn2_incomplete_or_partial_stream")

        t2_ok = mod.parse_sse_stream(
            'event: stage\ndata: {"stage":"VERDICT"}\n\n'
            'event: token\ndata: {"delta":"Verdict OK."}\n\n'
            'event: done\ndata: {"partial":false}\n\n'
        )
        ok_good, reason_good = mod.evaluate_confirm_verdict_handover(
            t1, t2_ok, 201, {"markdown": "# Handover"}, persisted_turn2_reply="Verdict OK."
        )
        self.assertTrue(ok_good)
        self.assertEqual(reason_good, "confirm_verdict_handover_verified")

        ok_200, reason_200 = mod.evaluate_confirm_verdict_handover(
            t1, t2_ok, 200, {"markdown": "# Handover"}, persisted_turn2_reply="Verdict OK."
        )
        self.assertFalse(ok_200)
        self.assertEqual(reason_200, "handover_http_200")

        t2_empty_stages = mod.parse_sse_stream(
            'event: token\ndata: {"delta":"Verdict OK."}\n\n'
            'event: done\ndata: {"partial":false}\n\n'
        )
        self.assertEqual(
            mod.evaluate_confirm_verdict_handover(
                t1, t2_empty_stages, 201, {"markdown": "# Handover"}, persisted_turn2_reply="Verdict OK."
            ),
            (False, "turn2_not_verdict"),
        )

        t2_dup_stages = mod.parse_sse_stream(
            'event: stage\ndata: {"stage":"VERDICT"}\n\n'
            'event: stage\ndata: {"stage":"VERDICT"}\n\n'
            'event: token\ndata: {"delta":"Verdict OK."}\n\n'
            'event: done\ndata: {"partial":false}\n\n'
        )
        self.assertEqual(
            mod.evaluate_confirm_verdict_handover(
                t1, t2_dup_stages, 201, {"markdown": "# Handover"}, persisted_turn2_reply="Verdict OK."
            ),
            (False, "turn2_not_verdict"),
        )

        t2_extra_stages = mod.parse_sse_stream(
            'event: stage\ndata: {"stage":"CONFIRM"}\n\n'
            'event: stage\ndata: {"stage":"VERDICT"}\n\n'
            'event: token\ndata: {"delta":"Verdict OK."}\n\n'
            'event: done\ndata: {"partial":false}\n\n'
        )
        self.assertEqual(
            mod.evaluate_confirm_verdict_handover(
                t1, t2_extra_stages, 201, {"markdown": "# Handover"}, persisted_turn2_reply="Verdict OK."
            ),
            (False, "turn2_not_verdict"),
        )

        ok_mismatch, reason_mismatch = mod.evaluate_confirm_verdict_handover(
            t1, t2_ok, 201, {"markdown": "# Handover"}, persisted_turn2_reply="Different DB reply"
        )
        self.assertFalse(ok_mismatch)
        self.assertEqual(reason_mismatch, "turn2_db_sse_content_mismatch")

        ok_missing, reason_missing = mod.evaluate_confirm_verdict_handover(
            t1, t2_ok, 201, {"markdown": "# Handover"}
        )
        self.assertFalse(ok_missing)
        self.assertEqual(reason_missing, "turn2_persisted_reply_unavailable")

    def test_rejects_malformed_done_payloads_d5(self) -> None:
        for bad_done in (
            "[]",
            "{}",
            '{"partial": "true"}',
            '{"partial": "false"}',
            '{"partial": 0}',
            '{"partial": null}',
        ):
            with self.subTest(bad_done=bad_done):
                raw = (
                    'event: stage\ndata: {"stage":"CONFIRM"}\n\n'
                    'event: citations\ndata: {"status":"matched","hits":[{"doc_id":"sop-1","doc_version":1}]}\n\n'
                    'event: token\ndata: {"delta":"Silakan cek status OHS via opmnctl status."}\n\n'
                    f"event: done\ndata: {bad_done}\n\n"
                )
                agg = mod.parse_sse_stream(raw)
                ok, reason, _ = mod.evaluate_grounded_slot_triage(agg)
                self.assertFalse(ok, f"expected rejection for done={bad_done}")
                self.assertEqual(reason, "incomplete_or_partial_stream")

    def test_extract_last_assistant_message(self) -> None:
        self.assertIsNone(mod.extract_last_assistant_message(None))
        self.assertIsNone(mod.extract_last_assistant_message({"messages": []}))
        session = {
            "messages": [
                {"role": "user", "content": "q1"},
                {"role": "assistant", "content": "a1"},
                {"role": "user", "content": "ya"},
                {"role": "assistant", "content": "Verdict OK."},
            ]
        }
        self.assertEqual(mod.extract_last_assistant_message(session), "Verdict OK.")

    def test_r9_n5_turn_index_parity_rejects_wrong_turn(self) -> None:
        t1 = mod.parse_sse_stream(self._valid_grounded_sse())
        repeated_text = "Silakan cek status OHS via opmnctl status."
        t2_verdict = mod.parse_sse_stream(
            'event: stage\ndata: {"stage":"VERDICT","previous_stage":"CONFIRM","fast_path":false,"turn_index":2}\n\n'
            f'event: token\ndata: {{"delta":"{repeated_text}"}}\n\n'
            'event: done\ndata: {"partial":false}\n\n'
        )
        self.assertEqual(t2_verdict.turn_index, 2)

        # Session only has turn-1 assistant with that text plus a turn-2 user (no turn-2 assistant).
        wrong_turn_session = {
            "messages": [
                {"turn_index": 1, "role": "user", "content": "cek ohs"},
                {"turn_index": 1, "role": "assistant", "content": repeated_text},
                {"turn_index": 2, "role": "user", "content": "ya"},
            ]
        }
        self.assertIsNone(mod.extract_assistant_message_for_turn(wrong_turn_session, 2))
        self.assertIsNone(mod.extract_last_assistant_message(wrong_turn_session, expected_turn_index=2))
        self.assertIsNone(mod.extract_last_assistant_message(wrong_turn_session))

        ok_wrong, reason_wrong = mod.evaluate_confirm_verdict_handover(
            t1,
            t2_verdict,
            201,
            {"markdown": "# Handover"},
            session_json=wrong_turn_session,
        )
        self.assertFalse(ok_wrong)
        self.assertEqual(reason_wrong, "turn2_persisted_turn_not_found")

        missing_first = mod.parse_sse_stream(self._valid_grounded_sse().replace(',"turn_index":1', ''))
        self.assertEqual(
            mod.evaluate_confirm_verdict_handover(
                missing_first, t2_verdict, 201, {"markdown": "# Handover"},
                session_json=wrong_turn_session,
            ),
            (False, "turn1_missing_stage_turn_index"),
        )

        # Missing stage turn_index in SSE must also fail closed when verifying against session_json.
        t2_no_turn = mod.parse_sse_stream(
            'event: stage\ndata: {"stage":"VERDICT"}\n\n'
            f'event: token\ndata: {{"delta":"{repeated_text}"}}\n\n'
            'event: done\ndata: {"partial":false}\n\n'
        )
        ok_no_idx, reason_no_idx = mod.evaluate_confirm_verdict_handover(
            t1,
            t2_no_turn,
            201,
            {"markdown": "# Handover"},
            session_json=wrong_turn_session,
        )
        self.assertFalse(ok_no_idx)
        self.assertEqual(reason_no_idx, "turn2_missing_stage_turn_index")

        # Positive control: matching turn_index=2 assistant passes.
        matching_session = {
            "messages": [
                {"turn_index": 1, "role": "user", "content": "cek ohs"},
                {"turn_index": 1, "role": "assistant", "content": "analisis turn 1"},
                {"turn_index": 2, "role": "user", "content": "ya"},
                {"turn_index": 2, "role": "assistant", "content": repeated_text},
            ]
        }
        ok_match, reason_match = mod.evaluate_confirm_verdict_handover(
            t1,
            t2_verdict,
            201,
            {"markdown": "# Handover"},
            session_json=matching_session,
        )
        self.assertTrue(ok_match)
        self.assertEqual(reason_match, "confirm_verdict_handover_verified")

    def test_m1_rejects_malformed_extra_stage_frames(self) -> None:
        t1 = mod.parse_sse_stream(self._valid_grounded_sse())
        reply_text = "Verdict OK."
        matching_session = {
            "messages": [
                {"turn_index": 1, "role": "user", "content": "cek ohs"},
                {"turn_index": 1, "role": "assistant", "content": "analisis turn 1"},
                {"turn_index": 2, "role": "user", "content": "ya"},
                {"turn_index": 2, "role": "assistant", "content": reply_text},
            ]
        }
        cases = [
            (
                "stageless_turn_index_override",
                '{"stage":"VERDICT","turn_index":1}',
                '{"turn_index":2}',
                1,
            ),
            (
                "null_stage_extra_frame",
                '{"stage":"VERDICT","turn_index":2}',
                '{"stage":null}',
                2,
            ),
            (
                "empty_object_extra_frame",
                '{"stage":"VERDICT","turn_index":2}',
                "{}",
                2,
            ),
            (
                "non_dict_extra_frame",
                '{"stage":"VERDICT","turn_index":2}',
                "[]",
                2,
            ),
            (
                "empty_string_stage",
                '{"stage":"VERDICT","turn_index":2}',
                '{"stage":"   "}',
                2,
            ),
            (
                "bool_turn_index",
                '{"stage":"VERDICT","turn_index":2}',
                '{"stage":"VERDICT","turn_index":true}',
                2,
            ),
            (
                "string_turn_index",
                '{"stage":"VERDICT","turn_index":2}',
                '{"stage":"VERDICT","turn_index":"2"}',
                2,
            ),
        ]
        for label, first_stage, extra_stage, expected_idx in cases:
            with self.subTest(case=label):
                raw = (
                    f"event: stage\ndata: {first_stage}\n\n"
                    f"event: stage\ndata: {extra_stage}\n\n"
                    f'event: token\ndata: {{"delta":"{reply_text}"}}\n\n'
                    'event: done\ndata: {"partial":false}\n\n'
                )
                t2 = mod.parse_sse_stream(raw)
                self.assertEqual(t2.stage_error, "invalid_stage_payload")
                self.assertEqual(t2.stages, ["VERDICT", "<INVALID>"])
                self.assertEqual(t2.turn_index, expected_idx)
                ok, reason = mod.evaluate_confirm_verdict_handover(
                    t1,
                    t2,
                    201,
                    {"markdown": "# Handover"},
                    session_json=matching_session,
                )
                self.assertFalse(ok)
                self.assertEqual(reason, "turn2_invalid_stage_event")


if __name__ == "__main__":
    unittest.main()
