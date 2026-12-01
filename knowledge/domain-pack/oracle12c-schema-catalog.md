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
| S_ORDER_ITEM | ROW_ID | Baris pesanan dan produk yang dipesan |
| S_ASSET | ROW_ID | Aset terpasang milik pelanggan |
| S_PROD_INT | ROW_ID | Definisi produk internal |

## 3. Tabel konfigurasi dan integrasi

| Tabel | Kunci | Isi |
| --- | --- | --- |
| S_APP_VER | ROW_ID | Versi aplikasi dan riwayat penerapan |
| S_SSE_PARAM | ROW_ID | Parameter konfigurasi tingkat aplikasi |
| S_IF_ROW_ID | ROW_ID | Pemetaan kunci antarmuka untuk proses batch |
| S_DOCK_INSTN | ROW_ID | Status siklus batch integrasi |
| S_AUDIT_ITEM | ROW_ID | Jejak audit perubahan atribut tertentu |

## 4. Cara membaca katalog

- Selalu mulai dari ROW_ID pada tabel induk, lalu telusuri tabel anak memakai kolom yang sama.
- Kolom status pada tabel transaksi memakai kode pendek; arti kode dijelaskan pada glosarium domain pack.
- Jangan menyimpulkan isi tabel yang tidak tercantum di katalog ini; nyatakan bahwa skema tidak ditemukan.
- Nama skema produksi tidak ditulis di dokumen ini dan tidak boleh ditebak.

## 5. Contoh pembacaan baca-saja

Contoh berikut adalah bentuk perintah untuk Engineer, bukan perintah yang dijalankan asisten.

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```sql
SELECT ROW_ID, SR_NUM, STATUS_CD FROM S_SRV_REQ WHERE ROW_ID = '<ROW_ID>';
```

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```sql
SELECT ROW_ID, ORDER_NUM FROM S_ORDER WHERE ORDER_NUM = '<ORDER_NUM>';
```
