"""Tests for Track B: FlagEmbedding BGE-M3 Hard-Negative Dataset + Colab ONNX INT8 Pipeline."""
from __future__ import annotations

import ast
import json
import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from training.bgem3_dataset_builder import (  # noqa: E402
    VALID_SEGMENTS,
    build_bgem3_datasets,
    scrub_text,
    validate_clean_text,
)
from training.colab.build_bgem3_colab import build_notebook, write_notebook  # noqa: E402
from training.rewards.mo_ncx_rewards import assert_zero_leak  # noqa: E402

TRAIN_PATH = REPO_ROOT / "training" / "data" / "mo_ncx_bgem3_train.jsonl"
EVAL_PATH = REPO_ROOT / "training" / "data" / "mo_ncx_bgem3_eval.jsonl"
NOTEBOOK_PATH = (
    REPO_ROOT / "training" / "colab" / "finetune_bgem3_flagembedding_onnx.ipynb"
)


def _load_jsonl(path: Path) -> list[dict]:
    assert path.exists(), f"Expected dataset file at {path}"
    return [
        json.loads(line)
        for line in path.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]


def test_dataset_builder_deterministic_and_counts(tmp_path: Path) -> None:
    s1 = build_bgem3_datasets(tmp_path / "run1")
    s2 = build_bgem3_datasets(tmp_path / "run2")

    assert s1["train_count"] >= 60
    assert s1["eval_count"] >= 15
    assert s1["train_eval_overlap"] == 0
    assert s1["eval_pos_in_train_pos"] == s1["eval_pos_in_train_neg"] == 0
    assert s1["privacy_leaks"] == 0
    assert s1["train_sha256"] == s2["train_sha256"]
    assert s1["eval_sha256"] == s2["eval_sha256"]


def test_generated_jsonl_schema_and_zero_pos_neg_overlap() -> None:
    train_rows = _load_jsonl(TRAIN_PATH)
    eval_rows = _load_jsonl(EVAL_PATH)

    assert len(train_rows) >= 60
    assert len(eval_rows) >= 15

    train_queries = {r["query"].strip().lower() for r in train_rows}
    eval_queries = {r["query"].strip().lower() for r in eval_rows}
    def documents(rows):
        return {" ".join(p.casefold().split()) for r in rows for p in r["pos"] + r["neg"]}

    assert documents(train_rows).isdisjoint(documents(eval_rows))
    assert train_queries.isdisjoint(eval_queries), "Train and eval queries must not overlap"

    expected_keys = {"query", "pos", "neg", "segment", "category"}
    for split_name, rows in (("train", train_rows), ("eval", eval_rows)):
        for idx, row in enumerate(rows):
            assert set(row.keys()) == expected_keys, f"{split_name}[{idx}] bad keys"
            assert isinstance(row["query"], str) and row["query"].strip()
            assert isinstance(row["pos"], list) and len(row["pos"]) >= 1
            assert isinstance(row["neg"], list) and len(row["neg"]) >= 1
            assert all(isinstance(p, str) and p.strip() for p in row["pos"])
            assert all(isinstance(n, str) and n.strip() for n in row["neg"])
            assert row["segment"] in VALID_SEGMENTS
            assert isinstance(row["category"], str) and row["category"].strip()

            pos_norm = {p.strip().lower() for p in row["pos"]}
            neg_norm = {n.strip().lower() for n in row["neg"]}
            assert pos_norm.isdisjoint(neg_norm), (
                f"{split_name}[{idx}] pos and neg passages overlap"
            )


def test_required_hard_negative_collision_pairs_present() -> None:
    for path in (TRAIN_PATH, EVAL_PATH):
        _assert_collision_pairs(_load_jsonl(path))


def _assert_collision_pairs(all_rows: list[dict]) -> None:

    # 1. Order AO vs Modify Agreement / Disconnect
    order_ao_rows = [
        r
        for r in all_rows
        if "order ao" in r["query"].lower()
        and any("order ao" in p.lower() for p in r["pos"])
    ]
    assert order_ao_rows, "Missing Order AO positive triplets"
    assert any(
        any("modify agreement" in n.lower() for n in r["neg"])
        and any("disconnect" in n.lower() for n in r["neg"])
        for r in order_ao_rows
    ), "Order AO triplets must include Modify Agreement and Disconnect as hard negatives"

    # 2. Quote New Install (including typo `qoute`) vs Late Input SN
    qoute_rows = [r for r in all_rows if "qoute" in r["query"].lower()]
    assert qoute_rows, "Missing typo `qoute` New Install triplets"
    assert any(
        any("late input sn" in n.lower() for n in r["neg"]) for r in qoute_rows
    ), "Quote New Install (`qoute`) triplets must include Late Input SN as hard negative"

    # 3. Total OTC vs Termin Value vs Business Scheme
    otc_rows = [
        r
        for r in all_rows
        if "otc" in r["query"].lower() and "termin" in r["query"].lower()
    ]
    assert otc_rows, "Missing Total OTC vs Termin Value triplets"
    assert any(
        any("business scheme" in n.lower() for n in r["neg"]) for r in otc_rows
    ), "Total OTC vs Termin Value triplets must include Business Scheme as hard negative"

    # 4. RETAIL vs EBIS vs WIBS cross-segment hard negatives
    retail_rows = [r for r in all_rows if r["segment"] == "RETAIL"]
    wibs_rows = [r for r in all_rows if r["segment"] == "WIBS"]
    assert retail_rows and wibs_rows
    assert any(
        any("[ebis" in n.lower() for n in r["neg"])
        and any("[wibs" in n.lower() for n in r["neg"])
        for r in retail_rows
    ), "RETAIL triplets must include EBIS and WIBS cross-segment hard negatives"
    assert any(
        any("[ebis" in n.lower() for n in r["neg"])
        and any("[retail" in n.lower() for n in r["neg"])
        for r in wibs_rows
    ), "WIBS triplets must include EBIS and RETAIL cross-segment hard negatives"

    # 5. OOS HR/cuti negatives (both as distractors on SOP queries and as OOS queries)
    assert any(
        any("cuti" in n.lower() and "hr" in n.lower() for n in r["neg"])
        for r in all_rows
    ), "MO NCX SOP triplets must include OOS HR/cuti hard negatives"
    assert any(
        "cuti" in r["query"].lower() and r["category"] == "oos_hr_cuti_negative"
        for r in all_rows
    ), "Missing explicit OOS HR/cuti triplets"


def test_secret_and_pii_scrubbing() -> None:
    dirty = (
        "Authorization: Bearer super-secret-token-123456789 "
        "password=MyRealPass999 email ops.person@corp.example "
        "host 10.24.55.12 phone +6281234567890"
    )
    cleaned = scrub_text(dirty)
    assert "super-secret-token-123456789" not in cleaned
    assert "MyRealPass999" not in cleaned
    assert "ops.person@corp.example" not in cleaned
    assert "10.24.55.12" not in cleaned
    assert "+6281234567890" not in cleaned
    validate_clean_text(cleaned, "unit-test-scrubbed")

    with pytest.raises(ValueError):
        validate_clean_text("contact user@example.com", "email-leak")
    with pytest.raises(ValueError):
        validate_clean_text("server 10.20.30.40", "ip-leak")

    # Verify exported train & eval files pass zero-leak gate
    assert_zero_leak(TRAIN_PATH.read_text(encoding="utf-8"), "train.jsonl")
    assert_zero_leak(EVAL_PATH.read_text(encoding="utf-8"), "eval.jsonl")


def test_colab_notebook_valid_nbformat_v4_and_contents(tmp_path: Path) -> None:
    nb = build_notebook()
    assert nb["nbformat"] == 4
    assert isinstance(nb["cells"], list) and len(nb["cells"]) >= 8

    # Ensure generated notebook on disk matches builder output
    assert NOTEBOOK_PATH.exists(), f"Missing generated notebook at {NOTEBOOK_PATH}"
    disk_nb = json.loads(NOTEBOOK_PATH.read_text(encoding="utf-8"))
    assert disk_nb == nb

    # Also verify write_notebook works to an arbitrary path
    out_nb = write_notebook(tmp_path / "test_out.ipynb")
    assert json.loads(out_nb.read_text(encoding="utf-8")) == nb

    # Every code cell must parse cleanly as Python (excluding shell magics)
    full_source_parts: list[str] = []
    for idx, cell in enumerate(disk_nb["cells"]):
        src = "".join(cell["source"])
        full_source_parts.append(src)
        if cell["cell_type"] == "code":
            non_magic = "\n".join(
                ln for ln in src.splitlines() if not ln.lstrip().startswith(("!", "%"))
            )
            ast.parse(non_magic, filename=f"cell_{idx}.py")

    joined = "\n".join(full_source_parts)
    for required_token in (
        "FlagEmbedding",
        "FlagEmbedding.finetune.embedder.encoder_only.m3",
        "optimum[onnxruntime]",
        "onnxruntime",
        "BAAI/bge-m3",
        "recall_at_1",
        "recall_at_5",
        "mrr",
        "model_quantized.onnx",
        "tokenizer.json",
        "tokenizer_config.json",
        "SHA256SUMS.txt",
        "/opt/ykztir-ncx-ai/models/bge-m3-onnx-int8",
        "Qdrant",
    ):
        assert required_token in joined, f"Notebook missing required token: {required_token}"
