# KB-OPS-07: Line Item `FBC` & Masuk `TIBS`, Header Order NCX Masih `In Progress`

**Doc ID:** `kb-ops-07-fbc-tibs-eai-ncx-header-in-progress` | **Segmen:** `EBIS` | **Sistem:** `NCX / EAI / TIBS` | **Mode:** `Advisory-Only (ADR-002)`

## Gejala

- Seluruh Line Item order di NCX sudah berstatus **`FBC`** (Fulfill Billing Complete) dan di EAI proses billing sudah berstatus `Complete`.
- Namun status **Header Order di NCX masih tertahan di `In Progress`** (tidak otomatis berpindah ke `Complete`).
- Pada beberapa kasus sebaliknya, status terlihat sudah maju padahal data tagihan belum benar-benar masuk ke sistem billing **TIBS**.

## Kode Error

- Tidak selalu memunculkan kode `SBL-`/`ORA-`; gejala berupa mismatch status: `Line Item = FBC`, `EAI = Complete`, `Header NCX = In Progress`.

## Penyebab

1. Callback status `Complete` dari EAI ke header order NCX gagal terkirim, timeout, atau terlewat saat trafik tinggi.
2. Kemungkinan data billing belum benar-benar terbentuk di **TIBS** meskipun status di EAI terlihat selesai, sehingga perlu verifikasi TIBS lebih dulu sebelum mengubah status header NCX.
3. Pada kasus `ADD OTC`, jika order lupa di-resubmit dari NCX, produk OTC tidak terbawa ke EAI dan TIBS.

## Langkah Verifikasi & Penanganan

1. **Verifikasi TIBS terlebih dahulu (Wajib):** Cek secara manual pada sistem billing **TIBS** apakah order dan seluruh line item benar-benar sudah masuk dan sukses ter-billing di TIBS. Jangan langsung memajukan status header NCX sebelum TIBS terkonfirmasi aman.
2. **Retrigger / Update dari EAI:** Setelah TIBS terkonfirmasi sudah masuk, lakukan penarikan daftar order terdampak lalu jalankan kirim ulang / **update status `Complete` dari EAI** ke NCX (baik satuan maupun massal sesuai kebijakan tim EAI).
3. **Verifikasi Header NCX:** Cek kembali layar Sales Order NCX apakah status Header Order sudah berubah dari `In Progress` menjadi `Complete`.
4. **Fallback Manual di NCX:** Apabila setelah update/retrigger dari EAI status Header NCX tetap tidak berubah (padahal TIBS sudah terkonfirmasi masuk dan seluruh line item `FBC`), lakukan pembaruan status melalui prosedur fallback manual di aplikasi NCX sesuai otoritas operasional.
5. **Catatan Kasus `ADD OTC`:** Bila terdapat penambahan produk OTC pada order, pastikan order selalu di-**resubmit** agar terbawa ke EAI dan TIBS, atau arahkan permintaan melalui prosedur **NDE** formal.

## Eskalasi

- Jika hasil pengecekan menunjukkan data belum masuk ke TIBS, eskalasikan terlebih dahulu ke tim TIBS & EAI sebelum tindakan lanjutan di NCX.
- Semua verifikasi dan fallback dilakukan melalui aplikasi resmi TIBS, EAI, dan NCX oleh operator berwenang (tanpa eksekusi SQL langsung oleh AI).
