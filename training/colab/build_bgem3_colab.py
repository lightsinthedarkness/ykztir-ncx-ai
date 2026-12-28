#!/usr/bin/env python3
"""
Builds the validated Google Colab T4 Notebook for Track B:
  `training/colab/finetune_bgem3_flagembedding_onnx.ipynb`

Pipeline stages:
1. GPU check (free Google Colab T4 16 GB VRAM) + dependency install:
   `FlagEmbedding` (`FlagOpen/FlagEmbedding`), `optimum[onnxruntime]`, `onnxruntime`,
   and `sentence-transformers`.
2. Build & zero-leak verify `training/data/mo_ncx_bgem3_{train,eval}.jsonl`.
3. Baseline retrieval eval BEFORE fine-tuning on `mo_ncx_bgem3_eval.jsonl`
   (Recall@1, Recall@5, MRR).
4. Hard-negative fine-tuning of `BAAI/bge-m3` via
   `FlagEmbedding.finetune.embedder.encoder_only.m3` (with automatic
   `sentence-transformers` MultipleNegativesRankingLoss fallback).
5. Post-fine-tuning retrieval eval AFTER fine-tuning (Before vs After delta).
6. ONNX export + dynamic INT8 quantization (`model_quantized.onnx` +
   `tokenizer.json`, `config.json`, `special_tokens_map.json`,
   `tokenizer_config.json`) — drop-in compatible with
   `/opt/ykztir-ncx-ai/models/bge-m3-onnx-int8` on `lightvela-vm` (dim 1024).
7. SHA-256 verification manifest + packaging + `lightvela-vm` deployment &
   Qdrant re-ingest runbook.
"""
from __future__ import annotations

import ast
import json
from pathlib import Path
from typing import Any

if __package__:
    from .build_stage2_colab_notebook import COLAB_SETUP, OPS_BUILD
else:
    from build_stage2_colab_notebook import COLAB_SETUP, OPS_BUILD

REPO_ROOT = Path(__file__).resolve().parent.parent.parent


def md_cell(text: str) -> dict[str, Any]:
    lines = [ln + "\n" for ln in text.strip("\n").splitlines()]
    if lines:
        lines[-1] = lines[-1].rstrip("\n")
    return {"cell_type": "markdown", "metadata": {}, "source": lines}


def code_cell(code: str) -> dict[str, Any]:
    non_magic = "\n".join(
        ln for ln in code.splitlines() if not ln.lstrip().startswith(("!", "%"))
    )
    ast.parse(non_magic)
    lines = [ln + "\n" for ln in code.strip("\n").splitlines()]
    if lines:
        lines[-1] = lines[-1].rstrip("\n")
    return {
        "cell_type": "code",
        "execution_count": None,
        "metadata": {},
        "outputs": [],
        "source": lines,
    }


def build_notebook() -> dict[str, Any]:
    cells = [
        md_cell(
            """# MO NCX RAG — Track B: `FlagOpen/FlagEmbedding` BGE-M3 Hard-Negative Fine-Tuning + ONNX INT8 Export (Colab T4)

**Tujuan:** Meningkatkan akurasi retrieval dense `BAAI/bge-m3` pada korpus SOP MO NCX (`EBIS`, `RETAIL`, `WIBS`, `GENERAL`) dengan **hard-negative fine-tuning** menggunakan `FlagOpen/FlagEmbedding`, lalu mengekspor dan mengkuantisasi hasilnya ke **ONNX INT8** (`model_quantized.onnx` + berkas tokenizer) yang **drop-in compatible** dengan `crates/sop-memory-rag` pada `/opt/ykztir-ncx-ai/models/bge-m3-onnx-int8` di `lightvela-vm`.

**Hard-Negative Collision Pairs yang Dilatih:**
- `Order AO` vs `Modify Agreement` / `Disconnect`
- `Quote New Install` (termasuk typo `qoute`, `new instal`) vs `Change Data Late Input SN`
- `Total OTC vs Termin Value` vs `Business Scheme`
- Isolasi lintas segmen: `RETAIL` vs `EBIS` vs `WIBS`
- Penolakan Out-of-Scope (OOS): `HR / cuti / reimburse / slip gaji / parkir`

Secara default, BGE-M3 menggabungkan data sintetis dengan data `ops_real` dari runbook yang sudah dianonimkan. Pelatihan memakai `bgem3_ops_train.jsonl` dan evaluasi sebelum serta sesudah pelatihan memakai `bgem3_ops_eval.jsonl`.

> **Keamanan (`CONSTRAINTS.md`)** — Pastikan `privacy_leaks=0`. **DILARANG** mengunggah SOP produksi mentah, IP internal, atau kredensial ke Google Colab.
"""
        ),
        code_cell(
            """# Cell 1 — Cek GPU Google Colab (T4 16 GB) & Konfigurasi Memori Aman
""" + COLAB_SETUP + """
assert torch.cuda.is_available(), "Aktifkan Runtime -> Change runtime type -> T4 GPU!"
gpu_name = torch.cuda.get_device_name(0)
vram_gb = round(torch.cuda.get_device_properties(0).total_memory / (1024 ** 3), 1)
print(f"GPU Terdeteksi: {gpu_name} ({vram_gb} GB VRAM)")

BASE_MODEL = "BAAI/bge-m3"
USE_FP16 = True
MAX_QUERY_LEN = 128
MAX_PASSAGE_LEN = 1024  # T-12: aligned with Rust embedder.rs default max_length=1024
TRAIN_GROUP_SIZE = 4  # 1 pos + 3 hard negs (aman di T4 16 GB)
PER_DEVICE_BATCH_SIZE = 2 if vram_gb < 22.0 else 4
GRAD_ACCUM_STEPS = 4 if vram_gb < 22.0 else 2
NUM_EPOCHS = 5
LEARNING_RATE = 1e-5

print(
    f"Config: model={BASE_MODEL}, fp16={USE_FP16}, group_size={TRAIN_GROUP_SIZE}, "
    f"batch={PER_DEVICE_BATCH_SIZE}x{GRAD_ACCUM_STEPS}, epochs={NUM_EPOCHS}"
)
"""
        ),
        code_cell(
            """# Cell 2 — Install FlagEmbedding, Optimum[ONNXRuntime], ONNXRuntime & Clone Repo
import subprocess, sys
from pathlib import Path

pkgs = [
    "FlagEmbedding>=1.3.2,<2.0.0",
    "optimum[onnxruntime]>=1.23.0,<2.0.0",
    "onnxruntime>=1.19.0,<2.0.0",
    "sentence-transformers>=3.0.0,<5.0.0",
    "transformers>=4.44.0,<5.0.0",
    "datasets>=2.20.0,<4.0.0",
    "accelerate>=0.34.0,<2.0.0",
]
subprocess.check_call([sys.executable, "-m", "pip", "install", "-q", *pkgs], env=SUBPROCESS_ENV)

# T-13: Pin to exact commit SHA for reproducible Colab runs
PINNED_REF = "2f9bd7e3092ce37f27f2793bbbe560b20d1fdde7"
REPO_URL = "https://github.com/lightsinthedarkness/ykztir-ncx-ai.git"
REPO_DIR = Path("/content/ykztir-ncx-ai")
if not REPO_DIR.exists():
    subprocess.check_call(["git", "clone", "--depth", "1", REPO_URL, str(REPO_DIR)], env=SUBPROCESS_ENV)
subprocess.check_call(["git", "-C", str(REPO_DIR), "fetch", "--depth", "1", "origin", PINNED_REF], env=SUBPROCESS_ENV)
subprocess.check_call(["git", "-C", str(REPO_DIR), "checkout", "--force", "FETCH_HEAD"], env=SUBPROCESS_ENV)
"""
        ),
        code_cell(
            """# Cell 3 — Bangun & Verifikasi Dataset Hard-Negative BGE-M3 (Zero-Leak Gate)
import json, sys
from pathlib import Path

REPO = Path("/content/ykztir-ncx-ai")
if str(REPO) not in sys.path:
    sys.path.insert(0, str(REPO))

from training.bgem3_dataset_builder import build_bgem3_datasets
from training.rewards.mo_ncx_rewards import assert_zero_leak

DATA_DIR = REPO / "training" / "data"

summary = build_bgem3_datasets(DATA_DIR)
print("Dataset Summary:", json.dumps(summary, indent=2, ensure_ascii=False))

assert summary["train_count"] >= 60, f"Expected >= 60 train triplets, got {summary['train_count']}"
assert summary["eval_count"] >= 15, f"Expected >= 15 eval triplets, got {summary['eval_count']}"
assert summary["train_eval_overlap"] == 0
assert summary["privacy_leaks"] == 0

TRAIN_JSONL = DATA_DIR / "mo_ncx_bgem3_train.jsonl"
EVAL_JSONL = DATA_DIR / "mo_ncx_bgem3_eval.jsonl"
assert_zero_leak(TRAIN_JSONL.read_text(encoding="utf-8"), "colab:mo_ncx_bgem3_train.jsonl")
assert_zero_leak(EVAL_JSONL.read_text(encoding="utf-8"), "colab:mo_ncx_bgem3_eval.jsonl")

EXTRA_TRAIN_SOURCES = []
EXTRA_EVAL_SOURCES = []
""" + OPS_BUILD + """
    print("Ops-Real Summary:", json.dumps(ops_summary["counts"], indent=2, ensure_ascii=False))
    assert ops_summary["bgem3_eval_pos_in_train_pos"] == 0
    assert ops_summary["bgem3_eval_pos_in_train_neg"] == 0
    for split_name, bucket in (("train", EXTRA_TRAIN_SOURCES), ("eval", EXTRA_EVAL_SOURCES)):
        src = OPS_DATA_DIR / f"bgem3_ops_{split_name}{JSONL_EXT}"
        assert_zero_leak(require_ops_split(src), f"colab:ops_real:{split_name}")
        bucket.append(src)
print("ZERO-LEAK PRIVACY GATE: PASS")
"""
        ),
        code_cell(
            """# Cell 4 — Fungsi Evaluasi Retrieval (Recall@1, Recall@5, MRR) & Skor Baseline SEBELUM Fine-Tuning
import json
import numpy as np
from pathlib import Path
from sentence_transformers import SentenceTransformer

def load_jsonl_many(paths: list[Path]) -> list[dict]:
    merged: list[dict] = []
    for p in paths:
        merged.extend(json.loads(line) for line in p.read_text(encoding="utf-8").splitlines() if line.strip())
    return merged

def evaluate_retrieval(model_name_or_path: str, eval_paths: list[Path]) -> dict[str, float]:
    rows = load_jsonl_many(eval_paths)
    # Kumpulkan seluruh korpus unik (pos + hard neg) dari eval set
    corpus_set: list[str] = []
    seen: set[str] = set()
    for row in rows:
        for p in row["pos"] + row["neg"]:
            if p not in seen:
                seen.add(p)
                corpus_set.append(p)
    passage_to_idx = {p: i for i, p in enumerate(corpus_set)}

    model = SentenceTransformer(model_name_or_path)
    corpus_emb = model.encode(corpus_set, normalize_embeddings=True, batch_size=16, show_progress_bar=False)
    queries = [row["query"] for row in rows]
    query_emb = model.encode(queries, normalize_embeddings=True, batch_size=16, show_progress_bar=False)

    sim_matrix = np.matmul(query_emb, corpus_emb.T)

    r1_hits = 0
    r5_hits = 0
    mrr_total = 0.0
    for q_idx, row in enumerate(rows):
        pos_indices = {passage_to_idx[p] for p in row["pos"]}
        ranked = np.argsort(-sim_matrix[q_idx])
        if ranked[0] in pos_indices:
            r1_hits += 1
        if any(idx in pos_indices for idx in ranked[:5]):
            r5_hits += 1
        for rank_pos, doc_idx in enumerate(ranked, start=1):
            if doc_idx in pos_indices:
                mrr_total += 1.0 / rank_pos
                break

    n = len(rows)
    metrics = {
        "eval_queries": n,
        "corpus_size": len(corpus_set),
        "recall_at_1": round(r1_hits / n, 4),
        "recall_at_5": round(r5_hits / n, 4),
        "mrr": round(mrr_total / n, 4),
    }
    del model
    torch.cuda.empty_cache()
    return metrics

EVAL_SOURCES = [EVAL_JSONL, *EXTRA_EVAL_SOURCES]
TRAIN_SOURCES = [TRAIN_JSONL, *EXTRA_TRAIN_SOURCES]
baseline_metrics = evaluate_retrieval(BASE_MODEL, EVAL_SOURCES)
print("BASELINE (SEBELUM Fine-Tuning):", json.dumps(baseline_metrics, indent=2))
"""
        ),
        code_cell(
            """# Cell 5 — Fine-Tuning BAAI/bge-m3 via FlagOpen/FlagEmbedding (dengan Fallback sentence-transformers)
import os, subprocess, sys
from pathlib import Path

OUTPUT_DIR = Path("/content/bge-m3-mo-ncx-ft")
OUTPUT_DIR.mkdir(parents=True, exist_ok=True)

# Format khusus FlagEmbedding JSONL (query, pos, neg) — gabungan base + ops_real
FLAG_TRAIN_JSONL = Path("/content/flag_train_bge_m3.jsonl")
with FLAG_TRAIN_JSONL.open("w", encoding="utf-8") as fout:
    for row in load_jsonl_many(TRAIN_SOURCES):
        fout.write(json.dumps({"query": row["query"], "pos": row["pos"], "neg": row["neg"]}, ensure_ascii=False) + "\\n")

cmd = [
    sys.executable, "-m", "torch.distributed.run",
    "--nproc_per_node", "1",
    "--master_port", "29517",
    "-m", "FlagEmbedding.finetune.embedder.encoder_only.m3",
    "--model_name_or_path", BASE_MODEL,
    "--train_data", str(FLAG_TRAIN_JSONL),
    "--output_dir", str(OUTPUT_DIR),
    "--overwrite_output_dir", "True",
    "--learning_rate", str(LEARNING_RATE),
    "--fp16", "True",
    "--num_train_epochs", str(NUM_EPOCHS),
    "--per_device_train_batch_size", str(PER_DEVICE_BATCH_SIZE),
    "--gradient_accumulation_steps", str(GRAD_ACCUM_STEPS),
    "--dataloader_drop_last", "False",
    "--normlized", "True",
    "--temperature", "0.02",
    "--query_max_len", str(MAX_QUERY_LEN),
    "--passage_max_len", str(MAX_PASSAGE_LEN),
    "--train_group_size", str(TRAIN_GROUP_SIZE),
    "--negatives_cross_device", "False",
    "--logging_steps", "5",
    "--save_strategy", "epoch",
    "--save_total_limit", "2",
    "--gradient_checkpointing", "True",
    "--unified_finetuning", "False",
    "--use_self_distill", "False",
    "--sentence_pooling_method", "cls",
]

print("Menjalankan FlagEmbedding fine-tuning...")
proc = subprocess.run(cmd, env={**SUBPROCESS_ENV, "WANDB_DISABLED": "true", "TOKENIZERS_PARALLELISM": "false"})

if proc.returncode != 0 or not (OUTPUT_DIR / "config.json").exists():
    print(f"FlagEmbedding CLI exit={proc.returncode}; beralih ke fallback sentence-transformers MultipleNegativesRankingLoss...")
    from datasets import Dataset
    from sentence_transformers import SentenceTransformer, SentenceTransformerTrainer, SentenceTransformerTrainingArguments
    from sentence_transformers.losses import MultipleNegativesRankingLoss

    st_model = SentenceTransformer(BASE_MODEL)
    triplets = []
    for row in load_jsonl_many(TRAIN_SOURCES):
        pos_doc = row["pos"][0]
        for neg_doc in row["neg"][:3]:
            triplets.append({"anchor": row["query"], "positive": pos_doc, "negative": neg_doc})

    train_ds = Dataset.from_list(triplets)
    loss = MultipleNegativesRankingLoss(st_model)
    args = SentenceTransformerTrainingArguments(
        output_dir=str(OUTPUT_DIR),
        num_train_epochs=NUM_EPOCHS,
        per_device_train_batch_size=PER_DEVICE_BATCH_SIZE,
        gradient_accumulation_steps=GRAD_ACCUM_STEPS,
        learning_rate=LEARNING_RATE,
        fp16=USE_FP16,
        logging_steps=5,
        save_strategy="epoch",
        save_total_limit=2,
        report_to=[],
    )
    trainer = SentenceTransformerTrainer(model=st_model, args=args, train_dataset=train_ds, loss=loss)
    trainer.train()
    st_model.save_pretrained(str(OUTPUT_DIR))
    del st_model
    torch.cuda.empty_cache()

assert (OUTPUT_DIR / "config.json").exists(), "Checkpoint hasil fine-tuning tidak ditemukan!"
print(f"Fine-tuning selesai. Model tersimpan di: {OUTPUT_DIR}")
"""
        ),
        code_cell(
            """# Cell 6 — Evaluasi Retrieval SETELAH Fine-Tuning (Before vs After Delta)
ft_metrics = evaluate_retrieval(str(OUTPUT_DIR), EVAL_SOURCES)

comparison = {
    "base_model": BASE_MODEL,
    "finetuned_dir": str(OUTPUT_DIR),
    "before": baseline_metrics,
    "after": ft_metrics,
    "delta": {
        "recall_at_1": round(ft_metrics["recall_at_1"] - baseline_metrics["recall_at_1"], 4),
        "recall_at_5": round(ft_metrics["recall_at_5"] - baseline_metrics["recall_at_5"], 4),
        "mrr": round(ft_metrics["mrr"] - baseline_metrics["mrr"], 4),
    },
}
print("=== PERBANDINGAN RETRIEVAL (BEFORE vs AFTER) ===")
print(json.dumps(comparison, indent=2))
comparison_path = Path("/content/exports/bgem3_eval_comparison.json")
comparison_path.parent.mkdir(parents=True, exist_ok=True)
comparison_path.write_text(
    json.dumps(comparison, indent=2), encoding="utf-8"
)
"""
        ),
        code_cell(
            """# Cell 7 — Export ONNX + Kuantisasi Dinamis INT8 (model_quantized.onnx) & Verifikasi SHA-256
import hashlib
import shutil
import numpy as np
import torch
import onnxruntime as ort
from onnxruntime.quantization import QuantType, quantize_dynamic
from pathlib import Path
from transformers import AutoModel, AutoTokenizer

ONNX_FP32_DIR = Path("/content/bge-m3-mo-ncx-onnx-fp32")
ONNX_INT8_DIR = Path("/content/exports/bge-m3-mo-ncx-onnx-int8")
ONNX_FP32_DIR.mkdir(parents=True, exist_ok=True)
ONNX_INT8_DIR.mkdir(parents=True, exist_ok=True)

# 1) Export PyTorch fine-tuned model -> ONNX FP32 (langsung via torch.onnx, bebas konflik diffusers/optimum)
tokenizer = AutoTokenizer.from_pretrained(str(OUTPUT_DIR))
tokenizer.save_pretrained(str(ONNX_INT8_DIR))
shutil.copy2(OUTPUT_DIR / "config.json", ONNX_INT8_DIR / "config.json")

pt_model = AutoModel.from_pretrained(str(OUTPUT_DIR)).eval().cpu()
dummy = tokenizer(
    ["Bagaimana cara membuat Order AO pada environment Prod EBIS?"],
    padding=True,
    truncation=True,
    max_length=128,
    return_tensors="pt",
)
fp32_onnx = ONNX_FP32_DIR / "model.onnx"
with torch.no_grad():
    torch.onnx.export(
        pt_model,
        (dummy["input_ids"], dummy["attention_mask"]),
        str(fp32_onnx),
        input_names=["input_ids", "attention_mask"],
        output_names=["last_hidden_state"],
        dynamic_axes={
            "input_ids": {0: "batch_size", 1: "sequence_length"},
            "attention_mask": {0: "batch_size", 1: "sequence_length"},
            "last_hidden_state": {0: "batch_size", 1: "sequence_length"},
        },
        opset_version=17,
        dynamo=False,
    )
del pt_model

# 2) Dynamic INT8 Quantization -> menghasilkan model_quantized.onnx
int8_onnx = ONNX_INT8_DIR / "model_quantized.onnx"
quantize_dynamic(str(fp32_onnx), str(int8_onnx), weight_type=QuantType.QUInt8)

# Pastikan seluruh berkas tokenizer yang dibaca `crates/sop-memory-rag/src/embedder.rs` tersedia
REQUIRED_FILES = (
    "model_quantized.onnx",
    "tokenizer.json",
    "config.json",
    "special_tokens_map.json",
    "tokenizer_config.json",
)
for fname in REQUIRED_FILES:
    fpath = ONNX_INT8_DIR / fname
    assert fpath.exists() and fpath.stat().st_size > 0, f"Missing required artifact: {fpath}"

# 3) Smoke-test ONNXRuntime inference (verifikasi output 1024-dim)
sess = ort.InferenceSession(str(ONNX_INT8_DIR / "model_quantized.onnx"), providers=["CPUExecutionProvider"])
sample = tokenizer(
    ["Bagaimana cara membuat Order AO pada environment Prod EBIS?"],
    padding=True,
    truncation=True,
    max_length=128,
    return_tensors="np",
)
ort_inputs = {k: v for k, v in sample.items() if k in {i.name for i in sess.get_inputs()}}
outputs = sess.run(None, ort_inputs)
cls_vec = outputs[0][:, 0, :]
assert cls_vec.shape == (1, 1024), f"Unexpected embedding shape: {cls_vec.shape}"
print(f"ONNX INT8 smoke-test OK: shape={cls_vec.shape}, norm={float(np.linalg.norm(cls_vec)):.4f}")

# 4) Hitung & simpan SHA-256 manifest secara chunked untuk verifikasi integritas saat deploy ke lightvela-vm
def sha256_file(path: Path, chunk_size: int = 1024 * 1024) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fp:
        for chunk in iter(lambda: fp.read(chunk_size), b""):
            h.update(chunk)
    return h.hexdigest()

sha_lines = []
for fname in REQUIRED_FILES:
    fpath = ONNX_INT8_DIR / fname
    digest = sha256_file(fpath)
    sha_lines.append(f"{digest}  {fname}")
    print(f"SHA256 {fname}: {digest} ({fpath.stat().st_size / (1024*1024):.2f} MB)")

(ONNX_INT8_DIR / "SHA256SUMS.txt").write_text("\\n".join(sha_lines) + "\\n", encoding="utf-8")
"""
        ),
        code_cell(
            """# Cell 8 — Kemas Arsip Tarball Drop-In untuk lightvela-vm
import tarfile
from pathlib import Path

ARCHIVE_PATH = Path("/content/exports/bge-m3-mo-ncx-onnx-int8.tar.gz")
with tarfile.open(ARCHIVE_PATH, "w:gz") as tar:
    for item in sorted(ONNX_INT8_DIR.iterdir()):
        if item.is_file():
            tar.add(item, arcname=item.name)

archive_sha = sha256_file(ARCHIVE_PATH)
sha_file = Path(str(ARCHIVE_PATH) + ".sha256")
sha_file.write_text(f"{archive_sha}  {ARCHIVE_PATH.name}\\n", encoding="utf-8")
print(f"Archive siap: {ARCHIVE_PATH} ({ARCHIVE_PATH.stat().st_size / (1024*1024):.2f} MB)")
print(f"Archive SHA-256: {archive_sha}")

# Backup otomatis ke Google Drive (opsional jika Drive dimount di Colab)
try:
    from google.colab import drive
    if AUTO_MOUNT_DRIVE or Path("/content/drive/MyDrive").is_dir():
        if AUTO_MOUNT_DRIVE and not Path("/content/drive/MyDrive").is_dir():
            drive.mount("/content/drive")
        drive_dir = Path("/content/drive/MyDrive/ykztir-ncx-ai/models")
        drive_dir.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ARCHIVE_PATH, drive_dir / ARCHIVE_PATH.name)
        shutil.copy2(sha_file, drive_dir / sha_file.name)
        print("Google Drive backup selesai di:", drive_dir / ARCHIVE_PATH.name)
    else:
        print("Drive not mounted; artifacts remain in /content/exports")
except Exception as exc:
    print(f"Lewati backup Google Drive otomatis ({exc}); silakan unduh manual dari {ARCHIVE_PATH}.")
"""
        ),
        md_cell(
            """## Deployment ke `lightvela-vm` & Qdrant Re-Ingest Runbook

Model hasil kuantisasi ini **drop-in compatible** dengan `/opt/ykztir-ncx-ai/models/bge-m3-onnx-int8` yang dimuat oleh `LocalBgem3Embedder` (`crates/sop-memory-rag/src/embedder.rs`).

> **Penting:** Karena bobot embedding `bge-m3` berubah, **seluruh koleksi vektor Qdrant WAJIB di-re-ingest** setelah pergantian model agar ruang vektor query dan dokumen tetap konsisten!

```bash
# 1. Salin arsip dari mesin lokal ke lightvela-vm
scp bge-m3-mo-ncx-onnx-int8.tar.gz lightvela-vm:/tmp/

# 2. Di lightvela-vm: backup model lama, ekstrak model baru, dan verifikasi SHA-256
ssh lightvela-vm '
  set -euo pipefail
  sudo cp -a /opt/ykztir-ncx-ai/models/bge-m3-onnx-int8 /opt/ykztir-ncx-ai/models/bge-m3-onnx-int8.bak.$(date +%Y%m%d%H%M%S)
  mkdir -p /tmp/bge-m3-staging
  tar -xzf /tmp/bge-m3-mo-ncx-onnx-int8.tar.gz -C /tmp/bge-m3-staging
  (cd /tmp/bge-m3-staging && sha256sum -c SHA256SUMS.txt)
  sudo rsync -av --delete /tmp/bge-m3-staging/ /opt/ykztir-ncx-ai/models/bge-m3-onnx-int8/
  sudo systemctl restart ykztir-triage-api
'

# 3. Verifikasi kesehatan layanan & re-ingest seluruh SOP + domain-pack ke Qdrant
ssh lightvela-vm '
  set -euo pipefail
  curl -fsS http://127.0.0.1:8080/healthz
  cd /opt/ykztir-ncx-ai
  node evals/scripts/ingest_domain_pack.mjs
  # Jalankan ulang pipeline sop-ingestion untuk seluruh SOP aktif (EBIS/RETAIL/WIBS/GENERAL)
  # agar seluruh embedding di Qdrant memakai bobot BGE-M3 fine-tuned terbaru.
'
```
"""
        ),
    ]

    return {
        "nbformat": 4,
        "nbformat_minor": 5,
        "metadata": {
            "kernelspec": {
                "display_name": "Python 3",
                "language": "python",
                "name": "python3",
            },
            "language_info": {
                "name": "python",
                "version": "3.12.0",
            },
            "accelerator": "GPU",
            "colab": {
                "name": "finetune_bgem3_flagembedding_onnx.ipynb",
                "provenance": [],
                "gpuType": "T4",
            },
        },
        "cells": cells,
    }


def write_notebook(output_path: Path | None = None) -> Path:
    target = output_path or (
        REPO_ROOT / "training" / "colab" / "finetune_bgem3_flagembedding_onnx.ipynb"
    )
    target.parent.mkdir(parents=True, exist_ok=True)
    nb = build_notebook()
    target.write_text(
        json.dumps(nb, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
        newline="\n",
    )
    return target


def main() -> int:
    out = write_notebook()
    print(f"Generated notebook: {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
