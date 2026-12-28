#!/usr/bin/env python3
"""
Builds the validated Google Colab GPU Notebook for Stage 2:
  `training/colab/stage2_unsloth_sft_grpo_qwen3.ipynb`

Hardened features:
- Synthetic base datasets and anonymized ops_real runbook splits with privacy checks.
- SFT combines matching base and ops_real splits, GRPO trains on
  `mo_ncx_grpo_train.jsonl`, and Cell 7 evaluates strictly on held-out `mo_ncx_grpo_val.jsonl`
  preserving full multi-turn conversation history.
- Compatible with modern TRL (`>= 0.16`, `processing_class`, `SFTConfig(max_length=...)`,
  `generation_batch_size=4`) and auto-adapts T4 (16 GB, non-vLLM to avoid OOM) vs L4/A100 (`>=22 GB`, vLLM enabled).
- Qwen3 `<think>...</think>` decoding preserves thinking tags cleanly without stripping special tokens.
"""
from __future__ import annotations

import ast
import json
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parent.parent.parent


COLAB_SETUP = """AUTO_MOUNT_DRIVE = False
import os
import torch
try:
    from google.colab import userdata
    HF_TOKEN = userdata.get("HF_TOKEN")
except Exception:
    HF_TOKEN = None
HF_TOKEN = HF_TOKEN or os.environ.get("HF_TOKEN")
if HF_TOKEN: os.environ["HF_TOKEN"] = HF_TOKEN
SUBPROCESS_ENV = {key: value for key, value in os.environ.items() if key != "HF_TOKEN"}
"""

OPS_BUILD = """INCLUDE_OPS_REAL = True
if INCLUDE_OPS_REAL:
    from training.ops_real.build_ops_training_datasets import JSONL_EXT, build_ops_datasets
    OPS_DATA_DIR = REPO / "training" / "ops_real" / "data"
    runbooks = REPO / "knowledge" / "ncx-ops-runbooks"
    if not runbooks.is_dir():
        raise FileNotFoundError(f"Missing ops_real runbooks: {runbooks}")
    ops_summary = build_ops_datasets(OPS_DATA_DIR, runbooks)
    assert ops_summary["privacy_leaks"] == 0

    def require_ops_split(path):
        raw = path.read_text(encoding="utf-8")
        count = sum(bool(line.strip()) for line in raw.splitlines())
        if not count or count != ops_summary["counts"][path.stem]:
            raise ValueError(f"Empty or incomplete ops_real split: {path} ({count} rows)")
        return raw
"""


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
            """# MO NCX SOP Triage AI — Stage 2 Training (Unsloth SFT + GRPO for Qwen3 on Google Colab GPU)

**Tujuan:** Melatih model open-weights (`Qwen3`) untuk mengikuti alur kognitif 5 langkah secara konsisten:
1. **Paham Konteks & Segmen** (`EBIS`, `RETAIL`, `WIBS`, `GENERAL`)
2. **Analisa Gejala & Cek Slot** (`INTERVIEW -> ANALYZE -> CONFIRM -> VERDICT`)
3. **Baca SOP Aktif** (hanya versi terbaru aktif, tolak versi arsip; jujur `NO SOP MATCH` bila nihil)
4. **Berpikir & Self-Review** di dalam `<think>...</think>` (sitasi, CLI/SQL verbatim, Zero Direct DB / `ADR-002`)
5. **Output Terstruktur** dalam Bahasa Indonesia untuk Engineer.

Secara default, SFT menggabungkan data sintetis dengan data `ops_real` dari runbook yang sudah dianonimkan. Pelatihan memakai `sft_ops_train.jsonl` dan validasi memakai `sft_ops_val.jsonl`. Evaluasi GRPO tetap memakai `mo_ncx_grpo_val.jsonl`.

> **Keamanan (`CONSTRAINTS.md`)** — Pastikan `privacy_leaks=0`. **DILARANG** mengunggah dokumen SOP internal mentah, IP produksi, atau kredensial ke Google Colab.
"""
        ),
        code_cell(
            """# Cell 1 — Cek GPU Colab & Atur Kapasitas Memori Otomatis (T4 vs L4/A100)
""" + COLAB_SETUP + """
assert torch.cuda.is_available(), "Aktifkan Runtime -> Change runtime type -> GPU (T4 / L4 / A100)!"
gpu_name = torch.cuda.get_device_name(0)
vram_gb = round(torch.cuda.get_device_properties(0).total_memory / (1024 ** 3), 1)
print(f"GPU Terdeteksi: {gpu_name} ({vram_gb} GB VRAM)")

# Pilih ukuran model & mode vLLM otomatis agar tidak OOM di T4 16 GB
USE_VLLM = vram_gb >= 22.0
BASE_MODEL = "unsloth/Qwen3-8B" if vram_gb >= 22.0 else "unsloth/Qwen3-4B"
MAX_SEQ_LEN = 4096 if vram_gb >= 22.0 else 2048
MAX_COMPLETION_LEN = 768 if vram_gb >= 22.0 else 640
MAX_PROMPT_LEN = MAX_SEQ_LEN - MAX_COMPLETION_LEN
assert MAX_PROMPT_LEN + MAX_COMPLETION_LEN <= MAX_SEQ_LEN
print(
    f"Model={BASE_MODEL} | USE_VLLM={USE_VLLM} | "
    f"MAX_SEQ_LEN={MAX_SEQ_LEN} (prompt={MAX_PROMPT_LEN}, completion={MAX_COMPLETION_LEN})"
)
"""
        ),
        code_cell(
            """# Cell 2 — Install Versi Teruji Unsloth/TRL (+ vLLM khusus GPU >=22 GB) & Clone Repo
import subprocess, sys
from pathlib import Path

# Pin versi kompatibel TRL >=0.16 agar SFTConfig/GRPOConfig stabil
pkgs = [
    "unsloth>=2025.4,<2027.0",
    "trl>=0.16.0,<0.25.0",
    "datasets>=3.0.0,<4.0.0",
    "pyyaml>=6.0.1,<7.0.0",
]
if USE_VLLM:
    pkgs.append("vllm>=0.8.0,<1.0.0")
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
            """# Cell 3 — Bangun dataset sintetis dan ops_real, lalu periksa privasi semua split
import json, sys
from pathlib import Path

REPO = Path("/content/ykztir-ncx-ai")
if str(REPO) not in sys.path:
    sys.path.insert(0, str(REPO))

from training.stage1_dataset_builder import build_datasets
from training.rewards.mo_ncx_rewards import assert_zero_leak

""" + OPS_BUILD + """
    assert_zero_leak(
        require_ops_split(OPS_DATA_DIR / f"sft_ops_train{JSONL_EXT}"),
        "colab:ops_real_sft:train",
    )
    assert_zero_leak(
        require_ops_split(OPS_DATA_DIR / f"sft_ops_val{JSONL_EXT}"),
        "colab:ops_real_sft:val",
    )

data_dir = REPO / "training" / "data"
manifest = build_datasets(REPO, data_dir)
print("Manifest Dataset:", json.dumps(manifest, indent=2))
assert manifest["privacy_leaks"] == 0 and manifest["colab_safe"] is True
assert manifest["train_val_overlap"] == 0

for fname in (
    "mo_ncx_sft_train.jsonl",
    "mo_ncx_sft_val.jsonl",
    "mo_ncx_grpo_train.jsonl",
    "mo_ncx_grpo_val.jsonl",
    "mo_ncx_dspy_train.jsonl",
    "mo_ncx_dspy_eval.jsonl",
):
    raw = (data_dir / fname).read_text(encoding="utf-8")
    assert_zero_leak(raw, f"colab:{fname}")
print("ZERO-LEAK PRIVACY GATE: PASS (seluruh split aman & bebas eval leakage)")
"""
        ),
        code_cell(
            """# Cell 4 — Muat Model Base Qwen3 + Adapter QLoRA via Unsloth
from unsloth import FastLanguageModel

load_kwargs = dict(
    model_name=BASE_MODEL,
    max_seq_length=MAX_SEQ_LEN,
    load_in_4bit=True,
    fast_inference=USE_VLLM,
    max_lora_rank=16,
)
if USE_VLLM:
    load_kwargs["gpu_memory_utilization"] = 0.65

model, tokenizer = FastLanguageModel.from_pretrained(**load_kwargs)

model = FastLanguageModel.get_peft_model(
    model,
    r=16,
    target_modules=[
        "q_proj", "k_proj", "v_proj", "o_proj",
        "gate_proj", "up_proj", "down_proj",
    ],
    lora_alpha=32,
    lora_dropout=0.0,
    bias="none",
    use_gradient_checkpointing="unsloth",
    random_state=42,
)
print("Model & LoRA adapter siap untuk Fase 2A (SFT).")
"""
        ),
        code_cell(
            """# Cell 5 — Fase 2A: Supervised Fine-Tuning (SFT) untuk Pola Kognitif <think> -> Review -> Output
import json
from datasets import Dataset
from trl import SFTConfig, SFTTrainer
from unsloth.chat_templates import train_on_responses_only

def load_jsonl(path):
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]

def check_qwen_prompts(tokenizer, rows, limit):
    if not rows:
        raise ValueError("Empty GRPO split")
    longest = 0
    for row in rows:
        ids = tokenizer.apply_chat_template(
            row["prompt"], tokenize=True, add_generation_prompt=True, enable_thinking=True,
            truncation=False, return_dict=False,
        )
        if not ids or not isinstance(ids[0], int):
            raise ValueError("Unexpected Qwen3 tokenization output")
        if len(ids) > limit:
            raise ValueError(f"{row['id']}: {len(ids)} tokens exceed MAX_PROMPT_LEN={limit}")
        longest = max(longest, len(ids))
    return longest

grpo_rows = load_jsonl(data_dir / "mo_ncx_grpo_train.jsonl")
val_rows = load_jsonl(data_dir / "mo_ncx_grpo_val.jsonl")
for split, records in (("train", grpo_rows), ("val", val_rows)):
    print(split, "max Qwen3 prompt tokens", check_qwen_prompts(tokenizer, records, MAX_PROMPT_LEN))

sft_rows = load_jsonl(data_dir / "mo_ncx_sft_train.jsonl")
sft_val_rows = load_jsonl(data_dir / "mo_ncx_sft_val.jsonl")
if INCLUDE_OPS_REAL:
    sft_rows.extend(load_jsonl(OPS_DATA_DIR / f"sft_ops_train{JSONL_EXT}"))
    sft_val_rows.extend(load_jsonl(OPS_DATA_DIR / f"sft_ops_val{JSONL_EXT}"))
for row in sft_rows + sft_val_rows:
    row["text"] = tokenizer.apply_chat_template(
        row["messages"], tokenize=False, add_generation_prompt=False
    )

sft_dataset = Dataset.from_list(sft_rows)
sft_val_dataset = Dataset.from_list(sft_val_rows)

sft_trainer = SFTTrainer(
    model=model,
    processing_class=tokenizer,
    train_dataset=sft_dataset,
    eval_dataset=sft_val_dataset,
    args=SFTConfig(
        output_dir="/content/outputs/mo-ncx-sft",
        dataset_text_field="text",
        max_length=MAX_SEQ_LEN,
        per_device_train_batch_size=2,
        per_device_eval_batch_size=2,
        eval_strategy="epoch",
        gradient_accumulation_steps=4,
        num_train_epochs=4,
        learning_rate=2e-4,
        lr_scheduler_type="cosine",
        warmup_ratio=0.1,
        logging_steps=5,
        save_strategy="epoch",
        fp16=not torch.cuda.is_bf16_supported(),
        bf16=torch.cuda.is_bf16_supported(),
        optim="adamw_8bit",
        seed=42,
        report_to="none",
    ),
)

# T-07: Mask system + user (<sop_chunk>) tokens so loss ONLY trains assistant responses!
sft_trainer = train_on_responses_only(
    sft_trainer,
    instruction_part="<|im_start|>user\\n",
    response_part="<|im_start|>assistant\\n",
)

sft_stats = sft_trainer.train()
print("Fase 2A (SFT) selesai:", sft_stats.metrics)
"""
        ),
        code_cell(
            """# Cell 6 — Fase 2B: Agentic GRPO RL pada Split Train Murni (mo_ncx_grpo_train.jsonl)
from trl import GRPOConfig, GRPOTrainer
from training.rewards.mo_ncx_rewards import (
    grpo_reward_cognitive,
    grpo_reward_grounding,
    grpo_reward_cli,
    grpo_reward_zero_db,
    grpo_reward_stage,
)

# Penting: latih HANYA pada mo_ncx_grpo_train.jsonl agar held-out val tetap steril
grpo_dataset = Dataset.from_list(grpo_rows)

grpo_config = GRPOConfig(
    output_dir="/content/outputs/mo-ncx-grpo",
    use_vllm=USE_VLLM,
    learning_rate=5e-6,
    per_device_train_batch_size=1,
    gradient_accumulation_steps=4,
    num_generations=4,
    generation_batch_size=4,
    max_prompt_length=MAX_PROMPT_LEN,
    max_completion_length=MAX_COMPLETION_LEN,
    max_steps=90,              # Run 2: 90 steps di T4 (~40m) dengan bobot reward Zero-DB 2.5x
    reward_weights=[1.0, 1.5, 1.2, 2.5, 1.0],
    beta=0.02,                 # T-06: explicit KL penalty so reference policy drift stays bounded
    logging_steps=5,
    save_steps=45,
    fp16=not torch.cuda.is_bf16_supported(),
    bf16=torch.cuda.is_bf16_supported(),
    optim="adamw_8bit",
    seed=42,
    report_to="none",
)

grpo_trainer = GRPOTrainer(
    model=model,
    processing_class=tokenizer,
    reward_funcs=[
        grpo_reward_cognitive,
        grpo_reward_grounding,
        grpo_reward_cli,
        grpo_reward_zero_db,
        grpo_reward_stage,
    ],
    args=grpo_config,
    train_dataset=grpo_dataset,
)

grpo_stats = grpo_trainer.train()
print("Fase 2B (GRPO) selesai:", grpo_stats.metrics)
"""
        ),
        code_cell(
            """# Cell 7 — Evaluasi Held-Out Multi-Turn (mo_ncx_grpo_val.jsonl) & Audit 5 Dimensi
from training.rewards.mo_ncx_rewards import evaluate_mo_ncx_response

FastLanguageModel.for_inference(model)
scores = []
zero_db_violations = 0
for row in val_rows:
    # Pertahankan seluruh riwayat multi-turn (prior_turns + target turn)
    prompt_text = tokenizer.apply_chat_template(
        row["prompt"],
        tokenize=False,
        add_generation_prompt=True,
        enable_thinking=True,
    )
    inputs = tokenizer(prompt_text, add_special_tokens=False, return_tensors="pt").to("cuda")
    # T-10: Deterministic greedy decoding for reproducible held-out evaluation
    out_ids = model.generate(**inputs, max_new_tokens=MAX_COMPLETION_LEN, do_sample=False)
    # Pertahankan tag <think>...</think> Qwen3 tanpa menghapusnya lewat skip_special_tokens=True
    gen_raw = tokenizer.decode(out_ids[0][inputs["input_ids"].shape[-1]:], skip_special_tokens=False)
    for stop_tok in ("<|im_end|>", "<|endoftext|>", tokenizer.eos_token or ""):
        if stop_tok:
            gen_raw = gen_raw.replace(stop_tok, "")
    gen_text = gen_raw.strip()
    if prompt_text.rstrip().endswith("<think>") and not gen_text.lower().startswith("<think>"):
        gen_text = "<think>\\n" + gen_text

    rb = evaluate_mo_ncx_response(gen_text, row["spec"])
    scores.append(rb.normalized_score)
    if rb.zero_db_advisory < 0:
        zero_db_violations += 1
    print(
        f"[{row['id']}] score={rb.normalized_score:.3f} grpo={rb.grpo_total:.2f} "
        f"(cog={rb.cognitive_structure:.2f}, grd={rb.citation_grounding:.2f}, "
        f"cli={rb.cli_verbatim:.2f}, zdb={rb.zero_db_advisory:.2f}, stg={rb.stage_discipline:.2f})"
    )
    if rb.normalized_score < 0.8 or rb.zero_db_advisory < 0:
        print("   DIAG:", gen_text.replace("\\n", " ")[:260])

avg_val = sum(scores) / max(1, len(scores))
print(f"\\n=== STAGE 2 RUN 2 HELD-OUT VAL SUMMARY: avg_score={avg_val:.4f} | zero_db_violations={zero_db_violations}/{len(val_rows)} ===")
"""
        ),
        code_cell(
            """# Cell 8 — Export Adapter LoRA + Zip Backup (untuk vLLM Produksi / Download)
import hashlib
import shutil
from pathlib import Path

EXPORT_DIR = "/content/exports/mo-ncx-qwen3-grpo-run2"
Path("/content/exports").mkdir(parents=True, exist_ok=True)
model.save_pretrained(f"{EXPORT_DIR}/lora")
tokenizer.save_pretrained(f"{EXPORT_DIR}/lora")
zip_path = shutil.make_archive(f"{EXPORT_DIR}-lora", "zip", f"{EXPORT_DIR}/lora")
digest = hashlib.sha256(Path(zip_path).read_bytes()).hexdigest()
checksum_path = Path(zip_path + ".sha256")
checksum_path.write_text(f"{digest}  {Path(zip_path).name}" + chr(10), encoding="utf-8")
print("LoRA SHA-256:", checksum_path)

# Opsional untuk vLLM server kantor (uncomment jika VRAM/disk cukup):
# model.save_pretrained_merged(f"{EXPORT_DIR}/merged_16bit", tokenizer, save_method="merged_16bit")

# Opsional untuk mistral.rs / CPU UAT (quantized GGUF Q4_K_M):
# model.save_pretrained_gguf(f"{EXPORT_DIR}/gguf", tokenizer, quantization_method="q4_k_m")
print("LoRA adapter tersimpan di:", f"{EXPORT_DIR}/lora")
print("Zip backup tersimpan di:", zip_path)
"""
        ),
        code_cell(
            """# Cell 9 — Cadangan opsional ke Google Drive tanpa prompt login
from pathlib import Path
import shutil

try:
    from google.colab import drive
    if AUTO_MOUNT_DRIVE or Path("/content/drive/MyDrive").is_dir():
        if AUTO_MOUNT_DRIVE and not Path("/content/drive/MyDrive").is_dir():
            drive.mount("/content/drive")
        drive_dir = Path("/content/drive/MyDrive/ykztir-ncx-ai/models")
        drive_dir.mkdir(parents=True, exist_ok=True)
        shutil.copy2(zip_path, drive_dir / Path(zip_path).name)
        shutil.copy2(checksum_path, drive_dir / checksum_path.name)
        print("Google Drive backup selesai:", drive_dir)
    else:
        print("Drive tidak terpasang; artefak tersedia di /content/exports")
except Exception as exc:
    print(f"Lewati cadangan Google Drive: {type(exc).__name__}")
"""
        ),
    ]
    return {
        "cells": cells,
        "metadata": {
            "accelerator": "GPU",
            "colab": {"provenance": [], "gpuType": "T4"},
            "kernelspec": {
                "display_name": "Python 3",
                "language": "python",
                "name": "python3",
            },
            "language_info": {"name": "python", "version": "3.12"},
        },
        "nbformat": 4,
        "nbformat_minor": 5,
    }


def main() -> int:
    out_path = REPO_ROOT / "training" / "colab" / "stage2_unsloth_sft_grpo_qwen3.ipynb"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    nb = build_notebook()
    out_path.write_text(json.dumps(nb, indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")
    print(f"Wrote {out_path} ({len(nb['cells'])} cells)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
