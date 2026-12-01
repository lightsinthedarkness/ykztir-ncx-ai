---
doc_id: dp-ncx-glossary
title: "Glosarium NCX (fixture sintetis)"
segment: GENERAL
source_type: domain_pack
version: 1
review_status: synthetic
---

# Glosarium NCX

Ringkasan istilah yang dipakai tim operasi. Sumber: glosarium internal (sintetis).

| Istilah | Arti | Contoh |
| --- | --- | --- |
| ROW_ID | Kunci baris pada tabel S_ milik Siebel | <ROW_ID> |
| SR | Service Request yang dibuat untuk satu keluhan pelanggan | <SR_NUM> |
| OOS | Out-of-scope: tidak ada SOP yang cocok dengan pertanyaan | - |

Contoh pemakaian: cari baris dengan ROW_ID <ROW_ID> pada segmen EBIS.

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```sql
SELECT ROW_ID, NAME FROM S_ORG_EXT WHERE NAME = '<ORG_NAME>';
```
