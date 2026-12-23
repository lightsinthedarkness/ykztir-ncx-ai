# KB-OPS-04: Error `SBL-BPR-00162` & `SBL-SCR-00140` Populate OLI Attribute (`PropertySet.GetChild` Child Tidak Lengkap)

**Doc ID:** `kb-ops-04-sbl-bpr-00162-sbl-scr-00140-oli-attribute-child` | **Segmen:** `EBIS` | **Sistem:** `NCX / Siebel 16 / EAI` | **Mode:** `Advisory-Only (ADR-002)`

## Gejala

- Tahap `Orchestrate Product` pada order NCX gagal saat menjalankan Business Service `PTI3 Attribute Line Items BS`.
- Pesan kesalahan menyatakan `PropertySet.GetChild()` gagal karena indeks child yang diminta melebihi jumlah child yang tersedia (misalnya indeks `2` tidak valid saat property set hanya memiliki `1` child).

## Kode Error

- `SBL-BPR-00162`: `Error invoking service 'PTI3 Attribute Line Items BS', method 'SetOLIAttributeDetails' at step 'Populate OLI Attribute'.`
- `SBL-SCR-00140`: `Unhandled Exception: Call to PropertySet.GetChild() failed. The specified index ... is invalid. The property set has ... children.`
- `SBL-EXL-00143` (dapat muncul bersamaan pada stack error orchestrate product).

## Penyebab

1. Struktur **child Line Item** pada Order Line Item (OLI) tidak lengkap dibandingkan struktur hierarki produk yang diharapkan oleh script `SetOLIAttributeDetails`.
2. Salah satu sub-produk atau child attribute hilang saat pembuatan revisi order atau saat sinkronisasi payload dari sistem upstream.
3. Script `PTI3 Attribute Line Items BS` mengakses child property set pada indeks tetap yang ternyata tidak terbentuk pada order bermasalah.

## Langkah Verifikasi & Penanganan

1. Buka Order terkait di layar Sales Order NCX dan periksa seluruh hierarki **parent dan child Line Item** pada produk yang gagal di-orchestrate.
2. Bandingkan kelengkapan child Line Item pada order bermasalah dengan template/struktur produk standar atau revisi order sebelumnya yang masih lengkap.
3. Identifikasi apakah ada child item wajib yang hilang, terhapus, atau belum ter-generate atribut OLI-nya.
4. Lengkapi child Line Item yang kurang melalui mekanisme revisi/perbaikan order di aplikasi NCX atau minta upstream mengirim ulang struktur produk lengkap sesuai katalog.
5. Setelah seluruh child Line Item lengkap, lakukan validasi dan jalankan ulang proses submit/orchestrate melalui alur resmi aplikasi.

## Eskalasi

- Apabila seluruh child Line Item terlihat lengkap di layar NCX namun `SBL-SCR-00140` tetap muncul saat `Populate OLI Attribute`, eskalasikan ke tim L3 NCX (Siebel eScript / Workflow) untuk pemeriksaan payload internal `PTI3 Attribute Line Items BS`.
- Catat jumlah order terdampak (tunggal atau massal) agar tim L3 dapat menentukan apakah diperlukan perbaikan konfigurasi produk atau patch workflow.
