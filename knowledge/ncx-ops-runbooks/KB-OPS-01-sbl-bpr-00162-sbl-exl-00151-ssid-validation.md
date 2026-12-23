# KB-OPS-01: Error `SBL-BPR-00162` & `SBL-EXL-00151` Validasi Karakter SSID (`SetAttribute` / `Create SSID`)

**Doc ID:** `kb-ops-01-sbl-bpr-00162-sbl-exl-00151-ssid-validation` | **Segmen:** `EBIS` | **Sistem:** `NCX / Siebel 16 / WMS / SCONE` | **Mode:** `Advisory-Only (ADR-002)`

## Gejala

- Proses `Verify` atau penyimpanan atribut layanan WiFi / WMS pada Quote Modify Order (MO) gagal di Siebel NCX.
- Muncul pesan error validasi karakter saat menjalankan `SetAttribute` untuk parameter `Create SSID` atau `SSID Venue`.
- Pengiriman payload dari SCONE atau input manual tertahan karena nilai SSID mengandung spasi atau karakter di luar aturan validasi.

## Kode Error

- `SBL-BPR-00162`: `Error invoking service 'Remote Complex Object Instance Service', method 'SetAttribute' at step 'Set Attribute'.`
- `SBL-EXL-00151`: `Silahkan Klik UNDO. Create SSID hanya boleh menggunakan huruf, angka dan tanda @ . ,`

## Penyebab

1. Nilai atribut `SSID Venue` atau `Create SSID` pada payload Quote / Line Item mengandung spasi (` `) atau simbol di luar karakter yang diizinkan (hanya huruf, angka, `@`, `.`, dan `,`).
2. Parameter turunan lain pada atribut WiFi (misalnya atribut SLG) kosong atau belum terisi sesuai skema produk WMS.
3. Sesi konfigurator Siebel masih menyimpan perubahan atribut sebelumnya yang gagal tervalidasi sehingga memerlukan aksi `UNDO` terlebih dahulu.

## Langkah Verifikasi & Penanganan

1. Minta operator atau user melakukan klik **UNDO** pada layar konfigurator Quote di Siebel NCX agar state atribut yang gagal ter-rollback bersih.
2. Periksa payload atau nilai atribut `Create SSID` / `SSID Venue` pada Quote Line Item secara manual: pastikan **tidak ada spasi** dan hanya memakai huruf, angka, serta tanda baca yang diizinkan (`@`, `.`, `,`).
3. Jika nama lokasi atau venue terdiri dari lebih dari satu kata, ganti pemisah spasi menggunakan tanda baca yang diizinkan (misalnya `.` atau `,`) sesuai kebijakan penamaan layanan.
4. Periksa kelengkapan atribut pendamping pada produk WMS (termasuk field SLG) agar tidak kosong sebelum validasi ulang.
5. Lakukan `Verify` / `Validate` ulang pada Quote melalui antarmuka SCONE atau NCX setelah atribut diperbaiki.

## Eskalasi

- Jika validasi `SBL-EXL-00151` tetap muncul padahal seluruh nilai SSID sudah bersih dari spasi dan karakter terlarang, eskalasikan ke tim L2/L3 NCX & SCONE dengan melampirkan tangkapan layar atribut Quote serta potongan payload teranonimisasi (tanpa kredensial).
- AI tidak melakukan perubahan data langsung ke database Oracle maupun eksekusi perintah pada server Siebel; seluruh perbaikan dilakukan secara manual melalui aplikasi oleh operator berwenang.
