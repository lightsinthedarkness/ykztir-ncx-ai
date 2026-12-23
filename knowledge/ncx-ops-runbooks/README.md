# `knowledge/ncx-ops-runbooks/` — Anonymized MO NCX Operations Troubleshooting Runbooks

Kumpulan 12 runbook troubleshooting operasional MO NCX (`KB-OPS-01` s.d. `KB-OPS-12`) yang disintesis secara ketat teranonimisasi (`0` PII, `0` nama orang/pelanggan, `0` ID transaksi/tiket/akun nyata, `0` IP/URL/kredensial) dan 100% patuh **`ADR-002` (Advisory-Only / Zero Direct DB)**.

Setiap berkas disusun tanpa frontmatter YAML mentah dan dengan bagian ringkas (`<= 1.200` karakter per blok) agar di-chunk bersih oleh `sop-ingestion` tanpa pemotongan tengah langkah.

| File | Doc ID | Segmen | Topik Utama |
| :--- | :--- | :--- | :--- |
| `KB-OPS-01-sbl-bpr-00162-sbl-exl-00151-ssid-validation.md` | `kb-ops-01-sbl-bpr-00162-sbl-exl-00151-ssid-validation` | `EBIS` | `SBL-BPR-00162` + `SBL-EXL-00151` `Create SSID` karakter/spasi & `UNDO` |
| `KB-OPS-02-sbl-bpr-00162-sbl-cfg-00155-empty-property-xa-id.md` | `kb-ops-02-sbl-bpr-00162-sbl-cfg-00155-empty-property-xa-id` | `EBIS` | `SBL-BPR-00162` + `SBL-CFG-00155` Empty Property Name/Path/XA Id (`Add`, `0,032–10000`, `Neucentrix Location`) |
| `KB-OPS-03-sbl-bpr-00162-sbl-iss-00120-prod-def-required.md` | `kb-ops-03-sbl-bpr-00162-sbl-iss-00120-prod-def-required` | `EBIS` | `SBL-BPR-00162` + `SBL-ISS-00120` `ISS_PROD_DEF` required (`Add`/`Delete` produk) |
| `KB-OPS-04-sbl-bpr-00162-sbl-scr-00140-oli-attribute-child.md` | `kb-ops-04-sbl-bpr-00162-sbl-scr-00140-oli-attribute-child` | `EBIS` | `SBL-BPR-00162` + `SBL-SCR-00140` `Populate OLI Attribute` child Line Item tidak lengkap |
| `KB-OPS-05-sbl-exl-00151-get-baso-suspend-in-progress.md` | `kb-ops-05-sbl-exl-00151-get-baso-suspend-in-progress` | `EBIS` | `SBL-EXL-00151` `Get BASO` gagal `Service Status is Suspend In Progress` |
| `KB-OPS-06-sbl-dat-00284-no-update-properties-to-submit.md` | `kb-ops-06-sbl-dat-00284-no-update-properties-to-submit` | `GENERAL` | `SBL-DAT-00284` `No Update properties` saat submit (`job to_submit`) |
| `KB-OPS-07-fbc-tibs-eai-ncx-header-in-progress.md` | `kb-ops-07-fbc-tibs-eai-ncx-header-in-progress` | `EBIS` | Line Item `FBC` & masuk `TIBS`, Header NCX masih `In Progress` |
| `KB-OPS-08-technical-suspend-resume-osm-bima-carent.md` | `kb-ops-08-technical-suspend-resume-osm-bima-carent` | `EBIS` | `Technical Suspend` complete, `Technical Resume` belum masuk `OSM`/`BIMA`, `TO_SUBMIT` di `Carent` |
| `KB-OPS-09-ora-01422-checkproductmomultiroot-fbf.md` | `kb-ops-09-ora-01422-checkproductmomultiroot-fbf` | `GENERAL` | `ORA-01422` `CHECKPRODUCTMOMULTIROOT` pada `FBF` (koordinasi TIBS) |
| `KB-OPS-10-scone-ncx-sync-cancel-approval-sm.md` | `kb-ops-10-scone-ncx-sync-cancel-approval-sm` | `EBIS` | Sync `SCONE` ↔ `NCX`, mismatch header/line item, `Waiting Approval SM`, cancel & revisi kosong |
| `KB-OPS-11-sbl-bpr-00183-build-default-line-item-and-cfg-conflict.md` | `kb-ops-11-sbl-bpr-00183-build-default-line-item-and-cfg-conflict` | `EBIS` | `SBL-BPR-00183` sub-process `Build Default Line Item` / `Resume` & `SBL-CFG-00164` conflict |
| `KB-OPS-12-sbl-eai-04451-sbl-dbc-00105-00111-and-session-cache.md` | `kb-ops-12-sbl-eai-04451-sbl-dbc-00105-00111-and-session-cache` | `GENERAL` | `SBL-EAI-04451`/`04376` (`SBL-DBC-00105`/`00111`, `SBL-CFG-00162`), `ERR_INVALID_ORDER` & clear cache |
