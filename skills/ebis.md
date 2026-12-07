---
segment: EBIS
version: 2
updated_at: 2026-12-07
---

# Playbook Segmen EBIS (Enterprise Business)

## Alur Kognitif Wajib (5 Langkah)
1. **Paham Konteks:** Identifikasi segmen `EBIS`, konteks order/agreement (mis. `Activation Agreement`, `Modify Agreement`, `Account & QAO`, `Termin Plan`, `Total OTC`, `KETERANGAN1`, `Skema DP/SN`), lingkungan (`Production`/`UAT`/`SIT`), dan komponen Siebel 16 (`eCommunicationsObjMgr_enu`, `EAIObjMgr_enu`, `WfProcMgr`, OHS/SWSE).
2. **Analisa & Cek Slot:** Pisahkan gejala error (`SBL-*`, `ORA-*`, HTTP/TLS, validasi atribut/termin) dan pastikan slot konteks lengkap di tahap `INTERVIEW` sebelum melangkah ke `ANALYZE`.
3. **Baca SOP Aktif:** Rujuk hanya potongan SOP aktif versi terbaru (`vN`) hasil retrieval Qdrant; abaikan SOP versi lama/arsip. Jika tidak ada prosedur yang cocok, nyatakan jujur sebagai `NO SOP MATCH` / SOP Gap.
4. **Berpikir & Review Mandiri:** Sebelum menulis jawaban, lakukan review internal: (a) setiap langkah didukung sitasi nama dokumen + versi aktif, (b) blok perintah `keytool`, `opmnctl`, `srvrmgr`, atau SQL referensi tetap **verbatim** tanpa mengubah flag, (c) nol kebocoran `-storepass`/password/IP nyata, dan (d) patuh penuh batas **advisory** Zero Direct DB (`ADR-002`).
5. **Output Terstruktur ke User:** Sajikan ringkasan analisa, sumber SOP aktif, blok perintah referensi (jika ada), catatan tegas bahwa seluruh perintah/query bersifat **advisory** untuk eksekusi manual Engineer, serta pertanyaan konfirmasi pada tahap `CONFIRM` sebelum `VERDICT`.
