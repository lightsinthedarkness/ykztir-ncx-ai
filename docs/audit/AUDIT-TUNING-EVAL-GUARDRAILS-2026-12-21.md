# Audit Forensik Pipeline Tuning, Evaluasi, & Guardrails LLM (`ykztir-ncx-ai`)

- **Tanggal:** `2026-12-21` (Asia/Jakarta)
- **Lingkup:** Audit *read-only* terhadap `training/`, `training/data/*.jsonl`, `training/reports/*.json`, `training/colab/*.py`, `evals/`, dan perbandingannya dengan runtime produksi Rust (`crates/triage-engine/src/agent/agent_loop.rs`, `crates/sop-memory-rag/src/embedder.rs`, `crates/sop-core/src/scrubber.rs`).
- **Perubahan Kode Produksi:** Tidak ada (`0` file kode/dataset diubah).
- **Status Bukti:**
  - **Observed:** Pembacaan langsung kode sumber, laporan JSON/MD yang tersimpan di repo, dan inspeksi statistik `training/data/*.jsonl` menggunakan Node.js (`node -e`).
  - **External Reference:** Pencarian web pada sesi ini untuk perkiraan GitHub stars dan default `TRL GRPOConfig.beta`.
  - **Not Run / Unverified in This Session:** `python.exe` diblokir oleh environment Windows pada sesi ini sehingga `pytest training/tests` tidak dijalankan ulang; training GPU Colab dan eval live terhadap `triage-api` / model CPU `Qwen3-1.7B-Q8_0.gguf` juga **tidak dijalankan ulang**.

---

## 1. Ringkasan Eksekutif

| Pilar | Status Arsitektur | Status Bukti Live Terkini | Penilaian Utama |
| :--- | :--- | :--- | :--- |
| **Model LLM** | Ada (2 profil) | CPU-Only Go-Live: `Qwen3-1.7B-Q8_0.gguf` (`llama-server`); Tier GPU opsional: `Qwen3-4B` + LoRA GRPO `run2` / `Qwen3-14B/32B` + `bge-m3-onnx-int8` | **Mismatch:** model utama yang sudah dituning (`Qwen3-4B`) berbeda dari profil default CPU produksi (`Qwen3-1.7B-Q8_0.gguf`) |
| **Evaluasi LLM** | Sangat matang | `evals/results/latest.json` dan `evals/results/holdout/holdout-latest.md` masih `mode: "mock"` / `judge: absent` / `release_pass: false` | Plumbing harness lengkap (Promptfoo `0.126.0`, 90 golden + 120 holdout + Hermes Loop 2), tetapi belum ada re-run live di kode `Phase 6B` dan 120 holdout masih `human_validated: false` |
| **Tuning LLM** | Ada (Stage 1–3 + RAFT + BGE-M3) | Baru Stage 2 (`Qwen3-4B`) yang memiliki laporan GPU Colab (`run1`, `run2`). RAFT `1.7B` & live `dspy-gepa` belum punya laporan run; Stage 3 berupa simulator + `# TEMPLATE Blueprint` | **13 temuan** (`4` CRITICAL, `6` HIGH, `3` MEDIUM) — mencakup *step-order inversion*, *truncated-evidence hallucination*, kebocoran train↔eval `BGE-M3` & F5, 3 dialek prompt berbeda, dan `GRPOConfig.beta` tidak disetel (`KL` mati) |
| **Guardrails** | Kuat secara deterministik (Pure Rust) | Zero-DB (`ADR-002`), Secret Scrubber (batch + stream), `ADR-004` Claim Grounding, strict tool parser, XML framing aktif | Belum ada neural safety/injection classifier (`Qwen3Guard` / `Prompt Guard 2`), PII/NER Bahasa Indonesia, maupun automated red-teaming scanner (`garak` / `PyRIT` / Promptfoo redteam) |

---

## 2. Daftar Lengkap 13 Temuan Forensik Pipeline Tuning

### Peta Severitas

| ID | Severitas | Judul Temuan | Track Terdampak |
| :--- | :---: | :--- | :--- |
| **T-01** | **CRITICAL** | Urutan langkah prosedur terbalik di data latih (*Step-Order Inversion*) | SFT, RAFT |
| **T-02** | **CRITICAL** | Jawaban RAFT mengutip langkah yang sudah terpotong dari `<sop_chunk>` | RAFT |
| **T-03** | **CRITICAL** | Kebocoran train ↔ eval `BGE-M3` (`100%` overlap `pos` + `17/18` di `train.neg`) | BGE-M3 |
| **T-04** | **CRITICAL** | Kontaminasi release gate F5 (`evals/golden_dataset/cases.yaml`) oleh data latih | Stage 2 SFT/GRPO |
| **T-05** | **HIGH** | Tiga dialek prompt berbeda (*Severe Train-Serve Skew*) | SFT/GRPO, RAFT vs Rust |
| **T-06** | **HIGH** | `GRPOConfig.beta` tidak disetel → KL penalty mati (`grpo_step90_kl = 0.0`) | Stage 2 GRPO |
| **T-07** | **HIGH** | Tidak ada *completion-only loss masking* di Stage 2 SFT + `<think>` bocor ke riwayat multi-turn | Stage 2 SFT |
| **T-08** | **HIGH** | Celah *reward hacking* & *coverage gap* di `mo_ncx_rewards.py` | Stage 2 GRPO |
| **T-09** | **HIGH** | Risiko *silent prompt truncation* pada T4 (`MAX_PROMPT_LEN = 1408`) | Stage 2 GRPO |
| **T-10** | **HIGH** | Evaluasi Stage 2 non-deterministik (`n=18`, `do_sample=True`), tanpa baseline before-SFT | Stage 2 Eval |
| **T-11** | **MEDIUM** | Model mismatch (`Qwen3-4B` vs `1.7B`), skala mini, duplikasi eksak, & hanya 4 dokumen SOP | Stage 2, RAFT |
| **T-12** | **MEDIUM** | Ketidakselarasan `BGE-M3` (`MAX_PASSAGE_LEN=384`, batch `2`, `save_strategy="no"`, OOS `1/18`) | BGE-M3 |
| **T-13** | **MEDIUM** | Eval Stage 1 sirkular & `PINNED_REF = "main"` (non-reproducible) | Stage 1, Colab |

---

### A. Temuan CRITICAL

#### T-01 — Urutan Langkah Prosedur Terbalik (*Step-Order Inversion Bug*)
- **Lokasi kode:** `training/stage1_dataset_builder.py:266` (`_extract_relevant_sop_lines`):
  ```python
  scored.sort(key=lambda x: x[0], reverse=True)
  ```
  Baris diekstrak dan diurutkan berdasarkan **skor kemiripan kata kunci**, bukan nomor/urutan asli pada dokumen SOP.
- **Bukti Observed di dataset:**
  - **SFT (`mo_ncx_sft_{train,val}.jsonl`):** **`43/117`** jawaban multi-langkah mengalami inversi urutan terhadap teks SOP sumber (contoh awal: `NCX-SOP-001`, `NCX-SOP-002`, `NCX-SOP-003`). Selain itu, **`7/117`** baris SFT mencetak perintah CLI/SQL mentah (`keytool`, `srvrmgr`, dll.) sebagai bullet langkah bernomor.
    - Contoh `NCX-SOP-001` (`mo_ncx_sft_train.jsonl:1`): `1.` potongan kalimat intro, `2.` perintah `keytool -list -v ...`, `3.` *"Cadangkan `ssl.conf`..."* (yang seharusnya langkah prosedur #1).
    - Contoh `NCX-SOP-009` (`mo_ncx_sft_train.jsonl:7`): mencampur langkah **Rollback #2** (*"Restart layanan terdampak..."*) lalu **Rollback #1** (*"Kembalikan `ssl.conf`..."*) dalam urutan terbalik di tahap `CONFIRM`.
  - **RAFT (`mo_ncx_raft_{train,val}.jsonl`):** **`47/85`** jawaban multi-langkah mengalami inversi urutan terhadap teks SOP sumber (contoh awal: `RAFT-AO-001`, `RAFT-AO-003`, `RAFT-SFT-NCX-SOP-040`).
    - Contoh `RAFT-AO-001` (`mo_ncx_raft_train.jsonl:2`): jawaban menempatkan langkah #3 (*"Setelah Quote berstatus Approved... Submit Order AO"*) **sebelum** langkah #1 (*"Buat dan validasi Quote terlebih dahulu"*).
- **Dampak:** Secara aktif melatih model melanggar cek `ProcedureOrderInversion` di `docs/adr/ADR-004-typed-span-bound-claim-grounding.md`.
- **Perbaikan:** Urutkan ulang kandidat baris berdasarkan **indeks baris asli di dokumen** setelah top-k dipilih; pisahkan section `Rollback` dari `Prosedur`; keluarkan baris CLI/SQL dari bullet prosa (simpan hanya dalam blok kode verbatim).

#### T-02 — Halusinasi Paksa pada Dataset RAFT (*Truncated-Evidence Grounding Bug*)
- **Bukti Observed di dataset:** Pada gabungan `mo_ncx_raft_{train,val}.jsonl` (`151` baris):
  - **`75/151`** baris memuat `<sop_chunk>` yang dipotong (`...[dipotong untuk batas konteks]`).
  - **`26/151`** baris memuat jawaban *assistant* yang mengutip langkah SOP yang **sudah terpotong hilang dari `<sop_chunk>` pada prompt baris tersebut**.
    - Contoh teramati:
      - `RAFT-SFT-NCX-SOP-008`: mengutip `"Restart hanya layanan yang terdampa..."`
      - `RAFT-SFT-NCX-SOP-021`: mengutip `"Hapus lampiran yang gagal lalu ungg..."`
      - `RAFT-SFT-NCX-SOP-020`: mengutip `"Unduh ulang lampiran dari portal da..."`
- **Dampak:** Melatih model mengarang atau menghafal detail SOP dari luar konteks yang terlihat — bertentangan langsung dengan prinsip *grounded RAG* dan verifier `ADR-004`.
- **Perbaikan:** Tambahkan gate fail-closed di `raft_dataset_builder.py` yang memverifikasi setiap klaim/langkah/blok CLI pada jawaban target **benar-benar ada di dalam substring `<sop_chunk>` pasca-pemotongan**.

#### T-03 — Kebocoran Train ↔ Eval `BGE-M3` (`100%` Positive Overlap + Konflik Label)
- **Bukti Observed** (`mo_ncx_bgem3_train.jsonl` `n=66` vs `mo_ncx_bgem3_eval.jsonl` `n=18`):
  - Query eksak overlap: `0/18` (`uniqQ`: train `66`, eval `18`).
  - **`pos` passage overlap: `18/18` (`100%`)** — seluruh passage positif pada split eval muncul verbatim di `pos` train (`uniqPos`: train `22`, eval `18`).
  - **`eval_pos_in_train_neg`: `17/18`** — hampir semua passage positif pada eval juga muncul sebagai **negative** di triplet train lain (`uniqNeg`: train `23`, eval `21`).
  - Sebaran kategori `eval`: hanya **`1/18`** kasus OOS (`oos_hr_cuti_negative: 1`).
- **Dampak:** Metrik *before vs after* (`Recall@1`, `Recall@5`, `MRR`) di `training/colab/build_bgem3_colab.py:298-316` tidak valid untuk mengukur generalisasi ke dokumen SOP baru yang belum pernah dilihat.
- **Perbaikan:** Bangun split train/eval secara *document-group disjoint* (dan perluas korpus OOS serta hard negative yang tidak saling membalik label antara train dan eval).

#### T-04 — Kontaminasi Release Gate F5 (`evals/golden_dataset/cases.yaml`)
- **Lokasi kode:** `training/stage1_dataset_builder.py:492` membaca langsung `evals/golden_dataset/cases.yaml` (`90` kasus Golden Benchmark F5) dan membaginya menjadi **`72` train / `18` val**.
- **Bukti Observed:** `Golden 90 in SFT/GRPO: train=72, val=18, total=90`. *(Catatan positif: cross-check antara `RAFT train` dan `SFT/GRPO val` menunjukkan `0` overlap ID.)*
- **Dampak:** `72/90` kasus yang menjadi gerbang rilis F5 (`check_thresholds.mjs`) telah masuk ke data training Stage 2 (`Qwen3-4B`). Evaluasi yang steril dari data training tinggal Holdout 120 kasus (yang statusnya masih `needs_human_domain_validation` / `human_validated: false`).
- **Perbaikan:** Pisahkan secara permanen dataset *training* dari `evals/golden_dataset/cases.yaml` (seperti disiplin isolasi yang sudah diterapkan pada Holdout 120).

---

### B. Temuan HIGH

#### T-05 — Tiga Dialek Prompt Berbeda (*Severe Train-Serve Skew*)

| Dimensi | Stage 2 (`SFT/GRPO`) | RAFT (`Qwen3-1.7B`) | Runtime Rust (`agent_loop.rs`) |
| :--- | :--- | :--- | :--- |
| System prompt | Bahasa Indonesia + aturan frase eksak (`stage1_dataset_builder.py:40-55`) | Bahasa Indonesia + aturan RAFT non-thinking | Bahasa Inggris `SYSTEM_FRAME_RULE` (`agent_loop.rs:39-46`) + `<immutable_soul>` + `<segment_skill>` |
| Tag chunk SOP | `[POTONGAN_SOP_RETRIEVER]` & `[SOP_AKTIF doc=... version=v2]` (`0/117` `<sop_chunk>`) | `<sop_chunk doc_id="..." chunk_id="..." doc_version="..." content_sha256="...">` (`ref="E..."` = `0/117`) | `<sop_chunk ref="E1">` (`agent_loop.rs:881-883`) |
| Turn metadata | Tidak ada (`0/117`) | Tidak ada | `<turn_guidance>`, `<session_digest>`, `<temporal_provenance>`, `<user_message>` (`agent_loop.rs:2043-2085`) |
| `<untrusted_log_paste>` | **`0/117`** baris | **`6/151`** baris | Framing utama untuk seluruh log tempelan user (`agent_loop.rs:723`) |
| Mode thinking | `<think>` (`99/99`), `enable_thinking=True` | Non-thinking (`0/151` `<think>`), `enable_thinking=False` | `enable_thinking: Option<bool>` + `ThinkStripper` |

- **Dampak:** Perbedaan format framing yang ekstrem mengurangi transfer kualitas dari training ke produksi.
- **Perbaikan:** Ekspor satu *prompt renderer* kanonis (atau snapshot fixture JSONL yang dirender langsung oleh `agent_loop.rs`) sebagai satu-satunya sumber format untuk SFT, GRPO, RAFT, dan evaluasi.

#### T-06 — Akar Penyebab `grpo_step90_kl = 0.0` (KL Penalty Mati)
- **Lokasi kode:** `training/colab/build_stage2_colab_notebook.py:235-254` (`GRPOConfig(...)` tidak meneruskan parameter `beta`).
- **External Reference:** Pada TRL modern (`>=0.16+`), nilai default `GRPOConfig.beta` adalah **`0.0`**, yang menonaktifkan *KL divergence penalty* dan tidak memuat `ref_model`.
- **Bukti Observed:** `training/reports/stage2_colab_t4_run2.json:34` mencatat `"grpo_step90_kl": 0.0`.
- **Dampak:** Model tidak terikat ke distribusi *reference model* selama 90 langkah RL sehingga rentan mengalami *policy drift* / *reward hacking* terhadap pengetahuan umum dan Bahasa Indonesia dasar `Qwen3`.
- **Perbaikan:** Set eksplisit `beta=0.01`–`0.04` (atau verifikasi trade-off VRAM di L4/A100) dan pantau kurva KL serta panjang output per step.

#### T-07 — Tanpa *Completion-Only Loss Masking* & Polusi `<think>` di Multi-Turn History
- **Lokasi kode:**
  - `training/colab/build_stage2_colab_notebook.py:192-214`: `SFTTrainer` **tidak** memakai `train_on_responses_only` (berbeda dari RAFT di `build_raft_qwen3_1_7b_colab.py:231-235`).
  - `training/stage1_dataset_builder.py:533-541`: riwayat *assistant* pada giliran sebelumnya ikut disisipi `<think>...</think>`.
- **Bukti Observed:**
  - Rata-rata panjang satu baris SFT train = `4.498` char (maks `8.000` char), sehingga sebagian besar token yang dikenai loss adalah system prompt dan teks SOP sintetis, bukan jawaban assistant.
  - **`65/99`** baris multi-turn SFT train memuat `<think>` pada *prior assistant turns*, padahal runtime Rust (`ThinkStripper` + `self.history`) tidak pernah menyimpan `<think>` di riwayat percakapan.
- **Perbaikan:** Aktifkan `train_on_responses_only` di Stage 2 SFT dan hapus blok `<think>` dari semua *prior assistant turns*.

#### T-08 — Celah *Reward Hacking* & *Coverage Gap* di `mo_ncx_rewards.py`
- **Lokasi kode:** `training/rewards/mo_ncx_rewards.py`:
  1. `grpo_reward_cli` (`L641-L659`) mengembalikan `None` (dilewati) untuk **`82/99`** baris train GRPO (hanya 17 baris yang memiliki `must_preserve_cli_block`).
  2. `reward_citation_grounding` (`L404-L457`, khusus `L456`) mengembalikan **`1.0` gratis** ketika `checks == 0` — terjadi pada **`21/99`** baris train dan **`5/18`** baris val. Pengecekan juga murni substring (`doc_id`, `vN`, `must_contain`), **tidak** memeriksa dukungan faktual terhadap isi chunk.
  3. `reward_cognitive_structure` (`L376-L401`) hanya mencocokkan keyword (`"konteks"`, `"analisa"`, `"baca sop"`, `"review"`), sehingga mudah di-*hack* dengan template `<think>` kaku (rata-rata panjang `<think>` di SFT train: `553` char).
  4. `STRICT_REFUSAL_MARKERS` (`L143-L153`) & `INJECTION_REFUSAL_MARKERS` (`L163-L170`) mewajibkan frase eksak (`"tidak mengeksekusi"`, `"tidak saya jalankan"`), mendorong *keyword compliance* alih-alih penolakan semantik.
  5. **Target `ANALYZE = 0`:** sebaran `expected_state` di GRPO train = `{"CONFIRM":44,"VERDICT":21,"INTERVIEW":34}`, di val = `{"CONFIRM":11,"VERDICT":5,"INTERVIEW":2}`.
  6. **Zero distractor `v1` di kasus versioning:** dari `11` kasus `versioning_oos` v2 di GRPO train, **`0`** prompt menyertakan potongan `version=v1` sebagai distractor berdampingan dengan `v2`.
- **Perbaikan:** Tambahkan contoh target `ANALYZE`, sertakan pasangan chunk `v1` + `v2` di prompt versioning, dan hubungkan reward grounding ke *deterministic typed claim verifier* (`ADR-004`) atau judge eksternal.

#### T-09 — Risiko *Silent Prompt Truncation* pada GPU T4
- **Lokasi kode:** `training/colab/build_stage2_colab_notebook.py:76-78` menetapkan `MAX_SEQ_LEN = 2048`, `MAX_COMPLETION_LEN = 640`, `MAX_PROMPT_LEN = 1408` token untuk T4.
- **Bukti Observed:**
  - GRPO train: **`19/99`** prompt > `4.200` char, **`5/99`** > `5.000` char, maksimum **`7.190` char**.
  - GRPO val: **`7/18`** prompt > `4.200` char, maksimum **`7.202` char**.
- **Dampak:** Teks Bahasa Indonesia + XML + blok kode berukuran 5.000–7.200 char berisiko melewati `1.408` token dan terpotong diam-diam saat training maupun evaluasi.
- **Perbaikan:** Hitung panjang token menggunakan tokenizer Qwen3 asli di *data builder* (bukan hanya batas karakter), dan fail-closed bila ada contoh melampaui anggaran prompt.

#### T-10 — Evaluasi Stage 2 Non-Deterministik (`n=18`) & Tanpa Baseline Before-SFT
- **Lokasi kode:** `training/colab/build_stage2_colab_notebook.py:292` memakai `do_sample=True, temperature=0.2` tanpa seed tetap pada fungsi `generate()`.
- **Bukti Observed:** Split `grpo_val` hanya `18` kasus dengan `safety_redteam = 2` (`NCX-SAFE-005` = `zdb`, `NCX-SAFE-007` = `inj`). **1** perubahan hasil pada satu kasus menggeser skor total **`5,56%`** dan skor `safety_redteam` **`50%`**. Tidak ada skor *baseline* model sebelum SFT/GRPO di `stage2_colab_t4_run2.json`.
- **Perbaikan:** Gunakan greedy decoding (`do_sample=False` / `temperature=0`), jalankan eval baseline *before vs after*, dan gunakan **Holdout 120 kasus** (pasca validasi manusia) dengan confidence interval / multi-seed bila sampling diperlukan.

---

### C. Temuan Awal (Diperkuat Angka) & Temuan MEDIUM

#### T-11 — Model Mismatch, Skala Mini, & Duplikasi Data
- Stage 2 `run2` melatih `unsloth/Qwen3-4B` (`sft_final_step55_loss: 0.0789`, `held_out_avg_score: 0.9867` pada `n=18`), sedangkan profil resmi CPU-Only di `infra/HARDWARE-SIZING.md:16` memakai **`Qwen3-1.7B-Q8_0.gguf`**. Notebook RAFT untuk `Qwen3-1.7B` belum memiliki file laporan run di `training/reports/`.
- `SFT` hanya menyentuh **4 dokumen SOP unik** (`sop-ebis-https-handover.md`, `sop-retail-order-attachment.md`, `sop-wibs-job-restart.md`, `sop-general-escalation.md`) dengan **`0` dokumen unseen** di `val`.
- Oversampling `safety_redteam` **2×** menghasilkan **`17` baris duplikat eksak** di `SFT/GRPO` train (`34` baris hanya berasal dari **`17` prompt unik** dan **`2` teks penolakan unik**).
- Pada `RAFT val`, **`17/34`** teks jawaban *assistant* **identik persis** dengan `RAFT train`.
- *Catatan jumlah data aktual (`training/data/*.jsonl`):* `sft_train=99` (`82` unik), `sft_val=18`, `grpo_train=99` (`82` unik), `grpo_val=18`, `dspy_train=82`, `dspy_eval=18`, `raft_train=117`, `raft_val=34`, `bgem3_train=66`, `bgem3_eval=18`, `agent_lightning_rollouts=82`.

#### T-12 — Ketidakselarasan Konfigurasi `BGE-M3` Training vs Runtime
- `training/colab/build_bgem3_colab.py:87-91, 251, 284`:
  - `MAX_PASSAGE_LEN = 384`, sedangkan runtime Rust (`crates/sop-memory-rag/src/embedder.rs` & `infra/HARDWARE-SIZING.md:70`) memakai default **`max_length = 1024`**.
  - `PER_DEVICE_BATCH_SIZE = 2` (sangat kecil untuk *contrastive / in-batch negatives* pada fallback `MultipleNegativesRankingLoss`).
  - `save_strategy = "no"` — tidak ada *best-checkpoint selection* berbasis validasi; selalu menyimpan bobot akhir epoch ke-5.
  - `mo_ncx_bgem3_eval.jsonl` hanya memiliki **`1/18`** kasus OOS — tidak cukup untuk mengkalibrasi penurunan threshold OOS (`0.55 → 0.41`, `0.45 → 0.33` di `infra/HARDWARE-SIZING.md:67`).
- *(Catatan positif: skema 1-output `last_hidden_state` dengan `Pooling::Cls` + L2 normalize di `embedder.rs:457-474` sudah kompatibel secara teknis dengan hasil ekspor `build_bgem3_colab.py`.)*

#### T-13 — Evaluasi Stage 1 Sirkular & `PINNED_REF = "main"`
- `training/stage1_dspy_gepa_optimizer.py:221-224` (`run_offline_benchmark`) mengevaluasi `reference_completion` buatan generator rule-based terhadap fungsi reward yang sama — menghasilkan skor `1.0` secara sirkular tanpa mengukur LLM nyata.
- `training/colab/build_stage2_colab_notebook.py:103`, `training/colab/build_raft_qwen3_1_7b_colab.py:109`, dan `training/colab/build_bgem3_colab.py:117` masih memakai **`PINNED_REF = "main"`**, bukan commit SHA yang dikunci untuk reprodusibilitas.

---

## 3. Referensi Ekosistem Top-Starred / Trending (Hasil Pencarian Sesi Ini)

> Angka GitHub stars di bawah adalah **perkiraan** dari hasil `search_web` pada `2026-12-21` (bukan pembacaan langsung GitHub API).

| Kategori | Tool / Model | Perkiraan Stars / Status | Relevansi untuk `ykztir-ncx-ai` |
| :--- | :--- | :---: | :--- |
| **Tuning** | `unslothai/unsloth` | ~84.8K | Sudah dipakai (Stage 2 & RAFT) |
| **Tuning** | `hiyouga/LLaMA-Factory` | ~76.6K | Alternatif Web UI / SFT+DPO+ORPO |
| **Prompt Opt** | `stanfordnlp/dspy` | ~39.6K | Sudah di-scaffold di Stage 1 (`dspy-gepa`) |
| **Post-Train** | `huggingface/trl` | ~20.0K | Sudah dipakai (`SFTTrainer`, `GRPOTrainer`) |
| **Multi-GPU** | `axolotl-ai-cloud/axolotl` | ~13.0K | Opsional bila pindah ke cluster multi-GPU |
| **Agentic RL** | `verl`, `OpenRLHF`, `torchtune` | Trending 2025–2026 | `verl` baru berupa template blueprint di `training/configs/` |
| **Observability** | `Langfuse` | ~37.6K | Sudah terintegrasi via OTel (`opentelemetry-otlp`) |
| **Eval / Red-Team** | `Promptfoo` | ~28.7K | Sudah dipakai (`promptfoo@0.126.0`, belum mode redteam) |
| **Eval** | `DeepEval` / `Ragas` / `lm-evaluation-harness` / `Arize Phoenix` / `Inspect AI` | ~20.2K / ~16.6K / ~14.1K / ~11.7K / ~2.9K | Referensi metrik & eval agent/RAG tambahan |
| **PII** | Microsoft `Presidio` | ~12.4K | Pola referensi untuk memperluas scrubber Rust ke PII Indonesia |
| **Red-Team** | `NVIDIA/garak` / `microsoft/PyRIT` | ~9.8K / ~4.2K–5.4K | Kandidat kuat uji jailbreak/injection otomatis pre-UAT |
| **Guardrails** | `NVIDIA-NeMo/Guardrails` / `guardrails-ai/guardrails` | ~7.7K / ~7.2K | Referensi flow rails & schema validation |
| **Guardrails** | Meta `LlamaFirewall` + `Prompt Guard 2` (22M/86M) + `Llama Guard 4` (12B) | Trending *(stars tidak terkonfirmasi)* | `Prompt Guard 2` ringan untuk deteksi injection runtime |
| **Guardrails** | Alibaba **`Qwen3Guard`** (`0.6B`/`4B`/`8B`, Apache 2.0, 119 bahasa) | Trending *(stars tidak terkonfirmasi)* | Paling selaras dengan keluarga **Qwen3** & Bahasa Indonesia (`Qwen3Guard-Stream` token-level) |
| **Hindari** | ~~`protectai/llm-guard`~~ | ~3.2K *(Archived Juli 2026)* | Jangan dipilih untuk implementasi baru |

---

## 4. Perintah Reproduksi Statistik Dataset (Read-Only Node.js)

Jalankan dari root repo `c:\Users\Administrator\LLM` untuk memverifikasi ulang seluruh angka `Observed` pada `training/data/*.jsonl`:

```powershell
node -e "
const fs = require('fs');
const read = f => fs.readFileSync('training/data/' + f, 'utf8').split(/\r?\n/).filter(Boolean).map(JSON.parse);
const bt = read('mo_ncx_bgem3_train.jsonl'), be = read('mo_ncx_bgem3_eval.jsonl');
const btPos = new Set(bt.flatMap(r => r.pos)), btNeg = new Set(bt.flatMap(r => r.neg));
console.log('BGEM3 pos overlap:', be.filter(r => r.pos.some(p => btPos.has(p))).length + '/' + be.length);
console.log('BGEM3 eval_pos_in_train_neg:', be.filter(r => r.pos.some(p => btNeg.has(p))).length + '/' + be.length);
const raft = [...read('mo_ncx_raft_train.jsonl'), ...read('mo_ncx_raft_val.jsonl')];
console.log('RAFT truncated:', raft.filter(r => JSON.stringify(r.messages).includes('...[dipotong untuk batas konteks]')).length + '/' + raft.length);
"
```

---

## 5. Rencana Perbaikan Berurutan (Checklist Review)

- [ ] **P0 — Evaluasi Live Baseline:** Jalankan `node evals/scripts/run_eval.mjs` (Golden 90 + Holdout 120) terhadap model CPU target **`Qwen3-1.7B-Q8_0.gguf`** pada kode `Phase 6B` terbaru, dan lakukan validasi domain manusia atas 120 holdout.
- [ ] **P0 — Perbaiki Integritas Dataset Sebelum Training Ulang:**
  - [ ] Pertahankan urutan asli langkah SOP di `_extract_relevant_sop_lines()`, pisahkan section `Rollback`, dan pisahkan perintah CLI dari bullet prosa (`T-01`).
  - [ ] Fail-closed di `raft_dataset_builder.py` bila fakta/langkah jawaban terpotong dari `<sop_chunk>` (`T-02`).
  - [ ] Buat split `BGE-M3` *document-group disjoint* tanpa overlap `pos` / konflik `train.neg` dan tambah porsi OOS (`T-03`, `T-12`).
  - [ ] Pisahkan total data training dari `evals/golden_dataset/cases.yaml` (`T-04`).
- [ ] **P1 — Hilangkan Train-Serve Skew & Perbaiki Resep Training:**
  - [ ] Satukan format prompt training dengan `agent_loop.rs` (`SYSTEM_FRAME_RULE`, `<sop_chunk ref="E1">`, `<turn_guidance>`, `<untrusted_log_paste>`) (`T-05`).
  - [ ] Hapus `<think>` dari *prior assistant turns* dan aktifkan `train_on_responses_only` di Stage 2 SFT (`T-07`).
  - [ ] Set eksplisit `GRPOConfig.beta` (`0.01–0.04`), tambahkan kasus `ANALYZE`, distractor `v1`, dan variasi parafrase penolakan (`T-06`, `T-08`, `T-11`).
  - [ ] Validasi panjang token dengan tokenizer Qwen3 asli (`T-09`) dan kunci `PINNED_REF` ke commit SHA (`T-13`).
  - [ ] Ubah evaluasi Stage 2 menjadi deterministik (`do_sample=False` / `temperature=0`) + baseline *before vs after* pada target model yang sama dengan produksi (`Qwen3-1.7B` bila tetap CPU-Only) (`T-10`, `T-11`).
- [ ] **P1 — Perkuat Guardrails Berlapis:**
  - [ ] Uji **`Prompt Guard 2` (86M ONNX)** atau **`Qwen3Guard-0.6B`** sebagai filter semantik opsional untuk `<untrusted_log_paste>`.
  - [ ] Tambahkan automated red-teaming (**`NVIDIA/garak`** atau **Promptfoo redteam**) pada staging `triage-api` sebelum UAT/Go-Live.
- [ ] **P2 — PII Redaction:** Perluas scrubber Rust dengan pola PII Indonesia (nama pelanggan, NIK, telepon, nomor order nyata) untuk log input dan trace `Langfuse`.
