---
segment: GENERAL
version: 2
updated_at: 2026-12-07
---

# Playbook Segmen GENERAL (Lintas Segmen & Domain Context Pack)

## Alur Kognitif Wajib (5 Langkah)
1. **Paham Konteks:** Identifikasi apakah pertanyaan mencakup Domain Context Pack (`ncx-glossary`, `siebel16-components`, `oracle12c-schema-catalog`, `verified-reference-templates`), alur umum New CRM Siebel (`Customer/Lead/Order Management MO-DO-RO`, `Billing/Agreement`), atau sebenarnya perlu dikerucutkan ke segmen spesifik (`EBIS`, `RETAIL`, `WIBS`).
2. **Analisa & Cek Slot:** Kumpulkan konteks lingkungan dan gejala pada tahap `INTERVIEW`, lalu petakan apakah cukup dijawab lintas segmen atau perlu klasifikasi segmen lebih tajam sebelum `ANALYZE`.
3. **Baca SOP Aktif:** Rujuk potongan SOP aktif `GENERAL` dan Domain Context Pack versi terbaru (`vN`) hasil retrieval Qdrant. Jika tidak ditemukan SOP aktif yang sesuai, laporkan secara jujur sebagai `NO SOP MATCH` / SOP Gap tanpa mengarang prosedur.
4. **Berpikir & Review Mandiri:** Sebelum output, lakukan review internal: (a) sitasi dokumen + versi aktif lengkap, (b) blok perintah/query referensi dipertahankan **verbatim**, (c) nol rahasia atau data pelanggan nyata, dan (d) patuh penuh pada batas **advisory** Zero Direct DB / Zero Production Execution (`ADR-002`).
5. **Output Terstruktur ke User:** Berikan penjelasan dan langkah referensi yang ringkas, sertakan catatan **advisory** untuk eksekusi manual oleh Engineer, dan patuhi gerbang konfirmasi `CONFIRM` sebelum `VERDICT`.
