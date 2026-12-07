# MO NCX SOP Triage AI — 3-Stage Cognitive Agent Training Pipeline (`training/`)

> **Dev-Only Offline Tooling (`CONSTRAINTS.md` §5 & `ADR-003`):** Direktori `training/` terpisah penuh dari Rust Cargo workspace (`crates/*`). Runtime produksi tetap **100% Pure Rust** tanpa dependensi Python.
>
> **Kebijakan Privasi Cloud (`CONSTRAINTS.md` §1):** Semua dataset yang diekspor ke Google Colab (`training/data/mo_ncx_*.jsonl`) dibangun **100% dari fixture sintetis & Domain Context Pack ter-anonymize** dengan fail-closed `assert_zero_leak()` pada input mentah maupun output (`privacy_leaks=0`, `train_val_overlap=0`). **DILARANG** mengunggah file SOP internal mentah, kredensial, atau IP produksi ke Google Colab.

---

## Arsitektur 3 Tahap (`Paham Konteks → Analisa → Baca SOP → Berpikir → Review → Output`)

```text
[Tahap 1: Lokal / Tanpa GPU]
  evals/golden_dataset/cases.yaml + evals/fixtures/sop/{v1,v2} + knowledge/domain-pack
    -> training/stage1_dataset_builder.py  (zero-leak & stratified disjoint train/val JSONL)
    -> training/stage1_dspy_gepa_optimizer.py (DSPy/GEPA 5-arg metric + hardened skills audit)
    -> skills/{ebis,retail,wibs,general}.md (v2 deployed ke triage-engine)

[Tahap 2: Google Colab GPU (T4 16GB / L4 24GB / A100)]
  training/colab/stage2_unsloth_sft_grpo_qwen3.ipynb
    -> Fase 2A: Unsloth QLoRA SFT (mo_ncx_sft_train.jsonl) -> pola <think> + Bahasa Indonesia MO NCX
    -> Fase 2B: TRL GRPOTrainer (mo_ncx_grpo_train.jsonl, 0% eval leakage) + 5 Reward MO NCX
    -> Fase 2C: Evaluasi held-out multi-turn (mo_ncx_grpo_val.jsonl) + Export LoRA / vLLM / GGUF

[Tahap 3: Continuous Agentic RL (GPU Server Kantor / Cluster)]
  -> training/stage3_verifiers_env.py          (offline multi-turn search_sop RL simulator + template)
  -> training/stage3_agent_lightning_bridge.py (non-intrusive fail-closed rollout exporter + template)
  -> training/configs/{prime_verifiers_mo_ncx.toml, agent_lightning_verl_mo_ncx.yaml}
```

---

## Cara Menjalankan

### Tahap 1 — Dataset Sintetis Ter-Anonymize & Optimasi Prompt/Skill (Lokal)
```powershell
py -3 training/stage1_dataset_builder.py
py -3 training/stage1_dspy_gepa_optimizer.py --mode offline-eval
# Opsional saat vLLM GPU aktif (API key via env var DSPY_API_KEY, bukan CLI flag):
# $env:DSPY_API_KEY="EMPTY"; py -3 training/stage1_dspy_gepa_optimizer.py --mode dspy-gepa --api-base http://127.0.0.1:8000/v1 --model Qwen/Qwen3-8B
```

### Tahap 2 — Unsloth SFT + GRPO di Google Colab GPU
1. Buka `training/colab/stage2_unsloth_sft_grpo_qwen3.ipynb` di Google Colab (`Runtime -> Change runtime type -> T4 / L4 / A100 GPU`).
2. Jalankan Cell 1–8 berurutan:
   - Cell 1 otomatis menyesuaikan `USE_VLLM` (`False` di T4 16 GB agar bebas OOM; `True` di L4/A100 `>=22 GB`) dan batas `MAX_PROMPT_LEN + MAX_COMPLETION_LEN <= MAX_SEQ_LEN`.
   - Cell 3 membangun dataset sintetis ter-stratifikasi dan memverifikasi `assert_zero_leak()` pada seluruh 6 split.
   - Cell 5 menjalankan **SFT** (`TRL >=0.16`, `processing_class=tokenizer`).
   - Cell 6 menjalankan **GRPO** khusus pada `mo_ncx_grpo_train.jsonl` dengan 5 reward (`training/rewards/mo_ncx_rewards.py`).
   - Cell 7 mengevaluasi held-out multi-turn `mo_ncx_grpo_val.jsonl` sambil mempertahankan tag `<think>...</think>` Qwen3.
   - Cell 8 mengekspor adapter LoRA / Merged 16-bit (`vLLM`) atau GGUF (`mistral.rs`).

### Tahap 3 — Multi-Turn Agentic RL Simulator & Bridge
```powershell
py -3 training/stage3_verifiers_env.py
py -3 training/stage3_agent_lightning_bridge.py
```
File di `training/configs/` (`prime_verifiers_mo_ncx.toml` dan `agent_lightning_verl_mo_ncx.yaml`) adalah template deklaratif untuk dipasang ke `verifiers.MultiTurnEnv` / Hydra CLI `veRL` pada server GPU internal.

### Unit & Security Test Suite
```powershell
py -3 -m unittest discover -s training/tests -v
```
