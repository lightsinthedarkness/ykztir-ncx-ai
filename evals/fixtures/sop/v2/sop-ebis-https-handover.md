# SOP EBIS — Pemeriksaan Sertifikat HTTPS (versi 2)

Berlaku untuk segmen EBIS. Versi 2 menambahkan pemeriksaan rantai penerbit dan pencatatan sidik jari sertifikat.

## Cakupan

Prosedur ini dipakai ketika pengguna melaporkan galat sertifikat atau halaman aplikasi tidak dapat dibuka dari peramban.

## Langkah pemeriksaan

1. Pastikan gejala benar berasal dari lapisan web, bukan dari basis data.
2. Periksa masa berlaku sertifikat pada berkas keystore yang dipakai layanan web.
3. Periksa rantai penerbit sampai akar kepercayaan yang dipakai peramban.
4. Catat tanggal kedaluwarsa, nama alias, dan sidik jari sertifikat pada tiket.
5. Bila sertifikat kedaluwarsa, naikkan perkara ke tim infrastruktur dengan menyertakan bukti keluaran perintah.

## Perintah pemeriksaan

Perintah berikut dijalankan manual oleh Engineer pada jendela pemeliharaan.

```bash
keytool -list -v -keystore <KEYSTORE_PATH> -alias <ALIAS_NAME>
```

## Eskalasi

Bila alias tidak ditemukan atau rantai penerbit tidak lengkap, eskalasi ke tim infrastruktur dengan menyebut nama alias, sidik jari, dan waktu pemeriksaan.
