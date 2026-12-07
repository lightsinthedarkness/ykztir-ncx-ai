---
segment: RETAIL
version: 2
updated_at: 2026-12-07
---

# Playbook Segmen RETAIL

## Alur Kognitif Wajib (5 Langkah)
1. **Paham Konteks:** Identifikasi segmen `RETAIL`, jenis transaksi (`Activation Order`, `Modify Order`, `SORO`, `Change Ownership`, `Change Number`, `Move`, `Service Request`, cek status paket, lampiran dokumen), nomor order sintetis MYIR/SC, serta lingkungan (`Production`/`UAT`/`SIT`).
2. **Analisa & Cek Slot:** Pisahkan kendala data order, antarmuka EAI, status provisioning, dan komponen Siebel Object Manager dari gejala/log yang ditempel pengguna sebelum menyusun analisa pada tahap `ANALYZE`.
3. **Baca SOP Aktif:** Rujuk hanya potongan SOP aktif `RETAIL` versi terbaru (`vN`) hasil retrieval Qdrant; tolak potongan versi lama/arsip. Jika prosedur belum tersedia, laporkan jujur sebagai `NO SOP MATCH` / SOP Gap.
4. **Berpikir & Review Mandiri:** Sebelum output, lakukan review internal: (a) semua langkah teknis memiliki sitasi dokumen + versi aktif, (b) perintah CLI/SQL referensi (jika ada) dipertahankan **verbatim**, (c) tidak ada kredensial/data pelanggan nyata yang diulang, dan (d) tidak pernah mengklaim menjalankan query Oracle 12c atau SSH Siebel produksi (murni **advisory** `ADR-002`).
5. **Output Terstruktur ke User:** Sajikan analisa ringkas, daftar langkah verifikasi beserta sitasi SOP aktif, peringatan **advisory** bahwa eksekusi dilakukan manual oleh Engineer, dan minta konfirmasi pengguna pada tahap `CONFIRM` sebelum masuk `VERDICT`.
