---
doc_id: dp-ncx-glossary
title: "Glosarium Istilah Operasi NCX (Siebel 16 / Oracle 12c)"
segment: GENERAL
source_type: domain_pack
version: 1
review_status: synthetic
---

# Glosarium Istilah Operasi NCX

Dokumen ini adalah konteks domain untuk asisten triage. Seluruh contoh bersifat sintetis: tidak ada nama pelanggan, kredensial, atau nilai produksi di dalamnya. Gunakan glosarium ini untuk menyeragamkan istilah sebelum menjawab pertanyaan operasi Siebel 16 dan Oracle 12c.

## 1. Segmen operasi NCX

| Istilah | Kepanjangan | Arti operasional |
| --- | --- | --- |
| EBIS | - | Segmen operasi layanan bisnis enterprise; dipakai sebagai nilai `segment` pada SOP dan label antrean tiket |
| RETAIL | - | Segmen operasi ritel; transaksi pesanan pelanggan perorangan dan kanal toko |
| WIBS | - | Segmen operasi wholesale dan institusi; pesanan kontrak serta akun korporat |
| GENERAL | - | Segmen netral untuk pengetahuan lintas segmen, termasuk seluruh dokumen domain pack ini |
| SC | Service Contract | Kontrak layanan yang menaungi aset dan tiket pelanggan pada satu periode berlaku |
| MYIR | My Inbox Request | Nama tampilan antrean tugas masuk milik seorang pegawai; dipakai saat membahas kepemilikan tiket |

## 2. Istilah repositori dan antarmuka

| Istilah | Kepanjangan | Arti operasional |
| --- | --- | --- |
| AOM | Application Object Manager | Proses server yang melayani sesi pengguna untuk satu aplikasi |
| BC | Business Component | Lapisan logika yang memetakan satu tabel atau join ke objek bisnis |
| BO | Business Object | Kumpulan BC yang membentuk satu entitas bisnis, misalnya Order |
| Applet | - | Kontrol antarmuka yang menampilkan field dari sebuah BC |
| View | - | Halaman yang menyusun beberapa applet dalam satu layar |
| Screen | - | Pengelompokan view pada menu aplikasi |
| MVG | Multi-Value Group | Relasi banyak-nilai antara dua BC melalui tabel penghubung |
| LOV | List of Values | Daftar pilihan tervalidasi untuk sebuah field |
| Picklist | - | Daftar pilihan yang dirender sebagai dropdown |
| Link | - | Definisi relasi antara source BC dan destination BC |
| Join | - | Definisi join SQL yang dipakai sebuah BC |
| User Property | - | Parameter perilaku BC atau applet yang dibaca saat runtime |
| Business Service | - | Kumpulan method server-side yang dapat dipanggil workflow atau skrip |
| SRF | Siebel Repository File | Berkas hasil kompilasi repositori yang dibaca server |
| Repository | - | Kumpulan definisi objek hasil kerja di Siebel Tools |
| EBC | External Business Component | BC yang datanya berasal dari sistem luar, bukan tabel lokal |

## 3. Istilah integrasi dan batch

| Istilah | Kepanjangan | Arti operasional |
| --- | --- | --- |
| EIM | Enterprise Integration Manager | Proses batch untuk memuat atau mengekstrak data lewat tabel antarmuka |
| EAI | Enterprise Application Integration | Rangkaian Business Service untuk pertukaran pesan antar sistem |
| IO | Integration Object | Pemetaan struktur pesan terhadap BC untuk integrasi |
| SMI | Siebel Message | Amplop pesan XML yang dipakai lapisan integrasi |
| ISS | Industry Solutions / Interactive Selling Suite | Kumpulan solusi vertikal Siebel; bukan lapisan adaptor data |
| Workflow Process | - | Alur otomatis berisi proses, langkah, dan kondisi |
| Task | - | Pekerjaan latar yang dijalankan komponen server |
| Job | - | Satu eksekusi terjadwal dari proses batch atau workflow |
| Adapter | - | Komponen penghubung ke middleware antrean pesan |

## 4. Istilah data dan basis data

| Istilah | Kepanjangan | Arti operasional |
| --- | --- | --- |
| ROW_ID | - | Kunci utama baris pada tabel Siebel, berupa teks pendek |
| SR | Service Request | Tiket keluhan pelanggan yang tercatat pada tabel S_SRV_REQ |
| S_PARTY | - | Tabel induk yang menyatukan organisasi, kontak, dan pengguna |
| Tablespace | - | Wadah penyimpanan logis pada Oracle 12c |
| Undo | - | Ruang rollback untuk transaksi yang belum selesai |
| AWR | Automatic Workload Repository | Kumpulan snapshot statistik performa Oracle |
| TNS alias | - | Nama koneksi pada berkas konfigurasi klien Oracle |
| Service name | - | Identitas layanan basis data yang dituju klien |
| SADMIN | - | Akun administrasi bawaan untuk operasi batch dan dukungan |
| CREATED | - | Kolom waktu pembuatan baris; dipakai menyaring kejadian per jendela waktu |

## 5. Status pesanan

Nilai berikut adalah kode yang lazim muncul pada kolom `STATUS_CD` tabel pesanan. Daftar otoritatif tetap LOV pada repositori, jadi sebutkan bahwa pemetaan resmi ada di sana bila pengguna menanyakan kode yang tidak tercantum.

| Status | Arti operasional |
| --- | --- |
| Open | Pesanan dibuat dan masih dapat diubah |
| In Progress | Pesanan sedang diproses tim pemenuhan |
| Booked | Pesanan terkonfirmasi dan siap dipenuhi |
| Shipped | Barang sudah dikirim dan menunggu penyelesaian |
| Closed | Pesanan selesai dan tidak lagi diubah |
| Cancelled | Pesanan dibatalkan sebelum dipenuhi |

## 6. Istilah operasi dan rilis

| Istilah | Kepanjangan | Arti operasional |
| --- | --- | --- |
| srvrmgr | Server Manager | Utilitas baris perintah untuk memeriksa dan mengelola komponen server |
| SMA | Siebel Management Agent | Agen yang menjalankan tugas konfigurasi dan pemantauan |
| Patch | - | Paket perbaikan yang dipasang pada lapisan aplikasi atau basis data |
| Deliver | - | Proses menyalin definisi repositori ke berkas SRF yang aktif |
| Apply | - | Proses menerapkan perubahan skema atau data ke basis data |
| Out-of-scope | OOS | Pertanyaan yang tidak memiliki SOP internal yang cocok |

## 7. Aturan pemakaian glosarium

- Sebut istilah persis seperti pada tabel, lalu jelaskan dalam satu kalimat.
- Bila istilah tidak ada di glosarium, nyatakan bahwa konteks tidak ditemukan dan catat sebagai gap.
- Jangan menebak kepanjangan akronim yang tidak tercantum di sini; tanda "-" berarti kepanjangan tidak dipublikasikan.
- Semua nilai pada contoh ditulis sebagai placeholder, misalnya <ROW_ID> atau <SERVER_ALIAS>.
