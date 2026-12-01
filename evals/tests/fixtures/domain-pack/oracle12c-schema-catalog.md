---
doc_id: dp-oracle12c-schema-catalog
title: "Katalog skema Oracle 12c (fixture sintetis)"
segment: GENERAL
source_type: domain_pack
version: 1
review_status: synthetic
---

# Katalog Skema Oracle 12c

Katalog ini hanya untuk membaca struktur tabel. Tidak ada perintah perubahan data.

## Tabel utama

| Tabel | Kolom kunci | Keterangan |
| --- | --- | --- |
| S_ORDER | ROW_ID, ORDER_NUM | pesanan pelanggan |
| S_ORG_EXT | ROW_ID, NAME | organisasi |

## Kolom kunci

Kolom ROW_ID selalu dipakai sebagai kunci baris. Nama skema disamarkan sebagai <SCHEMA_NAME>.

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```sql
SELECT ROW_ID, ORDER_NUM FROM S_ORDER WHERE ROW_ID = '<ROW_ID>';
```
