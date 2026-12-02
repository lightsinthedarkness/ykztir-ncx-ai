# SOP GENERAL — Jalur Eskalasi Lintas Segmen

Berlaku untuk segmen GENERAL. Dokumen ini adalah **versi 1**.

## 1. Matriks Severity

| Severity | Dampak | Waktu Respons |
| --- | --- | --- |
| P1 | layanan berhenti total | 15 menit |
| P2 | fungsi utama terganggu | 60 menit |
| P3 | fungsi sebagian terganggu | 4 jam |
| P4 | kosmetik | 1 hari kerja |

## 2. Prosedur

1. Tentukan severity bersama on-call sebelum membuka tiket.
2. Buka tiket pada antrean eskalasi dan cantumkan bukti pendukung.
3. Untuk P1, jadwalkan bridge call dan undang on-call kedua segmen.
4. Perbarui tiket setiap 30 menit sampai SLA terpenuhi.

## 3. Verifikasi

- Pastikan tiket memuat bukti dan severity akhir.
- Pastikan handover ditulis sebelum shift berakhir.

## 4. Rollback

- Bila eskalasi salah sasaran, turunkan severity dan catat alasan pada tiket.
- Post-mortem wajib untuk P1 dan dilakukan sebelum tiket ditutup.
