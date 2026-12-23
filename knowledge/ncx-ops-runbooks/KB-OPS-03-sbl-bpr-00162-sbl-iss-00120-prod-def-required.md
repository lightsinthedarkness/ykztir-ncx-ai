# KB-OPS-03: Error `SBL-BPR-00162` & `SBL-ISS-00120` `ISS_PROD_DEF` Value Required (`SyncInstance` / `SetAttribute`)

**Doc ID:** `kb-ops-03-sbl-bpr-00162-sbl-iss-00120-prod-def-required` | **Segmen:** `EBIS` | **Sistem:** `NCX / Siebel 16 / SCONE` | **Mode:** `Advisory-Only (ADR-002)`

## Gejala

- Proses `SyncInstance` atau `SetAttribute` pada Quote layanan (misalnya perubahan paket WiFi / PDA atau transaksi B2B dari SCONE) gagal di Siebel NCX.
- Layar atau respons integrasi menampilkan error bahwa definisi produk (`ISS_PROD_DEF`) wajib terisi namun identifier kosong.

## Kode Error

- `SBL-BPR-00162`: `Error invoking service 'Remote Complex Object Instance Service', method 'SyncInstance' at step 'Sync Instance'` atau `method 'SetAttribute' at step 'Set Attribute'.`
- `SBL-ISS-00120`: `Type - ISS_PROD_DEF; The value is required.; Identifier - (SBL-ISS-00120)`

## Penyebab

1. Struktur aksi `Add` / `Delete` pada komponen produk Quote tidak konsisten dengan definisi produk (`ISS_PROD_DEF`) yang sedang aktif pada Asset.
2. Pada kasus perubahan paket layanan (contoh: paket standar/silver), produk lama seharusnya berstatus aksi `Delete` ketika tidak ada produk pengganti yang di-`Add`, atau sebaliknya produk baru yang di-`Add` belum membawa referensi definisi produk yang lengkap.
3. Payload dari SCONE mengirim perubahan atribut pada item produk yang belum memiliki referensi `ISS_PROD_DEF` valid di katalog Siebel.

## Langkah Verifikasi & Penanganan

1. Periksa daftar Line Item pada Quote dan bandingkan dengan struktur Asset aktif pelanggan secara manual melalui layar NCX.
2. Pastikan setiap komponen lama yang diganti atau dilepas memiliki aksi **`Delete`** yang eksplisit (bukan dibiarkan tanpa aksi atau menggantung tanpa item `Add` yang valid).
3. Verifikasi bahwa produk target yang dipilih pada SCONE/NCX memiliki definisi produk (`ISS_PROD_DEF`) aktif dan tidak bertabrakan dengan cardinality aturan produk (minimal/maksimal item).
4. Jika transaksi berasal dari SCONE, minta operator memperbaiki susunan item `Add`/`Delete` pada Quote SCONE lalu kirim ulang proses `Verify` / `Sync`.
5. Setelah struktur komponen sesuai dengan aturan produk, lakukan validasi ulang di NCX sampai `SyncInstance` dan `SetAttribute` berhasil.

## Eskalasi

- Jika aksi `Add`/`Delete` sudah benar namun `SBL-ISS-00120` tetap terjadi, eskalasikan ke tim L2/L3 NCX & SCONE Ops dengan menyertakan nomor tiket internal, segmen transaksi, nama produk katalog, serta pesan error lengkap yang sudah disanitasi.
- Seluruh pengecekan dilakukan melalui UI/layanan resmi NCX dan SCONE tanpa akses langsung ke database Oracle.
