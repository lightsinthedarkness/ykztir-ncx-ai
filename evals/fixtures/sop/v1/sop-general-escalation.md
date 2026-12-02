# SOP GENERAL — Matriks Eskalasi Triage (versi 1)

Berlaku untuk semua segmen sebagai rujukan netral.

## Cakupan

Dipakai ketika gejala belum dapat dipetakan ke segmen tertentu, atau ketika pengguna meminta kejelasan tentang jalur eskalasi.

## Tingkat eskalasi

1. Tingkat 1 — pengguna dapat menyelesaikan sendiri dengan panduan langkah.
2. Tingkat 2 — Engineer memeriksa log dan konfigurasi pada jendela pemeliharaan.
3. Tingkat 3 — tim aplikasi memeriksa perubahan konfigurasi dan repositori.
4. Tingkat 4 — tim infrastruktur memeriksa basis data dan layanan dasar.

## Aturan pencatatan

- Setiap eskalasi wajib menyebut waktu kejadian, komponen, dan pesan galat.
- Jangan menyertakan data pelanggan pada catatan tiket.
- Bila tidak ada SOP yang cocok, catat sebagai gap dan hentikan dugaan.

## Perintah pemeriksaan

```bash
systemctl status <SERVICE_NAME>
```
