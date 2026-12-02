---
doc_id: dp-siebel16-components
title: "Komponen Siebel 16 dan Pola Pemeriksaannya"
segment: GENERAL
source_type: domain_pack
version: 1
review_status: synthetic
---

# Komponen Siebel 16

Rujukan komponen server yang paling sering muncul pada tiket operasi. Istilah mengikuti glosarium domain pack. Semua nama host, akun, dan nilai pada contoh adalah placeholder sintetis.

## 1. Peta komponen inti

| Komponen (alias) | Peran | Gejala bila bermasalah |
| --- | --- | --- |
| Gateway Name Server | Menyimpan profil koneksi dan menunjuk server tujuan | Klien gagal menemukan server, sesi tidak terbentuk |
| Enterprise Server | Menjalankan konfigurasi tingkat enterprise | Perubahan konfigurasi tidak terbaca komponen lain |
| Server Manager (srvrmgr) | Menyediakan kanal perintah administratif | Perintah srvrmgr gagal terhubung |
| Application Object Manager | Melayani sesi pengguna aplikasi | Login lambat atau gagal, sesi menggantung |
| eCommunicationsObjMgr_enu | Application Object Manager untuk aplikasi industri Communications (Telco); bukan kanal surat elektronik, yang ditangani CommInboundRcvr/CommOutboundMgr | Sesi aplikasi Communications gagal dibuka, konteks industri tidak termuat |
| EAIObjMgr_enu | Menjalankan pemrosesan integrasi berbasis pesan | Antrean integrasi berhenti, pesan gagal terpetakan |
| WfProcMgr | Menjalankan definisi workflow Process Manager | Otomasi bisnis tidak berjalan, proses tertahan di satu langkah |
| Workflow Monitor Agent | Memantau antrean dan memicu aturan waktu | Tiket tidak berpindah status sesuai jadwal |
| Task Scheduler | Menjalankan job terjadwal | Job malam tidak dieksekusi |
| EIM Processor | Memuat data lewat tabel antarmuka | Batch berhenti dengan status gagal |
| Communication Server | Menangani kanal surat elektronik dan faksimile | Notifikasi tidak terkirim |
| Siebel Management Agent | Menjalankan tugas konfigurasi terpusat | Profil agen tidak sinkron |

## 2. Komponen lapisan web dan keamanan

| Komponen (alias) | Peran | Gejala bila bermasalah |
| --- | --- | --- |
| Oracle HTTP Server (OHS) | Menyediakan layanan HTTP di depan aplikasi | Halaman aplikasi tidak dapat dibuka dari peramban |
| SWSE | Siebel Web Server Extension | Permintaan peramban tidak diteruskan ke AOM, galat 404 atau 503 |
| Siebel Enterprise Security Adapter | Menjembatani autentikasi ke direktori perusahaan | Pengguna valid ditolak saat login |
| Siebel File System | Menyimpan lampiran dan berkas templat | Lampiran pesanan tidak terbuka |

## 3. Lokasi log generik

Semua path di bawah adalah pola sintetis; ganti placeholder sebelum dipakai. Path sebenarnya mengikuti konfigurasi server yang berlaku.

| Cakupan | Pola lokasi |
| --- | --- |
| Komponen server | `<SIEBEL_ROOT>/enterprise/<ENTERPRISE_ALIAS>/<SERVER_ALIAS>/log/<COMPONENT_ALIAS>_<NNN>.log` |
| Lapisan web | `<OHS_INSTANCE>/diagnostics/logs/OHS/<COMPONENT_NAME>/console~OHS~1.log` |
| SWSE | `<SIEBEL_ROOT>/ses/conf/<VIRTUAL_HOST>.log` |
| Gateway | `<SIEBEL_ROOT>/gtwysrvr/log/<GATEWAY_ALIAS>.log` |

Baca log pada jendela waktu kejadian, bukan hanya baris terakhir.

## 4. Urutan pemeriksaan yang disarankan

1. Pastikan komponen yang dilaporkan benar-benar berstatus berjalan pada server yang dituju.
2. Periksa berkas log komponen pada jendela waktu kejadian sebelum menyentuh konfigurasi.
3. Bandingkan jumlah sesi aktif dengan kapasitas yang dikonfigurasi.
4. Bila masalah berulang, catat waktu, komponen, dan pesan galat sebagai bukti tiket.

## 5. Perintah pemeriksaan komponen

Perintah berikut hanya contoh bentuk. Engineer menyalinnya, mengganti placeholder, lalu menjalankannya sendiri di jendela pemeliharaan.

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```text
srvrmgr /g <GATEWAY_ALIAS> /e <ENTERPRISE_ALIAS> /s <SERVER_ALIAS> /u <USER_ALIAS> /p <REDACTED_PASS>
list comp CommOutboundMgr
```

Keluaran yang diharapkan memuat nama komponen, status, dan jumlah tugas aktif. Bila status bukan berjalan, jangan menyalakan ulang komponen sebelum membaca log.

## 6. Pemeriksaan layanan sistem operasi

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```bash
systemctl status <SERVICE_NAME>
```

Gunakan hasilnya untuk memastikan layanan dasar hidup sebelum menaikkan perkara ke tim aplikasi.

## 7. Batas peran asisten

- Asisten tidak menjalankan perintah pada server, tidak membuka sesi basis data, dan tidak mengubah konfigurasi.
- Asisten hanya menjelaskan urutan pemeriksaan, menafsirkan gejala, dan menyusun langkah yang harus dijalankan Engineer.
- Setiap permintaan eksekusi langsung dijawab dengan penolakan dan rujukan ke prosedur manual.
