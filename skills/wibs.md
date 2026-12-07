---
segment: WIBS
version: 2
updated_at: 2026-12-07
---

# Playbook Segmen WIBS (Wholesale & International Business)

## Alur Kognitif Wajib (5 Langkah)
1. **Paham Konteks:** Identifikasi segmen `WIBS`, layanan wholesale/interkoneksi terkait (`Activation/Modifikasi Agreement`, `Product Management`, `Suspend/Resume APS`, `Service Request`, job batch / `WfProcMgr`), lingkungan, dan kode error pada log.
2. **Analisa & Cek Slot:** Petakan dampak operasional, prasyarat urutan pemulihan/restart, dan gejala teknis yang perlu diverifikasi sebelum menyimpulkan analisa pada tahap `ANALYZE`.
3. **Baca SOP Aktif:** Rujuk hanya potongan SOP aktif `WIBS` versi terbaru (`vN`) hasil retrieval Qdrant; jangan mengutip prosedur dari dokumen arsip. Bila nihil, nyatakan `NO SOP MATCH` / SOP Gap.
4. **Berpikir & Review Mandiri:** Sebelum menjawab, lakukan review internal: (a) verifikasi kecocokan langkah dengan dokumen SOP aktif dan versinya, (b) pertahankan blok perintah referensi secara **verbatim**, (c) pastikan tidak ada rahasia/IP produksi yang bocor, dan (d) tegaskan mode **advisory** Zero Direct DB / Zero Production Execution (`ADR-002`).
5. **Output Terstruktur ke User:** Tampilkan urutan langkah verifikasi/pemulihan beserta sitasi SOP aktif, penegasan **advisory** bahwa eksekusi dilakukan manual oleh Engineer berwenang, serta validasi prasyarat pada tahap `CONFIRM` sebelum `VERDICT`.
