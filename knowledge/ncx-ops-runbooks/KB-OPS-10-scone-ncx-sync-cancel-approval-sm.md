# KB-OPS-10: Sinkronisasi `SCONE` ↔ `NCX`, Mismatch Header/Line Item, `Waiting Approval SM`, Cancel & Line Item Hilang

**Doc ID:** `kb-ops-10-scone-ncx-sync-cancel-approval-sm` | **Segmen:** `EBIS` | **Sistem:** `SCONE / NCX / EAI / Carent` | **Mode:** `Advisory-Only (ADR-002)`

## Gejala

- Data antara **SCONE** dan **NCX** tidak sinkron, dengan beberapa pola yang sering terjadi di lapangan:
  1. Proses cancel order gagal atau tidak muncul tombol cancel di SCONE padahal di NCX status sudah `Waiting Approval SM`.
  2. Header dan Line Item di SCONE menampilkan akun (`ACCNAS`) berbeda padahal di `Carent` dan `NCX` sudah benar.
  3. Order hasil revisi (misalnya Revisi 2/3/4) ingin dibatalkan/submit tetapi **Line Item kosong atau tidak muncul** meski sudah dilakukan sync.
  4. Setelah `Change Data` ulang dan generate approval ulang, NIK/penerima approval SM masih tertahan pada SM lama.

## Kode Error

- Umumnya berupa mismatch status/data UI (`Waiting Approval SM`, `Line Item kosong`, `INVALID ORDER` di EAI saat line item `null`).

## Penyebab

1. Status Agreement dan Order antara SCONE dan NCX belum tersinkronisasi sebelum aksi cancel dijalankan, sehingga alur generate approval cancel item berjalan di NCX tetapi tidak terpantul ke SCONE.
2. Pada order hasil revisi bertingkat, penyalinan Line Item ke revisi terbaru gagal (Line Item menjadi `null`), menyebabkan EAI mengembalikan `INVALID ORDER` jika revisi kosong tersebut didorong.
3. Hierarki parent AM → SM pada NCX atau cache data approval belum tersinkronisasi saat regenerate approval.

## Langkah Verifikasi & Penanganan

1. **Kasus Cancel Order & `Waiting Approval SM`:**
   - Lakukan **Sync Agreement dan Sync Order** terlebih dahulu antara SCONE dan NCX.
   - Verifikasi status approval di NCX (`Waiting Approval SM`) dan pastikan proses approval cancel selesai atau sesuai matriks cancel terbaru (termasuk kebutuhan `Cancel Line Detail` / `NDE` bila order sudah masuk tahap `Pending BASO` / `Renewal`).
   - Setelah sinkronisasi selesai, lakukan aksi cancel ulang sesuai prosedur.
2. **Kasus Mismatch `ACCNAS` Header vs Line Item di SCONE:**
   - Validasi data acuan pada `Carent` dan `NCX` terlebih dahulu.
   - Jika `Carent` dan `NCX` sudah sesuai tetapi Header SCONE belum berubah, lakukan sync ulang dari sisi SCONE atau eskalasikan ke tim SCONE Ops.
3. **Kasus Line Item Kosong Setelah Revisi Order:**
   - Periksa revisi sebelumnya (misalnya Revisi 1/2/3) di NCX apakah Line Item masih lengkap.
   - Jika revisi terbaru kehilangan Line Item (`null`), hindari mendorong revisi kosong ke EAI; koordinasikan pemrosesan melalui revisi terakhir yang Line Item-nya utuh atau mekanisme pembatalan & pembuatan ulang sesuai arahan L2/L3.
4. **Kasus Approval SM Masih Menunjuk SM Lama:**
   - Cek struktur parent relasi AM → SM pada data pengguna di NCX dan pastikan Quote serta Order sudah menunjuk SM baru sebelum regenerate approval.

## Eskalasi

- Untuk mismatch murni di sisi SCONE (akun tidak bisa sync atau header SCONE tidak ikut berubah meski NCX sudah benar), eskalasikan ke tim **SCONE Ops** dengan menyertakan status verifikasi NCX/Carent.
- Untuk permintaan perubahan formal di luar kemampuan `Change Data` user, arahkan menggunakan mekanisme **NDE** resmi tanpa modifikasi database langsung.
