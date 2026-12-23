# KB-OPS-05: Error `SBL-EXL-00151` `Get BASO` Gagal (`Service Status is Suspend In Progress`)

**Doc ID:** `kb-ops-05-sbl-exl-00151-get-baso-suspend-in-progress` | **Segmen:** `EBIS` | **Sistem:** `NCX / EAI / BASO` | **Mode:** `Advisory-Only (ADR-002)`

## Gejala

- Order yang sudah berada pada tahap `Get BASO` tidak dapat diselesaikan (`Done` / complete BASO).
- Muncul pesan error `Service Status is Suspend In Progress(SBL-EXL-00151)` saat operator memproses `Get BASO`.
- Pada pengecekan integrasi EAI, layanan sebenarnya sudah melalui proses buka isolir / `Resume` dan berstatus `Completed`, tetapi status layanan di NCX masih tertahan di `Suspend In Progress`.

## Kode Error

- `SBL-EXL-00151`: `Service Status is Suspend In Progress(SBL-EXL-00151)`

## Penyebab

1. Terjadi desinkronisasi status layanan antara EAI dan NCX: order buka isolir (`Resume` / Technical Resume) sudah berstatus `Completed` di EAI, namun pembaruan callback status ke Asset/Service NCX belum diterima atau tertahan.
2. Aturan validasi `Get BASO` di NCX menolak penyelesaian BASO selama status layanan (`Service Status`) masih `Suspend In Progress` untuk mencegah penagihan pada layanan yang dianggap masih terisolir.

## Langkah Verifikasi & Penanganan

1. Periksa status order isolir (`Suspend`) dan buka isolir (`Resume`) terkait Asset/layanan tersebut pada layar monitoring **EAI** secara manual.
2. Pastikan proses buka isolir (`Resume`) di EAI benar-benar sudah berstatus **`Completed`** dan tidak ada order suspend lain yang masih aktif (`Open` / `In Progress`).
3. Jika EAI sudah `Completed` tetapi status layanan di NCX masih `Suspend In Progress`, koordinasikan pengiriman ulang / sinkronisasi callback status `Resume Completed` dari EAI ke NCX.
4. Verifikasi kembali status layanan di NCX sudah berubah dari `Suspend In Progress` menjadi status aktif (`Active` / siap BASO).
5. Setelah status layanan di NCX sinkron, ulangi aksi **`Get BASO`** hingga berhasil diselesaikan.

## Eskalasi

- Jika callback `Resume` dari EAI sudah dikirim ulang tetapi status layanan di NCX tidak berubah, eskalasikan ke tim L2/L3 NCX & EAI dengan menyertakan bukti status `Completed` pada EAI dan pesan `SBL-EXL-00151` (teranonimisasi).
- Jangan melakukan pembaruan status langsung ke tabel database Oracle; gunakan mekanisme sinkronisasi EAI atau prosedur eskalasi resmi.
