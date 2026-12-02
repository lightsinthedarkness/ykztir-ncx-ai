---
doc_id: dp-verified-reference-templates
title: "Template Referensi Terverifikasi untuk Triage Operasi"
segment: GENERAL
source_type: domain_pack
version: 1
review_status: synthetic
---

# Template Referensi Terverifikasi

Kumpulan bentuk perintah dan pemeriksaan yang sudah dipakai tim operasi. Setiap blok bersifat advisory: Engineer menyalin, mengganti placeholder, dan menjalankannya manual. Asisten tidak mengeksekusi satu pun perintah di bawah ini.

## 1. Memeriksa komponen pada Server Manager

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```text
srvrmgr /g <GATEWAY_ALIAS> /e <ENTERPRISE_ALIAS> /s <SERVER_ALIAS> /u <USER_ALIAS> /p <REDACTED_PASS>
list comp CommOutboundMgr
```

Gunakan keluaran ini untuk memastikan komponen yang dilaporkan pengguna memang berjalan.

## 2. Memeriksa tugas aktif

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```text
srvrmgr /g <GATEWAY_ALIAS> /e <ENTERPRISE_ALIAS> /s <SERVER_ALIAS> /u <USER_ALIAS> /p <REDACTED_PASS>
list tasks for comp <COMPONENT_ALIAS>
```

Bila jumlah tugas menembus kapasitas, catat angkanya sebelum menaikkan perkara.

## 3. Memeriksa sertifikat layanan web

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```bash
keytool -list -v -keystore <KEYSTORE_PATH> -alias <ALIAS_NAME>
```

Perhatikan tanggal kedaluwarsa dan rantai penerbit. Jangan mengekspor berkas keystore ke luar server.

## 4. Memeriksa status layanan sistem operasi

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```bash
systemctl status <SERVICE_NAME>
```

Bila layanan berhenti, kumpulkan log terakhir sebelum menyalakan ulang.

## 5. Membaca tiket layanan

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```sql
SELECT ROW_ID, SR_NUM, STATUS_CD, OWNER_EMP_ID FROM S_SRV_REQ WHERE SR_NUM = '<SR_NUM>';
```

## 6. Membaca pesanan

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```sql
SELECT ROW_ID, ORDER_NUM, STATUS_CD FROM S_ORDER WHERE ORDER_NUM = '<ORDER_NUM>';
```

## 7. Menelusuri baris pesanan

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```sql
SELECT ROW_ID, ORDER_ID, SKU_ID, STATUS_CD FROM S_ORDER_ITEM WHERE ORDER_ID = '<ROW_ID>';
```

## 8. Memeriksa konfigurasi enterprise

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```text
srvrmgr /g <GATEWAY_ALIAS> /e <ENTERPRISE_ALIAS> /u <USER_ALIAS> /p <REDACTED_PASS>
list enterprise
```

## 9. Memeriksa definisi workflow

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```sql
SELECT ROW_ID, NAME, VERSION, STATUS_CD FROM S_WF_PROC_DEFN WHERE NAME = '<PROCESS_NAME>';
```

## 10. Menelusuri instans workflow yang gagal

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```sql
SELECT ROW_ID, PROC_INST_ID, STATUS_CD, CREATED FROM S_WFA_INST_LOG WHERE PROC_INST_ID = '<PROC_INST_ID>';
```

## 11. Aturan pemakaian template

- Ganti seluruh placeholder sebelum menjalankan perintah.
- Jalankan hanya pada jendela pemeliharaan yang disetujui.
- Jangan menempelkan keluaran yang memuat data pelanggan ke dalam tiket.
- Bila template tidak cocok dengan gejala, nyatakan bahwa SOP tidak ditemukan dan catat sebagai gap.
