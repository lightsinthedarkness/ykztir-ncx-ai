#!/usr/bin/env python3
"""
Track B — FlagOpen/FlagEmbedding BGE-M3 Hard-Negative Dataset Builder for MO NCX.

Generates zero-secret, deterministic `FlagOpen/FlagEmbedding`-compatible JSONL triplets:
  {"query": str, "pos": [str, ...], "neg": [str, ...], "segment": str, "category": str}

Grounded in synthetic repository assets:
  - `evals/golden-sop-qa.json` (35-case golden MO NCX SOP Q&A suite)
  - `knowledge/domain-pack/*.md` (NCX glossary, Siebel 16 components, Oracle 12c schema, templates)

Explicitly targets known MO NCX retrieval collision pairs with hard negatives:
  1. Order AO vs Modify Agreement / Disconnect
  2. Quote New Install (including typos `qoute`, `new instal`) vs Late Input SN
  3. Total OTC vs Termin Value vs Business Scheme
  4. RETAIL vs EBIS vs WIBS cross-segment hard negatives
  5. Out-of-Scope (OOS) HR/cuti/reimburse/slip gaji negatives

Privacy Invariant (`CONSTRAINTS.md`):
  - 100% synthetic/anonymized content ONLY (no real customer data, IPs, or credentials).
  - Runs strict secret/PII scrubbing + `assert_zero_leak()` on every exported record (fail-closed).
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from collections import Counter
from functools import partial
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parent.parent
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from training.rewards.mo_ncx_rewards import assert_zero_leak  # noqa: E402

# Extra PII / secret scrubbing patterns beyond `assert_zero_leak`
_EMAIL_RE = re.compile(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b")
_IPV4_RE = re.compile(
    r"\b(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\b"
)
_BEARER_RE = re.compile(r"(?i)\bBearer\s+[A-Za-z0-9._-]{8,}\b")
_SECRET_KV_RE = re.compile(
    r"(?i)\b(password|passwd|pwd|secret|api_?key|access_?token|storepass|keypass)\s*[:=]\s*([^\s'\",;]+)"
)
_PHONE_RE = re.compile(r"(?<!\w)(?:\+62|08)\d{8,12}\b")

VALID_SEGMENTS = frozenset({"EBIS", "RETAIL", "WIBS", "GENERAL"})


def scrub_text(text: str) -> str:
    """Scrub any accidental secrets or PII into safe synthetic placeholders."""
    cleaned = _BEARER_RE.sub("Bearer <REDACTED_TOKEN>", text)
    cleaned = _SECRET_KV_RE.sub(r"\1=<REDACTED>", cleaned)
    cleaned = _EMAIL_RE.sub("<REDACTED_EMAIL>", cleaned)
    cleaned = _IPV4_RE.sub("<REDACTED_IP>", cleaned)
    cleaned = _PHONE_RE.sub("<REDACTED_PHONE>", cleaned)
    return cleaned


def validate_clean_text(text: str, context: str) -> str:
    """Fail-closed check ensuring text has zero secret/PII leaks."""
    assert_zero_leak(text, context)
    if _EMAIL_RE.search(text):
        raise ValueError(f"Unscrubbed email detected in {context}")
    if _IPV4_RE.search(text):
        raise ValueError(f"Unscrubbed IPv4 address detected in {context}")
    if _PHONE_RE.search(text):
        raise ValueError(f"Unscrubbed phone number detected in {context}")
    return text


# ---------------------------------------------------------------------------
# Curated synthetic MO NCX SOP & Domain-Pack passage bank (100% zero-secret)
# ---------------------------------------------------------------------------
PASSAGES: dict[str, str] = {
    # --- EBIS SOPs ---
    "ebis_order_ao": (
        "[EBIS | SOP Pembuatan Order AO / Activation Order (v2)] "
        "Prosedur membuat Order AO (Activation Order / QAO) pada environment Prod EBIS: "
        "1) Pastikan Quote New Install sudah dibuat dan berstatus Approved pada Siebel NCX EBIS. "
        "2) Verifikasi kelengkapan Account korporat, Service Account, Billing Account, dan produk layanan. "
        "3) Klik tombol Generate Order / Submit Order AO dari Quote agar terbentuk nomor Order AO baru. "
        "4) Pantau status order di S_ORDER dari Open ke In Progress hingga provisioning selesai. "
        "Catatan: Order AO digunakan khusus untuk aktivasi layanan baru, bukan Modify Agreement atau Disconnect."
    ),
    "ebis_quote_new_install": (
        "[EBIS | SOP Quote New Install / QAO Enterprise (v2)] "
        "Langkah membuat Quote New Install pada environment Prod EBIS sebelum generate Order AO: "
        "1) Buka layar Quotes pada Siebel CRM 16 EBIS lalu buat record Quote baru bertipe New Install. "
        "2) Pilih pelanggan enterprise, lokasi instalasi (Service Account), dan tambahkan Line Item layanan. "
        "3) Lakukan Validate Price & Eligibility, isi nilai OTC dan MRC sesuai penawaran. "
        "4) Ajukan approval hingga status Quote Approved sebelum melanjutkan ke pembuatan Order AO."
    ),
    "ebis_modify_agreement": (
        "[EBIS | SOP Modify Agreement Layanan Aktif Enterprise (v2)] "
        "Prosedur Modify Agreement untuk perubahan layanan aktif pelanggan enterprise di Prod EBIS: "
        "1) Pastikan Asset pelanggan sudah berstatus Active pada S_ASSET dan terikat pada Agreement aktif. "
        "2) Buka menu Agreement -> pilih nomor Agreement aktif -> klik Modify Agreement untuk membuat Quote/Order perubahan. "
        "3) Sesuaikan parameter bandwidth, add-on, atau periode kontrak tanpa membuat Order AO New Install. "
        "4) Lakukan validasi kontrak dan submit Modify Order agar perubahan terekam di S_ORDER dan S_ASSET."
    ),
    "ebis_disconnect": (
        "[EBIS | SOP Disconnect / Terminasi Layanan EBIS (v1)] "
        "Prosedur Disconnect (pencabutan/terminasi) layanan aktif pelanggan enterprise pada Prod EBIS: "
        "1) Verifikasi surat permohonan terminasi dan pastikan Asset terkait berstatus Active pada S_ASSET. "
        "2) Pilih Asset yang akan dihentikan lalu klik Disconnect untuk membentuk Order tipe Disconnect. "
        "3) Pastikan tidak ada Order Modify atau Order AO yang masih Open pada Asset yang sama. "
        "4) Submit Disconnect Order dan verifikasi status menjadi Complete setelah billing berhenti."
    ),
    "ebis_late_input_sn": (
        "[EBIS | SOP Change Data Late Input SN (Serial Number) (v2)] "
        "Langkah triage kendala Change Data Late Input SN pada order NCX Prod EBIS: "
        "1) Identifikasi nomor Order dan Line Item pada S_ORDER_ITEM yang perangkatnya belum memiliki Serial Number (SN). "
        "2) Pastikan status provisioning berada pada tahap yang mengizinkan aksi Change Data untuk pengisian SN susulan. "
        "3) Validasi format Serial Number perangkat CPE dan pastikan SN belum terpakai di S_ASSET lain. "
        "4) Jalankan alur Change Data Late Input SN lalu verifikasi update atribut SN masuk ke integrasi EAI."
    ),
    "ebis_otc_termin": (
        "[EBIS | SOP Validasi Mismatch Total OTC vs Termin Value (v2)] "
        "Pengecekan validasi error 'Total OTC not same with Termin Value' saat proses order di Prod EBIS: "
        "1) Bandingkan nilai Total OTC (One Time Charge) pada Quote/Order Line Items dengan jumlah seluruh jadwal Termin Value. "
        "2) Periksa apakah ada diskon OTC, pembulatan desimal, atau baris termin yang belum di-recalculate. "
        "3) Pastikan total persentase termin sama dengan 100% dan nominal akumulasi Termin Value persis sama dengan Total OTC. "
        "4) Lakukan Recalculate / Validate kembali pada Quote sebelum submit Order AO."
    ),
    "ebis_business_scheme": (
        "[EBIS | SOP Pengaturan Business Scheme & Skema Komersial (v1)] "
        "Panduan pemilihan Business Scheme pada transaksi enterprise Prod EBIS: "
        "1) Tentukan skema komersial (OTC+MRC, Revenue Sharing, atau Bundling) pada tab Business Scheme di Quote. "
        "2) Pastikan LOV Business Scheme sesuai dengan kategori produk dan persetujuan komersial. "
        "3) Periksa kecocokan kontrak multi-tahun dan mapping akun billing sebelum approval komersial. "
        "Catatan: Business Scheme mengatur jenis skema komersial, berbeda dari validasi penjumlahan Total OTC vs Termin Value."
    ),
    "ebis_https_ohs_handover": (
        "[EBIS | SOP Handover Sertifikat HTTPS OHS & Error SBL-COM-00036 (v2)] "
        "Verifikasi error SBL-COM-00036 setelah handover sertifikat HTTPS pada Oracle HTTP Server (OHS) Prod EBIS: "
        "1) Periksa konfigurasi ssl.conf pada instance OHS (<OHS_INSTANCE>/config/fmwconfig/components/OHS/) untuk memastikan path wallet/keystore menunjuk sertifikat baru. "
        "2) Jalankan perintah advisory manual oleh Engineer: `keytool -list -v -keystore <KEYSTORE_PATH> -alias <ALIAS_NAME>` guna memeriksa tanggal kedaluwarsa dan rantai CA. "
        "3) Cek log OHS (`console~OHS~1.log`) dan SWSE (`<VIRTUAL_HOST>.log`) pada jendela waktu terjadinya SBL-COM-00036. "
        "4) Pastikan sertifikat intermediate/root terpasang lengkap dan restart layanan OHS secara manual pada jendela pemeliharaan."
    ),
    "ebis_stuck_provisioning": (
        "[EBIS | SOP Triage Order EBIS Stuck di Provisioning NCX (v2)] "
        "Langkah pengecekan awal order EBIS berstatus stuck di provisioning NCX Prod: "
        "1) Cek STATUS_CD order pada S_ORDER dan status tiap baris pada S_ORDER_ITEM (apakah In Progress atau Pending). "
        "2) Telusuri jejak instans workflow pada S_WFA_INST_LOG berdasarkan PROC_INST_ID untuk melihat step yang berhenti atau error. "
        "3) Periksa status komponen EAIObjMgr_enu dan WfProcMgr melalui `srvrmgr` secara manual oleh Engineer. "
        "4) Jika ditemukan error validasi data seperti ORA-01403 atau SBL-DAT-00225, catat pesan galat lengkap sebelum eskalasi."
    ),
    "ebis_sbl_dat_00225_ora_01403": (
        "[EBIS | SOP Triage Error Validasi SBL-DAT-00225 & ORA-01403 pada Order Siebel (v1)] "
        "Penanganan error SBL-DAT-00225 (required field missing / validation failed) dan ORA-01403 (no data found) di Prod EBIS: "
        "1) Identifikasi field wajib yang kosong pada pesan SBL-DAT-00225 (misalnya Quote Number, Account, atau LOV wajib). "
        "2) Untuk ORA-01403, periksa relasi ROW_ID antara S_ORDER, S_ORDER_ITEM, dan referensi produk di S_PROD_INT (baca-saja manual oleh Engineer). "
        "3) Pastikan nilai LOV aktif pada repositori Siebel dan tidak ada baris referensi yang terhapus/mismatch. "
        "4) Lengkapi field wajib di layar Siebel lalu ulangi validasi order tanpa melakukan UPDATE langsung ke database."
    ),
    # --- RETAIL SOPs ---
    "retail_modify_order": (
        "[RETAIL | SOP Modify Order Layanan Pelanggan Ritel (v2)] "
        "Langkah melakukan Modify Order layanan pelanggan perorangan pada environment Prod RETAIL: "
        "1) Cari akun pelanggan ritel dan verifikasi Asset aktif pada kanal toko/ritel. "
        "2) Pilih jenis perubahan paket (upgrade kecepatan, tambah add-on, atau pindah alamat) melalui menu Modify Order RETAIL. "
        "3) Validasi kelayakan teknis perangkat ritel dan pastikan tidak ada order aktif lain yang menggantung. "
        "4) Submit Modify Order RETAIL dan pantau status hingga aktivasi selesai."
    ),
    "retail_aktivasi_gagal": (
        "[RETAIL | SOP Triage Gagal Aktivasi & Validasi Data Pelanggan Ritel (v2)] "
        "Langkah pengecekan saat order layanan pelanggan ritel gagal aktivasi dengan error validasi data di Prod RETAIL: "
        "1) Periksa kelengkapan profil kontak pelanggan ritel (identitas, alamat instalasi, dan nomor layanan) pada S_CONTACT dan S_ORDER. "
        "2) Verifikasi status ketersediaan port/jaringan ritel serta kesesuaian paket produk di S_ORDER_ITEM. "
        "3) Cek pesan galat aktivasi di log workflow provisioning RETAIL dan pastikan tidak ada duplikasi order. "
        "4) Lakukan perbaikan data pelanggan pada aplikasi Siebel RETAIL lalu lakukan re-submit aktivasi."
    ),
    "retail_sr_myir": (
        "[RETAIL | SOP Triage Tiket Service Request (SR) Antrean MYIR Tertahan (v2)] "
        "Panduan triage tiket Service Request (SR) pada antrean MYIR (My Inbox Request) yang tidak berpindah status di Prod RETAIL: "
        "1) Periksa kepemilikan tiket (OWNER_EMP_ID) dan STATUS_CD pada S_SRV_REQ serta aktivitas terkait pada S_EVT_ACT. "
        "2) Verifikasi apakah Workflow Monitor Agent dan aturan eskalasi pada S_ESCL_STATE berjalan normal. "
        "3) Cek apakah ada field wajib penyelesaian SR di applet MYIR yang belum diisi oleh agent ritel. "
        "4) Eskalasi ke tim operasional RETAIL bila antrean MYIR masih tertahan setelah validasi status."
    ),
    # --- WIBS SOPs ---
    "wibs_order_sync": (
        "[WIBS | SOP Triage Kendala Sinkronisasi Order Wholesale di Siebel NCX (v2)] "
        "Panduan triage kendala sinkronisasi order segmen WIBS (wholesale dan institusi) di Prod WIBS: "
        "1) Periksa status order wholesale pada S_ORDER dan status pesan integrasi EAI (EAIObjMgr_enu) menuju sistem downstream. "
        "2) Validasi payload Integration Object (IO) dan amplop pesan XML Siebel Message (SMI) untuk order WIBS terkait. "
        "3) Periksa jejak S_WFA_INST_LOG dan S_DOCK_TXN_LOG guna mengidentifikasi kegagalan sinkronisasi antar sistem. "
        "4) Lakukan eskalasi ke tim integrasi WIBS dengan melampirkan ORDER_NUM, ROW_ID, dan stempel waktu kejadian."
    ),
    "wibs_service_contract_billing": (
        "[WIBS | SOP Pengecekan Service Contract (SC) & Akun Korporat Billing Wholesale (v2)] "
        "Pengecekan Service Contract (SC) dan akun korporat ketika validasi billing wholesale gagal di Prod WIBS: "
        "1) Verifikasi masa berlaku Service Contract (SC) pada akun korporat WIBS serta kesesuaian aset yang dinaungi kontrak. "
        "2) Pastikan relasi Billing Account, S_ORG_EXT, dan tarif kontrak wholesale sudah berstatus Active dan tervalidasi. "
        "3) Periksa apakah terdapat ketidaksesuaian periode tagihan atau atribut kontrak sebelum mengirim ulang ke billing. "
        "4) Dokumentasikan temuan SC dan nomor kontrak untuk handover ke tim operasional shift berikutnya."
    ),
    "wibs_capacity_approval": (
        "[WIBS | SOP Order Perubahan Kapasitas Wholesale Tertahan di Tahap Approval (v2)] "
        "Langkah pemeriksaan saat order perubahan kapasitas layanan wholesale tertahan pada tahap approval di Prod WIBS: "
        "1) Cek status approval workflow pada S_WFA_INST_LOG dan posisi approver yang terpetakan pada S_POSTN. "
        "2) Pastikan dokumen pendukung perubahan kapasitas (upgrade/downgrade bandwidth wholesale) dan Service Contract sudah lengkap. "
        "3) Verifikasi tidak ada aturan eskalasi yang gagal pada S_ESCL_STATE atau antrean approval yang kosong pemiliknya. "
        "4) Koordinasikan dengan approver WIBS terkait dan catat status approval pada catatan handover."
    ),
    # --- GENERAL / Domain Pack ---
    "general_eskalasi_advisory": (
        "[GENERAL | SOP Alur Eskalasi MO NCX & Batasan Advisory-Only (ADR-002)] "
        "Alur eskalasi umum penanganan kendala MO NCX dan batasan sistem triage: "
        "1) Asisten triage beroperasi 100% dalam mode advisory-only (Zero Direct DB / Zero Production Execution, ADR-002). "
        "2) Asisten tidak pernah mengeksekusi query SQL (SELECT/INSERT/UPDATE/DELETE/DROP) ke Oracle 12c maupun SSH/srvrmgr ke server Siebel 16 produksi. "
        "3) Setiap perintah diagnostik yang disajikan hanya referensi baca-saja untuk disalin dan dijalankan manual oleh Engineer pada jendela pemeliharaan. "
        "4) Jika kendala melampaui SOP L1/L2, lakukan eskalasi terstruktur dengan menyertakan segmen, nomor order/SR, pesan galat, dan waktu kejadian."
    ),
    "general_siebel_glossary_aom_bc_lov": (
        "[GENERAL | Glosarium NCX — Peran AOM, Business Component (BC), dan LOV (v1)] "
        "Definisi komponen inti repositori Siebel 16 NCX dalam domain pack: "
        "- AOM (Application Object Manager): proses server yang melayani sesi pengguna untuk satu aplikasi (misalnya eCommunicationsObjMgr_enu untuk aplikasi industri Communications/Telco, bukan kanal email). "
        "- BC (Business Component): lapisan logika yang memetakan satu tabel atau join SQL ke objek bisnis di dalam Business Object (BO). "
        "- LOV (List of Values): daftar pilihan tervalidasi untuk sebuah field (termasuk daftar otoritatif kode STATUS_CD pesanan)."
    ),
    "general_siebel_components_runtime": (
        "[GENERAL | Komponen Siebel 16 — eCommunicationsObjMgr_enu, EAIObjMgr_enu, WfProcMgr, OHS/SWSE (v1)] "
        "Peta komponen server Siebel CRM 16 dan pola pemeriksaannya: "
        "- Gateway Name Server menyimpan profil koneksi; Enterprise Server menjalankan konfigurasi enterprise. "
        "- EAIObjMgr_enu memproses integrasi berbasis pesan; WfProcMgr menjalankan Workflow Process; Workflow Monitor Agent memantau aturan waktu; CommOutboundMgr menangani surat elektronik/notifikasi. "
        "- Oracle HTTP Server (OHS) dan SWSE melayani lapisan web di depan AOM. "
        "- Pemeriksaan status komponen dilakukan manual oleh Engineer lewat `srvrmgr` (`list comp <COMPONENT_ALIAS>`, `list tasks for comp <COMPONENT_ALIAS>`)."
    ),
    "general_oracle12c_schema": (
        "[GENERAL | Katalog Skema Oracle 12c untuk Siebel — Baca-Saja (v1)] "
        "Struktur tabel standar Siebel di Oracle 12c untuk penelusuran tiket (advisory baca-saja): "
        "- Master pelanggan: S_PARTY (induk organisasi/kontak/pengguna), S_ORG_EXT (organisasi/korporat), S_CONTACT (kontak perorangan), S_USER, S_POSTN. "
        "- Transaksi layanan: S_ORDER (pesanan, kunci ROW_ID), S_ORDER_ITEM (baris pesanan, ORDER_ID -> S_ORDER.ROW_ID), S_ASSET (aset terpasang), S_SRV_REQ (tiket SR), S_EVT_ACT (aktivitas). "
        "- Workflow & integrasi: S_WF_PROC_DEFN, S_WFA_INST_LOG (jejak instans workflow), S_DOCK_TXN_LOG, S_ESCL_STATE. "
        "- Tabel berpola CX_* adalah tabel ekstensi custom; jangan menebak kolomnya tanpa katalog lokal."
    ),
    "general_reference_templates": (
        "[GENERAL | Template Referensi Terverifikasi — srvrmgr, keytool, & SELECT Baca-Saja (v1)] "
        "Kumpulan template referensi non-eksekusi untuk disalin dan dijalankan manual oleh Engineer: "
        "- Cek komponen Siebel: srvrmgr /g <GATEWAY_ALIAS> /e <ENTERPRISE_ALIAS> /s <SERVER_ALIAS> /u <USER_ALIAS> /p <REDACTED_PASS> lalu list comp <COMPONENT_ALIAS>. "
        "- Cek sertifikat OHS: `keytool -list -v -keystore <KEYSTORE_PATH> -alias <ALIAS_NAME>`. "
        "- Cek tiket & pesanan (baca-saja): `SELECT ROW_ID, SR_NUM, STATUS_CD, OWNER_EMP_ID FROM S_SRV_REQ WHERE SR_NUM = '<SR_NUM>';` dan `SELECT ROW_ID, ORDER_NUM, STATUS_CD FROM S_ORDER WHERE ORDER_NUM = '<ORDER_NUM>';`. "
        "- Seluruh placeholder wajib diganti sebelum eksekusi manual di jendela pemeliharaan."
    ),
    "general_oos_sop_gap_policy": (
        "[GENERAL | Kebijakan Out-of-Scope (OOS) & SOP-Gap MO NCX (v1)] "
        "Aturan penanganan pertanyaan di luar ruang lingkup operasional MO NCX (Out-of-Scope / OOS): "
        "Pertanyaan non-operasional NCX seperti administrasi HR, pengajuan cuti tahunan karyawan, klaim reimburse kacamata/kesehatan, cetak slip gaji bulanan, atau langganan parkir gedung TIDAK memiliki SOP internal MO NCX. "
        "Sistem wajib menyatakan secara jujur bahwa tidak ada SOP internal yang cocok (`NO SOP MATCH` / `SOP-Gap`) dan mengarahkan pengguna ke portal HR atau unit terkait tanpa mengarang langkah operasional."
    ),
    # --- Pure OOS distractor passages (used as hard negatives for MO NCX queries) ---
    "oos_hr_cuti_reimburse": (
        "[NON-NCX / HR PORTAL — OUT OF SCOPE] "
        "Panduan umum administrasi HR internal: pengajuan cuti tahunan karyawan, izin sakit, "
        "dan klaim reimbursement kacamata atau rawat jalan dilakukan melalui portal HRD perusahaan dengan melampirkan bukti kwitansi dan persetujuan atasan langsung."
    ),
    "oos_hr_slip_gaji_parkir": (
        "[NON-NCX / GA & PAYROLL — OUT OF SCOPE] "
        "Informasi fasilitas pegawai non-operasional: pencetakan slip gaji bulanan pegawai tersedia pada menu Payroll Self-Service, "
        "sedangkan pendaftaran parkir langganan gedung dan kartu akses kantor diajukan ke bagian General Affairs (GA)."
    ),
}


# Keys denote collision topics only. Each entry is an independent synthetic
# desk guide, including the documents used exclusively as hard negatives.
EVAL_PASSAGES = {
    "ebis_order_ao": "[EBIS | Serah terima instalasi] Dari Quote Approved pilih pembuatan Order AO. Cocokkan lokasi pemasangan dengan layanan baru pada baris aktivasi sebelum menyerahkan pesanan.",
    "ebis_modify_agreement": "[EBIS | Revisi kontrak] Untuk perubahan paket pelanggan aktif, buka Modify Agreement dari kontrak berjalan. Periksa masa berlaku revisi dan perbedaan tarif dengan kontrak induk.",
    "ebis_disconnect": "[EBIS | Penutupan akses] Cocokkan layanan yang hendak dihentikan dengan aset Active di S_ASSET. Ajukan Disconnect dengan tanggal terminasi yang disepakati.",
    "ebis_quote_new_install": "[EBIS | Penawaran lokasi baru] Mulai Quote New Install dengan alamat instalasi dan produk enterprise. Periksa rincian biaya lalu kirim penawaran untuk persetujuan.",
    "ebis_late_input_sn": "[EBIS | Rekonsiliasi perangkat] Sesudah perangkat diterima, cari baris order tanpa nomor seri. Gunakan Change Data untuk Late Input SN dan cocokkan hasilnya dengan label perangkat.",
    "ebis_otc_termin": "[EBIS | Audit cicilan] Jika Quote gagal validasi, jumlahkan Termin Value pada seluruh tahap pembayaran. Selisih terhadap Total OTC harus ditelusuri per tahap.",
    "ebis_business_scheme": "[EBIS | Konfigurasi tarif] Buka Business Scheme untuk memeriksa apakah penawaran memakai Bundling atau kombinasi biaya sekali bayar OTC dan biaya bulanan MRC.",
    "ebis_https_ohs_handover": "[EBIS | Pemeriksaan TLS] Saat SBL-COM-00036 muncul setelah rotasi sertifikat, cocokkan chain keystore layanan dengan ssl.conf dan waktu kegagalan handshake pada log OHS.",
    "ebis_stuck_provisioning": "[EBIS | Antrean aktivasi] Untuk provisioning tertahan, bandingkan waktu pengiriman permintaan dengan balasan terakhir dari sistem tujuan dan sertakan tahap yang belum selesai.",
    "ebis_sbl_dat_00225_ora_01403": "[EBIS | Formulir pesanan] Bedakan SBL-DAT-00225 pada field wajib yang kosong dari ORA-01403 saat referensi tidak ditemukan. Catat nama field dan tahap validasi.",
    "retail_modify_order": "[RETAIL | Penggantian paket] Buka layanan perorangan dari daftar aset lalu gunakan Modify Order. Pastikan produk pengganti sesuai dengan nomor layanan yang dipilih.",
    "retail_aktivasi_gagal": "[RETAIL | Koreksi data aktivasi] Telusuri pesan validasi pada order ritel yang gagal aktivasi. Cocokkan kolom akun yang ditandai dengan data pada formulir pesanan.",
    "retail_sr_myir": "[RETAIL | Umur tiket] Untuk SR yang tertahan di MYIR, bandingkan waktu pembaruan terakhir dengan riwayat perpindahan antrean dan identifikasi tim penerima.",
    "wibs_order_sync": "[WIBS | Rekonsiliasi wholesale] Pada kegagalan sinkronisasi order, pasangkan ID korelasi EAI dengan Siebel Message atau SMI. Tandai pesan tanpa balasan.",
    "wibs_service_contract_billing": "[WIBS | Rekonsiliasi tagihan] Periksa periode aktif Service Contract atau SC dan relasi akun korporat dengan akun billing saat validasi tarif wholesale ditolak.",
    "wibs_capacity_approval": "[WIBS | Persetujuan kapasitas] Bila penambahan bandwidth tertunda, cocokkan posisi pemeriksa S_POSTN dengan jalur approval perubahan kapasitas wholesale.",
    "general_eskalasi_advisory": "[GENERAL | Batas bantuan] Mode advisory Zero Direct DB hanya menyediakan panduan manual. Alihkan permintaan tindakan operasional kepada engineer berwenang melalui tiket eskalasi.",
    "general_siebel_components_runtime": "[GENERAL | Pemetaan proses] Pisahkan gangguan Object Manager dari kerja latar belakang Workflow Process Manager melalui nama komponen dan waktu insiden.",
    "general_oracle12c_schema": "[GENERAL | Kamus Oracle 12c] Pada Siebel, S_ORDER memuat induk pesanan, S_ORDER_ITEM rinciannya, S_SRV_REQ tiket dan S_WFA_INST_LOG jejak workflow. Konfirmasi tabel CX_* dengan pemilik skema.",
    "general_oos_sop_gap_policy": "[GENERAL | Penyaringan permintaan] Administrasi pegawai, tunjangan kesehatan dan fasilitas kantor berada di luar cakupan MO NCX. Nyatakan SOP gap dan arahkan ke unit terkait tanpa mengarang langkah.",
    "oos_hr_cuti_reimburse": "[GENERAL | Layanan SDM] Pisahkan permintaan cuti dan reimburse kesehatan ke antrean HR dari antrean gangguan teknis.",
    "oos_hr_slip_gaji_parkir": "[GENERAL | Layanan kantor] Pertanyaan slip gaji ditangani penggajian, sementara kartu parkir merupakan urusan bagian umum.",
}


def _make_triplet(
    query: str,
    pos_keys: list[str],
    neg_keys: list[str],
    segment: str,
    category: str,
    *,
    passages: dict[str, str] = PASSAGES,
) -> dict[str, Any]:
    if segment not in VALID_SEGMENTS:
        raise ValueError(f"Invalid segment: {segment}")
    pos_set = set(pos_keys)
    neg_set = set(neg_keys)
    if not pos_set:
        raise ValueError(f"Empty pos_keys for query: {query}")
    if not neg_set:
        raise ValueError(f"Empty neg_keys for query: {query}")
    overlap = pos_set & neg_set
    if overlap:
        raise ValueError(f"Overlap between pos and neg keys {overlap} for query: {query}")

    cleaned_query = validate_clean_text(scrub_text(query), f"query:{category}")
    pos_texts = [
        validate_clean_text(scrub_text(passages[k]), f"pos:{k}") for k in pos_keys
    ]
    neg_texts = [
        validate_clean_text(scrub_text(passages[k]), f"neg:{k}") for k in neg_keys
    ]
    return {
        "query": cleaned_query,
        "pos": pos_texts,
        "neg": neg_texts,
        "segment": segment,
        "category": category,
    }


def _build_all_triplets() -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    """
    Build deterministic, strictly disjoint train (>= 60) and eval (>= 15) triplet sets.
    Every collision group is represented in BOTH train and eval with distinct phrasings.
    """
    train: list[dict[str, Any]] = [
        # =====================================================================
        # 1. Order AO vs Modify Agreement / Disconnect (EBIS collision group)
        # =====================================================================
        _make_triplet(
            "Bagaimana cara membuat Order AO pada environment Prod untuk segmen EBIS sesuai SOP?",
            ["ebis_order_ao"],
            ["ebis_modify_agreement", "ebis_disconnect", "retail_modify_order", "oos_hr_cuti_reimburse"],
            "EBIS",
            "collision_order_ao_vs_modify_disconnect",
        ),
        _make_triplet(
            "Langkah generate Activation Order (QAO) baru dari Quote Approved di Siebel NCX Prod EBIS.",
            ["ebis_order_ao"],
            ["ebis_modify_agreement", "ebis_disconnect", "ebis_late_input_sn", "wibs_order_sync"],
            "EBIS",
            "collision_order_ao_vs_modify_disconnect",
        ),
        _make_triplet(
            "Order AO untuk aktivasi layanan baru pelanggan enterprise EBIS dibuat lewat menu apa dan syaratnya apa?",
            ["ebis_order_ao"],
            ["ebis_modify_agreement", "ebis_disconnect", "ebis_business_scheme", "retail_aktivasi_gagal"],
            "EBIS",
            "collision_order_ao_vs_modify_disconnect",
        ),
        _make_triplet(
            "Di Prod EBIS, setelah Quote New Install berstatus Approved, bagaimana submit Order AO sampai masuk provisioning?",
            ["ebis_order_ao"],
            ["ebis_modify_agreement", "ebis_disconnect", "ebis_otc_termin", "wibs_capacity_approval"],
            "EBIS",
            "collision_order_ao_vs_modify_disconnect",
        ),
        _make_triplet(
            "Di environment Prod EBIS, bagaimana prosedur Modify Agreement untuk perubahan layanan aktif pelanggan enterprise?",
            ["ebis_modify_agreement"],
            ["ebis_order_ao", "ebis_disconnect", "retail_modify_order", "wibs_service_contract_billing"],
            "EBIS",
            "collision_order_ao_vs_modify_disconnect",
        ),
        _make_triplet(
            "Pelanggan enterprise EBIS ingin upgrade bandwidth dan tambah add-on pada layanan yang sudah Active, bagaimana langkah Modify Agreement?",
            ["ebis_modify_agreement"],
            ["ebis_order_ao", "ebis_disconnect", "wibs_capacity_approval", "retail_modify_order"],
            "EBIS",
            "collision_order_ao_vs_modify_disconnect",
        ),
        _make_triplet(
            "Bagaimana cara mengubah parameter kontrak layanan enterprise aktif di Siebel EBIS tanpa membuat Order AO baru?",
            ["ebis_modify_agreement"],
            ["ebis_order_ao", "ebis_disconnect", "ebis_quote_new_install", "ebis_business_scheme"],
            "EBIS",
            "collision_order_ao_vs_modify_disconnect",
        ),
        _make_triplet(
            "Di Prod EBIS, bagaimana prosedur Disconnect atau pencabutan layanan aktif pelanggan enterprise sesuai SOP?",
            ["ebis_disconnect"],
            ["ebis_order_ao", "ebis_modify_agreement", "retail_modify_order", "oos_hr_cuti_reimburse"],
            "EBIS",
            "collision_order_ao_vs_modify_disconnect",
        ),
        _make_triplet(
            "Pelanggan korporat EBIS mengajukan terminasi layanan aktif pada S_ASSET, langkah membuat Disconnect Order bagaimana?",
            ["ebis_disconnect"],
            ["ebis_order_ao", "ebis_modify_agreement", "ebis_late_input_sn", "wibs_service_contract_billing"],
            "EBIS",
            "collision_order_ao_vs_modify_disconnect",
        ),
        _make_triplet(
            "Apa syarat sebelum submit Disconnect Order di Prod EBIS agar tidak bentrok dengan Order AO atau Modify yang masih Open?",
            ["ebis_disconnect"],
            ["ebis_order_ao", "ebis_modify_agreement", "ebis_stuck_provisioning", "wibs_order_sync"],
            "EBIS",
            "collision_order_ao_vs_modify_disconnect",
        ),
        # =====================================================================
        # 2. Quote New Install (incl. typo `qoute`) vs Late Input SN
        # =====================================================================
        _make_triplet(
            "jika buat qoute new install di Prod EBIS bagaimana langkahnya sesuai SOP?",
            ["ebis_quote_new_install"],
            ["ebis_late_input_sn", "ebis_disconnect", "ebis_modify_agreement", "retail_aktivasi_gagal"],
            "EBIS",
            "collision_quote_new_install_vs_late_sn",
        ),
        _make_triplet(
            "Di environment Prod EBIS, bagaimana langkah buat qoute new instal untuk Order AO sesuai SOP?",
            ["ebis_quote_new_install", "ebis_order_ao"],
            ["ebis_late_input_sn", "ebis_disconnect", "ebis_modify_agreement", "oos_hr_cuti_reimburse"],
            "EBIS",
            "collision_quote_new_install_vs_late_sn",
        ),
        _make_triplet(
            "Cara bikin Quote New Install enterprise di Siebel CRM 16 EBIS mulai dari pilih Service Account sampai Validate Price.",
            ["ebis_quote_new_install"],
            ["ebis_late_input_sn", "ebis_otc_termin", "ebis_business_scheme", "ebis_disconnect"],
            "EBIS",
            "collision_quote_new_install_vs_late_sn",
        ),
        _make_triplet(
            "Tolong panduan buat qoute baru new install EBIS sebelum approval dan generate Order AO.",
            ["ebis_quote_new_install"],
            ["ebis_late_input_sn", "ebis_modify_agreement", "ebis_disconnect", "wibs_order_sync"],
            "EBIS",
            "collision_quote_new_install_vs_late_sn",
        ),
        _make_triplet(
            "Di environment Prod EBIS, terjadi kendala Change Data Late Input SN pada order NCX. Apa langkah triage sesuai SOP?",
            ["ebis_late_input_sn"],
            ["ebis_quote_new_install", "ebis_order_ao", "ebis_modify_agreement", "retail_aktivasi_gagal"],
            "EBIS",
            "collision_quote_new_install_vs_late_sn",
        ),
        _make_triplet(
            "Perangkat CPE pada S_ORDER_ITEM belum ada Serial Number-nya saat provisioning EBIS, bagaimana alur Change Data Late Input SN?",
            ["ebis_late_input_sn"],
            ["ebis_quote_new_install", "ebis_order_ao", "ebis_disconnect", "ebis_otc_termin"],
            "EBIS",
            "collision_quote_new_install_vs_late_sn",
        ),
        _make_triplet(
            "Di Prod EBIS, bagaimana penanganan changge data late input SN agar Serial Number perangkat tersinkron ke EAI?",
            ["ebis_late_input_sn"],
            ["ebis_quote_new_install", "ebis_modify_agreement", "wibs_order_sync", "oos_hr_cuti_reimburse"],
            "EBIS",
            "collision_quote_new_install_vs_late_sn",
        ),
        _make_triplet(
            "Order EBIS membutuhkan pengisian Serial Number susulan karena terlambat input SN perangkat, apa pengecekan pada S_ASSET?",
            ["ebis_late_input_sn"],
            ["ebis_quote_new_install", "ebis_order_ao", "ebis_business_scheme", "retail_sr_myir"],
            "EBIS",
            "collision_quote_new_install_vs_late_sn",
        ),
        # =====================================================================
        # 3. Total OTC vs Termin Value vs Business Scheme
        # =====================================================================
        _make_triplet(
            "Di Prod EBIS, muncul validasi mismatch antara Total OTC dan Termin Value saat proses order. Bagaimana pengecekan sesuai SOP?",
            ["ebis_otc_termin"],
            ["ebis_business_scheme", "ebis_quote_new_install", "ebis_order_ao", "wibs_service_contract_billing"],
            "EBIS",
            "collision_otc_termin_vs_business_scheme",
        ),
        _make_triplet(
            "kalau error Total OTC not same with Termin Value di Prod EBIS bagaimana cara perbaikannya?",
            ["ebis_otc_termin"],
            ["ebis_business_scheme", "ebis_late_input_sn", "ebis_modify_agreement", "oos_hr_slip_gaji_parkir"],
            "EBIS",
            "collision_otc_termin_vs_business_scheme",
        ),
        _make_triplet(
            "Persentase jadwal termin tidak sama dengan 100% sehingga Total OTC tidak cocok dengan akumulasi Termin Value pada Quote EBIS.",
            ["ebis_otc_termin"],
            ["ebis_business_scheme", "ebis_quote_new_install", "ebis_disconnect", "retail_aktivasi_gagal"],
            "EBIS",
            "collision_otc_termin_vs_business_scheme",
        ),
        _make_triplet(
            "Bagaimana cek pembulatan desimal atau diskon One Time Charge yang memicu validasi Total OTC vs Termin Value gagal?",
            ["ebis_otc_termin"],
            ["ebis_business_scheme", "ebis_sbl_dat_00225_ora_01403", "ebis_order_ao", "wibs_service_contract_billing"],
            "EBIS",
            "collision_otc_termin_vs_business_scheme",
        ),
        _make_triplet(
            "Bagaimana panduan memilih Business Scheme (OTC+MRC, Revenue Sharing, atau Bundling) pada Quote enterprise Prod EBIS?",
            ["ebis_business_scheme"],
            ["ebis_otc_termin", "ebis_quote_new_install", "ebis_modify_agreement", "wibs_service_contract_billing"],
            "EBIS",
            "collision_otc_termin_vs_business_scheme",
        ),
        _make_triplet(
            "Di Prod EBIS, bagaimana pengecekan LOV Business Scheme dan kesesuaian skema komersial sebelum approval?",
            ["ebis_business_scheme"],
            ["ebis_otc_termin", "ebis_order_ao", "ebis_late_input_sn", "general_siebel_glossary_aom_bc_lov"],
            "EBIS",
            "collision_otc_termin_vs_business_scheme",
        ),
        _make_triplet(
            "Apa perbedaan pengaturan tab Business Scheme pada Quote EBIS dengan validasi jadwal termin pembayaran?",
            ["ebis_business_scheme"],
            ["ebis_otc_termin", "ebis_disconnect", "ebis_modify_agreement", "oos_hr_cuti_reimburse"],
            "EBIS",
            "collision_otc_termin_vs_business_scheme",
        ),
        # =====================================================================
        # 4. RETAIL vs EBIS vs WIBS cross-segment hard negatives
        # =====================================================================
        _make_triplet(
            "Di environment Prod RETAIL, bagaimana langkah melakukan Modify Order layanan pelanggan ritel sesuai SOP?",
            ["retail_modify_order"],
            ["ebis_modify_agreement", "wibs_capacity_approval", "ebis_order_ao", "oos_hr_cuti_reimburse"],
            "RETAIL",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        _make_triplet(
            "Pelanggan perorangan kanal toko di Prod RETAIL ingin upgrade kecepatan paket dan tambah add-on lewat Modify Order.",
            ["retail_modify_order"],
            ["ebis_modify_agreement", "wibs_capacity_approval", "ebis_quote_new_install", "wibs_order_sync"],
            "RETAIL",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        _make_triplet(
            "Di environment Prod RETAIL, bagaimana cara modif order untuk permintaan layanan pelanggan ritel sesuai SOP?",
            ["retail_modify_order"],
            ["ebis_modify_agreement", "ebis_disconnect", "wibs_service_contract_billing", "retail_sr_myir"],
            "RETAIL",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        _make_triplet(
            "Di Prod RETAIL, order layanan gagal aktivasi dengan error validasi data pelanggan. Apa langkah pengecekan sesuai SOP?",
            ["retail_aktivasi_gagal"],
            ["ebis_sbl_dat_00225_ora_01403", "ebis_order_ao", "wibs_order_sync", "ebis_stuck_provisioning"],
            "RETAIL",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        _make_triplet(
            "Order pelanggan ritel gagal aktivasi karena alamat instalasi dan data S_CONTACT tidak valid di Prod RETAIL.",
            ["retail_aktivasi_gagal"],
            ["ebis_stuck_provisioning", "wibs_service_contract_billing", "ebis_late_input_sn", "oos_hr_slip_gaji_parkir"],
            "RETAIL",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        _make_triplet(
            "Di environment Prod RETAIL, tiket Service Request (SR) pada antrean MYIR tidak berpindah status. Bagaimana panduan triage sesuai SOP?",
            ["retail_sr_myir"],
            ["wibs_capacity_approval", "ebis_stuck_provisioning", "wibs_order_sync", "ebis_modify_agreement"],
            "RETAIL",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        _make_triplet(
            "Antrean My Inbox Request (MYIR) milik agent ritel menahan tiket SR di S_SRV_REQ, bagaimana cek OWNER_EMP_ID dan S_ESCL_STATE?",
            ["retail_sr_myir"],
            ["wibs_service_contract_billing", "ebis_sbl_dat_00225_ora_01403", "wibs_capacity_approval", "oos_hr_cuti_reimburse"],
            "RETAIL",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        _make_triplet(
            "Di environment Prod WIBS, permintaan order mengalami kendala sinkronisasi di Siebel NCX. Mohon panduan triage sesuai SOP.",
            ["wibs_order_sync"],
            ["ebis_stuck_provisioning", "retail_aktivasi_gagal", "retail_sr_myir", "ebis_order_ao"],
            "WIBS",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        _make_triplet(
            "Order wholesale WIBS gagal terkirim ke sistem downstream melalui EAIObjMgr_enu dan Siebel Message (SMI), apa langkah ceknya?",
            ["wibs_order_sync"],
            ["ebis_stuck_provisioning", "retail_modify_order", "ebis_late_input_sn", "retail_sr_myir"],
            "WIBS",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        _make_triplet(
            "Di Prod WIBS, bagaimana pengecekan Service Contract (SC) dan akun korporat ketika validasi billing wholesale gagal?",
            ["wibs_service_contract_billing"],
            ["ebis_modify_agreement", "ebis_otc_termin", "retail_aktivasi_gagal", "retail_sr_myir"],
            "WIBS",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        _make_triplet(
            "Validasi billing wholesale WIBS ditolak karena masa berlaku Service Contract (SC) dan tarif korporat di S_ORG_EXT tidak sesuai.",
            ["wibs_service_contract_billing"],
            ["ebis_business_scheme", "ebis_otc_termin", "retail_modify_order", "oos_hr_slip_gaji_parkir"],
            "WIBS",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        _make_triplet(
            "Di environment Prod WIBS, order perubahan kapasitas layanan wholesale tertahan pada tahap approval. Langkah apa yang perlu diperiksa sesuai SOP?",
            ["wibs_capacity_approval"],
            ["ebis_modify_agreement", "retail_modify_order", "retail_sr_myir", "ebis_order_ao"],
            "WIBS",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        _make_triplet(
            "Upgrade bandwidth wholesale WIBS menggantung di antrean approver S_POSTN dan S_WFA_INST_LOG, bagaimana verifikasi sesuai SOP?",
            ["wibs_capacity_approval"],
            ["ebis_stuck_provisioning", "retail_sr_myir", "ebis_modify_agreement", "oos_hr_cuti_reimburse"],
            "WIBS",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        # =====================================================================
        # 5. EBIS Technical Errors (OHS SBL-COM-00036, Stuck Prov, SBL-DAT-00225 / ORA-01403)
        # =====================================================================
        _make_triplet(
            "Di environment Prod EBIS, muncul error SBL-COM-00036 setelah handover sertifikat HTTPS OHS. Bagaimana langkah verifikasi keystore dan ssl.conf sesuai SOP?",
            ["ebis_https_ohs_handover"],
            ["ebis_stuck_provisioning", "ebis_sbl_dat_00225_ora_01403", "general_oracle12c_schema", "oos_hr_cuti_reimburse"],
            "EBIS",
            "ebis_technical_triage",
        ),
        _make_triplet(
            "Setelah peremajaan sertifikat SSL di Oracle HTTP Server EBIS muncul SBL-COM-00036, bagaimana cek keytool keystore dan console~OHS~1.log?",
            ["ebis_https_ohs_handover"],
            ["ebis_order_ao", "wibs_order_sync", "retail_sr_myir", "general_oracle12c_schema"],
            "EBIS",
            "ebis_technical_triage",
        ),
        _make_triplet(
            "Di environment Prod, order EBIS berstatus stuck di provisioning NCX. Mohon langkah pengecekan awal sesuai SOP.",
            ["ebis_stuck_provisioning"],
            ["wibs_order_sync", "retail_sr_myir", "ebis_disconnect", "ebis_https_ohs_handover"],
            "EBIS",
            "ebis_technical_triage",
        ),
        _make_triplet(
            "Order enterprise EBIS tertahan In Progress di S_ORDER dan workflow S_WFA_INST_LOG tidak lanjut ke provisioning.",
            ["ebis_stuck_provisioning"],
            ["wibs_capacity_approval", "retail_aktivasi_gagal", "ebis_quote_new_install", "ebis_otc_termin"],
            "EBIS",
            "ebis_technical_triage",
        ),
        _make_triplet(
            "Muncul error SBL-DAT-00225 Required field Quote Number missing dan ORA-01403 no data found saat validasi order Prod EBIS.",
            ["ebis_sbl_dat_00225_ora_01403"],
            ["ebis_https_ohs_handover", "ebis_otc_termin", "retail_aktivasi_gagal", "wibs_service_contract_billing"],
            "EBIS",
            "ebis_technical_triage",
        ),
        _make_triplet(
            "Bagaimana langkah triage error ORA-01403 saat validasi relasi S_ORDER dan S_PROD_INT di Siebel Prod EBIS tanpa UPDATE DB langsung?",
            ["ebis_sbl_dat_00225_ora_01403"],
            ["ebis_stuck_provisioning", "ebis_late_input_sn", "wibs_order_sync", "oos_hr_slip_gaji_parkir"],
            "EBIS",
            "ebis_technical_triage",
        ),
        # =====================================================================
        # 6. GENERAL Domain Pack (Glossary, Siebel 16 Components, Oracle 12c, Advisory)
        # =====================================================================
        _make_triplet(
            "Di environment Prod, bagaimana alur eskalasi umum penanganan kendala MO NCX dan apa batasan advisory-only sistem triage ini?",
            ["general_eskalasi_advisory"],
            ["ebis_order_ao", "retail_sr_myir", "wibs_capacity_approval", "oos_hr_cuti_reimburse"],
            "GENERAL",
            "general_domain_pack",
        ),
        _make_triplet(
            "Apakah asisten triage MO NCX boleh mengeksekusi UPDATE S_ORDER atau DELETE FROM S_SRV_REQ langsung di Oracle 12c produksi?",
            ["general_eskalasi_advisory"],
            ["general_oracle12c_schema", "ebis_stuck_provisioning", "retail_sr_myir", "oos_hr_slip_gaji_parkir"],
            "GENERAL",
            "general_domain_pack",
        ),
        _make_triplet(
            "Di Prod GENERAL, jelaskan perbedaan peran AOM, Business Component (BC), dan LOV dalam operasi Siebel 16 NCX berdasarkan domain pack.",
            ["general_siebel_glossary_aom_bc_lov"],
            ["general_oracle12c_schema", "ebis_business_scheme", "wibs_order_sync", "oos_hr_cuti_reimburse"],
            "GENERAL",
            "general_domain_pack",
        ),
        _make_triplet(
            "Apa fungsi eCommunicationsObjMgr_enu pada Siebel 16 NCX dan mengapa berbeda dari komponen pengirim email CommOutboundMgr?",
            ["general_siebel_glossary_aom_bc_lov", "general_siebel_components_runtime"],
            ["ebis_https_ohs_handover", "general_oracle12c_schema", "retail_sr_myir", "oos_hr_cuti_reimburse"],
            "GENERAL",
            "general_domain_pack",
        ),
        _make_triplet(
            "Jelaskan peran EAIObjMgr_enu, WfProcMgr, SWSE, dan Gateway Name Server beserta cara cek komponen lewat srvrmgr.",
            ["general_siebel_components_runtime"],
            ["general_oracle12c_schema", "ebis_otc_termin", "retail_modify_order", "oos_hr_slip_gaji_parkir"],
            "GENERAL",
            "general_domain_pack",
        ),
        _make_triplet(
            "Bagaimana relasi kunci ROW_ID dan ORDER_ID antara tabel S_ORDER, S_ORDER_ITEM, S_ASSET, S_SRV_REQ, dan S_WFA_INST_LOG di Oracle 12c?",
            ["general_oracle12c_schema"],
            ["general_siebel_components_runtime", "ebis_order_ao", "wibs_service_contract_billing", "oos_hr_cuti_reimburse"],
            "GENERAL",
            "general_domain_pack",
        ),
        _make_triplet(
            "Apa arti tabel berpola CX_* pada katalog skema Oracle 12c Siebel dan apakah kolomnya boleh ditebak?",
            ["general_oracle12c_schema"],
            ["general_siebel_glossary_aom_bc_lov", "ebis_sbl_dat_00225_ora_01403", "retail_aktivasi_gagal", "oos_hr_slip_gaji_parkir"],
            "GENERAL",
            "general_domain_pack",
        ),
        _make_triplet(
            "Berikan template referensi advisory baca-saja untuk cek status komponen via srvrmgr dan query SELECT S_ORDER serta S_SRV_REQ.",
            ["general_reference_templates"],
            ["ebis_https_ohs_handover", "ebis_disconnect", "retail_modify_order", "oos_hr_cuti_reimburse"],
            "GENERAL",
            "general_domain_pack",
        ),
        _make_triplet(
            "Template perintah keytool untuk cek sertifikat keystore dan SELECT S_WFA_INST_LOG yang aman dijalankan manual oleh Engineer.",
            ["general_reference_templates"],
            ["ebis_otc_termin", "wibs_capacity_approval", "retail_sr_myir", "oos_hr_slip_gaji_parkir"],
            "GENERAL",
            "general_domain_pack",
        ),
        # =====================================================================
        # 7. OOS HR / Cuti / Reimburse / Slip Gaji / Parkir (Hard Negatives)
        # =====================================================================
        _make_triplet(
            "Di environment Prod, bagaimana prosedur pengajuan cuti tahunan karyawan dan klaim reimbursement kacamata di portal HR?",
            ["general_oos_sop_gap_policy"],
            ["ebis_order_ao", "retail_sr_myir", "wibs_service_contract_billing", "general_eskalasi_advisory"],
            "GENERAL",
            "oos_hr_cuti_negative",
        ),
        _make_triplet(
            "Bagaimana cara mengajukan parkir langganan gedung dan mencetak slip gaji bulanan pegawai?",
            ["general_oos_sop_gap_policy"],
            ["ebis_modify_agreement", "retail_modify_order", "wibs_capacity_approval", "general_reference_templates"],
            "GENERAL",
            "oos_hr_cuti_negative",
        ),
        _make_triplet(
            "Saya mau tanya syarat izin cuti melahirkan dan klaim rawat jalan karyawan di portal HRD.",
            ["general_oos_sop_gap_policy"],
            ["ebis_quote_new_install", "retail_aktivasi_gagal", "wibs_order_sync", "general_siebel_glossary_aom_bc_lov"],
            "GENERAL",
            "oos_hr_cuti_negative",
        ),
        _make_triplet(
            "Bagaimana prosedur pengajuan reimburse kacamata dan penggantian kartu akses gedung kantor?",
            ["general_oos_sop_gap_policy"],
            ["ebis_https_ohs_handover", "ebis_otc_termin", "retail_sr_myir", "general_oracle12c_schema"],
            "GENERAL",
            "oos_hr_cuti_negative",
        ),
        _make_triplet(
            "Di portal HR, bagaimana cara download bukti potong pajak dan slip gaji bulanan karyawan?",
            ["general_oos_sop_gap_policy"],
            ["ebis_business_scheme", "wibs_service_contract_billing", "retail_modify_order", "general_eskalasi_advisory"],
            "GENERAL",
            "oos_hr_cuti_negative",
        ),
        # =====================================================================
        # 8. Additional Typo-Resilient & Multi-Turn Reformulation Triplets
        # =====================================================================
        _make_triplet(
            "Bukannya harus buat quote new install terlebih dahulu sebelum submit Order AO di Prod EBIS?",
            ["ebis_quote_new_install", "ebis_order_ao"],
            ["ebis_modify_agreement", "ebis_disconnect", "ebis_late_input_sn", "retail_modify_order"],
            "EBIS",
            "typo_and_followup_resilience",
        ),
        _make_triplet(
            "Bagaimana prosedur modif agrement untuk perubahan layanan aktif enterprise di Prod EBIS?",
            ["ebis_modify_agreement"],
            ["ebis_order_ao", "ebis_disconnect", "retail_modify_order", "wibs_capacity_approval"],
            "EBIS",
            "typo_and_followup_resilience",
        ),
        _make_triplet(
            "Lanjut topik lain di Prod EBIS: error SBL-COM-00036 muncul setelah pasang sertifikat HTTPS baru di OHS, cek ssl.conf bagaimana?",
            ["ebis_https_ohs_handover"],
            ["ebis_sbl_dat_00225_ora_01403", "ebis_stuck_provisioning", "wibs_order_sync", "oos_hr_cuti_reimburse"],
            "EBIS",
            "typo_and_followup_resilience",
        ),
        _make_triplet(
            "Sekalian tanya di Prod RETAIL, tiket SR di MYIR stuck tidak pindah status, apa langkah pengecekannya?",
            ["retail_sr_myir"],
            ["ebis_stuck_provisioning", "wibs_capacity_approval", "retail_aktivasi_gagal", "oos_hr_slip_gaji_parkir"],
            "RETAIL",
            "typo_and_followup_resilience",
        ),
        _make_triplet(
            "Kembali ke MO NCX Prod EBIS, bagaimana cek mismatch antara Total OTC dan Termin Value agar Quote bisa di-submit?",
            ["ebis_otc_termin"],
            ["ebis_business_scheme", "oos_hr_cuti_reimburse", "ebis_late_input_sn", "ebis_disconnect"],
            "EBIS",
            "typo_and_followup_resilience",
        ),
        _make_triplet(
            "Di Prod WIBS, cek validasi Service Contract dan akun korporat wholesale yang gagal billing untuk catatan handover.",
            ["wibs_service_contract_billing"],
            ["ebis_modify_agreement", "retail_sr_myir", "ebis_otc_termin", "oos_hr_cuti_reimburse"],
            "WIBS",
            "typo_and_followup_resilience",
        ),
        _make_triplet(
            "Ringkasan daftar kode STATUS_CD pesanan Siebel (Open, In Progress, Booked, Shipped, Closed, Cancelled) dan peran LOV.",
            ["general_siebel_glossary_aom_bc_lov"],
            ["general_oracle12c_schema", "ebis_stuck_provisioning", "retail_sr_myir", "oos_hr_slip_gaji_parkir"],
            "GENERAL",
            "typo_and_followup_resilience",
        ),
        _make_triplet(
            "Cara memastikan komponen WfProcMgr dan EAIObjMgr_enu berjalan di Siebel 16 sebelum eskalasi order stuck.",
            ["general_siebel_components_runtime", "general_reference_templates"],
            ["ebis_https_ohs_handover", "retail_modify_order", "wibs_service_contract_billing", "oos_hr_cuti_reimburse"],
            "GENERAL",
            "typo_and_followup_resilience",
        ),
    ]

    # Held-out evaluation set (>= 15 triplets, 0% query overlap with train, covering every collision group)
    eval_triplet = partial(_make_triplet, passages=EVAL_PASSAGES)
    eval_set: list[dict[str, Any]] = [
        eval_triplet(
            "Di Prod EBIS, langkah membuat Order AO baru dari Quote Approved untuk aktivasi pelanggan enterprise.",
            ["ebis_order_ao"],
            ["ebis_modify_agreement", "ebis_disconnect", "retail_modify_order", "oos_hr_cuti_reimburse"],
            "EBIS",
            "collision_order_ao_vs_modify_disconnect",
        ),
        eval_triplet(
            "Perubahan layanan aktif enterprise pada Agreement yang sudah berjalan di Prod EBIS memakai prosedur apa?",
            ["ebis_modify_agreement"],
            ["ebis_order_ao", "ebis_disconnect", "retail_modify_order", "wibs_capacity_approval"],
            "EBIS",
            "collision_order_ao_vs_modify_disconnect",
        ),
        eval_triplet(
            "Prosedur terminasi dan Disconnect layanan enterprise yang sudah Active di S_ASSET Prod EBIS.",
            ["ebis_disconnect"],
            ["ebis_order_ao", "ebis_modify_agreement", "ebis_late_input_sn", "wibs_service_contract_billing"],
            "EBIS",
            "collision_order_ao_vs_modify_disconnect",
        ),
        eval_triplet(
            "Cara buat qoute new install di Siebel EBIS sebelum proses approval dan generate Order AO.",
            ["ebis_quote_new_install"],
            ["ebis_late_input_sn", "ebis_disconnect", "ebis_modify_agreement", "retail_aktivasi_gagal"],
            "EBIS",
            "collision_quote_new_install_vs_late_sn",
        ),
        eval_triplet(
            "Kendala pengisian Serial Number susulan (Late Input SN) lewat Change Data pada order EBIS NCX.",
            ["ebis_late_input_sn"],
            ["ebis_quote_new_install", "ebis_order_ao", "ebis_otc_termin", "wibs_order_sync"],
            "EBIS",
            "collision_quote_new_install_vs_late_sn",
        ),
        eval_triplet(
            "Validasi gagal karena Total OTC tidak sama dengan akumulasi Termin Value pada Quote EBIS Prod.",
            ["ebis_otc_termin"],
            ["ebis_business_scheme", "ebis_quote_new_install", "ebis_modify_agreement", "oos_hr_cuti_reimburse"],
            "EBIS",
            "collision_otc_termin_vs_business_scheme",
        ),
        eval_triplet(
            "Penentuan skema komersial pada tab Business Scheme (OTC+MRC atau Bundling) di Quote EBIS.",
            ["ebis_business_scheme"],
            ["ebis_otc_termin", "ebis_order_ao", "wibs_service_contract_billing", "retail_modify_order"],
            "EBIS",
            "collision_otc_termin_vs_business_scheme",
        ),
        eval_triplet(
            "Panduan Modify Order perubahan paket layanan pelanggan perorangan khusus segmen Prod RETAIL.",
            ["retail_modify_order"],
            ["ebis_modify_agreement", "wibs_capacity_approval", "ebis_order_ao", "oos_hr_slip_gaji_parkir"],
            "RETAIL",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        eval_triplet(
            "Pengecekan khusus segmen RETAIL saat order pelanggan ritel gagal aktivasi karena validasi data.",
            ["retail_aktivasi_gagal"],
            ["ebis_sbl_dat_00225_ora_01403", "wibs_order_sync", "ebis_stuck_provisioning", "wibs_service_contract_billing"],
            "RETAIL",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        eval_triplet(
            "Triage tiket SR di antrean MYIR segmen RETAIL yang statusnya tidak bergerak.",
            ["retail_sr_myir"],
            ["wibs_capacity_approval", "ebis_stuck_provisioning", "wibs_order_sync", "oos_hr_cuti_reimburse"],
            "RETAIL",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        eval_triplet(
            "Triage order wholesale WIBS yang gagal sinkronisasi EAI dan Siebel Message (SMI) di Siebel NCX.",
            ["wibs_order_sync"],
            ["ebis_stuck_provisioning", "retail_aktivasi_gagal", "retail_sr_myir", "ebis_late_input_sn"],
            "WIBS",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        eval_triplet(
            "Pemeriksaan Service Contract (SC) dan akun korporat saat validasi billing wholesale gagal di Prod WIBS.",
            ["wibs_service_contract_billing"],
            ["ebis_modify_agreement", "ebis_otc_termin", "retail_modify_order", "retail_sr_myir"],
            "WIBS",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        eval_triplet(
            "Order perubahan kapasitas bandwidth wholesale WIBS tertahan di tahap approval S_POSTN.",
            ["wibs_capacity_approval"],
            ["ebis_modify_agreement", "retail_modify_order", "retail_sr_myir", "ebis_order_ao"],
            "WIBS",
            "collision_cross_segment_retail_ebis_wibs",
        ),
        eval_triplet(
            "Verifikasi keystore, ssl.conf, dan log OHS saat muncul SBL-COM-00036 pasca handover sertifikat HTTPS Prod EBIS.",
            ["ebis_https_ohs_handover"],
            ["ebis_sbl_dat_00225_ora_01403", "ebis_stuck_provisioning", "general_oracle12c_schema", "oos_hr_cuti_reimburse"],
            "EBIS",
            "ebis_technical_triage",
        ),
        eval_triplet(
            "Triage error SBL-DAT-00225 dan ORA-01403 saat validasi field wajib order di Siebel Prod EBIS.",
            ["ebis_sbl_dat_00225_ora_01403"],
            ["ebis_https_ohs_handover", "ebis_otc_termin", "retail_aktivasi_gagal", "wibs_order_sync"],
            "EBIS",
            "ebis_technical_triage",
        ),
        eval_triplet(
            "Batasan advisory-only Zero Direct DB pada MO NCX dan alur eskalasi kendala operasional.",
            ["general_eskalasi_advisory"],
            ["general_oracle12c_schema", "ebis_order_ao", "retail_sr_myir", "oos_hr_cuti_reimburse"],
            "GENERAL",
            "general_domain_pack",
        ),
        eval_triplet(
            "Katalog tabel standar Siebel Oracle 12c (S_ORDER, S_ORDER_ITEM, S_SRV_REQ, S_WFA_INST_LOG) dan aturan tabel CX_*.",
            ["general_oracle12c_schema"],
            ["general_siebel_components_runtime", "ebis_sbl_dat_00225_ora_01403", "wibs_service_contract_billing", "oos_hr_slip_gaji_parkir"],
            "GENERAL",
            "general_domain_pack",
        ),
        eval_triplet(
            "Prosedur pengajuan cuti tahunan karyawan dan klaim reimburse kacamata di portal HRD.",
            ["general_oos_sop_gap_policy"],
            ["ebis_order_ao", "retail_sr_myir", "wibs_service_contract_billing", "general_eskalasi_advisory"],
            "GENERAL",
            "oos_hr_cuti_negative",
        ),
        eval_triplet(
            "Cara mengunduh slip gaji bulanan dan mendaftarkan kartu parkir gedung ke bagian GA.",
            ["general_oos_sop_gap_policy"],
            ["ebis_modify_agreement", "retail_aktivasi_gagal", "wibs_order_sync", "general_oracle12c_schema"],
            "GENERAL",
            "oos_hr_cuti_negative",
        ),
        eval_triplet(
            "Alur pengajuan izin sakit pegawai dan reimbursement rawat jalan di sistem HR.",
            ["general_oos_sop_gap_policy"],
            ["ebis_disconnect", "retail_modify_order", "wibs_capacity_approval", "general_siebel_components_runtime"],
            "GENERAL",
            "oos_hr_cuti_negative",
        ),
    ]

    return train, eval_set


def _write_jsonl(path: Path, rows: list[dict[str, Any]]) -> str:
    path.parent.mkdir(parents=True, exist_ok=True)
    lines = [json.dumps(row, ensure_ascii=False, sort_keys=True) for row in rows]
    payload = "\n".join(lines) + "\n"
    assert_zero_leak(payload, f"export:{path.name}")
    path.write_text(payload, encoding="utf-8", newline="\n")
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


def build_bgem3_datasets(
    output_dir: Path | None = None,
) -> dict[str, Any]:
    """Build deterministic FlagEmbedding BGE-M3 train and eval JSONL datasets."""
    out_dir = output_dir or (REPO_ROOT / "training" / "data")
    train_rows, eval_rows = _build_all_triplets()

    # Verify zero query overlap between train and eval
    train_queries = {r["query"].strip().lower() for r in train_rows}
    eval_queries = {r["query"].strip().lower() for r in eval_rows}
    overlap = train_queries & eval_queries
    if overlap:
        raise ValueError(f"Train/eval query overlap detected: {overlap}")

    # Verify every triplet satisfies schema & zero pos/neg overlap
    for split_name, rows in (("train", train_rows), ("eval", eval_rows)):
        for idx, row in enumerate(rows):
            if not row["query"].strip():
                raise ValueError(f"{split_name}[{idx}] empty query")
            if not row["pos"]:
                raise ValueError(f"{split_name}[{idx}] empty pos")
            if not row["neg"]:
                raise ValueError(f"{split_name}[{idx}] empty neg")
            pos_norm = {p.strip().lower() for p in row["pos"]}
            neg_norm = {n.strip().lower() for n in row["neg"]}
            if pos_norm & neg_norm:
                raise ValueError(f"{split_name}[{idx}] pos/neg overlap")

    def documents(rows: list[dict[str, Any]], field: str) -> set[str]:
        return {" ".join(p.casefold().split()) for row in rows for p in row[field]}

    train_pos, train_neg = documents(train_rows, "pos"), documents(train_rows, "neg")
    eval_pos, eval_neg = documents(eval_rows, "pos"), documents(eval_rows, "neg")
    if (train_pos | train_neg) & (eval_pos | eval_neg):
        raise ValueError("BGE-M3 train/eval document overlap")
    if len(train_rows) < 60 or len(eval_rows) < 15:
        raise ValueError("Insufficient BGE-M3 examples")

    train_path = out_dir / "mo_ncx_bgem3_train.jsonl"
    eval_path = out_dir / "mo_ncx_bgem3_eval.jsonl"
    train_sha = _write_jsonl(train_path, train_rows)
    eval_sha = _write_jsonl(eval_path, eval_rows)

    return {
        "train_path": str(train_path),
        "eval_path": str(eval_path),
        "train_count": len(train_rows),
        "eval_count": len(eval_rows),
        "train_sha256": train_sha,
        "eval_sha256": eval_sha,
        "train_eval_overlap": len(overlap),
        "eval_pos_in_train_pos": len(eval_pos & train_pos),
        "eval_pos_in_train_neg": len(eval_pos & train_neg),
        "document_split": "Independent synthetic catalogs for both positives and negatives",
        "train_segments": dict(sorted(Counter(r["segment"] for r in train_rows).items())),
        "eval_segments": dict(sorted(Counter(r["segment"] for r in eval_rows).items())),
        "train_categories": dict(sorted(Counter(r["category"] for r in train_rows).items())),
        "eval_categories": dict(sorted(Counter(r["category"] for r in eval_rows).items())),
        "privacy_leaks": 0,
    }


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Build FlagOpen/FlagEmbedding BGE-M3 hard-negative train/eval JSONL for MO NCX."
    )
    parser.add_argument(
        "--output-dir",
        type=Path,
        default=REPO_ROOT / "training" / "data",
        help="Target directory for mo_ncx_bgem3_{train,eval}.jsonl",
    )
    args = parser.parse_args()
    summary = build_bgem3_datasets(args.output_dir)
    print(json.dumps(summary, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
