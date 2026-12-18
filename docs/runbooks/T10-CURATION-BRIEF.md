# T10 Pre-Curation Screening & Decision Brief (Human Owner Action Guide)

- **Historical snapshot (`2026-12-13`)** from read-only screening of `triage_uat` PostgreSQL (`sop_documents`, `sop_assets`) and Qdrant `sop_chunks_v1` (`1,561` points) on `lightvela-vm`.
- **Execution Guardrails:** Read-only audit only. **No documents were archived and no assets were approved/rejected** on behalf of the Owner. All final curation decisions must be performed by the Human Owner / Admin SOP Lead in `/app/admin/documents` and `/app/admin/assets`.
- **Privacy Guarantee:** Zero credentials, IP addresses, emails, or customer PII are printed in this brief.
- All counts, approval states, overlap findings and priorities below describe the `2026-12-13` snapshot of `45` active documents (`4` Domain Pack + `41` SOPs).
- **Inferred timing.** [UAT checklist §4](UAT-SIGNOFF-CHECKLIST.md#4-basis-sop--asset-curation-appadmindocuments--appadminassets) records `2,910` pending after restoring `:v1:img9` from a temporary approval. This brief counted `2,909` pending and that same asset approved. The one-row difference is consistent with the gate test, but no independent timing evidence establishes the order of the snapshots.
- **Before Owner curation**, run [`infra/scripts/reconcile-t10-assets.sh`](../../infra/scripts/reconcile-t10-assets.sh) against the intended database (see `--help`). Use one `REPEATABLE READ READ ONLY` snapshot to recompute the active-pending intersection. Check `active_default_queue` and sum `active_pending` for the decks under consideration. Stop if the report fails.

---

## Executive Summary & Fast-Track Curation Strategy

| Dimension | UAT Count (`2026-12-13`) | Key Finding for Owner |
| :--- | :---: | :--- |
| **Active `sop_documents`** | **45** (`1,528` DB chunks) | `35` `RECOMMEND KEEP` (`4` Domain Pack + `28` segment SOPs + `3` unique `GENERAL` PPTXs) vs **`10` `RECOMMEND REVIEW/ARCHIVE`** (`8` overlapping `SOP USER` PPTXs + `2` overview/draft PPTXs). |
| **Total `sop_assets`** | **2,910** | **`2,909` `pending_review`** + **`1` `approved`** (`wibs-wibs-sop-suspend-aps-010818-pdf-7c80a5:v1:img9`, reviewed `2026-12-13 01:05:52+08`). |
| **Unique Asset Binaries (`SHA-256`)** | **2,148** (of `2,909` pending) | **`761` rows were exact binary duplicates** (`561` of them inside `GENERAL` PPTXs — repeated slide-master logos/banners). |
| **Asset Caption Screening (Postgres)** | **0 / 2,909 flagged** | **Important:** 100% (`2,909 / 2,909`) of pending `sop_assets.caption` rows were `[NOOP_VISION]` placeholders (vision captioning was skipped during ingestion). Metadata alone **cannot** prove screenshots are PII-free. |
| **Qdrant Text Cross-Correlation (Section-Level)** | **326 flagged** (`238` high-risk) | Cross-referencing `(doc_id, section_heading)` against `sop_chunks_v1` identified **`238` high-risk priority `REJECT` candidates** (`password`/`login`/`email`/`ip`), **`88` `user`-only** rows, and **`2,583` clean diagram candidates**. |

> [!TIP]
> **Fastest Owner Workflow (20–30 minutes total):**
> 1. **Step 1 (`/app/admin/documents`)** Review the `10` `RECOMMEND REVIEW/ARCHIVE` `GENERAL` PPTXs. They accounted for **`613` pending rows** (`21.1%` of the `2026-12-13` queue). Automatic reduction of the default `/app/admin/assets` queue depends on the Phase 4 `P1-12` filter (`exclude_archived=true`, `active_version_only=true`). Archiving hides only the pending rows still in that queue for the selected decks and preserves their review status.
> 2. **Step 2 (`/app/admin/assets` — Priority `REJECT` Pass):** Inspect the **`238` high-risk section-flagged assets** (especially login/credential pages in `EBIS`/`RETAIL` PDFs and `SOP USER` slides listed in Section 3.3) and `REJECT` any screenshots showing real usernames, passwords, emails, or internal IPs.
> 3. **Step 3 (`/app/admin/assets` — Bulk `APPROVE` / Noise Pass):** Reject repeated slide-master logos/banners in `GENERAL` PPTXs (`331` rows from just `12` hashes), then spot-check and `APPROVE` clean workflow diagrams from the **`2,583` clean candidates**.

---

## 1. `SOP USER (*.pptx)` & `GENERAL` PPTX Overlap Matrix (`13` Docs)

All `11` `SOP USER (*.pptx)` decks plus `2` other `GENERAL` `.pptx` decks were in `segment = GENERAL` (`659` chunks, `928` pending assets, only `367` unique SHA-256 hashes).

| `doc_id` | Source Filename | Chunks | Pending Assets (Unique) | Recommendation | Overlap & Curation Rationale |
| :--- | :--- | :---: | :---: | :---: | :--- |
| `general-sop-user-1-customer-management-new-crm-siebe-pptx-c666a3` | `SOP USER (1) - Customer Management New CRM - Siebel.pptx` | 99 | 126 (103) | **RECOMMEND REVIEW/ARCHIVE** | Overlaps with `EBIS` `SOP Account & QAO - 21 Jan 2026 (Production) - NCX.pdf` and `WIBS` `WBIS-SOP-Account Management-010818.pdf`. Keep only if `RETAIL` still relies on generic Customer Management slides. |
| `general-sop-user-2-lead-and-opportunity-management-s-pptx-1e1d79` | `SOP USER (2) - Lead and Opportunity Management - Siebel.pptx` | 56 | 123 (49) | **RECOMMEND KEEP** | Unique coverage — no segment-specific Lead & Opportunity SOP existed in `EBIS`, `RETAIL`, or `WIBS`. |
| `general-sop-user-3-quote-and-agreement-management-si-pptx-112a8a` | `SOP USER (3) - Quote and Agreement Management - Siebel.pptx` | 51 | 49 (35) | **RECOMMEND REVIEW/ARCHIVE** | Overlaps with `EBIS` `SOP Account & QAO - 21 Jan 2026`, `01 Activation`/`02 Modify Agreement`, and `WIBS` Agreement SOPs. **Caveat:** Cited in UAT alongside `SOP Account & QAO` for Quote New Install — confirm `SOP Account & QAO 2026` covers all Quote steps before archiving. |
| `general-sop-user-4-order-management-ao-pptx-b970f2` | `SOP USER (4) - Order Management (AO).pptx` | 39 | 47 (34) | **RECOMMEND REVIEW/ARCHIVE** | Direct 3-segment overlap: `EBIS` `01 Activation Agreement v1.pdf`, `RETAIL` `1. Activation Order.pdf`, `WIBS` `WBIS-SOP-Activation Agreement-010818.pdf`. |
| `general-sop-user-5-order-management-mo-pptx-b19adf` | `SOP USER (5) - Order Management (MO).pptx` | 63 | 87 (61) | **RECOMMEND REVIEW/ARCHIVE** | Direct 3-segment overlap: `EBIS` `02 Modify Agreement 290419_edited1.pdf`, `RETAIL` `2. Modify Order.pdf`, `WIBS` `WIBS-SOP-Modifikasi Agreement-010818.pdf`. |
| `general-sop-user-6-order-management-do-pptx-ab9f21` | `SOP USER (6) - Order Management (DO).pptx` | 55 | 77 (54) | **RECOMMEND REVIEW/ARCHIVE** | Overlaps with `EBIS` `03 Termination Agreement 290419.pdf` and `RETAIL` `update tanggal active utk permintaan DO eazy dibawah 1 tahun.docx`. Confirm `WIBS` DO/Termination needs before archiving. |
| `general-sop-user-7-order-management-so-pptx-b61a15` | `SOP USER (7) - Order Management (SO).pptx` | 39 | 47 (37) | **RECOMMEND REVIEW/ARCHIVE** | Overlaps with `RETAIL` `3. SORO.pdf` and `WIBS` `WIBS-SOP-Suspend APS-010818.pdf`. Confirm `EBIS` Suspend needs before archiving. |
| `general-sop-user-8-order-management-ro-pptx-f887f3` | `SOP USER (8) - Order Management (RO).pptx` | 51 | 58 (50) | **RECOMMEND REVIEW/ARCHIVE** | Overlaps with `RETAIL` `3. SORO.pdf` and `WIBS` `WBIS-SOP-Resume APS-010818.pdf`. Confirm `EBIS` Resume needs before archiving. |
| `general-sop-user-9-renewal-agreement-pptx-65193e` | `SOP USER (9) - Renewal Agreement.pptx` | 37 | 42 (35) | **RECOMMEND REVIEW/ARCHIVE** | Overlaps with `WIBS` `WIBS-SOP-Renewal Agreement-010818.pdf`. Confirm whether `EBIS` Renewal requires this deck before archiving. |
| `general-sop-user-10-supplier-management-pptx-6792e6` | `SOP USER (10) - Supplier Management.pptx` | 26 | 34 (23) | **RECOMMEND KEEP** | Unique coverage — no segment-specific Supplier Management SOP existed in `EBIS`, `RETAIL`, or `WIBS`. |
| `general-sop-user-high-level-bispro-new-crm-pptx-1b2ed5` | `SOP USER - HIGH LEVEL BISPRO New CRM.pptx` | 67 | 158 (56) | **RECOMMEND KEEP** | Primary end-to-end New CRM business process reference (keep this over the draft `v0.3` and overview decks below). |
| `general-overview1-new-crm-2-pptx-e5205a` | `OVERVIEW1 NEW CRM (2).pptx` *(other GENERAL pptx)* | 27 | 21 (14) | **RECOMMEND REVIEW/ARCHIVE** | Introductory overview deck superseded by `dp-ncx-glossary`, `dp-siebel16-components`, and `SOP USER - HIGH LEVEL BISPRO New CRM.pptx`. |
| `general-telkom-crm-bispro-new-crm-v0-3-pptx-acf90f` | `Telkom CRM - BISPRO New CRM v0.3.pptx` *(other GENERAL pptx)* | 49 | 59 (44) | **RECOMMEND REVIEW/ARCHIVE** | Earlier draft (`v0.3`) overlapping with `SOP USER - HIGH LEVEL BISPRO New CRM.pptx`. |

---

## 2. Complete Inventory of Remaining `32` Active `sop_documents` (All `RECOMMEND KEEP`)

### 2.1 `GENERAL` Domain Pack (`4` docs, `41` chunks, `0` assets)

| `doc_id` | Source Filename | Chunks | Pending Assets | Recommendation |
| :--- | :--- | :---: | :---: | :---: |
| `dp-ncx-glossary` | `ncx-glossary.md` | 10 | 0 | **RECOMMEND KEEP** |
| `dp-oracle12c-schema-catalog` | `oracle12c-schema-catalog.md` | 8 | 0 | **RECOMMEND KEEP** |
| `dp-siebel16-components` | `siebel16-components.md` | 10 | 0 | **RECOMMEND KEEP** |
| `dp-verified-reference-templates` | `verified-reference-templates.md` | 13 | 0 | **RECOMMEND KEEP** |

### 2.2 `EBIS` Segment SOPs (`10` docs, `377` chunks, `872` pending assets)

| `doc_id` | Source Filename | Chunks | Pending Assets (Unique) | Recommendation | Notes |
| :--- | :--- | :---: | :---: | :---: | :--- |
| `ebis-sop-account-qao-21-jan-2026-production-ncx-pdf-d02cea` | `SOP Account & QAO - 21 Jan 2026 (Production) - NCX.pdf` | 39 | 278 (278) | **RECOMMEND KEEP** | Newest (`21 Jan 2026`) Production EBIS SOP |
| `ebis-01-activation-agreement-v1-pdf-37746d` | `01 Activation Agreement v1.pdf` | 23 | 217 (217) | **RECOMMEND KEEP** | Segment-specific EBIS AO |
| `ebis-02-modify-agreement-290419-edited1-pdf-fc178b` | `02 Modify Agreement 290419_edited1.pdf` | 150 | 99 (98) | **RECOMMEND KEEP** | Segment-specific EBIS MO |
| `ebis-03-termination-agreement-290419-pdf-1888fa` | `03 Termination Agreement 290419.pdf` | 30 | 38 (38) | **RECOMMEND KEEP** | Segment-specific EBIS DO/Termination |
| `ebis-05-business-scheme-290419-pdf-d19607` | `05 Business Scheme 290419.pdf` | 71 | 101 (101) | **RECOMMEND KEEP** | Segment-specific EBIS Business Scheme |
| `ebis-sop-document-late-input-sn-ebis-v4-docx-714090` | `SOP_Document_–_Late Input_SN_EBIS_v4.docx` | 28 | 27 (26) | **RECOMMEND KEEP** | Verified cited in UAT T2 |
| `ebis-sop-document-skema-dp-sn-ebis-v1-1-docx-dc3cfa` | `SOP_Document_Skema DP_- _ SN EBIS v1.1.docx` | 33 | 106 (71) | **RECOMMEND KEEP** | Segment-specific EBIS Skema DP (`35` duplicate assets) |
| `ebis-case-error-attributr-keterangan1-docx-95b3c3` | `Case error  attributr KETERANGAN1.docx` | 1 | 1 (1) | **RECOMMEND KEEP** | Targeted EBIS error runbook |
| `ebis-case-termin-plan-kosong-docx-147307` | `Case Termin Plan kosong.docx` | 1 | 1 (1) | **RECOMMEND KEEP** | Targeted EBIS error runbook |
| `ebis-error-total-otc-not-same-with-termin-value-docx-fdd022` | `ERROR Total OTC not same with Termin Value.docx` | 1 | 4 (4) | **RECOMMEND KEEP** | Targeted EBIS error runbook |

### 2.3 `RETAIL` Segment SOPs (`9` docs, `152` chunks, `764` pending assets)

| `doc_id` | Source Filename | Chunks | Pending Assets (Unique) | Recommendation |
| :--- | :--- | :---: | :---: | :---: |
| `retail-1-activation-order-pdf-b71ee0` | `1. Activation Order.pdf` | 11 | 58 (58) | **RECOMMEND KEEP** |
| `retail-2-modify-order-pdf-6a03dd` | `2. Modify Order.pdf` | 80 | 408 (408) | **RECOMMEND KEEP** |
| `retail-3-soro-pdf-bb212c` | `3. SORO.pdf` | 17 | 64 (64) | **RECOMMEND KEEP** |
| `retail-4-change-ownership-pdf-4dca9f` | `4. Change Ownership.pdf` | 11 | 55 (55) | **RECOMMEND KEEP** |
| `retail-5-change-number-pdf-89a675` | `5. Change Number.pdf` | 3 | 10 (10) | **RECOMMEND KEEP** |
| `retail-6-move-pdf-20771f` | `6. Move.pdf` | 3 | 19 (19) | **RECOMMEND KEEP** |
| `retail-7-service-request-pdf-2f4b4e` | `7. Service Request.pdf` | 24 | 147 (147) | **RECOMMEND KEEP** |
| `retail-cara-cek-status-paket-ncx-retail-docx-93536c` | `Cara cek status paket NCX Retail.docx` | 1 | 3 (3) | **RECOMMEND KEEP** |
| `retail-update-tanggal-active-utk-permintaan-do-eazy-docx-41aa70` | `update tanggal active utk permintaan DO eazy dibawah 1 tahun.docx` | 2 | 0 (0) | **RECOMMEND KEEP** |

### 2.4 `WIBS` Segment SOPs (`9` docs, `299` chunks, `345` pending + `1` approved)

| `doc_id` | Source Filename | Chunks | Pending Assets (Unique) | Recommendation | Notes |
| :--- | :--- | :---: | :---: | :---: | :--- |
| `wibs-wbis-ncx-sop-service-request-150818-preview-pdf-2473f1` | `WBIS-NCX-SOP-Service Request-150818-PREVIEW.pdf` | 65 | 63 (63) | **RECOMMEND KEEP** | Filename has `-PREVIEW`; confirm if final PDF exists |
| `wibs-wbis-sop-account-management-010818-pdf-27afb6` | `WBIS-SOP-Account Management-010818.pdf` | 15 | 16 (16) | **RECOMMEND KEEP** | Segment-specific WIBS Account Mgmt |
| `wibs-wbis-sop-activation-agreement-010818-pdf-585c03` | `WBIS-SOP-Activation Agreement-010818.pdf` | 32 | 71 (71) | **RECOMMEND KEEP** | Segment-specific WIBS AO |
| `wibs-wbis-sop-partner-relationship-management-010818-pdf-d90c98` | `WBIS-SOP-Partner Relationship Management-010818.pdf` | 28 | 27 (27) | **RECOMMEND KEEP** | Segment-specific WIBS PRM |
| `wibs-wbis-sop-resume-aps-010818-pdf-3e7ac4` | `WBIS-SOP-Resume APS-010818.pdf` | 15 | 26 (26) | **RECOMMEND KEEP** | Segment-specific WIBS Resume |
| `wibs-wibs-sop-modifikasi-agreement-010818-pdf-cb6a38` | `WIBS-SOP-Modifikasi Agreement-010818.pdf` | 75 | 76 (76) | **RECOMMEND KEEP** | Segment-specific WIBS MO |
| `wibs-wibs-sop-product-management-010818-pdf-66fce0` | `WIBS-SOP-Product Management-010818.pdf` | 52 | 42 (42) | **RECOMMEND KEEP** | Segment-specific WIBS Product Mgmt |
| `wibs-wibs-sop-renewal-agreement-010818-pdf-aaa91d` | `WIBS-SOP-Renewal Agreement-010818.pdf` | 5 | 8 (8) | **RECOMMEND KEEP** | Segment-specific WIBS Renewal |
| `wibs-wibs-sop-suspend-aps-010818-pdf-7c80a5` | `WIBS-SOP-Suspend APS-010818.pdf` | 12 | 16 (16) | **RECOMMEND KEEP** | `1` asset (`:v1:img9`) was `approved` on `2026-12-13` |

---

## 3. `sop_assets` Pre-Curation Breakdown (`2,909` `pending_review` + `1` `approved` = `2,910`)

### 3.1 Breakdown by Segment, MIME Type & Caption Presence

| Segment | Pending Assets | Unique `SHA-256` | Exact Duplicates | `image/png` | `image/jpeg` | With Caption (`[NOOP_VISION]`) | Without Heading |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| `GENERAL` | 928 | 367 | **561** (`60.5%`) | 899 | 29 | 928 (`100%`) | 0 |
| `EBIS` | 872 | 711 | 161 (`18.5%`) | 490 | 382 | 872 (`100%`) | 11 |
| `RETAIL` | 764 | 744 | 20 (`2.6%`) | 367 | 397 | 764 (`100%`) | 3 |
| `WIBS` | 345 | 327 | 18 (`5.2%`) | 146 | 199 | 345 (`100%`) | 0 |
| **Total `pending_review`** | **2,909** | **2,148** | **761** (`26.2%`) | **1,902** | **1,007** | **2,909 (`100%`)** | **14** |

- **Caption Structure (`2,909` rows):** `1,839` PDF `Page #`, `928` PPTX `Slide #`, `104` `Proses Bisnis Skema DP`, `22` `Late Input` DOCX, `14` headingless, `2` `Troubleshooting`. All `2,909` used `[NOOP_VISION] ... (caption skipped in noop mode)`.
- **Duplicate Distribution (`content_sha256`):** `1,847` singleton images (`1` copy), `272` hashes with `2–5` copies (`611` rows), `23` hashes with `6–20` copies (`206` rows), and `6` hashes with `>20` copies (`245` rows). The top `12` repeated hashes (`>10` copies each) accounted for **`331` rows — 100% inside `GENERAL` PPTXs** (slide-master logos/banners).

### 3.2 Sensitive Keyword Screening Summary (`password`, `login`, `user`, `ip`, `credential`, `email`, `secret`)

| Screening Layer | Flagged (Any Keyword) | High-Risk (`password`/`login`/`email`/`ip`/`credential`/`secret`) | `user`-Only (Excl. `"SOP USER"` Title) | Clean Candidates | Notes |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **Postgres `sop_assets` metadata** (`caption`, `section_heading`, `section_path`) | **0** | **0** | **0** | 2,909 | `0` hits strictly because 100% of captions were `[NOOP_VISION]` placeholders. |
| **Qdrant `sop_chunks_v1` section correlation** (exact `(doc_id, section_heading)` match) | **326** | **238** | **88** | **2,583** | **Recommended Priority `REJECT` Queue.** Per-keyword asset counts: `user: 271`, `login: 223`, `password: 174`, `email: 23`, `ip: 7`, `credential: 0`, `secret: 0`. |
| **Qdrant `asset_ids` chunk-array correlation** (broader multi-page chunk link) | 1,190 | 787 | 403 | 1,719 | Broader safety net (includes multi-page PDF chunks that link all pages in a section). |

### 3.3 Priority `REJECT` Inspection Queue (By `doc_id`, Section-Correlated High-Risk Hits)

Inspect these **`26` documents** first in `/app/admin/assets` — especially the **`12` single-page login/IP screenshots** in `EBIS`/`RETAIL` PDFs and the flagged slides in `SOP USER` PPTXs:

| Priority | Segment | `doc_id` | Pending | High-Risk Assets | Keyword Flags (`pwd` / `login` / `email` / `ip` / `user`) | Flagged Sections |
| :---: | :---: | :--- | :---: | :---: | :--- | :---: |
| **P1** | `RETAIL` | `retail-1-activation-order-pdf-b71ee0` | 58 | **1** | `pwd:1`, `login:1`, `email:1`, `ip:1`, `user:1` | 1 page |
| **P1** | `RETAIL` | `retail-4-change-ownership-pdf-4dca9f` | 55 | **1** | `pwd:1`, `login:1`, `email:1`, `ip:1`, `user:1` | 1 page |
| **P1** | `RETAIL` | `retail-7-service-request-pdf-2f4b4e` | 147 | **1** | `pwd:1`, `login:1`, `email:1`, `ip:1`, `user:1` | 1 page |
| **P1** | `RETAIL` | `retail-2-modify-order-pdf-6a03dd` | 408 | **1** | `pwd:1`, `login:1`, `ip:1`, `user:1` | 1 page |
| **P1** | `RETAIL` | `retail-3-soro-pdf-bb212c` | 64 | **1** | `pwd:1`, `login:1`, `ip:1`, `user:1` | 1 page |
| **P1** | `RETAIL` | `retail-5-change-number-pdf-89a675` | 10 | **1** | `pwd:1`, `login:1`, `ip:1`, `user:1` | 1 page |
| **P1** | `RETAIL` | `retail-6-move-pdf-20771f` | 19 | **1** | `pwd:1`, `login:1`, `ip:1`, `user:1` | 1 page |
| **P1** | `EBIS` | `ebis-sop-account-qao-21-jan-2026-production-ncx-pdf-d02cea` | 278 | **1** | `pwd:1`, `login:1`, `email:1`, `user:1` | 1 page |
| **P1** | `EBIS` | `ebis-01-activation-agreement-v1-pdf-37746d` | 217 | **1** | `pwd:1`, `login:1`, `email:1`, `user:1` | 1 page |
| **P1** | `EBIS` | `ebis-02-modify-agreement-290419-edited1-pdf-fc178b` | 99 | **1** | `pwd:1`, `login:1`, `email:1`, `user:1` | 1 page |
| **P1** | `EBIS` | `ebis-03-termination-agreement-290419-pdf-1888fa` | 38 | **1** | `pwd:1`, `login:1`, `email:1`, `user:1` | 1 page |
| **P1** | `EBIS` | `ebis-05-business-scheme-290419-pdf-d19607` | 101 | **1** | `pwd:1`, `login:1`, `email:1`, `user:1` | 1 page |
| **P2** | `EBIS` | `ebis-sop-document-skema-dp-sn-ebis-v1-1-docx-dc3cfa` | 106 | **104** *(42 chunk-linked)* | `pwd`, `login`, `user` (shared DOCX heading `3.2 Proses Bisnis Skema DP`) | 1 section |
| **P2** | `EBIS` | `ebis-sop-document-late-input-sn-ebis-v4-docx-714090` | 27 | **17** *(12 chunk-linked)* | `login` (shared DOCX heading `Late Input dari Quote yang belum di buat`) | 1 section |
| **P2** | `GENERAL` | `general-sop-user-5-order-management-mo-pptx-b19adf` | 87 | **14** | `pwd:12`, `login:14`, `user:16` | 9 slides |
| **P2** | `GENERAL` | `general-sop-user-6-order-management-do-pptx-ab9f21` | 77 | **14** | `pwd:12`, `login:14`, `user:16` | 9 slides |
| **P2** | `GENERAL` | `general-sop-user-8-order-management-ro-pptx-f887f3` | 58 | **13** | `pwd:2`, `login:4`, `email:9`, `user:3` | 13 slides |
| **P2** | `GENERAL` | `general-sop-user-2-lead-and-opportunity-management-s-pptx-1e1d79` | 123 | **12** | `pwd:6`, `login:12`, `user:10` | 6 slides |
| **P2** | `GENERAL` | `general-sop-user-1-customer-management-new-crm-siebe-pptx-c666a3` | 126 | **10** | `pwd:2`, `login:9`, `email:1`, `user:9` | 10 slides |
| **P2** | `GENERAL` | `general-sop-user-3-quote-and-agreement-management-si-pptx-112a8a` | 49 | **10** | `pwd:10`, `login:10`, `user:14` | 8 slides |
| **P2** | `GENERAL` | `general-sop-user-7-order-management-so-pptx-b61a15` | 47 | **9** | `pwd:4`, `login:5`, `email:4`, `user:5` | 8 slides |
| **P2** | `GENERAL` | `general-sop-user-10-supplier-management-pptx-6792e6` | 34 | **7** | `login:6`, `email:1`, `user:3` | 7 slides |
| **P2** | `GENERAL` | `general-sop-user-9-renewal-agreement-pptx-65193e` | 42 | **7** | `pwd:6`, `login:7`, `user:7` | 5 slides |
| **P2** | `GENERAL` | `general-sop-user-4-order-management-ao-pptx-b970f2` | 47 | **6** | `pwd:4`, `login:6`, `user:8` | 5 slides |
| **P3** | `GENERAL` | `general-sop-user-high-level-bispro-new-crm-pptx-1b2ed5` | 158 | **2** | `login:2`, `user:41` (`39` user-only) | 16 slides |
| **P3** | `GENERAL` | `general-telkom-crm-bispro-new-crm-v0-3-pptx-acf90f` | 59 | **1** | `login:1`, `user:23` (`22` user-only) | 13 slides |

> [!NOTE]
> **`WIBS` PDFs (`345` pending assets):** `0` section-level hits in Qdrant, but chunk-array linking flagged `wibs-wbis-sop-activation-agreement-010818-pdf-585c03` (`login`/`pwd`), `wibs-wbis-sop-account-management-010818-pdf-27afb6` (`login`/`pwd`), and `wibs-wibs-sop-renewal-agreement-010818-pdf-aaa91d` (`login`/`email`). Spot-check the opening login pages of those `3` WIBS PDFs during review.
> **Approval at the `2026-12-13` snapshot.** `wibs-wibs-sop-suspend-aps-010818-pdf-7c80a5:v1:img9` was `approved` (`2026-12-13 01:05:52+08`). Check the report for its actual status and inspect the diagram before deciding whether to revert.
