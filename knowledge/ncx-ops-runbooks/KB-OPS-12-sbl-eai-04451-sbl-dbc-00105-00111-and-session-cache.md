# KB-OPS-12: Error `SBL-EAI-04451` / `SBL-EAI-04376` (`SBL-DBC-00105`/`00111`/`00104`, `SBL-CFG-00162`), `ERR_INVALID_ORDER` & Cache Sesi

**Doc ID:** `kb-ops-12-sbl-eai-04451-sbl-dbc-00105-00111-and-session-cache` | **Segmen:** `GENERAL` | **Sistem:** `NCX / EAI / Siebel 16 / BIMA` | **Mode:** `Advisory-Only (ADR-002)`

## Gejala

- Integrasi EAI Siebel Adapter gagal memproses operasi baca/tulis/hapus pada Business Component (`MACD Quote Item`, `SWIOrderItem`, atau `XA`) dengan error `SBL-EAI-04451` atau `SBL-EAI-04376`.
- Pada pengiriman ke OSS/BIMA muncul error EAI `ERR_INVALID_ORDER : Order Line ServiceAddress/LineOne attribute is Mandatory` sehingga order belum masuk BIMA.
- Pengguna melaporkan tampilan data/menu NCX masih menampilkan kondisi lama atau stuck pada sesi sebelumnya.

## Kode Error

- `SBL-EAI-04451` / `SBL-EAI-04376` bersama:
  - `SBL-DBC-00105` / `SBL-DBC-00111` / `SBL-DBC-00104` (error operasi atau pengambilan record database pada Business Component)
  - `SBL-CFG-00162`: `None is not a valid value for Value.` (pada Integration Component `XA`)
  - `SBL-DAT-00236`: `An error has occurred while deleting the record.`
- `ERR_INVALID_ORDER`: `Order Line ServiceAddress/LineOne attribute is Mandatory`

## Penyebab

1. **`SBL-EAI-04451` / `SBL-EAI-04376` + `SBL-CFG-00162`:** Payload integrasi mengirim string literal `"None"` untuk atribut `Value` pada Integration Component `XA`, yang tidak valid terhadap domain nilai atribut.
2. **`SBL-EAI-04451` / `SBL-EAI-04376` + `SBL-DBC-00105`/`00111`/`00104`:** Operasi Business Component melalui EAI Siebel Adapter gagal akibat record sedang terkunci/berubah bersamaan, gangguan sementara koneksi komponen, atau konfigurasi integrasi tidak sesuai.
3. **`ERR_INVALID_ORDER (ServiceAddress/LineOne Mandatory)`:** Alamat layanan (`ServiceAddress` / `LineOne` pada Service Account / Order Line) kosong atau belum terisi saat submit ke OSS/BIMA.
4. **Sesi Browser Lama:** Cache browser pengguna masih menyimpan sesi lama sehingga tampilan/aksi UI tidak mencerminkan state terbaru.

## Langkah Verifikasi & Penanganan

1. **Untuk `SBL-CFG-00162` (`None is not a valid value for Value`):**
   - Periksa payload `XA` dari sistem pengirim dan pastikan tidak ada nilai `"None"` yang dikirim sebagai string literal; ganti dengan nilai domain valid atau kosongkan sesuai spesifikasi atribut.
2. **Untuk `SBL-DBC-00105` / `SBL-DBC-00111` / `SBL-DBC-00104` / `SBL-DAT-00236` pada EAI:**
   - Periksa apakah terjadi percobaan paralel pada record yang sama, lalu coba ulang transaksi satu kali setelah memastikan tidak ada lock aktif.
   - Jika error berulang pada banyak transaksi, kumpulkan stempel waktu dan nama Business Component (`MACD Quote Item` / `SWIOrderItem`) untuk pengecekan log `EAISiebAdpt` oleh tim L2/L3.
3. **Untuk `ERR_INVALID_ORDER : ServiceAddress/LineOne attribute is Mandatory`:**
   - Periksa kelengkapan alamat `ServiceAddress/LineOne` pada Service Account & Order Line; bila order sudah gagal submit ke BIMA dengan payload tidak lengkap, lakukan prosedur **pembatalan dan pembuatan ulang** order dengan alamat layanan yang lengkap.
4. **Untuk Gejala Sesi Lama / UI Tidak Berubah:**
   - Minta pengguna melakukan **clear cache browser** lalu masuk ulang ke aplikasi agar tidak tertahan pada session lama, kemudian minta tangkapan layar konfirmasi bila sudah normal.

## Eskalasi

- Eskalasikan error berulang `SBL-DBC-00105`/`00111`/`00104` ke tim L2/L3 NCX & EAI (beserta jam kejadian dan nama Business Component teranonimisasi) untuk pemeriksaan kesehatan komponen server secara manual oleh administrator berwenang.
- Panduan ini bersifat advisory-only (`ADR-002`) untuk tindak lanjut manual melalui antarmuka resmi.
