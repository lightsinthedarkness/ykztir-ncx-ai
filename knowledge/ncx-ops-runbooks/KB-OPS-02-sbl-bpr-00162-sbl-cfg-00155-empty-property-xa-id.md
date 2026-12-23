# KB-OPS-02: Error `SBL-BPR-00162` & `SBL-CFG-00155` Empty Property Name, Path, atau XA Id (`SetAttribute`)

**Doc ID:** `kb-ops-02-sbl-bpr-00162-sbl-cfg-00155-empty-property-xa-id` | **Segmen:** `EBIS` | **Sistem:** `NCX / Siebel 16 / SCONE` | **Mode:** `Advisory-Only (ADR-002)`

## Gejala

- Quote dari SCONE gagal saat proses `Verify` atau `SetAttribute` di Siebel NCX dengan pesan internal `Complex Object Instance Service Internal Error: GetProperty failed`.
- Varian pesan yang sering muncul di lapangan:
  - `Property Path cannot be empty..(SBL-CFG-00155)`
  - `Property XA Id cannot be empty..(SBL-CFG-00155)`
  - `Property Name cannot be empty..(SBL-CFG-00155)`

## Kode Error

- `SBL-BPR-00162`: `Error invoking service 'Remote Complex Object Instance Service', method 'SetAttribute' at step 'Set Attribute'.`
- `SBL-CFG-00155`: `Complex Object Instance Service Internal Error: GetProperty failed. Property Path / XA Id / Name cannot be empty.`

## Penyebab

1. **Kasus `Property Path cannot be empty` (MPLS VPN IP Node):** Field `action` pada produk `MPLS VPN IP Node` kosong (seharusnya bernilai `Add`), dan/atau atribut `Circuit Speed` tidak berada pada rentang validasi Bandwidth (`0,032` sampai `10000`).
2. **Kasus `Property XA Id cannot be empty`:** Terdapat atribut XA pada payload yang bernilai `null` atau menggunakan nama atribut lama yang tidak cocok dengan katalog Siebel (contoh: payload masih mengirim `Lokasi Neucentrix` padahal nama atribut katalog yang benar adalah `Neucentrix Location`).
3. **Kasus `Property Name cannot be empty`:** Produk atau komponen yang di-`Delete` / di-`Verify` sudah nonaktif atau tidak lagi dijual pada katalog SCONE (misalnya penghapusan produk lama saat migrasi) atau terdapat ketidaksesuaian mapping payload SCONE.

## Langkah Verifikasi & Penanganan

1. Identifikasi sub-varian pesan `SBL-CFG-00155` (`Path`, `XA Id`, atau `Name`) dari log `Verify` Quote secara manual.
2. **Untuk `Property Path cannot be empty`:**
   - Periksa produk `MPLS VPN IP Node` pada payload SCONE: pastikan field `action` dilengkapi dengan nilai `'Add'`.
   - Periksa atribut `Circuit Speed` dan pastikan nilainya berada dalam rentang validasi minimal `0,032` hingga maksimal `10000` (misalnya `0,032` untuk batas minimum).
3. **Untuk `Property XA Id cannot be empty`:**
   - Telusuri daftar atribut `XA` di payload untuk menemukan `xaId` yang bernilai `null` atau kosong.
   - Cocokkan nama atribut payload dengan definisi katalog aktif di Siebel (ubah label lama seperti `Lokasi Neucentrix` menjadi `Neucentrix Location`).
4. **Untuk `Property Name cannot be empty`:**
   - Verifikasi apakah produk yang dihapus/dimodifikasi masih didukung pada mapping SCONE terbaru.
   - Jika kebutuhan bisnis mendesak dan perbaikan mapping SCONE masih menunggu jadwal rilis, koordinasikan pembuatan transaksi langsung melalui UI NCX sesuai prosedur operasi.
5. Ulangi proses `Verify` Quote setelah payload dan atribut dilengkapi.

## Eskalasi

- Eskalasikan ke tim SCONE untuk perbaikan payload (`action`, `Circuit Speed`, atau mapping nama atribut XA) apabila error berasal dari integrasi upstream.
- Untuk produk legacy yang sudah tidak tersedia di katalog SCONE, eskalasikan ke tim L2/L3 NCX & Product Catalog untuk panduan workaround manual tanpa akses langsung ke database.
