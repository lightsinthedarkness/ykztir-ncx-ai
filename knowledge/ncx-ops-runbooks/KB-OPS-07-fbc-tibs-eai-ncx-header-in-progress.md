# KB-OPS-07: Line Item `FBC` & Masuk `TIBS`, Header `In Progress` (`EAI` Sync)

**Doc ID:** `kb-ops-07-fbc-tibs-eai-ncx-header-in-progress` | **Segmen:** `EBIS` | **Sistem:** `EAI / TIBS / Billing` | **Mode:** `Advisory-Only (ADR-002)`

## Gejala

- Seluruh Line Item sudah berstatus **`FBC`** (Fulfill Billing Complete) dan proses billing di EAI berstatus `Complete`.
- Header transaksi masih tertahan `In Progress` (belum berpindah ke `Complete`), atau pada kasus lain data tagihan belum tercatat di **TIBS**.

## Kode Error

- Mismatch integrasi billing tanpa kode `SBL-`/`ORA-`: `Line Item = FBC`, `EAI = Complete`, `Header = In Progress`.

## Penyebab

1. Callback `Complete` dari EAI ke header transaksi gagal terkirim atau timeout saat trafik tinggi.
2. Data tagihan belum benar-benar terbentuk di **TIBS** meski tampak selesai di EAI, sehingga wajib verifikasi TIBS lebih dulu.
3. Pada penambahan produk `ADD OTC`, lupa resubmit menyebabkan item OTC tidak terbawa ke EAI dan TIBS.

## Langkah Verifikasi & Penanganan

1. **Verifikasi TIBS (Wajib):** Cek manual di **TIBS** bahwa seluruh item `FBC` benar-benar sudah ter-billing sebelum penyesuaian header.
2. **Retrigger EAI:** Setelah TIBS terkonfirmasi aman, tarik daftar terdampak dan lakukan kirim ulang **sinkronisasi `Complete` dari EAI** (satuan atau massal).
3. **Verifikasi Header:** Pastikan header sudah berpindah dari `In Progress` ke `Complete`.
4. **Fallback Manual:** Bila setelah retrigger EAI header tetap `In Progress` padahal TIBS sudah aman dan semua item `FBC`, lakukan penyesuaian manual sesuai otoritas aplikasi.
5. **Catatan `ADD OTC`:** Selalu lakukan resubmit setelah penambahan item OTC agar masuk EAI dan TIBS, atau gunakan jalur **NDE** formal.

## Eskalasi

- Jika data belum masuk **TIBS**, eskalasikan ke tim TIBS & EAI terlebih dahulu (advisory-only, `ADR-002`).
