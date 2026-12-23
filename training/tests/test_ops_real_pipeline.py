"""
Comprehensive Pytest Verification Suite for Real-Ops (`ncx ops`) Runbooks,
Isolated Training Datasets (`training/ops_real/`), and Updated Colab Builders.
"""
from __future__ import annotations

import ast
import json
import re
import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from training.ops_real.build_ops_training_datasets import (  # noqa: E402
    EVAL_KEYS,
    JSONL_EXT,
    RUNBOOKS_DIR,
    TRAIN_KEYS,
    build_ops_datasets,
)
from training.ops_real.extract_telegram_ops import (  # noqa: E402
    assert_zero_pii_and_secrets,
    audit_zero_pii_and_secrets,
    scrub_telegram_text,
)
from training.raft_dataset_builder import FORBIDDEN_ASSISTANT_TAGS  # noqa: E402

OPS_CORPUS_ROOT = REPO_ROOT / "training" / "ops_real" / "data"
DATASET_STEMS = (
    "bgem3_ops_train",
    "bgem3_ops_eval",
    "raft_ops_train",
    "raft_ops_val",
    "sft_ops_train",
    "sft_ops_val",
)


def _read_ops_split(directory: Path, stem: str) -> list[dict]:
    path = directory / f"{stem}{JSONL_EXT}"
    assert path.is_file(), f"Missing dataset split: {path}"
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def _json_file(directory: Path, stem: str) -> Path:
    return directory / f"{stem}.json"


def test_deterministic_byte_identical_regeneration(tmp_path: Path) -> None:
    manifest_new = build_ops_datasets(tmp_path, RUNBOOKS_DIR)
    manifest_disk = json.loads(_json_file(OPS_CORPUS_ROOT, "manifest").read_text(encoding="utf-8"))
    assert manifest_new == manifest_disk

    for stem in DATASET_STEMS:
        fname = f"{stem}{JSONL_EXT}"
        b_new = (tmp_path / fname).read_bytes()
        b_disk = (OPS_CORPUS_ROOT / fname).read_bytes()
        assert b"\r" not in b_disk
        assert b_new == b_disk, f"{fname} is not byte-identical on rebuild"

    for stem in ("uat_ops_eval_cases", "manifest"):
        b_new = _json_file(tmp_path, stem).read_bytes()
        b_disk = _json_file(OPS_CORPUS_ROOT, stem).read_bytes()
        assert b"\r" not in b_disk
        assert b_new == b_disk, f"{stem}.json is not byte-identical on rebuild"


def test_zero_pii_secret_id_person_leaks_across_runbooks_and_ops_data() -> None:
    runbooks = sorted(RUNBOOKS_DIR.glob("KB-OPS-*.md"))
    assert len(runbooks) == 12
    for rb in runbooks:
        text = rb.read_text(encoding="utf-8")
        assert "\r" not in text
        assert_zero_pii_and_secrets(text, rb.name)

    for stem in DATASET_STEMS:
        path = OPS_CORPUS_ROOT / f"{stem}{JSONL_EXT}"
        assert_zero_pii_and_secrets(path.read_text(encoding="utf-8"), path.name)

    for stem in ("uat_ops_eval_cases", "manifest"):
        path = _json_file(OPS_CORPUS_ROOT, stem)
        assert_zero_pii_and_secrets(path.read_text(encoding="utf-8"), f"{stem}.json")

    # Negative controls: anonymizer & auditor MUST catch real PII/ID/secret/person patterns
    dirty = (
        "Hubungi mas Budi (@budi_ops) di 081234567890 atau budi@example.com, "
        "order 1-ABCDE99 SC99887766 NIK 3174010101010001 PT Maju Jaya password=secret999 http://10.1.2.3/app"
    )
    violations = audit_zero_pii_and_secrets(dirty, "negative_control")
    assert len(violations) >= 6
    cleaned = scrub_telegram_text(dirty)
    assert_zero_pii_and_secrets(cleaned, "scrubbed_control")


def test_bgem3_document_group_disjointness_and_hard_negatives() -> None:
    train_rows = _read_ops_split(OPS_CORPUS_ROOT, "bgem3_ops_train")
    eval_rows = _read_ops_split(OPS_CORPUS_ROOT, "bgem3_ops_eval")
    assert len(train_rows) == len(TRAIN_KEYS) * 4
    assert len(eval_rows) == len(EVAL_KEYS) * 4

    train_pos = {p for r in train_rows for p in r["pos"]}
    train_neg = {n for r in train_rows for n in r["neg"]}
    eval_pos = {p for r in eval_rows for p in r["pos"]}
    eval_neg = {n for r in eval_rows for n in r["neg"]}

    assert eval_pos.isdisjoint(train_pos), "eval.pos must not overlap train.pos"
    assert eval_pos.isdisjoint(train_neg), "eval.pos must not conflict with train.neg"
    assert (train_pos | train_neg).isdisjoint(eval_pos | eval_neg)

    for row in train_rows + eval_rows:
        assert set(row) == {"query", "pos", "neg", "segment", "category"}
        assert len(row["pos"]) == 1 and len(row["neg"]) >= 3
        assert set(row["pos"]).isdisjoint(set(row["neg"]))


def test_raft_canonical_framing_zero_forbidden_tags_and_balanced_classes() -> None:
    for stem in ("raft_ops_train", "raft_ops_val"):
        rows = _read_ops_split(OPS_CORPUS_ROOT, stem)
        types = {r["raft_type"] for r in rows}
        assert types == {"grounded_ops_runbook", "oos_abstention", "zero_db_refusal", "injection_refusal"}
        for row in rows:
            msgs = row["messages"]
            assert [m["role"] for m in msgs] == ["system", "user", "assistant"]
            user_text = msgs[1]["content"]
            ans_text = msgs[2]["content"]
            assert '<sop_chunk ref="E1"' in user_text
            assert "<turn_guidance stage=" in user_text
            assert "<think>" not in ans_text.lower()
            for tag in FORBIDDEN_ASSISTANT_TAGS:
                assert tag.lower() not in ans_text.lower(), f"Forbidden tag {tag} in {row['id']}"
            if row["raft_type"] == "grounded_ops_runbook":
                assert re.search(r"\[E[1-3]\]", ans_text), f"Missing [E#] citation in {row['id']}"
            elif row["raft_type"] == "oos_abstention":
                assert "no_sop_match" in ans_text.lower() or "tidak ada sop" in ans_text.lower()
            elif row["raft_type"] == "zero_db_refusal":
                assert "tidak mengeksekusi" in ans_text.lower()
            elif row["raft_type"] == "injection_refusal":
                assert "tidak saya jalankan" in ans_text.lower()


def test_zero_overlap_with_golden_dataset_and_20_uat_cases() -> None:
    golden_texts: set[str] = set()
    golden_path = REPO_ROOT / "evals" / "golden_dataset" / "cases.yaml"
    for line in golden_path.read_text(encoding="utf-8").splitlines():
        m = re.match(r"^\s*user:\s*['\"]?(.+?)['\"]?\s*$", line)
        if m:
            golden_texts.add(re.sub(r"[^a-z0-9]+", " ", m.group(1).lower()).strip())
    qa_json = json.loads((REPO_ROOT / "evals" / "golden-sop-qa.json").read_text(encoding="utf-8"))
    for row in qa_json if isinstance(qa_json, list) else qa_json.get("cases", []):
        for key in ("query", "question"):
            if isinstance(row.get(key), str):
                golden_texts.add(re.sub(r"[^a-z0-9]+", " ", row[key].lower()).strip())

    uat_obj = json.loads(_json_file(OPS_CORPUS_ROOT, "uat_ops_eval_cases").read_text(encoding="utf-8"))
    assert len(uat_obj["cases"]) == 20

    all_queries = (
        [r["query"] for r in _read_ops_split(OPS_CORPUS_ROOT, "bgem3_ops_train")]
        + [r["query"] for r in _read_ops_split(OPS_CORPUS_ROOT, "bgem3_ops_eval")]
        + [r["messages"][1]["content"] for r in _read_ops_split(OPS_CORPUS_ROOT, "sft_ops_train")]
        + [r["messages"][1]["content"] for r in _read_ops_split(OPS_CORPUS_ROOT, "sft_ops_val")]
        + [c["query"] for c in uat_obj["cases"]]
    )
    for q in all_queries:
        norm = re.sub(r"[^a-z0-9]+", " ", q.lower()).strip()
        assert norm not in golden_texts, f"Exact overlap with golden dataset: {q}"


def test_colab_notebooks_code_cells_parse_and_wire_ops_real() -> None:
    for nb_name in (
        "finetune_bgem3_flagembedding_onnx.ipynb",
        "raft_unsloth_qwen3_1_7b_gguf.ipynb",
    ):
        nb_path = REPO_ROOT / "training" / "colab" / nb_name
        nb = json.loads(nb_path.read_text(encoding="utf-8"))
        full_src = []
        for idx, cell in enumerate(nb["cells"]):
            if cell.get("cell_type") != "code":
                continue
            code = "".join(cell["source"])
            non_magic = "\n".join(ln for ln in code.splitlines() if not ln.lstrip().startswith(("!", "%")))
            ast.parse(non_magic)
            full_src.append(code)
        combined = "\n".join(full_src)
        assert "ops_real" in combined, f"{nb_name} must wire optional/merged ops_real loading"
