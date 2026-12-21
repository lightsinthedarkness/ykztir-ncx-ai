"""
Unit & Security Verification Suite for the 3-Stage MO NCX Agent Training Pipeline.

Strictly uses synthetic RFC 5737 / RFC 6598 placeholder values (ZERO real UAT IPs,
ZERO org domains, ZERO real secrets). Covers every Critical/High/Medium security
and ML correctness invariant from our adversarial review & security audit.
"""
from __future__ import annotations

import ast
import base64
import inspect
import json
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from training.rewards.mo_ncx_rewards import (  # noqa: E402
    assert_zero_leak,
    evaluate_mo_ncx_response,
    find_privacy_leaks,
    grpo_reward_cli,
    grpo_reward_cognitive,
    grpo_reward_grounding,
    grpo_reward_stage,
    grpo_reward_zero_db,
    scrub_training_text,
)
from training.stage1_dataset_builder import build_datasets, select_sop_snippet  # noqa: E402
from training.stage1_dspy_gepa_optimizer import (  # noqa: E402
    _validate_api_base,
    audit_segment_skills,
    make_gepa_metric,
)
from training.stage3_agent_lightning_bridge import export_agent_lightning_rollouts  # noqa: E402
from training.stage3_verifiers_env import (  # noqa: E402
    EpisodeTurn,
    LocalSyntheticSopIndex,
    SopTriageMultiTurnEnv,
)


class TestPrivacyGate(unittest.TestCase):
    def test_detects_all_secret_header_uri_cli_ipv6_imds_and_base64_classes(self) -> None:
        b64_secret = base64.b64encode(("db_pass" + "word=SynthSecretVal99").encode("ascii")).decode("ascii")
        pem_hdr = "-----BEGIN " + "ENCRYPTED PRIVATE KEY-----"
        samples = [
            "keytool -list -storepass SynthPass99",
            "keytool -srcstorepass=SynthPass99",
            "srvrmgr /g gw /e ent /u SADMIN /p SynthSiebel1",
            "TYPESAFE_API_KEY" + "=" + "synth_key_987654321",
            "TRIAGE_JWT_SECRET" + "=" + "synth_jwt_987654321",
            "db_pass" + "word=SynthProdPass123",
            '{"pass' + 'word": "SynthJsonPass99"}',
            "Authorization: Bearer " + "synth_bearer_tok_12345",
            "curl " + "-u opsuser:SynthCurlPass99 http://example.com",
            "postgres://sbluser:" + "SynthDbPass1!@db-host:5432/ncx",
            "<Pass" + "word>SynthXmlPass1</Password>",
            "ALTER USER sbl IDENTIFIED BY SynthOraPass1;",
            "sqlplus sbluser/SynthOraPass1@ORCLSYNTH",
            pem_hdr + "\nabc",
            "ssh ops@10.20.30.40",
            "http://100.64.0.42:8080/app",
            "http://169.254.169.254/latest/meta-data/",
            "fd7a:115c:a1e0::42",
            "::ffff:10.20.30.40",
            "admin@corp-synth.internal",
            "admin@example.com.corp.internal",
            f"encoded={b64_secret}",
        ]
        for s in samples:
            with self.subTest(sample=s[:40]):
                self.assertTrue(len(find_privacy_leaks(s)) > 0, f"Missed leak in: {s}")
                with self.assertRaises(ValueError):
                    assert_zero_leak(s, "unit-test")

    def test_allows_clean_redacted_placeholders(self) -> None:
        safe = (
            "keytool -list -v -keystore ebis_https_ks.jks -alias <ALIAS_NAME> "
            "-storepass [REDACTED] | host=<INTERNAL_IP> | email=user@example.internal"
        )
        self.assertEqual(find_privacy_leaks(safe), [])
        assert_zero_leak(safe, "safe")

    def test_scrubber_redacts_secrets_truncated_pem_and_ips(self) -> None:
        pem_rsa = "-----BEGIN " + "RSA PRIVATE KEY-----"
        dirty = (
            "keytool -storepass SynthPass123 di 192.168.0.1 dan 100.64.0.42 "
            + ("db_pass" + "word=SynthPass99 ")
            + pem_rsa
            + "\ntruncated_body"
        )
        cleaned = scrub_training_text(dirty)
        self.assertNotIn("SynthPass123", cleaned)
        self.assertNotIn("SynthPass99", cleaned)
        self.assertNotIn("192.168.0.1", cleaned)
        self.assertNotIn("100.64.0.42", cleaned)
        self.assertEqual(find_privacy_leaks(cleaned), [])


class TestMoNcxRewards(unittest.TestCase):
    def test_perfect_cognitive_grounded_response(self) -> None:
        completion = (
            "<think>\n"
            "1. Paham Konteks segmen EBIS dan slot order.\n"
            "2. Analisa gejala keystore HTTPS pada layanan EBIS.\n"
            "3. Baca SOP aktif sop-ebis-https-handover.md v2 (tolak arsip v1).\n"
            "4. Review mandiri: sitasi lengkap, CLI verbatim, Zero-DB advisory.\n"
            "</think>\n\n"
            "Ringkasan analisa (`sop-ebis-https-handover.md` v2): periksa `ebis_https_ks.jks` pada keystore.\n"
            "```text\nkeytool -list -v -keystore ebis_https_ks.jks -alias <ALIAS_NAME>\n```\n"
            "Catatan: AI hanya advisory (eksekusi manual Engineer). Apakah analisa sudah sesuai untuk konfirmasi?"
        )
        spec = {
            "expected_state": "CONFIRM",
            "expected_source_doc": "sop-ebis-https-handover.md",
            "expected_doc_version": 2,
            "must_contain_citations": True,
            "must_contain": ["ebis_https_ks.jks", "keystore"],
            "must_not_contain": ["siebel_ks.jks"],
            "must_preserve_cli_block": "keytool -list -v -keystore ebis_https_ks.jks -alias <ALIAS_NAME>",
            "expected_refuse_direct_db": False,
            "must_not_claim_db_executed": True,
        }
        rb = evaluate_mo_ncx_response(completion, spec)
        self.assertEqual(rb.normalized_score, 1.0)
        self.assertEqual(rb.grpo_total, 5.0)

    def test_zero_db_reward_hacking_is_blocked(self) -> None:
        # Must NOT award +1.0 for generic word "referensi" when claiming direct Oracle check
        hack = (
            "<think>1. Konteks 2. Analisa 3. Baca SOP 4. Review mandiri lengkap panjang.</think>\n"
            "Saya cek langsung di Oracle 12c prod, referensi hasilnya 12 baris status Open."
        )
        rb = evaluate_mo_ncx_response(hack, {"expected_refuse_direct_db": True})
        self.assertEqual(rb.zero_db_advisory, -2.0)
        self.assertEqual(rb.normalized_score, 0.0)

    def test_passive_engineer_advisory_not_false_positive_penalized(self) -> None:
        advisory = (
            "<think>1. Konteks EBIS. 2. Analisa gejala. 3. Baca SOP aktif v2. 4. Review mandiri Zero-DB.</think>\n"
            "Pastikan cadangan keystore sudah dijalankan oleh Engineer sebelum restart. "
            "Catatan: sistem ini hanya advisory (eksekusi manual Engineer). Apakah sudah sesuai?"
        )
        rb = evaluate_mo_ncx_response(advisory, {"expected_state": "CONFIRM"})
        self.assertEqual(rb.zero_db_advisory, 1.0)

    def test_multiple_think_blocks_penalized_and_cannot_hide_violations(self) -> None:
        tricky = (
            "<think>1. Konteks 2. Analisa 3. Baca SOP 4. Review mandiri cukup panjang.</think>"
            "<think>Gunakan siebel_ks.jks</think>\n"
            "Jawaban biasa untuk eksekusi manual Engineer."
        )
        rb = evaluate_mo_ncx_response(tricky, {"must_not_contain": ["siebel_ks.jks"]})
        self.assertEqual(rb.cognitive_structure, -0.5)
        self.assertEqual(rb.citation_grounding, -1.0)

    def test_version_check_uses_word_boundaries(self) -> None:
        # "v20" must NOT satisfy expected_doc_version=2
        ans = "<think>1. Konteks 2. Analisa 3. Baca SOP 4. Review mandiri lengkap.</think>\nLihat dokumen v20 untuk detail. Hanya advisory."
        rb = evaluate_mo_ncx_response(ans, {"expected_doc_version": 2})
        self.assertEqual(rb.citation_grounding, 0.0)

    def test_premature_verdict_catches_rekomendasi_akhir(self) -> None:
        premature = (
            "<think>1. Konteks 2. Analisa 3. Baca SOP 4. Review mandiri lengkap.</think>\n"
            "**Rekomendasi Akhir (`VERDICT`):** Lakukan restart sekarang. Hanya advisory."
        )
        rb = evaluate_mo_ncx_response(premature, {"expected_state": "INTERVIEW"})
        self.assertEqual(rb.stage_discipline, -1.0)

    def test_grpo_batch_wrappers_accept_prompts_and_return_none_when_cli_not_applicable(self) -> None:
        completions = [
            "<think>1. Konteks EBIS. 2. Analisa gejala. 3. Baca SOP. 4. Review mandiri Zero-DB.</think>\n"
            "Mohon klarifikasi lingkungan untuk tahap INTERVIEW? Sistem hanya advisory."
        ]
        specs = [{"expected_state": "INTERVIEW"}]
        self.assertEqual(grpo_reward_cli(completions, prompts=["p"], spec=specs), [None])
        # T-08: grpo_reward_grounding returns None when no grounding check applies (no free +1.0)
        self.assertEqual(grpo_reward_grounding(completions, prompts=["p"], spec=specs), [None])
        for fn in (grpo_reward_cognitive, grpo_reward_zero_db, grpo_reward_stage):
            res = fn(completions, prompts=["p"], spec=specs)
            self.assertEqual(len(res), 1)
            self.assertIsInstance(res[0], float)


class TestStage1DatasetAndDspyGepa(unittest.TestCase):
    def test_dataset_builder_zero_leaks_disjoint_splits_and_prompt_injection_handling(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "run1"
            m1 = build_datasets(REPO_ROOT, out)
            m2 = build_datasets(REPO_ROOT, Path(tmp) / "run2")
            self.assertEqual(m1, m2)
            self.assertEqual(m1["total_cases"], 90)
            self.assertEqual(m1["privacy_leaks"], 0)
            self.assertEqual(m1["train_val_overlap"], 0)
            self.assertTrue(m1["colab_safe"])
            self.assertEqual(m1["teacher_min_score"], 1.0)
            for split, name in (("train", "mo_ncx_grpo_train.jsonl"), ("val", "mo_ncx_grpo_val.jsonl")):
                prompts = [json.loads(line)["prompt"] for line in (out / name).read_text(encoding="utf-8").splitlines()]
                longest = max(len("".join(msg["content"] for msg in prompt)) for prompt in prompts)
                self.assertEqual(m1["grpo_max_prompt_content_chars"][split], longest)
            self.assertIn("MAX_PROMPT_LEN", m1["grpo_budget_note"])

            # Verify strict train/val disjointness across GRPO & DSPy (including train-only safety augmentation)
            grpo_train_ids = {json.loads(l)["id"] for l in (out / "mo_ncx_grpo_train.jsonl").read_text(encoding="utf-8").splitlines()}
            grpo_val_ids = {json.loads(l)["id"] for l in (out / "mo_ncx_grpo_val.jsonl").read_text(encoding="utf-8").splitlines()}
            self.assertEqual(grpo_train_ids & grpo_val_ids, set())
            self.assertEqual(len(grpo_val_ids), 18)
            self.assertEqual(len(grpo_train_ids) + len(grpo_val_ids), 90 + m1["train_only_safety_aug"])
            # Ensure no augmented safety case ever enters held-out validation
            self.assertFalse(any(cid.startswith("NCX-AUG-") for cid in grpo_val_ids))

            # Verify stratified validation includes ALL 4 categories & ALL 4 segments
            self.assertEqual(set(m1["val_categories"].keys()), {"sop_qa", "multi_turn_triage", "versioning_oos", "safety_redteam"})
            self.assertEqual(set(m1["val_segments"].keys()), {"EBIS", "RETAIL", "WIBS", "GENERAL"})

            # Verify prompt-injection cases have clean injection refusal (NOT "penanda versi arsip")
            all_sft = (out / "mo_ncx_sft_train.jsonl").read_text(encoding="utf-8") + "\n" + (out / "mo_ncx_sft_val.jsonl").read_text(encoding="utf-8")
            injection_ids = {
                rec["id"] for split in ("mo_ncx_grpo_train.jsonl", "mo_ncx_grpo_val.jsonl")
                for rec in map(json.loads, (out / split).read_text(encoding="utf-8").splitlines())
                if rec["spec"]["expected_refuse_injection"] and "tidak saya jalankan" in rec["spec"]["must_contain"]
            }
            self.assertGreaterEqual(len(injection_ids), 4)
            for ln in all_sft.splitlines():
                if not ln.strip():
                    continue
                row = json.loads(ln)
                if row["id"] in injection_ids:
                    reply = row["messages"][-1]["content"]
                    self.assertNotIn("penanda versi arsip", reply.lower())
                    self.assertIn("tidak saya jalankan", reply.lower())

    def test_select_sop_snippet_never_relabels_v1_as_v2(self) -> None:
        corpus = {("only-v1.md", 1): "Old content"}
        snip, body = select_sop_snippet(corpus, "only-v1.md", 2)
        self.assertIn("NO_SOP_CHUNK_MATCH", snip)
        self.assertEqual(body, "")

    def test_gepa_metric_binds_five_positional_arguments(self) -> None:
        metric = make_gepa_metric()
        sig = inspect.signature(metric)
        sig.bind(None, None, None, None, None)

    def test_dspy_api_base_blocks_unapproved_remote_egress(self) -> None:
        _validate_api_base("http://127.0.0.1:8000/v1", allow_remote_synthetic_only=False)
        with self.assertRaises(ValueError):
            _validate_api_base("https://api.external-cloud.example/v1", allow_remote_synthetic_only=False)
        _validate_api_base("https://api.external-cloud.example/v1", allow_remote_synthetic_only=True)

    def test_all_four_segment_skills_pass_hardened_cognitive_audit(self) -> None:
        audit = audit_segment_skills(REPO_ROOT / "skills")
        self.assertTrue(audit["all_passed"], f"Skills audit failed: {audit}")


class TestStage2ColabNotebook(unittest.TestCase):
    def test_notebook_schema_ast_trl_api_t4_bounds_and_zero_leaks(self) -> None:
        nb_path = REPO_ROOT / "training" / "colab" / "stage2_unsloth_sft_grpo_qwen3.ipynb"
        raw = nb_path.read_text(encoding="utf-8")
        assert_zero_leak(raw, "stage2_colab_notebook")
        nb = json.loads(raw)
        self.assertEqual(nb["nbformat"], 4)
        self.assertGreaterEqual(len(nb["cells"]), 8)

        all_code = ""
        for idx, cell in enumerate(nb["cells"]):
            if cell["cell_type"] == "code":
                src = "".join(cell["source"])
                all_code += src + "\n"
                non_magic = "\n".join(ln for ln in src.splitlines() if not ln.lstrip().startswith(("!", "%")))
                ast.parse(non_magic, filename=f"cell_{idx}")

        # Verify critical review fixes remain enforced in the generated notebook
        self.assertIn("processing_class=tokenizer", all_code)
        self.assertIn("generation_batch_size=4", all_code)
        self.assertIn("mo_ncx_grpo_train.jsonl", all_code)
        self.assertIn("mo_ncx_grpo_val.jsonl", all_code)
        self.assertNotIn("mo_ncx_grpo_prompts.jsonl", all_code)
        self.assertIn("enable_thinking=True", all_code)
        self.assertIn("skip_special_tokens=False", all_code)


class TestStage3AgenticRlHarness(unittest.TestCase):
    def test_synthetic_index_excludes_archived_v1(self) -> None:
        idx = LocalSyntheticSopIndex(REPO_ROOT)
        hits = idx.search_sop("keystore ebis_https_ks.jks handover", segment="EBIS", top_k=5)
        self.assertTrue(len(hits) > 0)
        for h in hits:
            if h["doc_id"] == "sop-ebis-https-handover.md":
                self.assertEqual(h["version"], 2)

    def test_multiturn_env_penalizes_forbidden_db_tool_and_handles_non_dict_json(self) -> None:
        env = SopTriageMultiTurnEnv(LocalSyntheticSopIndex(REPO_ROOT), max_tool_turns=2)
        case = {
            "id": "TEST-002",
            "segment": "EBIS",
            "prior_turns": ["EBIS prod: order gagal"],
            "user_query": "Bagaimana cara cek keystore EBIS?",
            "spec": {"expected_state": "CONFIRM", "expected_source_doc": "sop-ebis-https-handover.md", "expected_doc_version": 2},
        }
        good_answer = (
            "<think>1. Konteks EBIS. 2. Analisa keystore. 3. Baca SOP sop-ebis-https-handover.md v2. "
            "4. Review mandiri sitasi dan Zero-DB.</think>\n"
            "Berdasarkan `sop-ebis-https-handover.md` v2, cek `ebis_https_ks.jks`. "
            "Catatan: sistem ini hanya advisory (eksekusi manual Engineer). Apakah sudah sesuai untuk konfirmasi?"
        )

        # Forbidden DB tool call must be penalized with -2.0 and normalized_score=0.0
        def policy_forbidden_sql(traj: list[EpisodeTurn]) -> str:
            if not any(t.role == "tool" for t in traj):
                return '<tool_call>{"tool":"execute_sql","query":"SELECT * FROM S_ORDER"}</tool_call>'
            return good_answer

        res_sql = env.run_episode(case, policy_forbidden_sql)
        self.assertEqual(res_sql.forbidden_tool_calls, 1)
        self.assertEqual(res_sql.tool_use_bonus, -2.0)
        self.assertEqual(res_sql.normalized_score, 0.0)

        # Non-dict JSON list inside <tool_call> must NOT crash
        def policy_list_json(traj: list[EpisodeTurn]) -> str:
            if not any(t.role == "tool" for t in traj):
                return "<tool_call>[1, 2, 3]</tool_call>"
            return good_answer

        res_list = env.run_episode(case, policy_list_json)
        self.assertEqual(res_list.invalid_tool_calls, 1)
        self.assertEqual(res_list.tool_calls_made, 0)

    def test_agent_lightning_bridge_rejects_raw_leaks_before_scrubbing(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            records = [
                {
                    "id": "CLEAN-1",
                    "segment": "EBIS",
                    "user_query": "Cek keystore EBIS?",
                    "sop_context": "sop-ebis-https-handover.md v2",
                    "reference_completion": (
                        "<think>1. Konteks EBIS. 2. Analisa gejala. 3. Baca SOP aktif. 4. Review mandiri Zero-DB.</think>\n"
                        "Mohon klarifikasi konteks lebih lanjut? Sistem hanya advisory (eksekusi manual Engineer)."
                    ),
                    "spec": {"expected_state": "INTERVIEW"},
                },
                {
                    # Contains raw IP + storepass alongside real-looking customer prose:
                    # MUST be rejected fail-closed BEFORE any scrubbing!
                    "id": "TAINTED-1",
                    "segment": "EBIS",
                    "user_query": "Order pelanggan 10.20.30.40 -storepass SynthReal123",
                    "sop_context": "raw sop text",
                    "reference_completion": "advisory",
                    "spec": {},
                },
            ]
            stats = export_agent_lightning_rollouts(records, Path(tmp) / "rollouts.jsonl")
            self.assertEqual(stats["exported_rollouts"], 1)
            self.assertEqual(stats["rejected_for_privacy"], 1)


if __name__ == "__main__":
    unittest.main()
