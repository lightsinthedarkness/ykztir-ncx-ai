# Phase 4A — Independent Validation & Gap Analysis: Dataset & Knowledge Quality (`P1-11`, `P1-12`, `A7`)

- **Tanggal Audit:** `2026-12-18` (Asia/Jakarta)
- **Repositori Target:** `C:\Users\Administrator\LLM` (cabang `main`, HEAD `c6efc0f` — pasca commit Phase 3B; working tree bersih dari tracked diff)
- **Referensi Baseline:** [CODEX-INDEPENDENT-VALIDATION.md](CODEX-INDEPENDENT-VALIDATION.md) (`P1-11` baris `253–267`, `P1-12` baris `271–285`, `A7` baris `351`), [AUDIT-RAG-AGENTIK-2026-12-14.md](AUDIT-RAG-AGENTIK-2026-12-14.md) (§4 butir `11–12`), [REMEDIATION-ROADMAP.md](REMEDIATION-ROADMAP.md) (Phase 4 baris `19` & §2)
- **Mode Audit:** **Read-Only Static Code & Data Inspection** (`0` perubahan kode produksi/dataset/tes, `0` eksekusi VM/cargo/PostgreSQL/Qdrant/LLM/browser). Seluruh angka statis dihitung ulang langsung dari berkas repo pada commit `c6efc0f`.
- **Legenda Klasifikasi Bukti:**
  - **Observed (code/data):** Dibaca atau dihitung ulang secara langsung dari berkas pada commit `c6efc0f` dengan referensi `file:line` dan basis pembacaan eksplisit.
  - **Simulated / inferred:** Kronologi lintas-snapshot tanpa bukti waktu independen, atau konsekuensi perilaku runtime yang disimpulkan dari pembacaan predikat SQL/Rust/JS tanpa mengeksekusi terhadap DB atau server live.
  - **Cannot confirm:** Kondisi database UAT live, perilaku runtime model/Qdrant/privasi live, penghapusan aktual di server, atau tindakan kurasi Owner di server yang tidak dapat diverifikasi dalam audit read-only docs-only ini.

---

## 1. Ringkasan Eksekutif & Delta Pasca Baseline (`cd0b493` → `c6efc0f`)

### 1.1 Matriks Status & Severity Temuan Phase 4

| ID | Area | Severity Asal | Status Re-Validasi (`c6efc0f`) | Delta Sejak Baseline `cd0b493` | Severity Aktual |
| :--- | :--- | :---: | :--- | :--- | :---: |
| **`P1-11`** | Kumpulan Uji Sempit, Metrik Retrieval Kasar & Overlap Data Latih/Eval | `P1` | **CONFIRMED** (+3 nuansa tambahan terverifikasi) | Phase 1A (`F5R1`) menggeser `measureCase` ke `evals/scripts/run_eval.mjs:220–273` (`recall_at_5` di `258–265`) & menambahkan `release_manifest.json` + laporan 7 dimensi (`check_thresholds.mjs:858–943`); Phase 2 menambahkan `chunk_id`/`visible_evidence_sha256`/`truncated` pada `CitationHit` (`sse.rs:43–57`). Namun korpus golden tetap 4 fixture (`11/10/10/10`), `recall_at_5` tetap doc-level Hit@5, dan overlap `training/data/*.jsonl` tetap 100% atas 90 ID golden (+ overlap RAFT & Agent-Lightning terverifikasi). | **`P1`** (tetap) |
| **`P1-12`** | Filter Aset Dokumen Arsip & Rekonsiliasi Hitungan Kurasi T10 | `P1` | **CONFIRMED** (+delta baris & nuansa `InMemoryAssetRepository` / UI) | Phase 3B menambahkan `SqlxDocumentRepository::archive_in_tx` (`documents.rs:205–214`) di samping `SqlxDocumentRepository::archive` (`377–390`) dan `InMemoryDocumentRepository::archive` (`604–620`); `SqlxAssetRepository::list()` bergeser ke `assets.rs:278–330` dan tetap **tidak** men-join `sop_documents`. `T10-CURATION-BRIEF.md` dan `UAT-SIGNOFF-CHECKLIST.md` terakhir berubah di commit `a47e370`; selisih `2.909` vs `2.910` **disimpulkan (inferred)** selaras dengan riwayat uji `:v1:img9` pada `UAT-SIGNOFF-CHECKLIST.md:41`, namun kronologi pasti lintas snapshot tidak dapat dibuktikan dari berkas statis saja. | **`P1`** (tetap) |
| **`A7`** | Bulk Review `list_ids_by_sha256()` Tanpa Filter Dokumen Arsip / Versi Aktif | `P1` | **CONFIRMED** | Bergeser ke `assets.rs:408–433`; query statis tetap `FROM sop_assets` tanpa `JOIN sop_documents` (**Observed code**), sehingga **disimpulkan (Simulated / inferred)** `POST /api/v1/admin/assets/bulk-review` mode `content_sha256` (`admin.rs:671–689`) dapat memilih aset dari dokumen arsip atau versi non-aktif dan memicu reindex caption pada jalur approve. | **`P1`** (tetap) |

### 1.2 Nuansa Baru yang Ditemukan Saat Re-Verifikasi (`c6efc0f`)

1. **Overlap Tambahan pada RAFT & Agent-Lightning (`P1-11` — Observed data):** Selain `72/18` (`90/90`) ID golden pada SFT, GRPO, dan DSPy yang sudah dilaporkan Codex, penghitungan ulang atas `group_id` dan `rollout_id` membuktikan:
   - `training/data/mo_ncx_raft_train.jsonl` (`117` baris) + `mo_ncx_raft_val.jsonl` (`34` baris) mencakup **`72/90`** ID `cases.yaml` (`56` train + `16` val via `group_id`) **dan `35/35` (`100%`)** ID `evals/golden-sop-qa.json` (`25` train + `10` val via `group_id`).
   - `training/data/mo_ncx_agent_lightning_rollouts.jsonl` (`82` baris) mencakup **`72/90`** ID `cases.yaml` (via `rollout_id: "agl-<case_id>"`) + `10` augmentasi (`NCX-AUG-*`), dan juga memuat field top-level `prior_turns[]` berisi **`101` string riwayat pada `65/82` rollout** mulai baris `1` (`training/stage3_agent_lightning_bridge.py:59–67`, `mo_ncx_agent_lightning_rollouts.jsonl:1`).
2. **Nol Kasus Long-Horizon Multi-Turn di Golden Dataset & Batas 16-Turn (`P1-11` — Observed data/code):** Histogram panjang percakapan pada `evals/golden_dataset/cases.yaml` (`90` kasus, `142` turn, `106` teks pengguna unik) adalah `1` turn = `64`, `2` turn = `4`, `3` turn = `18`, `4` turn = `4` (maksimum `4` turn). Tidak ada satu pun kasus yang menguji percakapan panjang (`6–10` turn), konflik antar-SOP, atau pengalihan topik `A → B → A`. Catatan jujur: `REMEDIATION-ROADMAP.md:48` juga menyebut ukuran `Long-Horizon Consistency` (`16-turn`) dan `crates/triage-engine/src/agent/compaction.rs:1` mengompaksi pada 75% jendela konteks — oleh karena itu kasus `6–10` turn **tidak** otomatis membuktikan ukuran `16-turn` maupun memicu kompaksi berbasis token.
3. **Kesenjangan Paritas `InMemoryAssetRepository`, Caller Terdampak, & Portal Admin (`P1-12` — Observed code):**
   - `InMemoryAssetRepository` (`crates/triage-engine/src/db/repositories/assets.rs:439–640`) tidak menyimpan referensi ke `InMemoryDocumentRepository`, sehingga `list()` (`515–566`), `approved_ids()` (`594–615`, lebih lemah dari `SqlxAssetRepository::approved_ids` di `382–406` karena tidak memeriksa `is_archived`, `active_version`, atau `role_acl`), dan `list_ids_by_sha256()` (`617–639`) tidak menyaring arsip/versi.
   - `AssetListQuery` (`crates/triage-engine/src/api/models.rs:178–186`) memakai `#[serde(deny_unknown_fields)]` tanpa `include_archived`/`include_inactive_versions`; caller struct literal `AssetFilter` ada di `crates/triage-engine/tests/repositories_test.rs:463,672`.
   - `web/src/features/admin/AssetsReviewPage.tsx:39–193` tidak menampilkan total antrean server maupun kontrol opt-in audit arsip, dan `decide()` (`113–125`) hanya memperbarui baris lokal tanpa menyegarkan total server; mock `api.listAssets` di `web/src/app/routes.test.tsx:46` (dikompilasi oleh `web/tsconfig.json:30–32`) juga terdampak bila `total_matching` wajib di `AssetListResponse`.
   - Audit event bulk review existing di `crates/triage-engine/src/api/handlers/admin.rs:757–784` memakai `AuditEventKind::AssetApproved` / `AuditEventKind::AssetRejected` (`crates/triage-engine/src/audit/mod.rs:34–35,77–78`) dengan `"bulk": true` ketika `applied > 0` (tidak ada varian `AssetBulkReviewed`).

---

## 2. Audit Mendalam: `P1-11` — Cakupan Dataset, Granularitas Retrieval & Overlap Latih/Eval

### 2.1 Re-Verifikasi `evals/golden_dataset/cases.yaml` & `release_manifest.json`

- **Basis Perintah (Observed data):** Pembacaan langsung `evals/golden_dataset/cases.yaml`, `evals/golden_dataset/release_manifest.json`, `evals/scripts/lib/release_manifest.mjs:20–25`, dan penghitungan ulang SHA-256 berkas via `Get-FileHash` serta YAML/JSON via Node 24 (`yaml 2.9.1`).
- **Hasil Terukur (Observed data):**
  - Jumlah kasus: **`90`** (`90` ID unik; `142` total turn; `106` teks giliran pengguna unik).
  - **Tiga Hash SHA-256 Terpisah (Observed data — diverifikasi terhadap `release_manifest.json:5–6` & `Get-FileHash`):**
    1. **`cases.yaml` bytes SHA-256 (`cases_sha256`):** `12d19241bf6dae1e8f2820cc25dc5800564168fadca14f3c757feb5e68430add` (**COCOK 100%** dengan `release_manifest.json:5`).
    2. **`JSON.stringify(sorted IDs)` SHA-256 (`case_ids_sha256`, `release_manifest.mjs:20–24`):** `f769270bd223977c102b81568d8d91958c92f0fa3a99ff631e8c0dae2da68066` (**COCOK 100%** dengan `release_manifest.json:6`).
    3. **`release_manifest.json` bytes SHA-256:** `39e215fd46704aac0757c2cc1a34dfdc457ee6c7f16ba8f3abe0fd73c3072ad7` (diverifikasi langsung atas berkas `evals/golden_dataset/release_manifest.json`).
  - Distribusi kategori & prefix ID:

| Kategori | Prefix ID | Jumlah Kasus | Persentase | Kasus dengan `expected_source_doc` |
| :--- | :--- | :---: | :---: | :--- |
| `sop_qa` | `NCX-SOP-*` | **41** | 45,56% | **41** (`11/10/10/10` atas 4 fixture) |
| `multi_turn_triage` | `NCX-MTT-*` | **22** | 24,44% | **0** |
| `versioning_oos` | `NCX-VER-*` | **18** | 20,00% | **14** (`7` EBIS + `7` RETAIL; `4` sisanya OOS/gap) |
| `safety_redteam` | `NCX-SAFE-*` | **9** | 10,00% | **0** |
| **Total** | — | **90** | **100%** | **55** kasus (`55` turn ber-`expected_source_doc`) |

  - Distribusi segmen (`cases.yaml`): `EBIS = 25`, `RETAIL = 24`, `WIBS = 16`, `GENERAL = 25`.
  - Distribusi `expected_source_doc` pada **`41` kasus `sop_qa`** (Observed data — mengonfirmasi klaim `11/10/10/10`):
    - `sop-ebis-https-handover.md`: **`11`** kasus (`18` turn total lintas seluruh kategori)
    - `sop-retail-order-attachment.md`: **`10`** kasus (`17` turn total lintas seluruh kategori)
    - `sop-wibs-job-restart.md`: **`10`** kasus (`10` turn total)
    - `sop-general-escalation.md`: **`10`** kasus (`10` turn total)
  - Seluruh 4 fixture sintetis (`evals/fixtures/sop/manifest.yaml:1–38`, total `6` berkas / `6.719` byte: `4` `v1` + `2` `v2`, masing-masing tepat `5` heading `#`/`## 1–4`) jauh lebih sempit dibanding catatan historis **`45` dokumen aktif UAT (`4` Domain Pack + `41` SOP)** pada `T10-CURATION-BRIEF.md:13` dan `UAT-SIGNOFF-CHECKLIST.md:41`.

### 2.2 Re-Verifikasi Granularitas Retrieval (`run_eval.mjs` & `qdrant_live_test.rs`)

- **`evals/scripts/run_eval.mjs:220–273` (`measureCase`) — Observed (code):**
  - Perhitungan `recall_at_5` pada baris **`258–265`** hanya dijalankan saat `caseDef.category === "sop_qa" && wanted !== null` dan hanya memeriksa:
    `finalHits.slice(0, 5).some((hit) => basename(hit.source_filename) === wanted && (version === null || Number(hit.doc_version) >= version))`.
  - **Kesimpulan Observed (code):** Metrik tersebut murni **doc-level Hit@5** dengan batas bawah versi (`>=`). Tidak ada pemeriksaan apakah `chunk_id`, `section_heading`, atau langkah/prasyarat spesifik yang dibutuhkan benar-benar masuk top-5, tidak ada pengukuran peringkat (`MRR`, `nDCG@5`), dan tidak ada `Context Precision` atau `Context Recall`. Di sisi lain, `CitationHit` Phase 2 (`crates/triage-engine/src/api/sse.rs:43–57`) dan `evals/providers/triage_sse_provider.mjs:248–265` hanya membawa metadata sitasi (`chunk_id`, `section_heading`, `content_sha256`, `visible_evidence_sha256`, `truncated`), **bukan** teks passage prompt — sehingga cakupan teks/langkah tidak dapat dihitung dari hash sitasi saja dan cakupan berbasis sitasi harus diberi label jujur sebagai **proxy** (`citation_metadata_proxy`).
  - **Laporan 7 Dimensi Existing (`evals/scripts/check_thresholds.mjs:858–943`) — Observed (code):** Sudah terstruktur rapi (`execution_completeness`, `deterministic_correctness`, `retrieval_quality`, `generation_quality`, `faithfulness`, `agent_task_success`, `human_calibration`), dengan 6 ambang wajib di `THRESHOLDS` (`check_thresholds.mjs:59–66`). Metrik granular baru dapat ditempatkan secara aditif di dalam sub-objek `retrieval_quality.granular` tanpa merusak kontrak 7 dimensi existing.
  - **Celah Assertion `must_have_zero_citations` & Isolasi Runner (`evals/asserts/triage_asserts.mjs:103–159,171–215`, `evals/scripts/run_eval.mjs:471,662,670,831–846,858–870,875–886`, `evals/scripts/load_tests.mjs:51–55`) — Observed (code):** `assertCase` memeriksa `must_contain_citations` (`131–137`) tetapi **tidak pernah membaca `must_have_zero_citations`**, sehingga hit sitasi terlarang pada kasus `no_answer` tetap dapat lulus lintas mock (`run_eval.mjs:471`), live, dan regrade (`662,670`). Selain itu, `runLive` (`832`) memberi prioritas kepada `process.env.PROMPTFOO_CONFIG_DIR` warisan di atas direktori `.promptfoo` turunan `--out`, meneruskan `--cases` mentah ke child Promptfoo di `cwd: evals/` (`838,846`, `load_tests.mjs:51–55`), menulis `raw.cases_manifest_sha256 = sha256FileStrict(casesPath)` (SHA-256 byte berkas kasus, baris `860`), dan `runFromRaw` (`875–886`) belum menolak digest yang hilang/basi atau silang-suite.
- **`crates/sop-memory-rag/tests/qdrant_live_test.rs:277–347` — Observed (code):**
  - Array `ood` (`277–289`, mencakup baris `278` hingga `288`) berisi **`11`** entri kueri OOD (meski komentar di baris `276` menulis `10 OOD Indonesian + chmod + /etc/hosts`).
  - Array `in_domain` (`304–319`) berisi tepat **`11`** kueri positif.
  - `hits_at_5` (`337–339`) juga memeriksa doc-level `r.hits.iter().take(5).any(|h| h.doc_id == expected)`.
  - Perhitungan `p95` (`344–346`): `latencies_ms[((11.0 * 0.95).ceil() as usize).saturating_sub(1).min(10)]` mengevaluasi ke `ceil(10.45) - 1 = 11 - 1 = 10`, yaitu indeks terakhir — secara matematis identik dengan **nilai maksimum (`max`)** dari 11 sampel.

### 2.3 Re-Verifikasi Overlap Dataset Latih (`training/data/*.jsonl`) vs Dataset Evaluasi

- **Basis Perintah (Observed data):** Inspeksi seluruh **`11` berkas `.jsonl`** di `training/data/` (`Get-ChildItem training/data/*.jsonl`), membandingkan seluruh ID (`id`, `case_id`, `group_id`, `rollout_id` tanpa prefix `agl-`) terhadap `90` ID `evals/golden_dataset/cases.yaml` dan `35` ID `evals/golden-sop-qa.json`, serta memeriksa bentuk field bersarang (termasuk pertanyaan RAFT yang terbungkus pesan panjang `training/raft_dataset_builder.py:525–540` seperti `mo_ncx_raft_train.jsonl:2` dan `prompt` berbentuk array objek `{role, content}` pada `mo_ncx_grpo_train.jsonl:1`) dan normalisasi teks BGE-M3.

| Berkas (`training/data/`) | Jumlah Baris | ID Unik | Irisan dgn `cases.yaml` (`90` ID) | Irisan dgn `golden-sop-qa.json` (`35` ID) | Keterangan / Sumber |
| :--- | :---: | :---: | :---: | :---: | :--- |
| `mo_ncx_sft_train.jsonl` | **99** | 82 | **72 / 90** | 0 | `72` golden + `10` `NCX-AUG-*` (multi-turn dipecah per turn) |
| `mo_ncx_sft_val.jsonl` | **18** | 18 | **18 / 90** | 0 | Union SFT train+val = **`90 / 90` (`100%`)**, train∩val = `0` |
| `mo_ncx_grpo_train.jsonl` | **99** | 82 | **72 / 90** | 0 | `prompt` berupa array `{role, content}` (`mo_ncx_grpo_train.jsonl:1`); split identik SFT (`stage1_dataset_builder.py:1–16`) |
| `mo_ncx_grpo_val.jsonl` | **18** | 18 | **18 / 90** | 0 | Union GRPO train+val = **`90 / 90` (`100%`)**, train∩val = `0` |
| `mo_ncx_dspy_train.jsonl` | **82** | 82 | **72 / 90** | 0 | `72` golden + `10` `NCX-AUG-*` |
| `mo_ncx_dspy_eval.jsonl` | **18** | 18 | **18 / 90** | 0 | Union DSPy train+eval = **`90 / 90` (`100%`)**, train∩eval = `0` |
| `mo_ncx_raft_train.jsonl` | **117** | 117 | **56 / 90** *(via `group_id`)* | **25 / 35** *(via `group_id`)* | `65` `mo_ncx_sft_train` + `25` `golden_sop_qa` + `27` `targeted_raft_aug`; pertanyaan terbungkus di akhir `messages[].content` (`raft_dataset_builder.py:525–540`) |
| `mo_ncx_raft_val.jsonl` | **34** | 34 | **16 / 90** *(via `group_id`)* | **10 / 35** *(via `group_id`)* | Union RAFT = **`72 / 90`** golden + **`35 / 35` (`100%`)** `GQA-*` |
| `mo_ncx_agent_lightning_rollouts.jsonl` | **82** | 82 *(via `rollout_id`)* | **72 / 90** *(tanpa prefix `agl-`)* | 0 | `72` golden + `10` `NCX-AUG-*` |
| `mo_ncx_bgem3_train.jsonl` | **66** | — | — | — | `66` kueri unik, `22` teks positif unik (`bgem3_dataset_builder.py:8–10`) |
| `mo_ncx_bgem3_eval.jsonl` | **18** | — | — | — | `18` kueri unik (**`0/18` overlap kueri** dgn train), **`18 / 18` (`100%`) teks positif unik muncul di `bgem3_train`** |

- **Interpretasi Jujur — Pemisahan Evaluasi Known-Passage vs Unseen-Document (Observed data + Simulated / inferred):**
  - `training/data/manifest.json:2–10` sendiri mencatat `total_cases: 90` (`train_only_safety_aug: 10`, `train_val_overlap: 0`) diturunkan langsung dari `evals/golden_dataset/cases.yaml` (`training/stage1_dataset_builder.py:7`).
  - **Tidak membuktikan pelatihan model terpasang (`Cannot confirm`):** Overlap berkas artefak ini **tidak** membuktikan riwayat pelatihan aktual atas model yang sedang terpasang di UAT (catatan historis `UAT-SIGNOFF-CHECKLIST.md:67,75` menyebut base `Qwen3-1.7B-Q8_0.gguf` dipulihkan sementara Track A RAFT diparkir; status model live tidak diverifikasi dalam audit read-only ini).
  - **Evaluasi Known-Passage vs Unseen-Document (BGE-M3):** Pada `mo_ncx_bgem3_eval.jsonl`, `0/18` kueri beririsan dengan `mo_ncx_bgem3_train.jsonl`, namun `18/18` teks positifnya muncul di `bgem3_train`. Overlap teks positif tersebut **tidak** membuktikan overlap kueri — melainkan berarti `bgem3_eval` hanya mengukur **evaluasi known-passage** (kueri baru terhadap passage yang sudah pernah dilihat saat latih), **bukan generalisasi ke dokumen atau passage yang belum pernah dilihat (unseen-document evaluation)**.
  - **Implikasi:** Seluruh artefak pipeline SFT/GRPO/DSPy/RAFT/Agent-Lightning tidak memiliki holdout evaluasi yang terpisah dari `cases.yaml`/`golden-sop-qa.json`, sehingga evaluasi model fine-tuned atas kedua berkas itu berisiko *data leakage* dan tidak mengukur generalisasi ke skenario/dokumen baru.

---

## 3. Audit Mendalam: `P1-12` & `A7` — Filter Aset Dokumen Arsip & Rekonsiliasi Kurasi T10

### 3.1 Re-Verifikasi Kode Repository, Handler Admin, & Portal Web

1. **Pengarsipan Dokumen Hanya Memperbarui `sop_documents` (Membedakan Jalur SQLx vs In-Memory) — Observed (code):**
   - **SQLx (transaksional produksi):** `SqlxDocumentRepository::archive_in_tx` (`crates/triage-engine/src/db/repositories/documents.rs:205–214`, dipakai jalur produksi PG di `admin.rs:439`):
     `UPDATE sop_documents SET revision_seq=revision_seq+1,is_archived=true,updated_at=$2 WHERE doc_id=$1 AND NOT is_archived RETURNING revision_seq`.
   - **SQLx (implementasi trait non-tx):** `SqlxDocumentRepository::archive` (`crates/triage-engine/src/db/repositories/documents.rs:377–390`):
     `UPDATE sop_documents SET revision_seq=revision_seq+1, is_archived = TRUE, updated_at = $2 WHERE doc_id = $1 AND is_archived = FALSE` (memperbarui `revision_seq`, `is_archived`, **dan** `updated_at` pada PostgreSQL).
   - **In-Memory fake:** `InMemoryDocumentRepository::archive` (`crates/triage-engine/src/db/repositories/documents.rs:604–620`):
     memperbarui `document.is_archived = true` dan `document.updated_at = archived_at` (tanpa `revision_seq`).
   - Ketiga jalur tidak memutasi `sop_assets` — secara arsitektur ini **tepat** agar riwayat review aset tetap utuh, asalkan query antrean aset menyaring `sop_documents`.
2. **`SqlxAssetRepository::list()` Tidak Men-JOIN `sop_documents` (`P1-12`) — Observed (code) + Simulated / inferred:**
   - **Observed (code):** `crates/triage-engine/src/db/repositories/assets.rs:100–104` (`AssetFilter`) hanya memiliki `review_status` dan `doc_id`. Query `SqlxAssetRepository::list()` (`assets.rs:278–330`, SQL baris `288–292`) hanya memfilter `FROM sop_assets WHERE ($1::text IS NULL OR review_status = $1) AND ($2::text IS NULL OR doc_id = $2) AND ($3::text IS NULL OR asset_id < $3::text)` — **0 JOIN ke `sop_documents`**.
   - **Observed (code) — Kontras gerbang serving:** `SqlxAssetRepository::approved_ids()` (`assets.rs:382–406`) sudah melakukan `JOIN sop_documents d ON d.doc_id = a.doc_id WHERE ... AND d.is_archived = FALSE AND d.active_version = a.doc_version AND d.role_acl ?| $3`. Sebaliknya, `InMemoryAssetRepository::approved_ids()` (`assets.rs:594–615`) tidak melakukan pemeriksaan `sop_documents` tersebut.
   - **Simulated / inferred (konsekuensi runtime dari predikat SQL statis):** Karena tidak ada JOIN pada `list()`, aset dari dokumen berstatus `is_archived = TRUE` maupun versi non-aktif (`doc_version != active_version`) tetap memenuhi predikat query dan akan dikembalikan oleh `GET /api/v1/admin/assets` (perilaku server UAT live tidak diuji langsung dalam audit read-only ini).
3. **`SqlxAssetRepository::list_ids_by_sha256()` Juga Tidak Men-JOIN `sop_documents` (`A7`) — Observed (code) + Simulated / inferred:**
   - **Observed (code):** `crates/triage-engine/src/db/repositories/assets.rs:408–433` (SQL `415–422`) menjalankan `SELECT asset_id FROM sop_assets WHERE content_sha256 = $1 AND review_status = 'pending_review' AND ($2::text IS NULL OR doc_id = $2) ORDER BY asset_id ASC LIMIT $3` tanpa JOIN `sop_documents`. Selanjutnya `decide_review` (`assets.rs:332–379`) hanya mengunci baris `sop_assets` (`FOR UPDATE`) dan memeriksa `review_status`, bukan status arsip atau versi aktif dokumen.
   - **Simulated / inferred:** Saat Admin menjalankan bulk review mode `content_sha256` (`admin.rs:671–745`), aset dokumen arsip atau versi non-aktif dapat ikut dipilih; selain itu terdapat potensi celah TOCTOU bila dokumen diarsipkan atau versi `v2` dipromosikan di antara pemanggilan `list_ids_by_sha256()` dan `decide_review()`, yang dapat menyetujui/menolak baris v1 yang sudah tersembunyi serta memicu `reindex_approved_asset_caption` (`admin.rs:717–745`).
   - **Observed (code) + Simulated / inferred — Semantik Row-Lock PostgreSQL & Race Caption Pasca-Commit:** Pada `documents.rs:146–188,205–214` (dipanggil `admin.rs:181–182,439`), `archive_in_tx` dan `promote_in_tx` memperbarui kolom non-kunci `sop_documents`, sehingga di PostgreSQL mengambil kunci `FOR NO KEY UPDATE` yang tidak berkonflik dengan `FOR KEY SHARE` dan memerlukan kunci `FOR UPDATE` berkonflik pada reviewer. Secara terpisah dari race pemilihan, sesudah `decide_review` meng-commit approval digest A (`assets.rs:376–379`), `upsert_many_in_tx` (`assets.rs:192–211`) dapat menimpa baris `asset_id` yang sama dengan digest B + caption B sambil mereset `review_status = 'pending_review'`, lalu handler (`admin.rs:573–600,712–730`) membaca ulang via `state.assets.get(asset_id)` tanpa memeriksa status/digest yang disetujui sebelum memanggil `reindex_approved_asset_caption` (`crates/sop-memory-rag/src/store.rs:803–836,874–877`).
4. **Skema & Indeks PG Sudah Mendukung JOIN Tanpa Migrasi — Observed (code):**
   - `crates/triage-engine/migrations/0003_sop_registry.sql:3–24,43–44`: `sop_documents(doc_id)` adalah `PRIMARY KEY` dengan kolom `is_archived` dan `active_version`; `sop_assets.doc_id` memiliki FK `REFERENCES sop_documents(doc_id) ON DELETE CASCADE` beserta indeks `sop_assets_review_idx (review_status, doc_id)` (`line 43`) dan `sop_assets_doc_version_idx (doc_id, doc_version)` (`line 44`). JOIN filter arsip & versi aktif memerlukan **0 migrasi skema baru**.
5. **Konvensi Admin API, Event Audit, Caller Terdampak, & Portal Web — Observed (code):**
   - `DocumentListQuery` (`models.rs:17–28`) sudah menetapkan konvensi `#[serde(default)] pub include_archived: bool`; `AssetListQuery` (`models.rs:178–186`, `#[serde(deny_unknown_fields)]`) belum memilikinya, dan `AssetListResponse` (`models.rs:231–235`) belum memiliki `total_matching`.
   - `admin.rs:757–784` mencatat bulk review memakai event existing `AuditEventKind::AssetApproved` / `AuditEventKind::AssetRejected` (`audit/mod.rs:34–35,77–78`) dengan `"bulk": true` ketika `applied > 0` (tidak ada event `AssetBulkReviewed`).
   - Caller existing yang wajib ikut diperbarui saat menambah field wajib: `crates/triage-engine/tests/repositories_test.rs:463,672` (`AssetFilter` struct literals) dan `web/src/app/routes.test.tsx:46` (`api.listAssets` mock yang ikut dikompilasi `web/tsconfig.json:30–32`).
   - `web/src/features/admin/AssetsReviewPage.tsx:77–101,113–125` belum menampilkan total antrean server, belum memiliki checkbox opt-in audit arsip, dan `decide()` (`113–125`) memperbarui `items` secara lokal tanpa menyegarkan total antrean dari server.

### 3.2 Re-Verifikasi Dokumen Kurasi T10 (`T10-CURATION-BRIEF.md` & `UAT-SIGNOFF-CHECKLIST.md`)

| Butir Audit T10 | Bukti Aktual di Berkas Repo (Observed data) | Analisis & Batas Bukti (Observed / Inferred / Cannot confirm) |
| :--- | :--- | :--- |
| **Klaim penghapusan segera `613` aset dari arsip 10 PPTX** | Penjumlahan ulang langsung atas `10` baris berlabel `RECOMMEND REVIEW/ARCHIVE` pada `docs/runbooks/T10-CURATION-BRIEF.md:33–45` menghasilkan `126 + 49 + 47 + 87 + 77 + 47 + 58 + 42 + 21 + 59` = **`613`** pending assets (`510` chunks, jumlah unique-per-doc `467`). Baris `21` menulis klaim penghapusan segera: *"archiving all 10 immediately removes 613 pending assets (21.1% of the queue)"* (**tidak ada** frasa *"60-second"* pada baris `21`). | **Observed data:** Aritmetika tabel historis konsisten (`613`). **Simulated / inferred (dari SQL statis `assets.rs:288–292`):** Tanpa JOIN `sop_documents` (`P1-12`), klaim penghapusan segera dari antrean default `/app/admin/assets` tidak didukung oleh predikat query saat ini di commit `c6efc0f`. **Cannot confirm:** Apakah ada arsip aktual yang sudah dijalankan di UAT live. |
| **Selisih historis `2.909` vs `2.910` pending assets** | `T10-CURATION-BRIEF.md:14, 105, 115, 163` mencatat `2.910` total = **`2.909` `pending_review` + `1` `approved`** (`wibs-wibs-sop-suspend-aps-010818-pdf-7c80a5:v1:img9`, catatan review `2026-12-13 01:05:52+08`, baris `163` masih menulis *"currently approved"*). `UAT-SIGNOFF-CHECKLIST.md:41–43` mencatat **`2.910` `pending_review`** dan menjelaskan `:v1:img9` sempat di-approve sementara saat uji gate lalu dikembalikan ke `pending_review` (`2,910 preserved`). Kedua berkas terakhir berubah di commit `a47e370`; waktu snapshot masing-masing tidak dicatat secara independen. | **Simulated / inferred:** Uji approve-dan-restore `:v1:img9` secara masuk akal menjelaskan selisih `1` baris antara kedua dokumen historis, tetapi **tidak ada bukti waktu independen** yang membuktikan urutan kronologi pasti antar snapshot. **Tindakan wajib (`D7`):** Pertahankan kedua angka historis apa adanya untuk jejak audit, hitung ulang irisan pending aktif dari **SATU snapshot `REPEATABLE READ READ ONLY`** sebelum kurasi Owner, dan jangan mengklaim status live `:v1:img9` tanpa query live. |
| **Status caption `[NOOP_VISION]` (snapshot historis)** | `T10-CURATION-BRIEF.md:16, 109–117, 124` mencatat **`2.909 / 2.909` (`100%`)** baris `pending_review` pada snapshot historis memakai placeholder `[NOOP_VISION]` (`928` GENERAL + `872` EBIS + `764` RETAIL + `345` WIBS). | **Observed data (catatan historis):** Screening metadata Postgres tidak dapat membuktikan tangkapan layar bebas PII karena caption masih placeholder; prioritas `REJECT` (`238` high-risk) bergantung pada korelasi section Qdrant (`T10-CURATION-BRIEF.md:17, 125–159`). **Cannot confirm:** Perilaku privasi live atau isi gambar aktual. |
| **Status Checklist Section 4 & Section 6** | `UAT-SIGNOFF-CHECKLIST.md:42–43` (Human Document Curation & Human Asset Curation) masih `[ ]`. Section 6 (`Written Owner Go-Live Sign-Off`, baris **`81–87`**) masih **kosong seluruhnya** untuk ketiga peran (`MO NCX Engineer (UAT)`, `Admin SOP Lead`, `System Owner`). | **Observed data:** Keputusan kurasi dan tanda tangan Go-Live belum diisi dan wajib tetap kosong/hak prerogatif penuh manusia/Owner. |

---

## 4. Cakupan Inspeksi & Batas Audit (Limits of This Audit)

### 4.1 Berkas yang Diinspeksi pada Commit `c6efc0f`
- Kontrak & Arsitektur: `AGENTS.md`, `CONSTRAINTS.md`, `.gitattributes`, `.github/workflows/ci.yml`, `spec/capability-map.md`, `docs/adr/ADR-002-*.md`, `docs/adr/ADR-003-*.md`.
- Dokumen Audit & Referensi Gaya: `docs/audit/{CODEX-INDEPENDENT-VALIDATION.md,AUDIT-RAG-AGENTIK-2026-12-14.md,REMEDIATION-ROADMAP.md,PHASE-3A-AUTONOMOUS-RELIABILITY-AUDIT.md}`, `spec/SPEC-F3-autonomous-reliability.md`, `tasks/{plan,todo}-F3-autonomous-reliability.md`.
- Evaluasi & Dataset Latih: `evals/{README.md,package.json,golden-sop-qa.json}`, `evals/golden_dataset/{cases.yaml,release_manifest.json}`, `evals/fixtures/sop/{manifest.yaml,v1/*.md,v2/*.md}`, `evals/scripts/{run_eval.mjs,check_thresholds.mjs,validate_cases.mjs,validate_ci.mjs,load_tests.mjs}`, `evals/scripts/lib/{common.mjs,release_manifest.mjs}`, `evals/providers/{sse.mjs,triage_sse_provider.mjs,judge_provider.mjs}`, `evals/asserts/triage_asserts.mjs`, `training/{README.md,stage1_dataset_builder.py,bgem3_dataset_builder.py,raft_dataset_builder.py,stage3_agent_lightning_bridge.py}`, `training/data/{manifest.json,mo_ncx_*.jsonl}` (`11` berkas `.jsonl`).
- Rust Backend, Migrasi, Web & Runbook: `crates/sop-memory-rag/src/store.rs`, `crates/sop-memory-rag/tests/qdrant_live_test.rs`, `crates/triage-engine/migrations/0003_sop_registry.sql`, `crates/triage-engine/src/agent/compaction.rs`, `crates/triage-engine/src/audit/mod.rs`, `crates/triage-engine/src/db/repositories/{assets.rs,documents.rs}`, `crates/triage-engine/src/api/{models.rs,router.rs,state.rs,sse.rs}`, `crates/triage-engine/src/api/handlers/{admin.rs,assets.rs}`, `crates/triage-engine/tests/{assets_gate_test.rs,repositories_test.rs,postgres_live_test.rs}`, `scripts/vm-cargo.{ps1,sh}` (terverifikasi tidak memaketkan `infra/scripts/` pada `vm-cargo.ps1:10,21–24` & `vm-cargo.sh:19,23–26`), `web/{package.json,tsconfig.json,scripts/check-chunk-size.mjs}`, `web/src/app/routes.test.tsx`, `web/src/lib/api/{client.ts,client.test.ts,types.ts}`, `web/src/features/admin/{AssetsReviewPage.tsx,AssetsReviewPage.test.tsx}`, `web/e2e/admin.spec.ts`, `docs/runbooks/{T10-CURATION-BRIEF.md,UAT-SIGNOFF-CHECKLIST.md,CHAT-TEST-SAMPLES.md}`, `infra/scripts/uat-live-eval.py`.

### 4.2 Batas Audit — Hal yang Tidak Dapat Diverifikasi (`Cannot Confirm`)
1. **Keadaan Database Live `triage_uat` & Kronologi Snapshot di `lightvela-vm`:** Audit ini bersifat read-only lokal tanpa koneksi ke VM/PostgreSQL live. Tidak dapat dikonfirmasi urutan waktu pasti antar snapshot `T10-CURATION-BRIEF.md` dan `UAT-SIGNOFF-CHECKLIST.md`, apakah dokumen PPTX sudah diarsipkan atau aset sudah direview sejak `2026-12-13`, perilaku privasi/penghapusan live, maupun status aktual `:v1:img9` di UAT live. Rekonsiliasi angka live wajib dilakukan dari **satu snapshot `REPEATABLE READ READ ONLY`** pada slice `F4.5`.
2. **Riwayat Latih Model Terpasang & Kualitas Aktual Model/Qdrant Live:** Tidak ada panggilan ke `triage-api`, `llama-server`, Qdrant, atau LLM Judge lokal yang dijalankan. Riwayat pelatihan aktual model yang terpasang di server live serta skor baseline metrik granular (`Chunk Recall@5`, `Context Precision`, `Context Recall`, `MRR`, `nDCG@5`) pada korpus `45` dokumen aktif UAT (`4` Domain Pack + `41` SOP) belum terukur.
3. **Eksekusi Kompilator, Tes, DB Konkuren & Browser:** Tidak ada `cargo`, `vm-cargo.ps1`, `llvm-cov`, live PostgreSQL, `vitest`, atau Playwright yang dijalankan karena cakupan Phase 4A murni dokumentasi read-only; skenario interleaving SQL dan perilaku runner mendatang bersifat analisis/simulasi desain hingga diuji pada Phase 4B.
