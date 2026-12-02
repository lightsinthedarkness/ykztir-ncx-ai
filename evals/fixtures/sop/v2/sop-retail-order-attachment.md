# SOP RETAIL — Lampiran Pesanan (Portal Attachments)

Berlaku untuk segmen RETAIL. Dokumen ini adalah **versi 2**: lampiran tidak lagi disimpan
pada share folder, melainkan melalui portal `RETAIL/attachments` dan direferensikan pada
`S_ORDER_ITEM.ATTACH_ID`.

## 1. Prasyarat

- Peran RETAIL dengan hak baca applet `ATTACHMENT`.
- Format berkas wajib sesuai MIME allowlist: `application/pdf`, `image/png`, `image/jpeg`.
- Ukuran maksimum 10 MB per berkas lampiran.

## 2. Prosedur

1. Buka pesanan pada applet `ATTACHMENT` lalu pilih unggah.
2. Pilih berkas dari portal `RETAIL/attachments`; jangan memakai share folder.
3. Pastikan nama berkas tidak memuat spasi ganda.
4. Simpan; sistem menulis `ATTACH_ID` pada baris `S_ORDER_ITEM`.
5. Bila muncul `SBL-DAT-00467`, periksa MIME allowlist.
6. Bila muncul `ORA-01438`, periksa panjang nama berkas.

## 3. Verifikasi

- Unduh ulang lampiran dari portal dan bandingkan ukuran berkas.
- Pastikan `ATTACH_ID` terisi pada baris pesanan.

## 4. Rollback

- Hapus lampiran yang gagal lalu unggah ulang melalui portal.
- Bila `ATTACH_ID` sudah terlanjur tertulis, kosongkan lalu simpan ulang.
