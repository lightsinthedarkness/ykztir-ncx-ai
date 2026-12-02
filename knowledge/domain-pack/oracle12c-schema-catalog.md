---
doc_id: dp-oracle12c-schema-catalog
title: "Katalog Skema Oracle 12c untuk Siebel (Baca-Saja)"
segment: GENERAL
source_type: domain_pack
version: 1
review_status: synthetic
---

# Katalog Skema Oracle 12c (Siebel)

Katalog ini hanya menjelaskan struktur tabel yang lazim dipakai saat menelusuri tiket. Tidak ada perintah perubahan data, tidak ada DDL produksi, dan tidak ada kredensial. Nama skema ditulis sebagai placeholder.

## 1. Tabel master pelanggan

| Tabel | Kunci | Isi |
| --- | --- | --- |
| S_PARTY | ROW_ID | Induk untuk organisasi, kontak, dan pengguna |
| S_ORG_EXT | ROW_ID | Atribut organisasi dan pelanggan bisnis |
| S_CONTACT | ROW_ID | Data kontak perorangan |
| S_USER | ROW_ID | Akun pengguna aplikasi dan status keaktifannya |
| S_POSTN | ROW_ID | Posisi organisasi yang dipakai aturan visibilitas |

## 2. Tabel transaksi layanan

| Tabel | Kunci | Isi |
| --- | --- | --- |
| S_SRV_REQ | ROW_ID | Tiket Service Request beserta status dan pemiliknya |
| S_SRV_REQ_X | ROW_ID | Atribut tambahan tiket yang jarang dipakai |
| S_ACT_EMP | ROW_ID | Keterkaitan aktivitas dengan pegawai |
| S_EVT_ACT | ROW_ID | Aktivitas terjadwal dan riwayat penyelesaian |
| S_ORDER | ROW_ID | Pesanan penjualan beserta nomor pesanan |
| S_ORDER_ITEM | ROW_ID, ORDER_ID | Baris pesanan dan produk yang dipesan |
| S_ASSET | ROW_ID | Aset terpasang milik pelanggan |
| S_PROD_INT | ROW_ID | Definisi produk internal |

## 3. Tabel konfigurasi, workflow, dan integrasi

| Tabel | Kunci | Isi |
| --- | --- | --- |
| S_APP_VER | ROW_ID | Versi aplikasi dan riwayat penerapan |
| S_WF_PROC_DEFN | ROW_ID | Definisi proses workflow beserta versi dan status aktifnya |
| S_WFA_INST_LOG | ROW_ID, CREATED | Jejak instans workflow yang berjalan, termasuk pesan galat per langkah |
| S_DOCK_TXN_LOG | ROW_ID, CREATED | Jejak transaksi docking dan antarmuka batch |
| S_ESCL_STATE | ROW_ID | Status eskalasi yang sedang diproses aturan waktu |
| S_AUDIT_ITEM | ROW_ID | Jejak audit perubahan atribut tertentu |

Tabel berpola `CX_*` adalah tabel ekstensi buatan implementasi, bukan tabel standar. Contoh penamaannya `CX_ORDER_ATTR` atau `CX_SR_NOTE`. Isinya berbeda antar implementasi, jadi jangan menyimpulkan kolomnya tanpa katalog lokal.

## 4. Kolom kunci yang sering dipakai

| Kolom | Tabel | Arti |
| --- | --- | --- |
| ROW_ID | hampir semua tabel | Kunci utama berupa teks pendek |
| ORDER_ID | S_ORDER_ITEM, S_ASSET | Menunjuk S_ORDER.ROW_ID pada pesanan induk |
| CREATED | S_ORDER, S_SRV_REQ, S_WFA_INST_LOG | Waktu pembuatan baris; dasar penyaringan jendela waktu |
| OWNER_EMP_ID | S_SRV_REQ, S_EVT_ACT | Pegawai pemilik tiket atau aktivitas |

## 5. Cara membaca katalog

- Selalu mulai dari ROW_ID pada tabel induk, lalu telusuri tabel anak memakai kolom yang sama.
- Kolom status pada tabel transaksi memakai kode pendek; arti kode dijelaskan pada glosarium domain pack.
- Jangan menyimpulkan isi tabel yang tidak tercantum di katalog ini; nyatakan bahwa skema tidak ditemukan.
- Nama skema produksi tidak ditulis di dokumen ini dan tidak boleh ditebak.

## 6. Contoh pembacaan baca-saja

Contoh berikut adalah bentuk perintah untuk Engineer, bukan perintah yang dijalankan asisten.

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```sql
SELECT ROW_ID, SR_NUM, STATUS_CD, OWNER_EMP_ID, CREATED FROM S_SRV_REQ WHERE ROW_ID = '<ROW_ID>';
```

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```sql
SELECT ROW_ID, ORDER_NUM, STATUS_CD, CREATED FROM S_ORDER WHERE ORDER_NUM = '<ORDER_NUM>';
```

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```sql
SELECT ROW_ID, PROC_INST_ID, STATUS_CD, CREATED FROM S_WFA_INST_LOG WHERE PROC_INST_ID = '<PROC_INST_ID>';
```
