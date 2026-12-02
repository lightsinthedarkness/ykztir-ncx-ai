# SOP RETAIL — Lampiran Pesanan Tidak Terbuka (versi 1)

Berlaku untuk segmen RETAIL. Seluruh nilai ditulis sebagai placeholder sintetis.

## Cakupan

Dipakai ketika lampiran pesanan tidak dapat dibuka dari layar pesanan, baik karena berkas hilang maupun karena layanan berkas tidak menjawab.

## Langkah pemeriksaan

1. Periksa status layanan berkas pada server yang dituju.
2. Pastikan berkas lampiran benar-benar terdaftar pada pesanan yang dilaporkan.
3. Bandingkan waktu unggah lampiran dengan jendela waktu kejadian.
4. Bila berkas tidak ditemukan, minta pengguna mengunggah ulang melalui kanal resmi.

## Perintah pemeriksaan

```bash
systemctl status <SERVICE_NAME>
```

## Eskalasi

Bila layanan berkas berhenti berulang dalam satu hari, eskalasi ke tim aplikasi dengan menyertakan potongan log.
