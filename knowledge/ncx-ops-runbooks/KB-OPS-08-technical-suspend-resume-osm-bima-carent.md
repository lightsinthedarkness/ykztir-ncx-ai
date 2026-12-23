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

1. Pastikan task `Technical Suspend` di `OSM`, `BIMA`, dan `EAI` sudah `Complete` penuh tanpa task suspend menggantung.
2. Cek status `Technical Resume` di **`Carent`** (`TO_SUBMIT`) serta antrean job **`EAI`** secara manual (pastikan tidak ada job aktif berjalan).
3. Koordinasikan dengan tim EAI untuk melakukan **resubmit network**, lalu lakukan submit ulang `Technical Resume` setelah job resubmit selesai.
4. Periksa kembali apakah task `Technical Resume` sudah masuk ke `OSM` dan `BIMA` serta status `Carent` sudah maju.
5. Jika status `Carent` tetap `TO_SUBMIT` dan belum masuk `OSM`/`BIMA`, lakukan eskalasi ke EAI/NOSSF untuk **RTU (hit ulang `Technical Resume`)**.

## Eskalasi

- Lampirkan status pada `NCX`, `EAI`, `Carent`, dan `OSM`/`BIMA` serta referensi tiket NOSSF/HD NCX teranonimisasi.
- Panduan bersifat advisory-only (`ADR-002`); resubmit network dan RTU dilakukan manual oleh operator EAI/NCX melalui antarmuka resmi.
