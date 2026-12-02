# SOP RETAIL — Lampiran Pesanan Tidak Terbuka (versi 2)

Berlaku untuk segmen RETAIL. Versi 2 menambahkan pemeriksaan ruang penyimpanan sebelum menyimpulkan berkas hilang.

## Cakupan

Dipakai ketika lampiran pesanan tidak dapat dibuka dari layar pesanan, baik karena berkas hilang maupun karena layanan berkas tidak menjawab.

## Langkah pemeriksaan

1. Periksa status layanan berkas pada server yang dituju.
2. Periksa ruang penyimpanan yang tersisa pada volume berkas.
3. Pastikan berkas lampiran benar-benar terdaftar pada pesanan yang dilaporkan.
4. Bandingkan waktu unggah lampiran dengan jendela waktu kejadian.
5. Bila berkas tidak ditemukan, minta pengguna mengunggah ulang melalui kanal resmi.

## Perintah pemeriksaan

```bash
systemctl status <SERVICE_NAME>
```

## Eskalasi

Bila layanan berkas berhenti berulang dalam satu hari atau ruang penyimpanan menipis, eskalasi ke tim aplikasi dengan menyertakan potongan log.
