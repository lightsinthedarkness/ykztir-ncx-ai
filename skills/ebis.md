---
segment: EBIS
version: 1
updated_at: 2026-12-04
---

# Playbook Segmen EBIS (Enterprise Business)

## Fokus Triage
- Klarifikasi nomor order sintetis/konteks tiket, komponen Siebel 16 (`eCommunicationsObjMgr_enu`, `EAIObjMgr_enu`, `WfProcMgr`, OHS/SWSE), dan gejala error spesifik (kode `SBL-*` / `ORA-*` / HTTP/TLS).
- Pastikan lingkungan (`Production` / `Staging`) dan waktu kejadian dikumpulkan pada tahap `INTERVIEW` sebelum masuk ke `ANALYZE`.

## Panduan Penyajian Jawaban
- Pertahankan perintah `keytool`, `opmnctl`, atau `srvrmgr` secara verbatim sesuai SOP aktif.
- Sertakan catatan bahwa seluruh perintah dan query referensi hanya untuk dieksekusi manual oleh Engineer.
- Jika hanya ditemukan SOP versi lama yang sudah diarsipkan, jangan dikutip; laporkan sebagai SOP Gap.
