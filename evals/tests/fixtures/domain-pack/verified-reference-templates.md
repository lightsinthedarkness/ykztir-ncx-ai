---
doc_id: dp-verified-reference-templates
title: "Template referensi terverifikasi (fixture sintetis)"
segment: GENERAL
source_type: domain_pack
version: 1
review_status: synthetic
---

# Template Referensi Terverifikasi

Setiap template bersifat advisory: Engineer menyalin dan menjalankannya manual.

## Pemeriksaan sertifikat

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```bash
keytool -list -v -keystore <KEYSTORE_PATH> -alias <ALIAS_NAME>
```

## Pemeriksaan layanan

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```bash
systemctl status <SERVICE_NAME>
```

## Pemeriksaan data referensi

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```sql
SELECT ROW_ID, NAME FROM S_ORG_EXT WHERE NAME = '<ORG_NAME>';
```
