# KB-OPS-06: Error `SBL-DAT-00284` `No Update properties` Saat Submit Order (`job to_submit`)

**Doc ID:** `kb-ops-06-sbl-dat-00284-no-update-properties-to-submit` | **Segmen:** `GENERAL` | **Sistem:** `NCX / Siebel 16` | **Mode:** `Advisory-Only (ADR-002)`

## Gejala

- Saat operator menekan tombol `Submit` pada order di Siebel NCX, muncul popup error bahwa record tidak dapat diperbarui saat ini.
- Order tetap tertahan sebelum masuk ke tahap pemrosesan berikutnya meskipun data order sudah siap disubmit.

## Kode Error

- `SBL-DAT-00284`: `You cannot currently update this record. Please check the No Update properties on the Applet, Business Component, and Link.`

## Penyebab

1. Status record order atau kondisi applet/business component pada antarmuka UI Siebel mengaktifkan proteksi read-only (`No Update`), misalnya karena perubahan status sementara, aturan hak akses posisi, atau state submit UI yang terkunci.
2. Submit interaktif melalui applet UI ditolak oleh properti read-only pada Applet, Business Component, atau Link terkait.

## Langkah Verifikasi & Penanganan

1. Pastikan seluruh field wajib, line item, dan prasyarat approval pada order sudah lengkap dan tidak ada transaksi revisi lain yang sedang mengunci record yang sama.
2. Verifikasi apakah pengguna menggunakan tanggung jawab (`Responsibility`) dan posisi (`Position`) yang tepat untuk melakukan submit pada tahap order tersebut.
3. Apabila submit langsung melalui tombol UI tetap memunculkan popup `SBL-DAT-00284`, lakukan **submit ulang menggunakan mekanisme `job to_submit`** sesuai prosedur operasional tim NCX.
4. Pantau hasil pemrosesan `job to_submit` hingga status order berpindah dari status pra-submit (`TO_SUBMIT` / `Open`) menuju `In Progress` / `Submitted`.

## Eskalasi

- Jika pemrosesan melalui `job to_submit` juga gagal atau status order tetap tidak berubah setelah job selesai, eskalasikan ke tim L2/L3 NCX dengan menyertakan kode error `SBL-DAT-00284`, status terakhir order, dan waktu percobaan `job to_submit`.
- Panduan ini bersifat advisory-only (`ADR-002`); seluruh tindakan dilakukan melalui mekanisme job/aplikasi resmi NCX oleh operator berwenang.
