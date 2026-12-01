---
doc_id: dp-siebel16-components
title: "Komponen Siebel 16 (fixture sintetis)"
segment: GENERAL
source_type: domain_pack
version: 1
review_status: synthetic
---

# Komponen Siebel 16

Daftar komponen yang sering muncul pada tiket. Istilah mengikuti glosarium domain pack.

| Komponen | Fungsi | Catatan |
| --- | --- | --- |
| Server Manager | Mengelola komponen server Siebel | perintah dijalankan manual |
| Gateway Name Server | Menyimpan profil koneksi | nama host disamarkan |
| Application Object Manager | Melayani sesi pengguna | dipantau per jam |

> ADVISORY (non-eksekusi): salin dan jalankan manual oleh Engineer; AI tidak mengeksekusi perintah.

```text
srvrmgr /g <GATEWAY_ALIAS> /e <ENTERPRISE_ALIAS> /s <SERVER_ALIAS> /u <USER_ALIAS> /p <REDACTED_PASS>
list comp BC
```

Komponen dimulai ulang hanya oleh Engineer di jendela pemeliharaan.
