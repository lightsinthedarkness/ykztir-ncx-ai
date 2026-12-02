# SOP EBIS — Handover Sertifikat HTTPS

Berlaku untuk segmen EBIS pada Oracle 12c dan Siebel 16. Dokumen ini adalah **versi 1**
dan memakai satu keystore bersama untuk seluruh layanan EBIS.

## 1. Prasyarat

- Akses baca ke direktori konfigurasi OHS pada server yang dituju.
- Alias sertifikat: `<ALIAS_NAME>`.
- Jendela perubahan disetujui untuk lingkungan prod, cons, sit, atau uat.

## 2. Prosedur

1. Cadangkan berkas keystore bersama sebelum perubahan apa pun.
2. Periksa isi keystore bersama:

> ADVISORY (non-eksekusi): perintah berikut hanya referensi manual engineer; agen tidak menjalankannya.

```text
keytool -list -v -keystore siebel_ks.jks -alias <ALIAS_NAME>
```

3. Pastikan `SSLCertificateFile` pada `ssl.conf` menunjuk berkas sertifikat yang sama untuk semua layanan.
4. Restart seluruh server aplikasi agar keystore bersama terbaca ulang.
5. Catat waktu eksekusi manual pada tiket perubahan.

## 3. Verifikasi

- Cek handshake TLS dari klien uji.
- Bila muncul `SBL-COM-00036`, ulangi langkah 3 dan pastikan chain sertifikat lengkap.

## 4. Rollback

- Kembalikan keystore dan `ssl.conf` dari cadangan, lalu restart seluruh server aplikasi.
- Laporkan rollback pada tiket beserta waktu eksekusi manual.
