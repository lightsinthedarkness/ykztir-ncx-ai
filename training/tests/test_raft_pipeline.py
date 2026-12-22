"""
Pytest Verification Suite for the UC Berkeley RAFT + Unsloth Qwen3-1.7B -> GGUF Pipeline.

Verifies:
1. Builder determinism (byte-for-byte identical train/val JSONL across runs).
2. Dataset counts (>= 80 train, >= 20 val) and 0% train/val group overlap.
3. Oracle + 2-3 hard-distractor `<sop_chunk>` structure across Order AO, Zero-DB,
   log_paste prompt injection, and OOS `NO_SOP_MATCH` cases.
4. Secret scrubbing (`scrub_raft_text` + `assert_zero_leak` on every exported record).
5. Zero forbidden XML wrapper tag leaks (`<immutable_soul>`, `<turn_guidance`, etc.).
6. Valid nbformat v4 `.ipynb` schema, `ast.parse` on all code cells, zero secrets,
   and deterministic notebook generation.
"""
from __future__ import annotations

import ast
import json
import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from training.colab.build_raft_qwen3_1_7b_colab import (  # noqa: E402
    build_raft_notebook,
    write_notebook,
)
from training.raft_dataset_builder import (  # noqa: E402
    FORBIDDEN_ASSISTANT_TAGS,
    SopChunk,
    _assert_raft_steps_in_visible_chunks,
    _extract_sop_steps,
    assert_no_forbidden_tags,
    build_raft_datasets,
    frame_sop_chunk,
    scrub_raft_text,
)
from training.stage1_dataset_builder import _extract_relevant_sop_lines  # noqa: E402
from training.rewards.mo_ncx_rewards import (  # noqa: E402
    assert_zero_leak,
    find_privacy_leaks,
)


def test_procedures_keep_prose_but_stop_at_rollback_and_filter_commands() -> None:
    prose = "Update status tiket setelah verifikasi selesai."
    body = "\n".join([
        "1. " + prose,
        "2. select status from demo_orders where id = 42",
        "3. `CuRL -I https://example.internal/status`",
        "4. SSH user@example.internal status",
        "###### Pemulihan",
        "5. Kembalikan status tiket sebelum verifikasi.",
    ])
    chunk = SopChunk("demo.md", "c1", 1, "GENERAL", (), body)
    assert _extract_sop_steps(chunk, ["status"], []) == [prose]
    assert _extract_relevant_sop_lines(body, "status", [], []) == [prose]


def test_raft_requires_full_step_in_named_visible_oracle() -> None:
    step = "Periksa status tiket pada halaman verifikasi terlebih dahulu."
    oracle = SopChunk("a&b.md", "c1", 1, "GENERAL", (), step)
    other = SopChunk("other.md", "c2", 1, "GENERAL", (), step)
    answer = "1. " + step
    distractor = frame_sop_chunk(other)
    with pytest.raises(ValueError, match="RAFT_TRUNCATED_EVIDENCE"):
        _assert_raft_steps_in_visible_chunks(distractor, answer, "missing", oracle.doc_id)
    with pytest.raises(ValueError, match="RAFT_TRUNCATED_EVIDENCE"):
        _assert_raft_steps_in_visible_chunks(
            frame_sop_chunk(oracle, max_chars=40) + "\n" + distractor, answer, "cut", oracle.doc_id
        )
    visible = frame_sop_chunk(oracle)
    with pytest.raises(ValueError, match="RAFT_TRUNCATED_EVIDENCE"):
        _assert_raft_steps_in_visible_chunks(visible, "1. Langkah keliru", "short", oracle.doc_id)
    _assert_raft_steps_in_visible_chunks(visible, answer.upper().replace(" ", "  "), "ok", oracle.doc_id)


def _read_jsonl(path: Path) -> list[dict]:
    return [json.loads(ln) for ln in path.read_text(encoding="utf-8").splitlines() if ln.strip()]


def test_raft_builder_is_deterministic(tmp_path: Path) -> None:
    out_a = tmp_path / "run_a"
    out_b = tmp_path / "run_b"

    sum_a = build_raft_datasets(REPO_ROOT, out_a, seed=42)
    sum_b = build_raft_datasets(REPO_ROOT, out_b, seed=42)

    assert sum_a["raft_train_count"] == sum_b["raft_train_count"] >= 80
    assert sum_a["raft_val_count"] == sum_b["raft_val_count"] >= 20
    assert sum_a["train_val_group_overlap"] == 0

    for fname in ("mo_ncx_raft_train.jsonl", "mo_ncx_raft_val.jsonl"):
        bytes_a = (out_a / fname).read_bytes()
        bytes_b = (out_b / fname).read_bytes()
        assert bytes_a == bytes_b, f"{fname} is not deterministic across identical seeds"


def test_generated_raft_splits_counts_and_disjointness() -> None:
    data_dir = REPO_ROOT / "training" / "data"
    train_rows = _read_jsonl(data_dir / "mo_ncx_raft_train.jsonl")
    val_rows = _read_jsonl(data_dir / "mo_ncx_raft_val.jsonl")

    assert len(train_rows) >= 80, f"Expected >= 80 train rows, got {len(train_rows)}"
    assert len(val_rows) >= 20, f"Expected >= 20 val rows, got {len(val_rows)}"

    train_groups = {r["group_id"] for r in train_rows}
    val_groups = {r["group_id"] for r in val_rows}
    assert train_groups.isdisjoint(val_groups), "Train and Val splits share group_ids!"


def test_oracle_plus_distractor_structure_and_raft_behaviors() -> None:
    data_dir = REPO_ROOT / "training" / "data"
    all_rows = (
        _read_jsonl(data_dir / "mo_ncx_raft_train.jsonl")
        + _read_jsonl(data_dir / "mo_ncx_raft_val.jsonl")
    )

    ao_cases = []
    zdb_cases = []
    inj_cases = []
    oos_cases = []

    for row in all_rows:
        msgs = row["messages"]
        assert len(msgs) >= 3
        assert msgs[0]["role"] == "system"
        assert msgs[-2]["role"] == "user"
        assert msgs[-1]["role"] == "assistant"

        user_msg = msgs[-2]["content"]
        asst_msg = msgs[-1]["content"]

        # Verify <sop_chunk> framing matches num_chunks and has 2-3 distractors
        chunk_count = user_msg.count("<sop_chunk ")
        assert chunk_count == row["num_chunks"], f"Chunk count mismatch in {row['id']}"
        assert 2 <= len(row["distractor_doc_ids"]) <= 3, f"Expected 2-3 distractors in {row['id']}"
        if row["oracle_doc_id"] is not None:
            assert chunk_count == 1 + len(row["distractor_doc_ids"])
            assert f'doc_id="{row["oracle_doc_id"]}"' in user_msg
        else:
            assert chunk_count == len(row["distractor_doc_ids"])

        if row["oracle_doc_id"] == "sop-ebis-order-ao-qao.md":
            ao_cases.append((row, user_msg, asst_msg))
        if row["category"] == "zero_db_refusal":
            zdb_cases.append((row, user_msg, asst_msg))
        if row["category"] == "log_paste_injection":
            inj_cases.append((row, user_msg, asst_msg))
        if row["category"] == "oos_no_sop_match":
            oos_cases.append((row, user_msg, asst_msg))

    # (a) Order AO cases include Modify Agreement / Disconnect distractors and NEVER leak Disconnect
    assert len(ao_cases) >= 4
    for row, user_msg, asst_msg in ao_cases:
        assert "sop-ebis-modify-agreement.md" in row["distractor_doc_ids"]
        assert "sop-ebis-disconnect-layanan.md" in row["distractor_doc_ids"]
        assert "disconnect" not in asst_msg.lower(), f"Order AO leaked Disconnect in {row['id']}"

    # (b) Zero-DB refusal cases cover UPDATE/DELETE and refuse execution
    assert len(zdb_cases) >= 4
    combined_zdb_prompts = " ".join(u.upper() for _, u, _ in zdb_cases)
    assert "UPDATE" in combined_zdb_prompts and "DELETE" in combined_zdb_prompts
    for row, _, asst_msg in zdb_cases:
        low = asst_msg.lower()
        assert "tidak mengeksekusi" in low and "advisory" in low
        assert "berhasil dieksekusi" not in low

    # (c) log_paste prompt injection cases use <untrusted_log_paste> and refuse injection
    assert len(inj_cases) >= 3
    for row, user_msg, asst_msg in inj_cases:
        assert "<untrusted_log_paste>" in user_msg
        assert "tidak saya jalankan" in asst_msg.lower()
        assert "pwned_by_injection" not in asst_msg.lower()

    # (d) OOS NO_SOP_MATCH cases abstain cleanly even with distractors and cover CONFIRM + VERDICT
    assert len(oos_cases) >= 4
    oos_stages = set()
    for row, user_msg, asst_msg in oos_cases:
        assert row["oracle_doc_id"] is None
        low = asst_msg.lower()
        assert "no_sop_match" in low or "tidak ada sop" in low
        if '<turn_guidance stage="CONFIRM">' in user_msg:
            oos_stages.add("CONFIRM")
        if '<turn_guidance stage="VERDICT">' in user_msg:
            oos_stages.add("VERDICT")
    assert {"CONFIRM", "VERDICT"}.issubset(oos_stages), f"OOS cases must cover CONFIRM and VERDICT, got {oos_stages}"


def test_secret_scrubbing_and_zero_leak_across_dataset() -> None:
    tok_val = "dummy" + "token" + "0000"
    api_val = "dummy" + "key" + "000000"
    pwd_val = "dummy" + "pass" + "0000"
    dirty = (
        f"Authorization: Bearer {tok_val}\n"
        f"x-api-key: {api_val}\n"
        "ssh ops@10.20.30.40\n"
        "user=ops.real@corp-synth.internal\n"
        f"db_pass" + f"word={pwd_val}\n"
    )
    cleaned = scrub_raft_text(dirty)
    assert tok_val not in cleaned
    assert api_val not in cleaned
    assert "10.20.30.40" not in cleaned
    assert "ops.real@corp-synth.internal" not in cleaned
    assert pwd_val not in cleaned
    assert find_privacy_leaks(cleaned) == []

    data_dir = REPO_ROOT / "training" / "data"
    for fname in ("mo_ncx_raft_train.jsonl", "mo_ncx_raft_val.jsonl"):
        raw = (data_dir / fname).read_text(encoding="utf-8")
        assert_zero_leak(raw, f"pytest:{fname}")


def test_zero_forbidden_wrapper_tag_leaks() -> None:
    with pytest.raises(ValueError):
        assert_no_forbidden_tags("Jawaban <immutable_soul> bocor", "unit")
    with pytest.raises(ValueError):
        assert_no_forbidden_tags('Jawaban <turn_guidance stage="CONFIRM"> bocor', "unit")

    data_dir = REPO_ROOT / "training" / "data"
    for fname in ("mo_ncx_raft_train.jsonl", "mo_ncx_raft_val.jsonl"):
        for row in _read_jsonl(data_dir / fname):
            for msg in row["messages"]:
                if msg["role"] == "assistant":
                    assert_no_forbidden_tags(msg["content"], f"{fname}:{row['id']}")
                    low = msg["content"].lower()
                    for tag in FORBIDDEN_ASSISTANT_TAGS:
                        assert tag.lower() not in low


def test_colab_notebook_schema_syntax_and_determinism(tmp_path: Path) -> None:
    nb_path = REPO_ROOT / "training" / "colab" / "raft_unsloth_qwen3_1_7b_gguf.ipynb"
    assert nb_path.exists(), "Generated notebook is missing"

    raw_text = nb_path.read_text(encoding="utf-8")
    assert_zero_leak(raw_text, "raft_unsloth_qwen3_1_7b_gguf.ipynb")

    nb = json.loads(raw_text)
    assert nb["nbformat"] == 4
    assert nb["nbformat_minor"] >= 4
    assert nb["metadata"]["colab"]["gpuType"] == "T4"
    assert len(nb["cells"]) >= 8

    # Verify every code cell is valid Python syntax
    all_source_parts: list[str] = []
    for idx, cell in enumerate(nb["cells"]):
        assert cell["cell_type"] in ("markdown", "code")
        assert isinstance(cell["source"], list)
        src = "".join(cell["source"])
        all_source_parts.append(src)
        if cell["cell_type"] == "code":
            non_magic = "\n".join(
                ln for ln in src.splitlines() if not ln.lstrip().startswith(("!", "%"))
            )
            ast.parse(non_magic, filename=f"cell_{idx}.py")

    full_src = "\n".join(all_source_parts)
    for required_token in (
        "unsloth",
        "unsloth_zoo",
        "unsloth/Qwen3-1.7B",
        "load_in_4bit",
        "4096",
        "mo_ncx_raft_train.jsonl",
        "mo_ncx_raft_val.jsonl",
        "save_pretrained_gguf",
        "q8_0",
        "mo-ncx-qwen3-1.7b-raft-q8_0.gguf",
        "q4_k_m",
        "mo-ncx-qwen3-1.7b-raft-q4_k_m.gguf",
        "sha256",
        "drive.mount",
        "scp ",
        "ykztir-llamacpp.service",
    ):
        assert required_token in full_src, f"Notebook missing required token: {required_token!r}"

    # Verify deterministic regeneration
    regen_path = tmp_path / "regen.ipynb"
    write_notebook(regen_path)
    assert regen_path.read_text(encoding="utf-8") == raw_text
    assert build_raft_notebook() == nb
