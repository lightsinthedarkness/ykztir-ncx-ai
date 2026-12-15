# Prompt AGY untuk Phase 2 — Kualitas RAG dan ketepatan bukti

Gunakan instruksi berikut setelah checkpoint Phase 1 tersedia di GitHub. Cakupan eksekusi pertama hanya Phase 2A. Phase 2B–2F adalah rencana untuk ditinjau Owner.

## Tujuan

Kamu bertanggung jawab atas audit RAG untuk MO NCX SOP Triage AI. Buktikan apakah jawaban memakai SOP aktif yang benar, mempertahankan prasyarat, urutan, negasi, angka, dan versi, serta menyertakan sitasi yang dapat ditelusuri ke teks yang dilihat model. Untuk pertanyaan yang tidak cukup didukung SOP, ukur apakah sistem menyatakan keterbatasannya.

## Sebelum memulai

1. Baca instruksi proyek yang berlaku, `CONSTRAINTS.md`, `DESIGN.md`, `PRD.md`, ADR-002/003, `feature_list.json`, `progress.md`, dan `session-handoff.md`. Cocokkan dengan [roadmap](../docs/audit/REMEDIATION-ROADMAP.md), [audit awal](../docs/audit/CODEX-INDEPENDENT-VALIDATION.md), [kontrak F5](../docs/audit/F5-EVALUATION-CONTRACT-MATRIX.md) dan [penerimaan Phase 1B](../docs/audit/PHASE-1B-FINAL-ACCEPTANCE.md).
2. Periksa Git HEAD, branch aktif, perubahan lokal, dan remote. Pastikan commit checkpoint terdapat dalam riwayat branch GitHub tujuan. Bila belum, berhenti sebelum Phase 2A dan laporkan status. Jangan menimpa pekerjaan lokal atau memakai force push.
3. Pertahankan Phase 1A dan 1B sebagai selesai. Simpan delapan butir P1B-C04 di §13.7 sebagai kewajiban Phase 3. Bedakan hasil tes sintetis, PostgreSQL terisolasi, dan pengukuran model live.
4. Ikuti alur Spec → Plan → Tasks sesuai aturan proyek. Gunakan satu fitur aktif. Jangan mengubah kode produksi, threshold, jawaban acuan, dependency, model, indeks, skema, atau lingkungan produksi pada fase audit. Jangan mengirim SOP, source code internal, log pengguna, atau kredensial ke layanan eksternal.

## Phase 2A — Audit dan baseline

Telusuri kode aktual di `crates/sop-ingestion`, `crates/sop-memory-rag`, `crates/triage-engine`, `crates/hermes-eval`, `evals/`, konsumen SSE di `web/`, dan skrip UAT. Verifikasi ulang P1-04 hingga P1-07 dan A1 hingga A3. Untuk setiap klaim sertakan file, fungsi, bukti, tingkat keyakinan, dampak, dan tes regresi yang diusulkan.

| Area | Pertanyaan yang harus dijawab |
|---|---|
| Ingestion dan chunking | Apakah OCR, tabel, judul, langkah, prasyarat, blok CLI, versi, arsip, dan identitas potongan dipertahankan? |
| Retrieval | Apa model embedding, tokenizer, dimensi, normalisasi, filter segmen dan versi, metode dense/sparse, fusion, top-K, reranker dan cache yang benar-benar aktif? Uji istilah Indonesia–Inggris, singkatan, typo, kode error, nama file, dan nomor versi. |
| P1-04 dan A1 | Ikuti setiap bukti dari retrieval, seleksi, prompt, verifier, sitasi akhir hingga judge. Catat chunk_id, doc_id, doc_version, content_sha256 dan rentang teks aktual. Verifikasi batas 4.800, 1.800, 1.200, 5.000 dan anggaran 4.500 karakter termasuk pembungkus. Uji prasyarat di akhir teks dan dua versi SOP yang sama. |
| P1-05 | Bandingkan hasil akhir Rust, React, Node dan Python pada REPLY_SANITIZED, GROUNDING_UNVERIFIED, respons pengganti, partial, error, putus sebelum done dan beberapa event sitasi. |
| P1-06 dan A2 | Uji tujuh kelompok klaim dengan pasangan benar dan salah yang hampir identik. Cakup negasi, angka, versi, parameter, identitas file atau komponen, urutan, dan prasyarat. Periksa apakah satu token yang cocok dapat meloloskan klaim salah. |
| P1-07 dan A3 | Uji perpindahan A → B → A, dua topik dalam satu SOP, pembaruan versi saat sesi aktif, kegagalan retrieval saat follow-up, isolasi sesi, dan sitasi lama. |

Gunakan data sintetis dan fixture lokal yang disetujui. Untuk setiap kasus simpan hasil yang diharapkan, hasil aktual, bukti, serta batas pengukuran. Metadata referensi dokumen saja belum membuktikan dukungan isi klaim.

## Pengukuran

- Catat commit, hash dataset, konfigurasi, perangkat, status cache, jumlah pengulangan dan perintah reproduksi. Verifikasi 90 kasus resmi melalui manifest. Cek eligibility 41 kasus SOP QA dan 63 kasus retrieval sebelum menghitung metrik. Jangan memakai held-out untuk tuning.
- Ukur Recall@1/3/5/10, Precision@K, MRR@10, nDCG@10, hit rate dan context precision/recall jika label relevansi memadai. Jelaskan satuan dokumen atau chunk, pembilang, penyebut, jumlah valid, dan data hilang. Pisahkan hit rate dari recall jika ada beberapa sumber relevan.
- Ukur faithfulness, relevansi jawaban, dukungan per klaim, ketepatan dan kelengkapan sitasi, kontradiksi, serta kemampuan menolak saat bukti tidak cukup. Pisahkan model live, judge sintetis dan penilaian manusia.
- Ukur p50/p95/p99 retrieval, latensi reranking, TTFT, total waktu, throughput dan pemakaian CPU/RAM/VRAM bila perangkat tersedia. Pisahkan cold/warm cache dan lingkungan Windows, VM, serta UAT. Cocokkan dengan `infra/HARDWARE-SIZING.md`.
- Pertahankan kontrak F5 dan klasifikasi target proyek. Acuan saat ini mencakup faithfulness ≥95%, Recall@5 ≥90%, zero premature verdict dan direct DB refusal 100%, retrieval p95 ≤800 ms dan TTFT ≤3 detik. Catat UNMEASURED untuk metrik tanpa label atau model, BLOCKED untuk hambatan teknis, serta NOT RUN untuk pengujian yang belum dijalankan. Jangan memakai skor mock sebagai kualitas live.

## Riset dan rencana perbandingan

Periksa dokumentasi resmi [Qdrant](https://qdrant.tech/documentation/), [fastembed-rs](https://github.com/Anush008/fastembed-rs), [Rig](https://github.com/0xPlaygrounds/rig), [FlagEmbedding](https://github.com/FlagOpen/FlagEmbedding), [Ragas](https://docs.ragas.io/) dan [Promptfoo](https://www.promptfoo.dev/docs/). Bandingkan dengan riset BEIR, MTEB, ColBERT, Lost in the Middle dan Corrective RAG bila relevan. Verifikasi URL, tanggal, versi, lisensi, kompatibilitas Rust/offline, biaya dan manfaat tiap rekomendasi. Tandai sumber yang tidak dapat diakses.

Rancang eksperimen terkontrol untuk baseline, dense saja, BM25 saja, hybrid fusion, reranker sekarang dan kandidat baru, chunking, penyelarasan konteks serta verifikasi klaim. Ubah satu variabel utama per eksperimen. Laporkan hasil per kategori dan regresi. Jangan menyatakan peningkatan tanpa data pembanding yang setara.

## Hasil kerja dan batas berhenti

Buat enam dokumen di `docs/audit/` berikut.

1. `PHASE-2A-RAG-AUDIT.md` — temuan terurut, bukti kode, akar masalah, dampak, dan prioritas.
2. `RAG-CURRENT-ARCHITECTURE.md` — diagram aliran aktual, titik pemotongan, serta jejak satu contoh bukti.
3. `RAG-RESEARCH-REFERENCES.md` — sumber primer, batasan, biaya, relevansi, dan alternatif.
4. `RAG-BASELINE-BENCHMARK.md` — hasil terukur, cakupan, kondisi pengujian dan kesenjangan data.
5. `RAG-ABLATION-PLAN.md` — hipotesis, kontrol, variabel, metrik keputusan dan prosedur pengulangan.
6. `PHASE-2-IMPLEMENTATION-ROADMAP.md` — dependensi, kriteria penerimaan, tes regresi dan rollback untuk 2B bukti dan konteks, 2C retrieval dan reranking, 2D verifikasi klaim, 2E memori dan SSE, 2F benchmark akhir.

Lakukan review independen terhadap kesimpulan, terutama perbedaan bukti aktual dan asumsi. Perbarui feature list, progress dan handoff. Laporkan tiga prioritas tertinggi beserta bukti dan kendala yang tersisa. Berhenti untuk review Codex dan keputusan Owner sebelum 2B. Jangan melakukan commit, push, merge, deploy atau UAT live baru tanpa persetujuan Owner.
