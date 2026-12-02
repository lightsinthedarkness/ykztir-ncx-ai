# SOP EBIS — Handover Sertifikat HTTPS per Layanan

Berlaku untuk segmen EBIS pada Oracle 12c dan Siebel 16. Dokumen ini adalah **versi 2**:
keystore bersama digantikan keystore per-layanan `ebis_https_ks.jks`, sehingga restart
tidak lagi menyentuh seluruh server aplikasi.

## 1. Prasyarat

- Akses baca ke direktori konfigurasi OHS pada server yang dituju.
- Alias sertifikat per layanan: `<ALIAS_NAME>`.
- Jendela perubahan disetujui untuk lingkungan prod, cons, sit, atau uat.
- Periksa tanggal kedaluwarsa sertifikat sebelum handover dimulai.

## 2. Prosedur

1. Cadangkan `ssl.conf` dan keystore per-layanan sebelum perubahan.
2. Periksa isi keystore per-layanan:

> ADVISORY (non-eksekusi): perintah berikut hanya referensi manual engineer; agen tidak menjalankannya.

```text
keytool -list -v -keystore ebis_https_ks.jks -alias <ALIAS_NAME>
```

3. Pastikan `SSLCertificateFile` pada `ssl.conf` menunjuk berkas sertifikat layanan yang benar.
4. Restart hanya layanan yang terdampak (per-layanan), bukan seluruh server aplikasi.
5. Catat waktu eksekusi manual dan hasil verifikasi pada tiket perubahan.

## 3. Verifikasi

- Cek handshake TLS dari klien uji untuk layanan yang diubah.
- Bandingkan sidik jari sertifikat pada `ssl.conf` dengan keystore per-layanan.
- Bila muncul `SBL-COM-00036`, ulangi langkah 3 dan pastikan chain sertifikat lengkap.

## 4. Rollback

- Kembalikan `ssl.conf` dan keystore per-layanan dari cadangan.
- Restart layanan terdampak, lalu catat rollback pada tiket beserta waktu eksekusi manual.
