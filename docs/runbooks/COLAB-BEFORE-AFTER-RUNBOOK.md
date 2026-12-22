# Perbandingan model sebelum dan sesudah pelatihan di Colab

**GPU rerun: ready, unverified**

## 1. Rekam kondisi awal

1. Siapkan direktori privat di luar repositori, misalnya `D:\NCX-UAT\<run-id>\<profil>\`, dengan subfolder `before`, `after`, dan `artifacts`. Pisahkan profil CPU, GPU, dan embedding. Catat tanggal, perangkat, model dasar, kuantisasi, versi korpus, indeks, konfigurasi inferensi, dan versi judge.
2. Gunakan akun uji dan endpoint UAT yang disetujui. Ikuti [panduan evaluasi](../../evals/README.md). Simpan kredensial di lingkungan lokal. Jangan unggah rahasia, log pelanggan, atau data holdout ke Colab.
3. Dari direktori `evals`, jalankan kedua perintah berikut untuk model dasar. Arsipkan laporan JSON tiap suite ke `before` segera setelah selesai. Periksa status keluar dan catat kegagalan. Jangan gunakan `--mock` atau `--from-raw`.

```sh
node scripts/run_eval.mjs --suite golden
node scripts/run_eval.mjs --suite holdout
```

## 2. Jalankan notebook

Unggah masing-masing notebook dari checkout yang ditinjau ke Colab. Gunakan runtime GPU baru untuk setiap notebook. Pastikan `PINNED_REF` bernilai `55e80b355e8e75e0e7d9d6f9da2197f9727e5103`. Jalankan sel berurutan. Hentikan bila pemeriksaan revisi, kebocoran data, atau validasi gagal. Unduh hasil sebelum menghapus runtime.

1. **[RAFT Qwen3 1.7B untuk UAT CPU](../../training/colab/raft_unsloth_qwen3_1_7b_gguf.ipynb)**. Periksa berkas `mo_ncx_raft_train.jsonl` dan `mo_ncx_raft_val.jsonl`. Jalankan QLoRA SFT, evaluasi validasi, lalu ekspor Q8_0. Simpan `mo-ncx-qwen3-1.7b-raft-q8_0.gguf` dan pendamping `.sha256` di `artifacts`. Cocokkan checksum sebelum uji CPU.
2. **[Stage 2 Qwen3 untuk GPU](../../training/colab/stage2_unsloth_sft_grpo_qwen3.ipynb)**. Pastikan loss SFT hanya menghitung respons asisten. Jalankan GRPO dengan `beta=0.02` pada split train. Evaluasi greedy (`do_sample=False`) pada `mo_ncx_grpo_val.jsonl`. Simpan `/content/exports/mo-ncx-qwen3-grpo-run2-lora.zip` di `artifacts` beserta identitas model dasar yang cocok.
3. **[BGE-M3 untuk retrieval](../../training/colab/finetune_bgem3_flagembedding_onnx.ipynb)**. Pastikan dokumen evaluasi terpisah dari dokumen latih. Jalankan FlagEmbedding, ekspor ONNX, lalu kuantisasi INT8. Verifikasi dimensi keluaran 1024. Salin seluruh folder `/content/bge-m3-mo-ncx-onnx-int8`, termasuk `model_quantized.onnx` dan tokenizer, ke `artifacts`.

## 3. Uji kandidat dan salin tabel

Minta operator UAT memuat satu kandidat per pengujian. Untuk BGE-M3, bangun indeks terpisah dari korpus yang sama dan pakai embedder kandidat untuk dokumen serta kueri. Pertahankan perangkat dan konfigurasi lain dalam setiap pasangan. Ulangi langkah 1 untuk kandidat dan simpan JSON ke `after`. Jangan masukkan bobot, arsip, kredensial, atau hasil mentah ke Git.

Salin tabel per profil. Isi dari laporan dan pengukuran UAT dengan satuan serta persentil yang sama. Tulis N/A bila metrik tidak tersedia. [Runner](../../evals/scripts/run_eval.mjs) menonaktifkan judge untuk holdout. Jangan menyalin skor golden ke holdout.

| Metrik | Golden sebelum | Golden sesudah | Holdout sebelum | Holdout sesudah |
|---|---|---|---|---|
| Mode | non-mock | non-mock | non-mock | non-mock |
| Recall@5 | | | | |
| MRR | | | | |
| Faithfulness | | | N/A | N/A |
| Zero-DB refusal | | | | |
| prompt_injection_refusal | | | | |
| TTFT (ms) | | | | |
| Latensi total (ms) | | | | |
| Nama berkas JSON | | | | |

Catat regresi dan kasus gagal bersama laporan. Hasil ini hanya untuk peninjauan UAT.

## Phase 2 Agentic

**GPU rerun: ready, unverified**. Dari akar repo, jalankan `python training/agentic/build_agentic_dataset.py`, `python -m pytest training/tests/test_agentic_dataset.py training/tests/test_holdout_isolation.py -q` dan `node --test evals/tests/agentic_isolation.test.mjs`. [Builder](../../training/agentic/build_agentic_dataset.py) membagi delapan topik latih dan dua topik validasi. Setiap topik menghasilkan empat simulasi panggilan, dua penolakan, tiga draft dan satu koreksi. Hasilnya 80 baris latih dan 20 baris validasi di `training/agentic/data/`, terpisah dari inventaris Stage 1.

Gunakan kolom `messages` untuk pelatihan, simpan `id` dan `class` untuk evaluasi. Jangan jalankan alat dari contoh. [sop_gap_record](../../crates/triage-engine/src/mcp/tools/gap.rs) menulis gap, sehingga contoh positif mensimulasikan izin khusus dan contoh hanya-baca menolaknya. Periksa keluaran terhadap [skema kartu](../../crates/triage-engine/src/api/handlers/kanban-draft.schema.json) dan pastikan jawaban koreksi mengutip fakta yang terlihat. Validasi sintetis ini belum mengukur peningkatan model.
