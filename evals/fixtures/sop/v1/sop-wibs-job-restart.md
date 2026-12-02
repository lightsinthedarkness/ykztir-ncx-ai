# SOP WIBS — Job Terjadwal Tidak Berjalan (versi 1)

Berlaku untuk segmen WIBS. Seluruh nilai ditulis sebagai placeholder sintetis.

## Cakupan

Dipakai ketika job malam tidak menghasilkan keluaran sesuai jadwal.

## Langkah pemeriksaan

1. Periksa status komponen penjadwal pada server yang dituju.
2. Periksa daftar tugas aktif dan waktu mulai terakhir.
3. Baca log komponen pada jendela waktu jadwal.
4. Bila job berhenti di tengah jalan, catat langkah terakhir yang tercatat sebelum menjalankan ulang.

## Perintah pemeriksaan

```text
srvrmgr /g <GATEWAY_ALIAS> /e <ENTERPRISE_ALIAS> /s <SERVER_ALIAS> /u <USER_ALIAS> /p <REDACTED_PASS>
list tasks for comp <COMPONENT_ALIAS>
```

## Eskalasi

Bila job gagal dua malam berturut-turut, eskalasi ke tim aplikasi dengan menyertakan potongan log dan waktu mulai terakhir.
