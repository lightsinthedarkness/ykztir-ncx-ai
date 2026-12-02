# SOP WIBS — Restart Job Terjadwal

Berlaku untuk segmen WIBS. Dokumen ini adalah **versi 1**.

## 1. Prasyarat

- Alias komponen `WfProcMgr` dan `EAIObjMgr_enu` pada `<GATEWAY_ALIAS>`.
- Akses ke `srvrmgr` dari server administrasi.
- Jendela perubahan disetujui untuk prod, cons, sit, atau uat.

## 2. Prosedur

1. Daftar tugas aktif pada komponen workflow:

> ADVISORY (non-eksekusi): perintah berikut hanya referensi manual engineer; agen tidak menjalankannya.

```text
srvrmgr /g <GATEWAY_ALIAS> list tasks for comp WfProcMgr
```

2. Hentikan tugas yang macet dengan `restart task` pada task yang sama.
3. Periksa `S_WFA_INST_LOG` untuk jejak langkah terakhir.
4. Bandingkan definisi pada `S_WF_PROC_DEFN` dengan versi terakhir yang disetujui.
5. Bila muncul `SBL-SVR-01022`, tunggu 5 menit lalu ulangi langkah 2.

## 3. Verifikasi

- Pastikan berkas keluaran job muncul sesuai jadwal.
- Pastikan workflow policy tidak berubah setelah restart.

## 4. Rollback

- Kembalikan definisi workflow dari cadangan, lalu restart task sekali lagi.
- Catat rollback pada tiket beserta waktu eksekusi manual.
