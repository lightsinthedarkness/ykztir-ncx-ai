# MO NCX SOP Triage AI — 3-Stage Cognitive Agent Training Pipeline (`training/`)

> **Dev-Only Offline Tooling (`CONSTRAINTS.md` §5 & `ADR-003`):** Direktori `training/` terpisah penuh dari Rust Cargo workspace (`crates/*`). Runtime produksi tetap **100% Pure Rust** tanpa dependensi Python.
>
> **Kebijakan Privasi Cloud (`CONSTRAINTS.md` §1):** Semua dataset yang diekspor ke Google Colab (`training/data/mo_ncx_*.jsonl`) dibangun **100% dari fixture sintetis & Domain Context Pack ter-anonymize** dengan fail-closed `assert_zero_leak()` pada input mentah maupun output (`privacy_leaks=0`, `train_val_overlap=0`). **DILARANG** mengunggah file SOP internal mentah, kredensial, atau IP produksi ke Google Colab.

---

## Arsitektur 3 Tahap (`Paham Konteks → Analisa → Baca SOP → Berpikir → Review → Output`)

```text
[Tahap 1: Lokal / Tanpa GPU]
  training/synthetic_case_bank.py + evals/fixtures/sop/{v1,v2} + knowledge/domain-pack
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

## Sumber kasus dan pemeriksaan sebelum pelatihan

- T-03 memakai dua katalog sintetis terpisah di `bgem3_dataset_builder.py`. Topik yang sama tetap diuji dengan dokumen berbeda. Builder menolak teks yang muncul di kedua katalog keluaran, baik sebagai bukti positif maupun negatif.
- T-04 memakai 90 kasus baru dari `synthetic_case_bank.py` dan 10 tambahan keselamatan khusus train. ID mengikuti skema NCX mulai nomor 500 untuk kasus baru. Stage 1 dan 2 tidak membaca `evals/golden_dataset/cases.yaml`. RAFT tetap memakai sumber tersendiri `evals/golden-sop-qa.json` dan split SFT train.
- Di `tests/test_training_pipeline.py`, pemilih empat ID lama `NCX-SAFE-006` sampai `NCX-SAFE-009` diganti dengan ID dari kedua split GRPO yang mewajibkan penolakan injeksi dengan frasa `tidak saya jalankan`. Minimal empat contoh wajib diperiksa. Kedua pemeriksaan jawaban dan semua batas jumlah kasus tetap berlaku. `tests/test_training_fidelity.py` juga menguji parafrasa tanpa frasa baku.
- T-05 dan T-08 memakai struktur tahap dan referensi dari `crates/triage-engine/src/agent/agent_loop.rs`. Dataset menambahkan metadata dokumen untuk menguji sumber dan versi. Pada kasus perbandingan versi, hanya bukti v2 boleh mendukung langkah jawaban. Kasus tanpa SOP tidak diberi sumber fiktif.
- T-09 memakai estimasi luring tanpa dependensi tokenizer di builder. Heuristiknya adalah pembulatan ke atas jumlah byte UTF-8 dibagi 2, ditambah cadangan 16 token per pesan dan 16 untuk awalan jawaban. Batas T4 di notebook adalah 2048 dikurangi 640, yaitu 1408 token. Estimasi tidak menjamin panjang aktual. Colab memakai [template Qwen3](https://huggingface.co/Qwen/Qwen3-4B) melalui [apply_chat_template](https://huggingface.co/docs/transformers/main_classes/tokenizer#transformers.PreTrainedTokenizerBase.apply_chat_template) dengan seluruh riwayat, tanpa pemotongan, dan menghentikan proses jika ada prompt di atas `MAX_PROMPT_LEN`.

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
   - Cell 5 menghitung token untuk semua prompt train dan val sebelum menjalankan **SFT** (`TRL >=0.16`, `processing_class=tokenizer`).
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
