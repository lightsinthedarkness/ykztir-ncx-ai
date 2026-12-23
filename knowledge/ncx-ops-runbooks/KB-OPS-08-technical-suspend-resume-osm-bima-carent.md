# KB-OPS-08: `Technical Suspend` Complete, `Technical Resume` Belum Masuk `OSM` / `BIMA` (Status `TO_SUBMIT` di `Carent`)

**Doc ID:** `kb-ops-08-technical-suspend-resume-osm-bima-carent` | **Segmen:** `EBIS` | **Sistem:** `NCX / EAI / OSM / BIMA / Carent / NOSSF` | **Mode:** `Advisory-Only (ADR-002)`

## Gejala

- Task **`Technical Suspend`** sebelumnya sudah masuk ke `OSM` / `BIMA` dan berstatus `Complete`.
- Ketika dilakukan **`Technical Resume`** (Technical Resumption / buka isolir), order tidak masuk ke `OSM` dan `BIMA` sehingga status di NCX tetap tertahan di `Technical In Progress` atau `Suspend In Progress`.
- Di sisi monitoring **`Carent`**, status order masih tertahan di **`TO_SUBMIT`**, meskipun job EAI sudah selesai berjalan.

## Kode Error

- Tidak selalu disertai kode `SBL-`/`ORA-`; gejala berupa status `Technical In Progress` di NCX, tidak ada task masuk di `OSM`/`BIMA`, dan status `TO_SUBMIT` di `Carent`.

## Penyebab

1. Sesi/state network pada integrasi EAI ↔ OSS (`OSM`/`BIMA`) belum tersinkronisasi pasca `Technical Suspend`, sehingga pengiriman perintah `Technical Resume` tertolak atau tertahan di antrean.
2. Job pengiriman ulang EAI selesai tanpa memajukan status di `Carent` (`TO_SUBMIT`), sehingga diperlukan **resubmit network** atau **RTU (Return To User / hit ulang)** untuk memicu ulang alur `Technical Resume`.

## Langkah Verifikasi & Penanganan

1. Verifikasi status task `Technical Suspend` pada `OSM`, `BIMA`, dan `EAI` sudah benar-benar `Complete` dan tidak ada task suspend terbuka yang menggantung.
2. Periksa status order `Technical Resume` pada **`Carent`** dan antrean job **`EAI`** secara manual (pastikan tidak ada job aktif yang masih berjalan pada order yang sama).
3. Koordinasikan dengan tim EAI untuk menjalankan **resubmit network** terlebih dahulu, lalu coba submit ulang perintah `Technical Resume` setelah job resubmit selesai.
4. Periksa kembali status di **`Carent`** serta apakah task `Technical Resume` sudah masuk ke `OSM` dan `BIMA`.
5. Jika setelah job selesai status di `Carent` masih tertahan di `TO_SUBMIT` dan belum maju ke `OSM`/`BIMA`, lakukan eskalasi ke EAI/NOSSF untuk pengecekan apakah diperlukan **RTU (hit ulang Technical Resume)** oleh pemohon/sistem upstream.

## Eskalasi

- Sertakan status pada empat sistem (`NCX`, `EAI`, `Carent`, serta `OSM`/`BIMA`) dan referensi tiket internal (NOSSF / HD NCX tanpa data pribadi pelanggan) saat melakukan koordinasi lintas tim.
- Seluruh proses resubmit network maupun RTU dijalankan secara manual oleh operator EAI/NCX melalui antarmuka resmi; AI hanya memberikan panduan verifikasi.
