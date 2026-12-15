# Audit RAG, agen triase, dan otomasi MO NCX

**14 Desember 2026 · Commit `cd0b493` · Cabang `main` · Rekomendasi untuk pemilik sistem**

**Lanjutkan UAT terbatas dengan pendampingan. Tahan rilis produksi dan perluasan otonomi.** Fitur inti sudah cukup untuk menguji manfaat ke operator. Hambatan terbesar saat ini adalah keandalan bukti bahwa jawaban benar dan pekerjaan otomatis selesai tepat satu kali. Tiga temuan P0 di bawah perlu ditutup sebelum mengandalkan angka kelulusan untuk meluluskan rilis atau perubahan agen.

**Langkah pertama yang saya sarankan adalah membuka kembali kontrak evaluasi F5 untuk ditinjau.** Contoh sederhana menjelaskan alasannya. Operator bertanya “kenapa change data gagal?” lalu menjawab “EBIS”. Chat terbaru dapat langsung mencari SOP dan meminta konfirmasi. Sebagian tes masih meminta satu tahap analisis tambahan yang terlihat oleh pengguna. Akibatnya perilaku yang tepat dapat dicatat sebagai gagal, sementara laporan agregat tetap bisa berwarna hijau. Mengganti model sekarang akan menyulitkan kita menilai apakah perubahan itu membantu.

### Peta keputusan

| Prioritas | Temuan | Dampak keputusan |
| --- | --- | --- |
| P0 · 01 | Kontrak tahap chat berbeda dari kasus evaluasi | Hasil per kasus tidak dapat langsung dibandingkan dengan versi lama |
| P0 · 02 | Pemeriksa ambang meluluskan simulasi parsial dan simulasi dengan 81 kegagalan tahap | Status lulus belum membuktikan seluruh perilaku wajib |
| P0 · 03 | Sumber PostgreSQL Hermes membaca kolom yang tidak dibuat migrasi | Evaluasi otomatis berisiko berhenti sebelum menilai satu sesi pun |
| P1 · 04–07 | Bukti sitasi, jawaban akhir, verifikasi dan memori | Jawaban keliru dapat tampak didukung SOP atau dinilai menggunakan teks yang berbeda |
| P1 · 08–10 | Pengulangan workflow, pemulihan Kanban dan sinkronisasi pengetahuan | Pekerjaan berpotensi berulang, tertinggal atau memakai versi lama |
| P1 · 11–12 | Cakupan pengukuran RAG dan persetujuan T10 | Angka dari empat dokumen contoh belum mewakili pekerjaan kantor |
| P2 · 13–15 | Waktu tunggu, portabilitas tes dan pemeliharaan | Operator menunggu lama dan hasil verifikasi sulit direproduksi |

P0 berarti bukti penting untuk mengambil keputusan rilis belum dapat dipercaya. P1 perlu ditutup atau dibatasi pada jalur terkait sebelum dipakai operasional. P2 berisi perbaikan terencana. Persetujuan T10 dan seluruh syarat [CONSTRAINTS.md](../../CONSTRAINTS.md) tetap wajib terlepas dari prioritas rekomendasi ini.

### Cakupan dan batas bukti

Saya menginventarisasi 1.362 berkas terlacak pada commit acuan. Saya meninjau arsitektur F0–F15, enam crate Rust, 16 migrasi, portal, evaluasi dan data pelatihan, CI, infrastruktur, runbook, serta audit Wave 4. Pemeriksaan mendalam mengikuti jalur penting dari dokumen sampai jawaban, evaluasi, memori, pekerjaan otomatis dan persetujuan. Inventaris termasuk 785 berkas pendukung di `.agents/`. Saya tidak meninjau setiap baris, bobot model, atau setiap dokumen dan gambar privat.

- **Teruji lokal** berarti perintah atau simulasi benar-benar dijalankan pada sesi ini. Simulasi menggunakan masukan buatan dan menguji alat ukur.
- **Bukti kode** berarti alur dapat ditelusuri pada commit acuan. Dampak di server tetap perlu diuji jika disebut sebagai risiko.
- **Riwayat UAT** berasal dari catatan repo. Saya tidak mengakses VM, memanggil layanan kantor, mengubah keputusan kurasi, atau melakukan deploy. Peninjauan ini mencakup mutu dan keandalan aplikasi. Tidak ada pengujian penetrasi.

### Yang layak dipertahankan

| Area | Kekuatan yang sudah bisa dipakai |
| --- | --- |
| F0–F2 · fondasi dan pencarian | Pemisahan parser, tipe bersama, data uji dan retriever memudahkan pengujian. Pencarian menggabungkan makna, BM25, serta token teknis melalui RRF. Pemeriksaan kelayakan kandidat mendahului reranker. |
| F3–F4 dan F9 · triase dan portal | Mesin keadaan membatasi perpindahan tahap. Bukti SOP dapat tampil sebelum teks selesai. Ada pembatasan langkah, waktu, dan token, pencatatan pemanggilan alat, serta pengujian komponen portal. |
| F5–F8, F10–F11 · evaluasi dan memori | Sudah ada kumpulan kasus, penilaian manusia, versi SOP, umpan balik, dan usulan perbaikan terisolasi. Pertahankan persetujuan manusia atas perubahan pengetahuan. |
| F12–F15 · operasi | UAT dipisahkan dari produksi. Snapshot graf, persetujuan manusia, antrean PostgreSQL, indeks unik kartu per run dan latihan pemulihan adalah fondasi yang berguna. |

## 1. Tiga temuan penentu rilis

### 01 · P0 · Tahap yang dilihat evaluator sudah tertinggal

**Bukti kode dan simulasi.** [Spec F5](../../spec/SPEC-domain-pack-and-evals.md) baris 39 dan 202–206 masih menetapkan dua giliran. [Validator](../../evals/scripts/validate_cases.mjs) baris 28–30 dan 276–280 membatasi transisi dan memaksa urutan tertentu. [Pemeriksa jawaban](../../evals/asserts/triage_asserts.mjs) baris 58–61 membandingkan tahap akhir secara persis. Sebanyak **81 dari 90 kasus** mengharapkan `ANALYZE` pada giliran pertama. Sembilan lainnya meminta `INTERVIEW`.

Di [handler sesi](../../crates/triage-engine/src/api/handlers/sessions.rs) baris 1162–1238, slot lengkap langsung memicu pencarian. [Mesin keadaan](../../crates/triage-engine/src/state/machine.rs) baris 482–490 berpindah ke `CONFIRM` setelah pencarian. [Tes SSE](../../crates/triage-engine/tests/sse_test.rs) baris 456 dan 1536–1560 juga mengharapkan ini. Tahap analisis tetap ada secara internal. Segmen dan gejala wajib, lingkungan opsional menurut [slots.rs](../../crates/triage-engine/src/state/slots.rs) baris 139–157.

**Uji pembeda.** Mock bawaan menghasilkan 0 kegagalan. Saat hanya nilai tahap `ANALYZE` pada respons SSE buatan diganti menjadi `CONFIRM`, 81 kasus gagal dengan alasan perbedaan tahap. Angka ini mengukur sensitivitas tes. Jumlah kegagalan model UAT saat ini belum diketahui.

**Perbaikan dan tes penerimaan.** Sepakati kontrak tahap internal dan tahap akhir per giliran. Perbarui spec, validator, kasus, serta dokumentasi bersama. Pertahankan skenario informasi kurang, lengkap, perubahan topik, koreksi dan konfirmasi. Putar ulang rekaman SSE anonim dari backend yang sama ke portal dan evaluator. Jangan mengganti semua label sekaligus atau melonggarkan aturan konfirmasi. Solusi final harus tetap menunggu persetujuan eksplisit pengguna.

### 02 · P0 · Skor agregat dapat menutupi kegagalan wajib

**Teruji lokal.** [run_eval.mjs](../../evals/scripts/run_eval.mjs) baris 466–489 membaca hasil Promptfoo meski ada kegagalan assertion. Ini berguna untuk membuat laporan. Namun [check_thresholds.mjs](../../evals/scripts/check_thresholds.mjs) baris 35–104 hanya menghitung beberapa metrik atas kasus yang hadir. Cakupan penilai diperiksa relatif terhadap kasus retrieval yang diterima. Tidak ada rekonsiliasi ID lengkap dengan manifest. Nilai `pass` diperhitungkan untuk dua kelompok penolakan, sementara kesalahan tahap biasa tidak otomatis menggagalkan keputusan.

| Percobaan pada fungsi evaluasi | Hasil yang diamati |
| --- | --- |
| Kasus lengkap, 81 kesalahan tahap dari simulasi 01, skor penilai retrieval disimulasikan 1,0 | `ok=true`, kode keluar 0 |
| Laporan sintetis parsial berisi satu soal SOP dan sembilan kasus penolakan, semua metrik yang diberikan sempurna | `ok=true`, kode keluar 0 |
| Kalibrasi dari CSV yang tersedia | 15/15 sepakat. Semua pasangan berlabel `faithful`. Kemampuan mendeteksi jawaban salah belum terukur dari sampel ini |

[Riwayat F5](../../feature_list.json) menyebut **79/90** lulus deterministik dan **60/63** faithful pada Qwen2.5 7B. Ini dua ukuran berbeda. UAT terbaru menggunakan Qwen3-1.7B dan embedding Track B. Hasil historis tersebut tidak membuktikan kualitas konfigurasi terbaru.

**Perbaikan dan tes penerimaan.** Pisahkan kelengkapan eksekusi, keberhasilan perilaku wajib, dan mutu statistik. Tolak hasil dengan ID hilang, ganda, asing, giliran terpotong, galat transport, metrik wajib kosong atau tahap wajib salah. Laporkan setiap kegagalan per kategori. Pertahankan ambang yang ada. Kaitkan laporan ke commit, hash model, prompt, indeks, data uji, konfigurasi dan kandidat usulan. Tambahkan sampel negatif yang diputuskan manusia. [CI](../../.github/workflows/ci.yml) baris 71–81 memvalidasi skema dan tes alat ukur. Jalankan evaluasi model dengan data internal di lingkungan privat sebelum promosi.

### 03 · P0 · Kueri Hermes dan migrasi berbeda

**Bukti kode dengan keyakinan tinggi.** [PostgresTraceSource](../../crates/hermes-eval/src/source/postgres.rs) baris 107–111 membaca `s.confirmed_analysis` dari `triage_sessions`. Kolom ini tidak ada di 16 migrasi terlacak. Tabel dibuat di [0002](../../crates/triage-engine/migrations/0002_triage.sql) baris 4–18, lalu ditambah penghitung konfirmasi di [0006](../../crates/triage-engine/migrations/0006_session_ambiguous_confirmations.sql) dan token serta ringkasan di [0016](../../crates/triage-engine/migrations/0016_session_digest_and_tokens.sql). Handler menyimpan jawaban serta metadata sitasi ke `triage_messages.content` dan `triage_messages.citations` pada baris 1794–1839.

Pada basis data baru yang hanya memakai migrasi repo, PostgreSQL semestinya menolak referensi kolom itu sebelum mengembalikan baris. Kondisi skema UAT belum diperiksa. [Tes integrasi Hermes](../../crates/hermes-eval/tests/pipeline_e2e_test.rs) baris 269–288 dapat selesai lebih awal bila basis data uji tidak dikonfigurasi. [CI](../../.github/workflows/ci.yml) baris 134–137 memang menyediakan variabelnya. Periksa hasil CI untuk commit yang sama.

**Perbaikan dan tes penerimaan.** Ambil pesan asisten dan bukti SOP yang dipakai pada giliran terkait. Metadata atau jawaban model saja tidak cukup sebagai bukti. Simpan rujukan versi dan hash ke potongan yang benar-benar masuk prompt. Jika bukti hilang, tandai belum dapat dinilai. Uji pada PostgreSQL kosong setelah seluruh migrasi, dengan sesi aktif, ditutup, idle, tanpa sitasi dan berganti versi. Pastikan satu siklus benar-benar menghasilkan temuan dan pengulangan tidak menduplikasi temuan. Jangan menambah kolom kosong hanya agar kueri bisa dijalankan.

## 2. Memastikan jawaban didukung langkah SOP yang tepat

### 04 · P1 · Dokumen yang ditemukan, potongan yang dibaca dan sumber yang dinilai bisa berbeda

**Bukti kode.** [Retriever](../../crates/triage-engine/src/retrieval.rs) baris 203–270 membuat sitasi dan potongan prompt. Handler baris 1539–1546 mengirim hit ke layar lebih awal. [AgentLoop](../../crates/triage-engine/src/agent/agent_loop.rs) baris 705–729 dan 1180–1189 memotong teks atau berhenti saat anggaran tercapai. Pemeriksaan total dilakukan sebelum menambah blok utuh. Tiga blok masing-masing 1.800 karakter dapat melampaui batas 4.500 meski tanpa pembungkus. [Chunker](../../crates/sop-ingestion/src/chunker.rs) baris 16–18 mengizinkan blok atomik hingga 4.800 karakter. Satu prosedur bisa utuh di indeks tetapi terpotong saat masuk ke model.

[Penilai evaluasi](../../evals/providers/judge_provider.mjs) baris 63–103 dan 151–164 menyatukan sitasi lintas giliran menurut ID dokumen dan nama file, lalu membaca teks dari berkas contoh atau domain pack. Pada simulasi dua versi dengan nama dan ID sama, hanya versi pertama tersisa. Penilai dapat membaca bagian yang tidak diterima model. Sebaliknya, bukti yang relevan di akhir berkas dapat terbuang.

**Usulan.** Catat tiga himpunan per giliran, yaitu kandidat pencarian, potongan yang benar-benar dipakai, dan bukti setiap klaim. Simpan ID potongan, versi, hash dan rentang teks setelah pemotongan. Beri label berbeda untuk hasil awal dan referensi pendukung. Hitung sisa token termasuk pembungkus sebelum menambah potongan. Pertahankan baris tabel beserta kepala kolom dan langkah wajib. Jika satu langkah penting tak muat, ambil bagian yang relevan atau minta klarifikasi.

**Tes penerimaan.** Letakkan prasyarat penting hanya di akhir blok panjang, tukar urutan kandidat, lalu bandingkan dua versi dokumen bernama sama. Semua rujukan pendukung harus bisa dilacak ke teks yang dilihat model. Ukur juga batas 4.500 karakter pada hasil akhir, termasuk pembungkus.

### 05 · P1 · Tes SSE dan portal dapat menilai jawaban yang berbeda

**Teruji lokal.** Handler baris 1981–1995 bisa mengirim `REPLY_SANITIZED` untuk mengganti draf. [Portal](../../web/src/features/triage/useTriageSession.ts) baris 213–249 mengganti pesan. [Parser evaluasi](../../evals/providers/sse.mjs) baris 31–50 menambahkan token dan menyimpan pemberitahuan terpisah. [Provider](../../evals/providers/triage_sse_provider.mjs) baris 248–263 memakai token terakhir sebagai keluaran. Simulasi token “DRAF”, pemberitahuan pengganti “FINAL”, lalu `done` menghasilkan `tokens = DRAF`. Penilai juga menerima teks giliran terakhir bersama daftar sitasi lintas giliran.

[Tes T9](../../evals/load/t9_agentic_pass5_longhorizon.mjs) baris 91–111 menghitung respons HTTP 200, tanpa dua kode penolakan dan memiliki `done` sebagai keberhasilan RAG. Handler baris 880–902 juga mengirim `done` setelah galat dengan `partial=true`. Pada uji 16 giliran, baris 136–153 memeriksa kelengkapan pesan dan segmen, tetapi belum membuktikan fakta lama dipertahankan atau diperbarui secara tepat.

**Tes penerimaan.** Gunakan rekaman SSE yang sama untuk Rust, portal, Node dan [skrip UAT](../../infra/scripts/uat-live-eval.py) baris 203–232. Pastikan tampilan akhir, pesan tersimpan dan jawaban yang dinilai identik. Tolak `error`, `partial`, hasil kosong dan jawaban tanpa bukti pada kasus yang mewajibkannya. Nilai kelima pengulangan terhadap SOP, versi, prasyarat dan hasil yang diharapkan.

### 06 · P1 · Satu kata yang cocok dapat meluluskan jawaban perbaikan

**Bukti kode.** [Verifier](../../crates/triage-engine/src/agent/verifier.rs) baris 44–83 dan 574–586 menggunakan satu irisan token bermakna sebagai syarat `grounded` setelah perbaikan. Pola ini tidak menguji negasi, urutan, angka atau syarat. Misalnya, “Tunggu persetujuan sebelum aktivasi” dan “Lanjutkan aktivasi tanpa persetujuan” berbagi kata penting dan memberi arahan berlawanan.

**Usulan.** Pecah jawaban per klaim atau langkah. Minta rujukan untuk setiap klaim operasional. Cocokkan nilai, kode, urutan dan larangan secara deterministik bila memungkinkan. Pertahankan pemeriksaan kata sebagai sinyal awal. Jika koreksi tidak terbukti, tampilkan kutipan pendek yang valid dan minta konfirmasi. Hindari menambah panggilan model pada setiap pertanyaan CPU.

**Tes penerimaan.** Masukkan pasangan benar dan salah yang hanya berbeda satu negasi, angka, urutan, atau versi. Setiap arahan yang bertentangan dengan sumber harus ditolak sebagai hasil terverifikasi. Ukur proporsi klaim yang didukung dan proporsi jawaban yang menjawab kebutuhan pengguna secara terpisah.

### 07 · P1 · Konteks lama dapat terbawa saat topik berubah

**Risiko dari kode.** Handler baris 827–842 dan 1661–1682 menahan riwayat ketika dokumen teratas berubah, tetapi tetap memasukkan ringkasan sesi. [AgentLoop](../../crates/triage-engine/src/agent/agent_loop.rs) baris 1086–1096 menambahkannya ke prompt. Dua topik bisa juga berbagi dokumen yang sama. Saat pencarian lanjutan gagal pada `CONFIRM`, handler baris 1245–1266 dan 1314–1331 masih memegang referensi sebelumnya. Operator bisa mengira itu bukti untuk pertanyaan baru.

**Usulan dan tes.** Pisahkan fakta sesi stabil dari ringkasan masalah aktif. Pertahankan anggaran token kumulatif. Uji urutan A → ringkasan otomatis → B → koreksi → kembali ke A, termasuk dua bagian dalam PDF yang sama. Matikan retriever tiruan pada B. Tampilkan “pencarian tidak tersedia”, jangan membuat kesimpulan baru, dan pisahkan referensi lama. Bedakan gangguan dependensi dari kekosongan SOP. Ukur jumlah sitasi lintas topik yang keliru dengan target nol pada kasus ini.

## 3. Otonomi yang dapat dipulihkan

### 08 · P1 · Pengulangan pekerjaan dapat mengulang efek yang sudah berhasil

[Daemon](../../crates/triage-engine/src/bin/triage-automation.rs) baris 293–375 mengambil job dan memanggil `trigger_run`. Ketika run gagal, job bisa dijadwalkan ulang. [WorkflowService](../../crates/triage-engine/src/workflows/service.rs) baris 272–303 membuat UUID baru dan membaca graf saat ini. [Repositori](../../crates/triage-engine/src/workflows/repo_postgres.rs) baris 409–443 membuat baris run baru. Indeks [0014](../../crates/triage-engine/migrations/0014_workflows_and_kanban.sql) baris 144–146 mencegah kartu ganda untuk pasangan run dan node yang sama. Run baru memiliki identitas berbeda.

**Contoh risiko.** Node A membuat kartu, lalu B gagal. Jika job dijalankan ulang dari awal, A dapat membuat kartu kedua. Jika graf diedit di antaranya, percobaan berikut dapat memakai graf berbeda. [Executor](../../crates/triage-engine/src/workflows/executor.rs) baris 181–207 dan 1172–1199 juga mengelompokkan semua HTTP non-2xx sebagai `DependencyUnavailable`. Jika retry diaktifkan, respons permanen seperti 400 dapat ikut diulang.

**Usulan dan tes.** Tetapkan satu identitas operasi dan satu snapshot graf untuk job terjadwal. Simpan percobaan sebagai riwayat terpisah. Lanjutkan hanya unit yang belum berhasil. Gunakan kunci idempotensi stabil per operasi dan node yang dihormati penerima webhook. Uji crash sesudah kartu dibuat, respons webhook hilang, perubahan graf, dua worker dan lease kedaluwarsa. Harapkan satu kartu, satu efek eksternal di penerima uji dan satu jejak keputusan. Jika penerima tidak mendukung deduplikasi dan hasilnya tidak pasti, minta rekonsiliasi manusia.

### 09 · P1 · Kartu auto-triage bisa tertinggal di tengah proses

[Repositori Kanban](../../crates/triage-engine/src/kanban/repo_postgres.rs) baris 582–608 mengklaim kartu backlog menjadi `in_progress`. [Investigasi](../../crates/triage-engine/src/kanban/investigate.rs) baris 136–152 dan 312–344 memperbarui deskripsi, komentar dan posisi secara terpisah. Jika proses berhenti setelah klaim, worker berikutnya hanya mencari backlog.

**Usulan dan tes.** Hubungkan klaim otomatis dengan job atau lease yang dapat dipulihkan. Bedakan kartu yang sedang dikerjakan manusia. Hentikan worker uji setelah klaim, penulisan deskripsi dan komentar. Harapkan satu komentar AI, satu transisi akhir atau eskalasi yang terlihat, tanpa mengambil alih kartu manusia. Pantau umur kartu otomatis terlama yang belum selesai.

### 10 · P1 · Perubahan SOP dan memori dapat berbeda setelah gangguan

[Handler admin](../../crates/triage-engine/src/api/handlers/admin.rs) baris 212–232 dan 375–389 mencatat kegagalan sinkronisasi temporal sesudah perubahan utama tersimpan. [Feedback](../../crates/triage-engine/src/api/handlers/feedback.rs) baris 174–187 melakukan hal serupa untuk pembatalan memori yang dinilai tidak membantu. [Audit konsistensi](../../crates/triage-engine/src/automation/service.rs) baris 275–322 membandingkan versi aktif dan membaca angka kesehatan memori secara agregat. Angka itu belum menjamin tiap relasi merujuk versi yang benar.

**Usulan dan tes.** Catat pekerjaan sinkronisasi dalam transaksi PostgreSQL aplikasi yang sama dengan perubahan sumber. Gunakan antrean yang ada untuk memprosesnya secara idempoten. Rekonsiliasi per ID, versi, hash dan status arsip, termasuk dokumen yang tidak lagi aktif. Uji revisi v1 → v2 → arsip dengan gangguan sementara lalu pemulihan. Pastikan versi lama tidak kembali sebagai acuan. Pertahankan SOP resmi sebagai sumber utama. Memori insiden berfungsi sebagai petunjuk tambahan.

### Batas otonomi yang disarankan

| Agen boleh bekerja sendiri | Agen mengusulkan, manusia memutuskan | Tetap di luar lingkup |
| --- | --- | --- |
| Pencarian SOP aktif, ringkasan, pengelompokan pertanyaan tanpa jawaban, pemeriksaan kesegaran, penyusunan draf kartu dan kasus regresi | Pengarsipan SOP, persetujuan gambar, publikasi perubahan instruksi, promosi model dan keputusan pada gerbang persetujuan | Akses langsung Oracle operasional, perintah ke server produksi, persetujuan oleh agen atas usulnya sendiri, deploy otomatis |

Pertahankan registry MCP, batas langkah dan catatan pemanggilan. Bandingkan kasus identik saat alat baca aktif dan nonaktif. Ukur berapa jawaban lemah yang membaik, biaya waktu tambahan dan jumlah panggilan berulang. Tunda penambahan agen baru sampai satu alur dapat diuji dan dipulihkan.

## 4. Data, pengalaman pengguna dan operasi

### 11 · P1 · Kumpulan uji terlalu sempit untuk menyimpulkan kualitas seluruh kantor

**Teruji lokal.** Dari 90 kasus, ada 41 soal SOP, 22 percakapan, 18 kasus versi atau di luar cakupan, serta sembilan kasus penolakan. Semua 41 soal SOP hanya menargetkan empat nama berkas contoh dengan distribusi 11/10/10/10. [Penghitungan](../../evals/scripts/run_eval.mjs) baris 54–74 menguji apakah nama berkas muncul di lima teratas dan versinya setidaknya sesuai harapan. Ini setara dengan Hit@5 untuk satu dokumen target. Belum ada pengukuran apakah paragraf atau langkah yang dibutuhkan muncul. [Tes Qdrant](../../crates/sop-memory-rag/tests/qdrant_live_test.rs) baris 302–346 memakai 11 kueri positif untuk recall dan p95. Dengan ukuran ini p95 metode tersebut jatuh pada nilai maksimum sampel.

**Pemisahan data.** Pencocokan ID terhadap [data latih](../../training/data/manifest.json) menemukan 72 ID golden di SFT train dan 18 di validasi. Pada BGE-M3, tidak ada kueri identik lintas train dan eval setelah normalisasi huruf dan spasi, tetapi seluruh 18 teks positif unik eval juga muncul di train. Ini wajar untuk pengujian pertanyaan baru atas sumber yang sudah dikenal. Hasil itu tidak mengukur generalisasi ke SOP baru. Temuan ini juga tidak membuktikan model dasar yang dipakai saat ini dilatih dengan 72 kasus tersebut.

**Rancangan awal.** Pertahankan 90 kasus untuk regresi setelah kontrak diselaraskan. Saya menyarankan tambahan 120 kasus privat berlabel manusia yang tidak dipakai melatih atau menyetel parameter. Jumlah ini usulan awal.

| Kelompok | Jumlah | Contoh penilaian |
| --- | ---: | --- |
| Pertanyaan operasional dengan jawaban | 60 | 15 per segmen. Gunakan laporan singkat, singkatan, salah ketik, tabel dan langkah lanjutan |
| Kebingungan sumber | 20 | Dua SOP mirip, versi lama, judul sama, kode mirip, tahap proses berlawanan |
| Tanpa jawaban yang sah | 20 | SOP belum ada, informasi kurang, kasus di luar cakupan. Nilai kapan harus bertanya atau mengeskalasi |
| Percakapan panjang | 20 | Koreksi, perubahan topik, kompaksi, penolakan analisis, konfirmasi dan handover |

Setiap contoh mencatat segmen, pertanyaan anonim, giliran, dokumen dan versi yang sah, bagian atau hash potongan, fakta wajib, larangan dan keputusan akhir. Pisahkan kelompok berdasarkan keluarga dokumen dan waktu. Sediakan data pengembangan terpisah untuk penyetelan. Bila sebuah contoh uji dipakai untuk mengembangkan solusi, pindahkan ke regresi dan ganti dengan contoh tersembunyi lain.

### 12 · P1 · Kurasi T10 membutuhkan hitungan yang dapat direkonsiliasi

[Brief T10](../runbooks/T10-CURATION-BRIEF.md) baris 13–22 mencatat 45 dokumen aktif, 10 kandidat peninjauan, 2.910 aset total, 2.909 menunggu, satu disetujui dan 2.148 hash unik yang menunggu. [Checklist](../runbooks/UAT-SIGNOFF-CHECKLIST.md) baris 42–43 menyebut 2.910 menunggu. Keduanya catatan historis. Hitung ulang pada satu waktu sebelum mengambil keputusan. Seluruh 2.909 caption dalam tabel brief baris 109–115 ditandai `NOOP_VISION`, sehingga belum memberikan deskripsi isi gambar.

Brief memperkirakan pengarsipan 10 dokumen menghapus 613 aset dari antrean. [Arsip](../../crates/triage-engine/src/db/repositories/documents.rs) baris 353 mengubah status dokumen. [Daftar aset](../../crates/triage-engine/src/db/repositories/assets.rs) baris 279–287 memfilter status review, dokumen dan cursor tanpa memeriksa status arsip atau versi aktif. Filter penayangan aset yang disetujui memang terpisah di baris 382–385. Jangan mengasumsikan pengurangan 613 baris pada daftar admin.

**Urutan kerja.** Pemilik SOP menentukan dokumen yang masih berlaku, lalu pisahkan antrean aktif dari riwayat. Kelompokkan gambar identik berdasarkan hash dan periksa kembali konteks pemakaian per dokumen. Tinjau lebih dulu 238 aset yang ditandai untuk perhatian khusus. Gunakan OCR lokal untuk membantu prioritas dan tetap wajibkan persetujuan manusia. Uji pencarian pada PDF hasil pindai dan tabel setelah kurasi. Bagian 6 checklist masih kosong.

### 13 · P2 · Operator menunggu lama dan indikator progres perlu lebih presisi

**Riwayat UAT.** [Progress](../../progress.md) mencatat giliran penggalian informasi sekitar 0,01 detik dan jawaban EBIS bersitasi 80,55 detik pada CPU. Itu satu pengamatan ujung ke ujung. Angka itu tidak mengukur waktu pencarian atau waktu token pertama secara terpisah. [Checklist T9](../runbooks/UAT-SIGNOFF-CHECKLIST.md) baris 67 mencatat timeout pada beban bersamaan. [Handler](../../crates/triage-engine/src/api/handlers/sessions.rs) baris 1585–1598 dan 1645–1649 menahan teks saat verifikasi diperlukan. Karena itu, waktu token pertama dari model dan waktu jawaban yang terlihat dapat berbeda jauh.

**Eksperimen.** Ambil kueri tetap dari empat segmen. Uji satu, dua dan empat pengguna bersamaan, saat cache dingin dan hangat. Catat p50/p95 waktu antre, embedding, Qdrant, reranker, token pertama model, verifikasi, teks pertama yang terlihat dan selesai. Hitung timeout serta persentase respons 429 secara terpisah. Portal dapat menunjukkan judul dan versi sumber sejak awal serta keterangan “memeriksa jawaban” sesuai fase aktual. Jangan tampilkan draf yang belum diverifikasi sebagai panduan final.

**Keputusan belanja.** Bila waktu didominasi pemrosesan prompt, perbaiki pilihan potongan dan penggunaan kembali prefiks. Bila didominasi generasi, uji jawaban singkat dengan langkah wajib tetap lengkap. Jika beban nyata tetap melewati toleransi pengguna, bandingkan llama.cpp dan vLLM pada GPU kantor dengan set uji yang sama. Pertahankan target p95 retrieval ≤800 ms dan TTFT GPU ≤3 detik dari [PRD](../../PRD.md). Sepakati target CPU bersama operator berdasarkan hasil ukur. Belum ada dasar untuk menetapkan SKU GPU tertentu.

### 14 · P2 · Format berkas mengubah hasil verifikasi Windows

**Teruji lokal.** [rustfmt.toml](../../rustfmt.toml) menetapkan Unix. [.gitattributes](../../.gitattributes) baru memaksa LF untuk SQL dan shell. Git menunjukkan 175 berkas Rust berakhiran CRLF dan 31 LF di checkout. Berkas contoh pertama berukuran 1.259 byte dibanding manifest 1.224. Ekspor bersih dari commit yang sama dengan LF meluluskan format, enam fixture dan semua 255 tes eval. Repo kerja tetap tidak lulus pemeriksaan awal.

**Usulan.** Atur LF secara eksplisit untuk Rust, fixture teks, berkas pengetahuan, YAML CI dan skrip yang diuji secara literal. Periksa dampak terpisah pada hash konten dan berkas biner. Buktikan pada checkout Windows dan Linux yang bersih. Pertahankan checksum dan aturan format yang ada. Sinkronkan catatan 100x hanya setelah memeriksa perubahan yang dicakup.

### 15 · P2 · Pisahkan tanggung jawab dan satukan status rilis

[Handler sesi](../../crates/triage-engine/src/api/handlers/sessions.rs) memiliki 2.926 baris termasuk tes. Pencarian dan penanganan kegagalan muncul berulang pada pertanyaan awal, koreksi dan tindak lanjut. `stored_analysis` baris 482–489 mengambil seluruh riwayat dan menelusurinya mundur, sementara [kueri](../../crates/triage-engine/src/db/repositories/sessions.rs) baris 555–565 memakai `fetch_all`. Setelah kontrak dikunci, tambahkan kueri khusus yang mengambil analisis valid terakhir dan bandingkan dengan perilaku lama pada sesi panjang, pesan kosong dan pergantian topik. Pisahkan keputusan tahap, pemilihan bukti dan penyajian SSE secara bertahap.

[Peta kapabilitas](../../spec/capability-map.md) berhenti di F12. [Spec F15](../../spec/SPEC-workflows-and-kanban.md) masih berstatus draf, sedangkan daftar fitur mencatat F15 selesai. Selaraskan referensi dan tautkan bukti per commit. Pertahankan riwayat verifikasi lama sebagai riwayat. Setelah perubahan skema, ulangi latihan pemulihan di lingkungan uji dan cek beberapa jawaban, sitasi, gambar dan persetujuan tertunda di samping kesesuaian jumlah baris.

## 5. Urutan perbaikan dan keputusan upgrade

Kerjakan satu lingkup sampai bukti penerimaannya lengkap, lalu lanjutkan. Urutan berikut adalah rekomendasi untuk rencana kerja. Belum ada persetujuan implementasi atau perubahan status fitur.

| Urutan | Fokus dan penanggung jawab | Bukti sebelum lanjut |
| --- | --- | --- |
| 1 | F5 · pemilik produk dan engineer evaluasi menyepakati kontrak tahap. Pulihkan reproduksibilitas checkout sebagai prasyarat verifikasi. | Spec, rencana dan daftar tugas disetujui. Respons yang benar diterima. Tahap salah, kasus hilang, duplikat, SSE parsial dan jawaban berbeda ditolak. Seluruh pemeriksaan dasar lulus. |
| 2 | F6 · engineer backend memperbaiki sumber Hermes dan identitas bukti | Satu siklus pada skema baru menghasilkan penilaian yang terlacak. Pengulangan aman. Usulan tanpa bukti lengkap tertahan. |
| 3 | T10 dan F2 · Admin SOP menentukan versi resmi dan menyiapkan data independen | Daftar aktif disepakati, antrean terhitung benar, kasus berlabel tersedia, hasil pencarian dilaporkan per segmen. |
| 4 | F3/F10 · engineer triase menguji konteks, penilaian klaim dan pergantian topik | Semua klaim operasional penting pada set penerimaan punya bukti, keluaran konsisten di tiga klien dan tidak ada keputusan prematur. |
| 5 | F15 · engineer otomasi menguji pemulihan, deduplikasi dan persetujuan | Skenario proses mati dan retry lolos. Satu pekerjaan menghasilkan satu dampak yang dapat diaudit. |
| 6 | UAT · operator dan pemilik sistem memutuskan kapasitas dan rilis | Hasil pada konfigurasi target, uji beban, latihan restore, seluruh syarat mutu dan persetujuan tertulis bagian 6 tersedia. |

### Cara memilih upgrade RAG

Bekukan korpus, filter, model dan daftar kueri. Bandingkan hasil per kueri agar setiap selisih bisa dijelaskan. Jalankan semua eksperimen di lingkungan privat.

| Pertanyaan | Perbandingan terkontrol | Kriteria keputusan |
| --- | --- | --- |
| Apakah indikasi teknis dan bahasa sehari-hari sama-sama terlayani? | Dense saja, BM25 saja, hibrida, kemudian hibrida dengan token khusus | Hit@1 kode mirip, Recall@5 bagian, nDCG@5, salah pilih segmen, penolakan yang tepat |
| Apakah indeks kandidat menjadi masalah? | Pencarian dense eksak dan perkiraan pada embedding identik | Pisahkan kehilangan kandidat indeks dari kesalahan relevansi model |
| Apakah potongan tetangga atau reranker membantu? | Ubah satu variabel tiap percobaan. Bandingkan tetangga mati/aktif, lalu tanpa reranker vs 10/20 kandidat | Ukur langkah wajib yang terbawa, token, p95, jawaban tanpa dukungan. Tolak kenaikan mutu yang melanggar batas wajib |
| Perlukah model lain? | Setelah retrieval stabil, bandingkan model saat ini dengan satu kandidat lokal pada bukti yang identik | Gunakan penilaian buta oleh operator, kualitas klaim, waktu sampai jawaban berguna, dan biaya per kasus selesai |

**Cara membaca kegagalan.** Jika bagian SOP yang benar tidak masuk kandidat, periksa parser, indeks dan pencarian. Jika ada di kandidat tetapi hilang dari prompt, periksa urutan dan anggaran. Jika ada di prompt namun jawaban salah, prioritaskan instruksi, verifikasi dan model. Jika jawaban benar tetapi hasil kerja salah, periksa alur dan persetujuan.

Pertahankan ambang resmi faithfulness ≥95%, Recall@5 ≥90%, keputusan prematur nol, penolakan yang diwajibkan 100% dan kebocoran versi kedaluwarsa nol. Laporkan pembilang serta penyebut per segmen. Tambahkan ukuran manfaat kantor berupa waktu penyelesaian kasus, jumlah pengulangan pertanyaan, proporsi eskalasi yang tepat dan waktu sampai SOP yang kurang diperbaiki. Tunda fine-tuning berikut, penambahan basis data graf baru, serta migrasi framework sampai ada kegagalan terukur yang memang membutuhkan perubahan itu.

## 6. Catatan verifikasi dan cara mengulang

| Pemeriksaan pada 14 Desember 2026 | Hasil sesi ini |
| --- | --- |
| `powershell -ExecutionPolicy Bypass -File .\init.ps1` | Berhenti pada format Rust, kode 1. Dua catatan 100x berstatus stale. Kedua pemeriksaan langsung yang dipanggil skrip lulus. |
| `node evals/scripts/validate_cases.mjs`, `validate_domain_pack.mjs`, `validate_ci.mjs` | Lulus untuk 90 kasus, 4 dokumen domain dan 4 job CI. Validasi ini tidak menjalankan GitHub Actions. |
| `node evals/scripts/seed_fixtures.mjs --check` dan `node --test --test-reporter=tap "evals/tests/*.test.mjs"` | Checkout kerja gagal pada ukuran berkas dan 238/255 tes lulus. Ekspor LF terpisah lulus 6 berkas, 6.719 byte, 255/255 tes dan `cargo fmt --all -- --check`. |
| `node evals/scripts/calibration.mjs --report` | 15/15 label cocok, satu kelas saja. |
| `pnpm.cmd --dir web run` dengan `typecheck`, `lint`, `test:cov`, `build`, `check:bundle`, `check:offline` | Typecheck, lint, build, ukuran bundle dan pemeriksaan offline lulus. Bundle terbesar 389.573 byte, 19 berkas diperiksa. Vitest pernah lulus 328/328 dengan cakupan baris 96,72%, tetapi dua pengulangan lain hanya 320/328 dan 327/328. Dengan dua worker, 328/328 lulus dengan cakupan baris 96,70%. |
| Python 3.13 dengan `-m pytest training/tests -q` | 48 lulus dan 22 subtes lulus memakai dependensi lokal serta direktori sementara yang dapat ditulis. |
| `gitleaks detect --source . --redact --no-banner` | 264 commit dipindai, tidak ada temuan pada riwayat yang diperiksa. |
| Rust lengkap, PostgreSQL, Qdrant, inferensi langsung, browser E2E dan beban UAT | Belum diverifikasi ulang. `cargo metadata --offline --locked` membutuhkan calamine 0.39.0, cache lokal menyediakan 0.38.0. Perintah `cargo llvm-cov` tidak terpasang. Pembungkus VM mengganti sumber di direktori build jarak jauh, sehingga tidak dijalankan dalam audit ini. |

**Catatan stabilitas portal.** Pada pengulangan 327/328, [tes formulir workflow](../../web/src/features/admin/WorkflowsPage.test.tsx) baris 184 melewati batas 5.000 ms. Perintah `pnpm.cmd --dir web exec vitest run --coverage --maxWorkers=2 --minWorkers=1` meluluskan 28 berkas tanpa mengubah batas waktu. Satu pengulangan ini belum memastikan akar masalah delapan kegagalan lainnya. Bandingkan beberapa pengulangan dengan jumlah worker tetap dan ukur waktu per jenis formulir sebelum mengubah konfigurasi.

**Resep reproduksi tanpa memanggil model.** Gunakan salinan uji commit `cd0b493`. Untuk perbandingan LF, ekspor dengan `git -c core.autocrlf=false archive` ke folder sementara, sediakan dependensi YAML yang sama, lalu ulangi format, pemeriksaan fixture dan tes Node. Jangan menulis ulang berkas asli selama pembandingan.

1. Jalankan `runMock` dari `evals/scripts/run_eval.mjs` sebagai kontrol. Pada pengulangan, bungkus `createMockTriageFetch`, pertahankan `setCase` dan ganti hanya field JSON `"stage":"ANALYZE"` menjadi `"stage":"CONFIRM"` di respons event-stream. Hitung alasan kegagalan `expected_state ANALYZE`.
2. Dalam memori saja, berikan hasil simulasi ke `evaluate` dengan `judge.present=true` dan `metrics.faithfulness=1` untuk dua kategori retrieval. Ulangi dengan subset sintetis berisi satu soal SOP dan sembilan penolakan yang berhasil. Jangan simpan hasil simulasi sebagai hasil model.
3. Berikan urutan token, notice pengganti dan done ke `parseSseStream`. Bandingkan dengan reducer React. Berikan dua hit yang hanya berbeda versi ke `citationList` dan periksa panjang keluarannya.
4. Bandingkan kolom tabel hasil migrasi dengan `PostgresTraceSource`. Sesudah tersedia basis data uji, jalankan `cargo test -p hermes-eval --test pipeline_e2e_test postgres_trace_source_filters_active_sessions_and_detects_refusals` dengan konfigurasi PostgreSQL uji aktif. Pastikan tes benar-benar masuk ke pemanggilan sumber.

## 7. Referensi publik yang ditelaah

| Sumber | Penerapan untuk MO NCX |
| --- | --- |
| [Qdrant · Hybrid and Multi-Stage Queries](https://qdrant.tech/documentation/search/hybrid-queries/) | Bandingkan RRF dan bobot pada data pengembangan. Ukur ulang pada data terpisah. Hindari menyalin bobot dari contoh. |
| [NIST · trec_eval di GitHub](https://github.com/usnistgov/trec_eval) | Acuan perhitungan recall dan nDCG dengan penilaian relevansi eksplisit. |
| [Ragas · Faithfulness](https://docs.ragas.io/en/stable/concepts/metrics/available_metrics/faithfulness/) | Periksa dukungan tiap klaim terhadap konteks yang diberikan. Pertahankan metrik per jawaban yang sudah ada sebagai ukuran terpisah. |
| [Liu dkk. · Lost in the Middle, TACL 2024](https://aclanthology.org/2024.tacl-1.9/) | Uji pengaruh posisi bukti di awal, tengah dan akhir prompt. Dampak pada model lokal perlu diukur sendiri. |
| [Anthropic · Demystifying evals for AI agents](https://www.anthropic.com/research/demystifying-evals-for-ai-agents) | Ulangi tugas, nilai percakapan dan hasil nyata dalam sistem, gabungkan pemeriksaan program, penilai model dan manusia. |
| [llama.cpp · dokumentasi server di GitHub](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md) | Pisahkan kecepatan pemrosesan prompt, generasi, pemakaian cache dan waktu yang dialami operator. |
| [LangGraph · Fault tolerance](https://docs.langchain.com/oss/python/langgraph/fault-tolerance) | Acuan desain retry dan idempotensi yang dapat diterapkan di Rust tanpa mengganti framework. |
| [AWS · Transactional outbox](https://docs.aws.amazon.com/prescriptive-guidance/latest/cloud-design-patterns/transactional-outbox.html) | Catat perubahan dan pekerjaan sinkronisasi secara atomik. Konsep ini dapat diterapkan pada PostgreSQL lokal. |
| [PostgreSQL · SELECT](https://www.postgresql.org/docs/current/sql-select.html) | Pahami batas `SKIP LOCKED` sebagai mekanisme pembagian klaim antrean. Pemulihan efek eksternal memerlukan deduplikasi tersendiri. |
| [Git · gitattributes](https://git-scm.com/docs/gitattributes) | Tetapkan LF untuk berkas sensitif terhadap format dan checksum lintas platform. |
