# Progress Log — NCX Triage & Internal Self-Evolving Autonomous AI (`ykztir-ncx-ai`)

- **Last Updated:** `2026-11-29T19:50:30+07:00` (`Asia/Jakarta`)
- **Active Branch:** `feat/sop-ingestion` (HEAD `6fbb196`, 10 commits ahead of `origin/feat/sop-ingestion`; `main` at `5390e0c`)
- **Current State:** **`F0-foundation-docs` DONE** & **`F1-sop-ingestion` (Module #1 — 100% Pure Rust) DONE & VERIFIED** (`44/44` tests, `81.83%` line coverage, `0` clippy/fmt/gitleaks issues, fresh-context adversarial review reconciled). Ready for branch integration & **Module #2 (`F2-sop-memory-rag`)**.

---

## 1. Completed Tasks — Detailed Record

### `F0-foundation-docs` (2026-11-26 — 2026-11-29) — DONE
- Locked **Design 2.5 / PRD 2.5 / ADR-001, ADR-002, ADR-003** (100% Pure Rust backend workspace, Zero Direct Oracle 12c DB / Zero Siebel 16 SSH Execution, On-Prem/Intranet First, Domain Context Pack, Office 2-Tier RBAC `user_kantor`/`admin_sop`, Standalone OpenDesign Web Portal).
- Hardened specs & constraints via full-doc review (`6496142`, `c153011`, `0866f44`):
  - **Asset Review Gate** (`PendingReview -> Approved`), **explicit `doc_id` revision binding** (`--doc-id`), **shared `sop-core` Secret Scrubber** across ingest/chat/audit/trace, **Fast Path** (`INTAKE -> ANALYZE -> CONFIRM`), **Agent-Loop Hardening** (stop conditions 6–8 steps / 60s / 3× no-progress, 75% context compaction, tool error-as-observation, cryptographic tool receipts in `prev_hash` append-only Postgres audit log, provider fallback chain, tolerant tool-call parser), backup/rate-limit targets (`infra/HARDWARE-SIZING.md` §2b), human judge calibration 20–30% (`evals/README.md`), and Spikes S1–S3.
- Built & validated **4 Archify Showcase Diagrams** (`ff78b62`, `5390e0c`): Architecture, Lifecycle, RAG Dataflow, End-to-End Triage Sequence (HTML + dual-theme dark/light SVGs).
- Provisioned dev & smoke-test environment on **`lightvela-vm` (`100.76.73.71`, Tailscale-only)**: `rustc 1.100.1`, `cargo-llvm-cov 0.9.2`, `gitleaks 8.30.1`, `mistral.rs` v0.9.5 (`Qwen3-1.7B-Q8_0.gguf` offline local, `:8000`, verified 3.1s from Windows PC), `Qdrant` (`:6333/:6334`), `PostgreSQL 18.6`.

### `F1-sop-ingestion` (2026-11-29, Branch `feat/sop-ingestion`) — DONE
| Task | Commit | Summary of Work Completed |
| :--- | :---: | :--- |
| **Task 1** | `9932d09` | Scaffolded Rust 2021 Cargo Workspace (`Cargo.toml`, `crates/sop-core`, `crates/sop-test-support`, `crates/sop-ingestion`); implemented all public `serde` + `schemars::JsonSchema` models, `NonZeroU32` `doc_version`, `AssetReviewStatus::PendingReview`, `SCREAMING_SNAKE_CASE` error codes, `make_doc_id` (≤64 chars, ext-qualified), `sha256_*`, synthetic fixture builders, & `zero_db_policy` guard (`8/8` tests). |
| **Task 2** | `30961aa` | Implemented shared `crates/sop-core/src/scrubber.rs` (`secret_scrubber` + negative tests) and async Windows-safe `assets.rs` (`LocalFsAssetStore` & `MinioAssetStore`, traversal/reserved-name/symlink checks before `create_dir_all`, atomic temp-file rename, `v1`/`v2` isolation, rollback `delete_version_dir()`) (`11` tests). |
| **Task 3** | `4707780` | Implemented hardened async `vision.rs` (`NoopVisionCaptioner` + `OpenAiCompatibleVisionCaptioner` with `.no_proxy()`, `redirect::Policy::none()`, DNS pre-resolve + IP pinning, unconditional public/IMDS/IPv4-mapped IPv6 block, `max_tokens=300`, 1× `5xx`-only retry, 3-failure circuit breaker) + **Checkpoint 1** (`26/26` PASS). |
| **Task 4a** | `b8a88dc` | Implemented `parser/mod.rs` (`ResourceLimits` + bounded ZIP decompression-bomb guard + `normalize_image_bytes`) & `parser/docx.rs` (run concat, `styles.xml` `<w:outlineLvl>`, Markdown tables, DrawingML+VML, `TargetMode="External"` rejection). |
| **Task 4b** | `8086f81` | Implemented `parser/pptx.rs` (`<p:sldIdLst>` slide ordering + `../media/` resolution) & `parser/xlsx.rs` (`calamine 0.38` + `xl/media/*` + `max_xlsx_cells`). |
| **Spike S1 + Task 4c** | `16930ef` | Locked `pdf-extract 0.12` + `lopdf 0.42` + `image` PNG re-encode (MIT); implemented `parser/pdf.rs` (born-digital text, raw `/FlateDecode` XObject → PNG, 0-text scanned PDF support, encrypted/corrupt rejection). |
| **Task 4d** | `b920998` | Implemented `parser/script.rs` (`.md`, `.yaml`, `.yml`, `.sh`, `.sql`, `.xml` with `encoding_rs` UTF-8/UTF-16 BOM + binary NUL rejection before `Windows-1252`). |
| **Task 5** | `6201dba` | Implemented UTF-8 char-safe `chunker.rs` (`CommandSafeChunker`: `CodeCli` classification, overlap-safe atomic blocks, `\n`-only split >4800, positional `block_index` asset linking with 0 orphans, single `valid_from`, Vision-independent `content_sha256`). |
| **Task 6** | `4db78cf` | Implemented streaming async `pipeline.rs` (immediate image buffer drop + mid-doc rollback + `--doc-id` override) & `main.rs` (`clap` CLI) + **Checkpoint 2** (`40/40` PASS, `81.07%` line coverage). |
| **Final Adversarial Review & Fix Pass** | `6fbb196` | Fresh-context `code-reviewer` (`ec3618cf`) caught **2 Critical + 6 Important** bugs; all 8 fixed via TDD RED→GREEN in one pass (DOCX off-by-one anchor & nested `<w:p>` textbox stack + `<mc:Fallback>` skip, CLI `--segment EBIS` `ignore_case`, scrubber `<>`/`-storepass=`/`db_password=`/`<Password/>`/HTTP URL fixes, heading/path scrubbing, 0-image re-ingest cleanup, sequential PDF + bounded `flate2` + `image::Limits` 32 MiB + VLM 1 MiB response cap, full regression tests). **8 Minor findings deferred.** |

---

## 2. Observed Verification Evidence (Latest — `6fbb196`)
- `cargo fmt --all -- --check`: **PASS** (0 diffs)
- `cargo clippy --workspace --all-targets -- -D warnings`: **PASS** (0 warnings, `0 unsafe`, `0 #[allow]`)
- `cargo test --workspace`: **PASS — 44/44** (`7` scrubber, `8` models+zero_db, `5` assets, `8` vision, `9` parser, `3` chunker, `4` pipeline/CLI)
- `cargo test -p sop-core secret_scrubber`: **PASS — 7/7**
- `cargo test zero_db_policy`: **PASS — 1/1** (scans `Cargo.toml`, `Cargo.lock`, & `crates/*/src`)
- `cargo llvm-cov --workspace --fail-under-lines 80`: **PASS — 81.83% lines** (`2,824` lines; `86.77%` functions; `80.46%` regions)
- `gitleaks detect --source . --redact --no-banner`: **PASS — 0 leaks**
- `bash ./init.sh` (on `lightvela-vm`): **PASS** (`[OK] Rust detected`)

---

## 3. Errors Encountered & Fixes Log
1. **Windows MSVC linker missing (`link.exe` resolved to Git's GNU `link.exe`):** Resolved by installing Rust `1.100.1` + `cargo-llvm-cov` + `gitleaks` on `lightvela-vm` (`100.76.73.71`, Linux native `gcc`/`ld`) and syncing via tar-over-SSH while editing locally in `c:/Users/Administrator/LLM`.
2. **`dl.min.io` binary download `HTTP 410 Gone`:** Resolved using `LocalFsAssetStore` on dev VM (and S3 Rust option `RustFS`/`Garage` for later).
3. **Hugging Face `HTTP 429` on anonymous VM IP:** Resolved by pre-downloading `Qwen3-1.7B-Q8_0.gguf` locally via `hf-mirror.com` (`~/ykztir-services/models/qwen3-1.7b/`).
4. **`mistralrs` GGUF tokenizer vocab mismatch (`151669` vs `151936`):** Resolved by removing `-t tokenizer.json` so `mistralrs` uses the tokenizer embedded inside the GGUF.
5. **`calamine 0.26.1` vs `zip 2.6.1` compile error:** Upgraded to `calamine = "0.38"`; aligned `lopdf = "0.42"` with `pdf-extract = "0.12"`.
6. **PowerShell 5.1 `>` redirection corrupted `Cargo.lock` as UTF-16LE:** Fixed by writing raw UTF-8 bytes via Python (`open('Cargo.lock', 'wb').write(...)`).
7. **Rust 1.100 strict Clippy lints (`type_complexity`, `field_reassign_with_default`, `chunks_exact_to_as_chunks`, `dead_code`):** Refactored cleanly with zero `#[allow]`.
8. **Fresh-Context Review Critical & Important Bugs (8 total):** DOCX off-by-one image anchor across sections, DOCX nested `<w:p>` textbox clobbering, CLI `--segment EBIS` case rejection, scrubber edge cases (`<>`, `-storepass=`, `db_password=`, `<Password/>`, HTTP URL false match), unscrubbed `section_heading`/`section_path`, 0-image re-ingest stale assets, unbounded PDF/image/vision memory allocations — all fixed via TDD RED→GREEN in `6fbb196`.

---

## 4. Next Steps
1. **Branch Integration (`feat/sop-ingestion`):** Push `feat/sop-ingestion` (and merge to `main` once Owner chooses integration option) + sync `lightvela-vm`.
2. **Module #2 (`F2-sop-memory-rag`) — Spike S2 → Spec → Plan → TDD:**
   - Run **Spike S2** (measure `BAAI/bge-m3` + `bge-reranker-v2-m3` latency CPU vs GPU against 800 ms p95 target).
   - Author `spec/SPEC-sop-memory-rag.md` (`spec-driven-development` + `qdrant-search-quality` + `hybrid-search-implementation`) → adversarial review (`doubt-driven-development`) → TDD plan → implement against live Qdrant (`100.76.73.71:6333`).
3. **Sequential Roadmap:** Module #3 (`F3-triage-engine-api`) → Module #4 (`F4-opendesign-web-portal`).
