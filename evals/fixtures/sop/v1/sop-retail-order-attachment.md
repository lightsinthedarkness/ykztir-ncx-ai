# SOP RETAIL — Lampiran Pesanan

Berlaku untuk segmen RETAIL. Dokumen ini adalah **versi 1** dan menyimpan lampiran pesanan
pada share folder berkas jaringan.

## 1. Prasyarat

- Peran RETAIL dengan hak tulis ke share folder lampiran.
- Ukuran berkas maksimum 5 MB per lampiran.
- Nama berkas wajib unik di dalam share folder.

## 2. Prosedur

1. Simpan lampiran ke share folder `\\fs01\retail\attach`.
2. Catat nama berkas pada kolom keterangan pesanan.
3. Bila unggahan gagal, ulangi unggah manual ke share folder yang sama.
4. Bila muncul `SBL-DAT-00467`, periksa izin tulis pada share folder.

## 3. Verifikasi

- Buka share folder dan pastikan lampiran terlihat.
- Pastikan tidak ada berkas ganda dengan nama sama.

## 4. Rollback

- Hapus lampiran dari share folder lalu unggah ulang berkas versi sebelumnya.
