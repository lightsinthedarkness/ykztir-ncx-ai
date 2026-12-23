# KB-OPS-09: Error `ORA-01422` `CHECKPRODUCTMOMULTIROOT` pada Kasus `FBF` (Koordinasi Pengecekan TIBS)

**Doc ID:** `kb-ops-09-ora-01422-checkproductmomultiroot-fbf` | **Segmen:** `GENERAL` | **Sistem:** `NCX / EAI / TIBS / Oracle 12c` | **Mode:** `Advisory-Only (ADR-002)`

## Gejala

- Order gagal maju pada tahap billing (**`FBF`** — Fulfill Billing Failed) meskipun operator sudah mencoba penyesuaian atribut layanan/nomor akses (seperti penggantian NDOS/telepon).
- Pesan kesalahan menampilkan kegagalan fungsi validasi produk multi-root `CHECKPRODUCTMOMULTIROOT` dengan kode Oracle `ORA-01422`.

## Kode Error

- `ORA-01422`: `CHECKPRODUCTMOMULTIROOT: -1422 - ORA-01422: exact fetch returns more than requested number of rows`

## Penyebab

1. Prosedur validasi `CHECKPRODUCTMOMULTIROOT` di sisi billing/TIBS melakukan query `SELECT ... INTO` yang mengharapkan tepat satu baris produk root, namun menemukan **lebih dari satu baris data (duplikat / multi-root)** untuk layanan atau akun terkait.
2. Inkonsistensi data produk aktif di **TIBS** (misalnya masih terdapat record produk lama/duplikat yang aktif bersamaan pada SID/ND terkait) sehingga retrigger ulang dari NCX saja tidak dapat menyelesaikan `FBF`.

## Langkah Verifikasi & Penanganan

1. Catat pesan galat lengkap `CHECKPRODUCTMOMULTIROOT: -1422 - ORA-01422` beserta tipe transaksi (MO / AO / perubahan produk) dan segmen layanan (tanpa membagikan data pribadi pelanggan).
2. Hentikan percobaan ganti parameter berulang di NCX apabila error `ORA-01422` tetap identik, karena akar masalah berada pada duplikasi baris data produk di sisi TIBS.
3. Lakukan koordinasi pengecekan data ke tim **TIBS** untuk memastikan apakah ada data produk root ganda atau record produk lama yang belum tertutup pada layanan tersebut.
4. Minta konfirmasi tertulis/info hasil pengecekan dari tim **TIBS** bahwa duplikasi produk root sudah dibersihkan melalui mekanisme resmi TIBS.
5. Setelah tim TIBS mengonfirmasi perbaikan data selesai, barulah lakukan retrigger ulang alur billing (`FBF` → `FBC`) melalui EAI/NCX.

## Eskalasi

- Eskalasikan tiket `FBF` dengan `ORA-01422` (`CHECKPRODUCTMOMULTIROOT`) langsung ke tim **TIBS** beserta hasil cek EAI/NCX yang sudah disanitasi.
- Sesuai kebijakan `ADR-002`, AI tidak melakukan koneksi langsung ke database Oracle maupun menjalankan query/DML; seluruh pemeriksaan data di TIBS dilakukan oleh tim DBA/TIBS berwenang.
