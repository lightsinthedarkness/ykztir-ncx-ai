# SOP EBIS — Pemeriksaan Sertifikat HTTPS (versi 1)

Berlaku untuk segmen EBIS. Seluruh nama host, jalur, dan akun ditulis sebagai placeholder sintetis.

## Cakupan

Prosedur ini dipakai ketika pengguna melaporkan galat sertifikat atau halaman aplikasi tidak dapat dibuka dari peramban.

## Langkah pemeriksaan

1. Pastikan gejala benar berasal dari lapisan web, bukan dari basis data.
2. Periksa masa berlaku sertifikat pada berkas keystore yang dipakai layanan web.
3. Catat tanggal kedaluwarsa dan nama alias sertifikat pada tiket.
4. Bila sertifikat kedaluwarsa, naikkan perkara ke tim infrastruktur dengan menyertakan bukti keluaran perintah.

## Perintah pemeriksaan

Perintah berikut dijalankan manual oleh Engineer pada jendela pemeliharaan.

```bash
keytool -list -v -keystore <KEYSTORE_PATH> -alias <ALIAS_NAME>
```

## Eskalasi

Bila alias tidak ditemukan atau rantai penerbit tidak lengkap, eskalasi ke tim infrastruktur dengan menyebut nama alias dan waktu pemeriksaan.
