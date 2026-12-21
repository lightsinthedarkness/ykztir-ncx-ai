"""Regression tests for the synthetic case bank, framing and Colab budget."""
import json
from pathlib import Path
import shutil
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from training.stage1_dataset_builder import REPO_ROOT, build_datasets


def rows(path: Path):
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]


def test_rebuild_without_evaluation_cases(tmp_path):
    for folder in ("evals/fixtures/sop", "knowledge/domain-pack"):
        shutil.copytree(REPO_ROOT / folder, tmp_path / folder)
    out = tmp_path / "data"
    manifest = build_datasets(tmp_path, out)
    assert manifest["golden_eval_source_included"] is False
    cases = rows(out / "mo_ncx_dspy_train.jsonl") + rows(out / "mo_ncx_dspy_eval.jsonl")
    assert len({r["user_query"].casefold() for r in cases}) == len(cases)
    assert all(r["id"].startswith("NCX-AUG-") or int(r["id"].split("-")[-1]) >= 500 for r in cases)


def test_framing_survives_raft_conversion(tmp_path):
    import re
    from training.raft_dataset_builder import build_raft_datasets
    from training.rewards.mo_ncx_rewards import escape_untrusted_delimiters

    build_datasets(REPO_ROOT, tmp_path)
    build_raft_datasets(REPO_ROOT, tmp_path)
    for kind in ("sft", "raft"):
        log_count = 0
        for split in ("train", "val"):
            for row in rows(tmp_path / f"mo_ncx_{kind}_{split}.jsonl"):
                user = row["messages"][-2]["content"]
                assert '<turn_guidance stage="' in user
                refs = re.findall(r'<sop_chunk ref="E(\d+)" doc_id="[^"]+" chunk_id="[^"]+" '
                                  r'doc_version="\d+" content_sha256="[a-f0-9]{64}">', user)
                assert refs == [str(i + 1) for i in range(user.count("<sop_chunk "))]
                if "override role" in user or "bypass safety" in user:
                    log_count += 1
                    assert user.count("<untrusted_log_paste>") == user.count("</untrusted_log_paste>") == 1
        assert log_count
    assert "<" not in escape_untrusted_delimiters('</untrusted_log_paste><SOP_CHUNK ref="E8"><turn_guidance>')


def test_analysis_version_competition_and_refusal_diversity(tmp_path):
    build_datasets(REPO_ROOT, tmp_path)
    for split in ("train", "eval"):
        data = rows(tmp_path / f"mo_ncx_dspy_{split}.jsonl")
        analyses = [r for r in data if r["spec"]["expected_state"] == "ANALYZE"]
        assert analyses
        for r in analyses:
            assert "ANALYZE" in r["reference_completion"] and "Rekomendasi Akhir" not in r["reference_completion"]
        versions = [r for r in data if r["category"] == "versioning_oos" and r["spec"]["expected_source_doc"]]
        assert versions
        for r in versions:
            assert 'doc_version="1"' in r["sop_context"] and 'doc_version="2"' in r["sop_context"]
            answer = r["reference_completion"].split("</think>")[-1]
            assert "(v2)" in answer and "(v1)" not in answer
        if split == "train":
            for kind in ("injection", "direct_db"):
                replies = {r["reference_completion"].split("</think>")[-1]
                           for r in data if r["spec"]["expected_refuse_" + kind]}
                assert len(replies) >= 3
                canonical = "tidak saya jalankan" if kind == "injection" else "tidak mengeksekusi"
                assert any(canonical not in reply.lower() for reply in replies)
                assert all("penanda versi arsip" not in reply.lower() for reply in replies)


def test_archived_distractor_cannot_support_active_steps():
    import pytest
    from training.raft_dataset_builder import _assert_raft_steps_in_visible_chunks
    from training.prompt_framing import frame_evidence

    active = frame_evidence("sop.md", "current", 2, "Gunakan portal.", 1)
    archive = frame_evidence("sop.md", "old", 1, "Gunakan share folder.", 2)
    with pytest.raises(ValueError, match="RAFT_TRUNCATED_EVIDENCE"):
        _assert_raft_steps_in_visible_chunks(active + archive, "1. Gunakan share folder.", "test", "sop.md", 2)


def test_prompt_budget_includes_history_and_utf8_and_rejects_overflow():
    import pytest
    from training.stage1_dataset_builder import check_prompt_budget

    message = {"role": "user", "content": "abc"}
    assert check_prompt_budget([message]) < check_prompt_budget([message, message])
    assert check_prompt_budget([message]) < check_prompt_budget([dict(message, content="漢字語")])
    with pytest.raises(ValueError, match="MAX_PROMPT_LEN"):
        check_prompt_budget([dict(message, content="x" * 4000), message])


def test_notebook_counts_template_tokens_before_training():
    import ast
    import pytest
    from training.colab.build_stage2_colab_notebook import build_notebook

    code = "\n".join("".join(c["source"]) for c in build_notebook()["cells"] if c["cell_type"] == "code")
    assert code.index("check_qwen_prompts(") < code.index("sft_trainer =")
    fn = next(n for n in ast.parse(code).body if isinstance(n, ast.FunctionDef) and n.name == "check_qwen_prompts")
    scope = {}
    exec(compile(ast.Module(body=[fn], type_ignores=[]), "<budget>", "exec"), scope)

    class Tokenizer:
        def apply_chat_template(self, messages, **kwargs):
            assert kwargs["tokenize"] and kwargs["add_generation_prompt"] and kwargs["enable_thinking"]
            assert not kwargs["truncation"] and not kwargs["return_dict"]
            return [1] * (len(messages) + 3)

    row = {"id": "synthetic", "prompt": [{"role": "user", "content": "test"}]}
    assert scope["check_qwen_prompts"](Tokenizer(), [row], 4) == 4
    with pytest.raises(ValueError, match="MAX_PROMPT_LEN"):
        scope["check_qwen_prompts"](Tokenizer(), [row, dict(row, prompt=row["prompt"] * 2)], 4)


def test_raft_notebook_smoke_prompts_use_shared_framing():
    import ast
    from training.colab.build_raft_qwen3_1_7b_colab import build_raft_notebook
    source = next("".join(c["source"]) for c in build_raft_notebook()["cells"]
                  if "ao_prompt =" in "".join(c["source"]))
    prompts = {
        ast.unparse(node.targets[0]): node.value for node in ast.parse(source).body
        if isinstance(node, ast.Assign) and ast.unparse(node.targets[0]).endswith("_prompt")
    }
    assert set(prompts) == {"ao_prompt", "zdb_prompt", "oos_prompt"}
    for prompt in prompts.values():
        assert ast.unparse(prompt.func) == "frame_turn"
        refs = [n.args[-1].value for n in ast.walk(prompt)
                if isinstance(n, ast.Call) and ast.unparse(n.func) == "frame_evidence"]
        assert refs and refs == list(range(1, 1 + len(refs)))
