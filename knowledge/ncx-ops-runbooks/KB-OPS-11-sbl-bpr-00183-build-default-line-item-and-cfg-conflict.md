# KB-OPS-11: Error `SBL-BPR-00183` Sub-Process Line Item / Resume & `SBL-CFG-00164` Conflict Request (`Verify` / `Undo`)

**Doc ID:** `kb-ops-11-sbl-bpr-00183-build-default-line-item-and-cfg-conflict` | **Segmen:** `EBIS` | **Sistem:** `NCX / Siebel 16 / SCONE` | **Mode:** `Advisory-Only (ADR-002)`

## Gejala

- Proses `Verify` Quote, pembuatan Line Item default, atau `Resume Order` (`RO`) gagal dengan wrapper error sub-process `SBL-BPR-00183`.
- Varian sub-process yang sering ditemukan:
  - `Error running sub-process 'PTI1 Build Default Line Item Attribute' at step 'Build Line Item'.(SBL-BPR-00183)`
  - `Error running sub-process 'PTI SISOMResumeWebService-Order' at step 'Resume'.(SBL-BPR-00183)`
- Saat `SetAttribute` / `Verify`, dapat pula muncul `SBL-CFG-00164`: `There is a conflict with your last request. Please click the Undo button to undo your last request.`

## Kode Error

- `SBL-BPR-00183`: `Error running sub-process '<SubProcess>' at step '<Step>'.`
- `SBL-CFG-00164`: `There is a conflict with your last request. Please click the Undo button to undo your last request. For a detailed explanation of this conflict, please click the Explanation button.`

## Penyebab

1. **Sub-process `PTI1 Build Default Line Item Attribute` (`SBL-BPR-00183`):** Terdapat kegagalan pada langkah turunan (`SyncInstance`, `RemoveFailedRequests`, atau `SIS OM PMT Service.Synchronize`) akibat atribut wajib produk belum terisi atau struktur Asset/Quote tidak konsisten.
2. **Konflik Konfigurator (`SBL-CFG-00164`):** Terdapat **Quote atau transaksi lain yang sedang berjalan/aktif (concurrent)** pada Asset/layanan yang sama, atau perubahan atribut terakhir bertentangan dengan aturan constraint/compatibility produk di konfigurator Siebel.
3. **Sub-process `PTI SISOMResumeWebService-Order` (`SBL-BPR-00183`):** Status Asset/Order sebelum proses `RO` (Resume Order) belum memenuhi prasyarat sub-process `SIS OM Suspend / Resume Asset Sub-Process`.

## Langkah Verifikasi & Penanganan

1. Baca pesan error berantai di belakang `SBL-BPR-00183` (sering diikuti `SBL-BPR-00162`, `SBL-ISS-00120`, atau `SBL-CFG-00164`) untuk mengidentifikasi langkah spesifik yang gagal.
2. **Untuk `SBL-CFG-00164` (Conflict with last request):**
   - Periksa secara manual apakah masih ada **Quote atau Order lain yang sedang `Open` / `In Progress`** pada Asset pelanggan yang sama.
   - Klik tombol **Undo** pada layar konfigurator Siebel untuk membatalkan request terakhir yang konflik, lalu klik **Explanation** untuk membaca aturan constraint yang terpicu.
   - Selesaikan atau batalkan Quote yang bertabrakan sebelum mengulang proses `Verify`.
3. **Untuk `PTI1 Build Default Line Item Attribute`:**
   - Periksa kelengkapan atribut default Line Item pada Quote dan pastikan tidak ada item gagal (`Failed Requests`) yang menggantung sebelum melakukan `Verify` ulang.
4. **Untuk `PTI SISOMResumeWebService-Order`:**
   - Verifikasi status Asset yang akan di-Resume sudah berstatus `Suspended` penuh dan tidak ada order suspend/modify lain yang masih berjalan.

## Eskalasi

- Jika tidak ada Quote/Order paralel yang aktif dan klik `Undo` tidak menyelesaikan `SBL-BPR-00183` / `SBL-CFG-00164`, eskalasikan ke tim L2/L3 NCX dengan melampirkan teks lengkap stack error sub-process serta penjelasan dari tombol `Explanation` (teranonimisasi).
- Penanganan bersifat advisory-only (`ADR-002`) dan selalu dilakukan manual melalui aplikasi NCX/SCONE oleh operator berwenang.
