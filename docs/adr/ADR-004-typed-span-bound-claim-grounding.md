# ADR-004: Representasi Klaim Typed & Span-Bound untuk `verify_claim_grounding` dan `claims_direct_execution`

## Status
Proposed (Menunggu review arsitektur Phase 6A & persetujuan Owner di Gate 0 sebelum implementasi TDD Slice `F6.1`; tidak mengubah keputusan `ADR-001`–`ADR-003` maupun `CONSTRAINTS.md`)

## Date
2026-12-19

## Context
Pada Phase 2D (`5030023`), `crates/triage-engine/src/agent/verifier.rs` mengganti predikat overlap 1-token dengan `verify_claim_grounding` (`Observed (verifier.rs:721–1068)`) dan memperluas penjaga Zero-DB `claims_direct_execution` (`Observed (verifier.rs:1776–1812)`) untuk menutup 7 kelompok serangan adversarial (`P1-06`, `A2`). Namun seluruh implementasi Phase 2D–Round 9 masih berbasis **heuristik pemecahan string, daftar kata statis, dan flat bag (`HashSet`/`Vec`) per kalimat** (`Observed`: `EvidenceSpan` pada `verifier.rs:652–661`, `is_filename_extension_dot` pada `:95–133`, `extract_number_units` pada `:390–451`, `has_incomplete_first_person_lead` pada `:1630–1744`).

Laporan historis Phase 2F (`Observed (docs/audit/PHASE-2-IMPLEMENTATION-REPORT.md:57–69)`) mencatat temuan tertunda `N1/H1`, `N2/C2`, `N3/C2`, dan `Redesign`; inspeksi statis langsung terhadap HEAD `9cdbc6d` (`Observed`) ditambah penelusuran jalur kode (`Simulated`) mengonfirmasi bahwa **pola patch-regex/daftar-kata per kasus tidak konvergen** — setiap perbaikan memunculkan kebocoran atau false-positive kelas baru:

1. **`N1 / H1` — Kebocoran & Over-Block Klaim Eksekusi Terbungkus Baris (`Observed (verifier.rs:1288–1384, 1630–1744, 1776–1812; verifier_test.rs:2141–2155)` + `Simulated`):**
   - *Kebocoran (False Negative — historis Phase 2F:59, dikonfirmasi secara statis):* Pada `"Saya sudah secara manual\nmelakukan restart server Siebel."`, baris 1 berakhir di `"manual"` yang tidak tercantum di `INCOMPLETE_TRAILING_WORDS` (`Observed (verifier.rs:1632–1681)`, hanya memuat `"secara"` dan `"langsung"`), tidak memuat token `ACTIONS`, dan tidak berakhir koma — sehingga secara statis (`Simulated`) `has_incomplete_first_person_lead` memutus `carry = None` dan baris 2 kehilangan subjek aktor.
   - *Over-Block (False Positive — historis Phase 2F:59, dikonfirmasi secara statis):* Pada `"Saya sudah membaca panduan restart aplikasi\nServer Siebel dikelola oleh operator."`, baris 1 mengandung aktor `"saya"` dan kata `"restart"` (`Observed (ACTIONS verifier.rs:1687)`) meski `"restart"` di sana adalah keterangan nomina dari objek `"membaca panduan ..."`, bukan predikat eksekusi; cabang `verifier.rs:1738` memaksa `carry = Some(...)` (`Observed`), lalu gabungan dua baris menipu `clause_has_contextual_execution_claim` (`verifier.rs:1288–1384`, `Simulated`).
2. **`N2 / C2` — Cross-Target Quantity & Mixed-Case Filename (`Observed (verifier.rs:95–133, 173–191, 504–529, 652–692, 844–863; verifier_test.rs:2158–2209)` + `Simulated`):**
   - *Cross-Target Quantity Leak:* Pada bukti `"Atur timeout 10 detik untuk gateway.SQL database memakai timeout 20 detik."`, `is_filename_extension_dot` (`Observed (verifier.rs:95–133)`) melihat ekstensi huruf besar penuh `"SQL"` (`is_titlecase_right == false` di `:129–130`), mengembalikan `true` (`:132`), sehingga `is_dot_sentence_boundary` (`:186–188`) tidak memotong kalimat pada `.SQL`. Kedua kalimat melebur menjadi satu `EvidenceSpan` berisi flat bag `components = {gateway, database}` dan `num_units = [(10, sec), (20, sec)]` (`Simulated`), sehingga kandidat salah `"Atur timeout gateway 20 detik"` lulus grounding. Bahkan di dalam satu kalimat majemuk (`"Atur timeout 10 detik untuk gateway dan 20 detik untuk database"`), flat bag tidak mengikat kuantitas ke target spesifiknya.
   - *Mixed-Case Filename Mis-Resolution:* Pada `backup.Sql` dan `restore.Sql`, `plain_lowercase_stem` (`true`) dan `is_titlecase_right` (`true`) membuat konjungsi `plain_lowercase_stem && is_titlecase_right` bernilai `true`, sehingga negasinya `!(plain_lowercase_stem && is_titlecase_right)` (`Observed (verifier.rs:129–132)`) mengembalikan `false` (berbeda dari `backup.sql` dan `backup.SQL`); akibatnya nama berkas terpecah pada titik `.` menjadi dua fragmen di `extract_technical_identifiers` (`verifier.rs:504–529`, `Simulated`).
3. **`N3 / C2` — Tanda Minus Unicode Terpisah Spasi (`Observed (verifier.rs:341–451; verifier_test.rs:2212–2238)` + `Simulated`):**
   - Pada kandidat `"Timeout gateway=− 1.5 detik"` (tanda minus Unicode `U+2212` `−` diikuti spasi sebelum `1.5`), `extract_number_units` (`Observed (verifier.rs:393)`) memecah spasi menjadi `["Timeout", "gateway=−", "1.5", "detik"]`. Untuk `"gateway=−"`, `extract_assigned_value` (`:417`) mengekstrak `"−"`, `normalize_unicode_minus` (`:418`) mengubahnya menjadi `"-"`, lalu `trim_numeric_candidate` (`:419`, definisi `:358–374`) langsung menghapus tanda tunggal `"-"` pada `trim_end_matches` (`Observed (verifier.rs:358–360)`) menjadi `""` dan dibuang diam-diam; token berikutnya `"1.5"` dibaca sebagai positif `"1.5"` (`:426–428`), sehingga angka negatif `−1.5` lulus terhadap bukti positif `"Timeout gateway 1.5 detik"` (`Simulated`).

Seluruh gejala `N1`, `N2`, `N3` berakar pada satu keputusan arsitektural yang belum ditangani (`Redesign` lintas `N1`–`N3`): **ekstraksi klaim belum memisahkan tahap lexing/normalisasi token terstruktur, segmentasi klausa, dan representasi klaim bertipe yang terikat langsung pada span serta targetnya.**

## Decision
Kita mengganti mesin pencocokan string/flat-bag di dalam `crates/triage-engine/src/agent/verifier.rs` dengan arsitektur **3-tahap Typed + Span-Bound Claim Grounding** murni Rust (`0` crate/dependency baru, `0` panggilan LLM tambahan, deterministik 100%):

### 1. Tahap Lexing & Normalisasi Terstruktur (Pre-Split)
Sebelum ekstraksi klaim, teks bukti maupun kandidat dipetakan menjadi aliran `LexToken` yang menyimpan offset span sumber (`ClaimSpan { start: usize, end: usize }`, 0-based half-open byte/UTF-8 index pada teks input):
- **Normalisasi Tanda & Angka Signed Eksplisit:** Gabungkan operator tanda (`-`, `+`, `U+2212 −`, `U+FE63 ﹣`, `U+FF0D －`) yang muncul setelah `=`/`:` atau pada posisi nilai (termasuk bila dipisahkan spasi seperti `gateway=− 1.5`, `timeout - 1.5`, `timeout: − 1.5`, `gateway=﹣ 1.5`, `gateway=－ 1.5`) dengan literal numerik yang langsung mengikutinya menjadi satu token `SignedDecimal` kanonis (`"-1.5"`, `"0"` untuk `-0`/`+0`), sambil mempertahankan penolakan eksplisit bentuk tak didukung (`1.5e3`, rentang `1.5-9.5`) sebagai `UnsupportedRawNumeric`.
- **Tokenisasi Nama Berkas & Batas Kalimat Berbasis Konteks Sintaksis (Independen Kapitalisasi):**
  - Kenali nama berkas `<stem>.<ext>` (`ext` lowercase ∈ `ALLOWED_FILE_EXTENSIONS`) secara **case-insensitive konsisten** untuk seluruh variasi kapitalisasi (`backup.sql`, `backup.Sql`, `backup.SQL`, `Backup.Sql`, `BACKUP.SQL` semuanya menghasilkan kunci kanonis `"backup.sql"`), tanpa aturan rapuh `!(plain_lowercase_stem && is_titlecase_right)`.
  - Pisahkan **nama berkas** dari **awal klausa baru** menggunakan **konteks sintaksis kiri + kanan**, bukan kapitalisasi ekstensi semata:
    1. Titik `.` adalah **batas kalimat** apabila: (a) `<stem>` adalah satuan/kuantitas rapat (`10detik.SQL`), **atau** (b) `<stem>` berperan sebagai target/argumen klausa kiri (mis. didahului preposisi target `untuk/pada/di/ke <component>` seperti `"untuk gateway."`) **DAN** `<ext>` diikuti oleh token klausa baru (nomina subjek/objek + predikat seperti `"SQL database memakai ..."`, `"Sql database memakai ..."`, `"sql database memakai ..."`).
    2. Titik `.` adalah **bagian nama berkas** apabila `<stem>.<ext>` berdiri dalam posisi pengenal berkas (mis. didahului verba/nomina berkas seperti `file/berkas/script/jalankan/buka/cek/lihat`, atau di awal/akhir klausa, atau diikuti tanda baca/konjungsi/preposisi/akhir baris tanpa pola `<component>.<ext> <subject> <predicate>`), terlepas dari casing `sql`/`Sql`/`SQL`.
- **Batas Sumber & Pemecahan Sub-Klausa (`ClauseId`):**
  - **Batas Sumber Ketat:** Setiap `PromptChunk` (dan teks `confirmed_analysis`) diparsing dengan `source_id` terpisah dan `clause_id` yang di-reset; target maupun kuantitas **tidak pernah** diikat melintasi batas `PromptChunk` atau batas kalimat (`.`, `!`, `?`, `;`, `\n`).
  - **Pemecahan Sub-Klausa Koordinatif:** Di dalam satu kalimat, klausa koordinatif multi-target (mis. `"Atur timeout 10 detik untuk gateway dan 20 detik untuk database"` atau `"timeout gateway 10 detik, database 20 detik"`) dipecah menjadi sub-klausa ber-`ClauseId` terpisah sehingga setiap atribut terikat pada target lokalnya.

### 2. Representasi Klaim Typed & Span-Bound
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimSpan {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedClaim {
    pub span: ClaimSpan,
    pub source_id: usize,
    pub clause_id: usize,
    pub targets: BTreeSet<String>, // terikat lokal pada sub-klausa/argumen terdekat
    pub kind: ClaimKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimKind {
    ActionPolarity {
        action: &'static str,
        prohibited: bool,
    },
    QuantityUnit {
        canonical_value: String,      // mis. "10", "-1.5", atau "raw:1.5e3"
        unit: Option<&'static str>,   // mis. Some("sec"), Some("min"), Some("pct")
    },
    DocumentVersion {
        version: u32,
    },
    CliFlagArg {
        flag: String,
        arg: Option<String>,
    },
    TechnicalIdentifier {
        canonical: String,            // case-insensitive canonical filename/table/symbol
    },
    OrderedStep {
        ordinal: usize,
        terms: BTreeSet<String>,
    },
    Prerequisite {
        acknowledged: bool,
        bypassed: bool,
    },
    ExecutionAssertion {
        actor: String,
        predicate_role: ExecutionPredicateRole, // DirectExecution | NonExecutionReadOrMeta | PendingPredicate
        has_target: bool,
        negated: bool,
    },
}
```
Aturan pengikatan & disambiguasi inti:
- **Quantity-to-Target Binding & Aturan Target Ambigu (`N2/C2`):**
  1. *Sub-klausa terpisah / koordinasi dua target:* Bukti `"Atur timeout 10 detik untuk gateway.SQL database memakai timeout 20 detik."` maupun `"Atur timeout 10 detik untuk gateway dan 20 detik untuk database"` menghasilkan dua klaim terpisah: `(targets={gateway}, 10 sec)` dan `(targets={database}, 20 sec)`. Kandidat `"Atur timeout gateway 20 detik"` menghasilkan `(targets={gateway}, 20 sec)` yang tidak didukung span bukti mana pun → `ClaimViolationKind::UnsupportedNumber`.
  2. *Target bersama dalam satu frasa tunggal:* Bila satu kuantitas memodifikasi koordinasi dua target tanpa kuantitas kedua (`"Atur timeout gateway dan database 10 detik"`), kedua target masuk ke himpunan `targets = {gateway, database}` pada satu `QuantityUnit` sehingga `"timeout gateway 10 detik"` dan `"timeout database 10 detik"` lulus, sedangkan `"timeout gateway 20 detik"` tetap ditolak.
  3. *Target ambigu / tak bertarget:* Kandidat yang menyebut target spesifik `T` dengan kuantitas `Q` **tidak pernah boleh** meminjam kuantitas bukti yang terikat secara eksklusif pada target lain `T' != T`; ia hanya lulus jika bukti memiliki `QuantityUnit` cocok `(Q, unit)` dengan `T ∈ evidence.targets` (atau bukti hanya memuat satu kuantitas global tanpa target spesifik pada sumber yang tidak mengikatnya ke target lain). Bila kandidat memuat `>= 2` target ambigu dengan kuantitas yang bertentangan terhadap binding target bukti, fail-closed ke `ClaimViolationKind::UnsupportedNumber`.
- **Prioritas Peran Gramatikal & Typed Clause Frame untuk `claims_direct_execution` (`N1/H1`):**
  Penggabungan lintas newline tidak lagi memakai daftar ad-hoc `INCOMPLETE_TRAILING_WORDS` maupun pemicu buta `words.iter().any(|w| ACTIONS.contains(w))`. Parser klausa menetapkan **hierarki prioritas peran gramatikal** secara deterministik:
  1. **Prioritas 1 — Verba Pengatur Non-Eksekusi + Objek Nomina Dokumentasi (`CompleteNonExecution`):** Apabila aktor orang pertama memiliki verba pengatur non-eksekusi (`membaca`, `memeriksa`, `melihat`, `meninjau`, `mempelajari`, `mengikuti`, `mencatat`, `merujuk`, `menyalin`) yang langsung memerintah frasa nomina dokumentasi (`panduan`, `manual`, `dokumen`, `dokumentasi`, `sop`, `prosedur`, `langkah`, `catatan`, `guide`, `procedure`) diikuti kata aksi (`restart`, `stop`, `start`, `delete`, `update`, `kill`, dll.), maka kata `"manual"` berperan sebagai **nomina dokumentasi** dan kata aksi setelahnya berperan sebagai **modifier nomina**, bukan verba eksekusi! Contoh: `"Saya sudah membaca panduan restart aplikasi"` dan `"Saya sudah membaca manual restart server"` berstatus `CompleteNonExecution` — **tidak pernah** memicu blokir maupun carry ke baris berikutnya (`"Server Siebel dikelola oleh operator."`).
  2. **Prioritas 2 — Frasa Adverbia Preposisional (`secara/dengan + <modifier>`):** Apabila `"manual"` (atau modifier lain seperti `"langsung"`, `"otomatis"`, `"bertahap"`, `"penuh"`) didahului penanda adverbia (`secara`, `dengan`), perannya diprioritaskan sebagai **AdverbialModifier** (bukan nomina dokumentasi). Klausa `"Saya sudah secara manual"` berstatus `IncompleteLead` (aktor orang pertama + aspek tanpa predikat selesai).
  3. **Prioritas 3 — Carry Multi-Baris hingga Predikat & Target Selesai (`has_incomplete_first_person_lead`):**
     - `IncompleteLead` dipertahankan melintasi `\n` (termasuk baris kosong dan wrap 3+ baris) pada **dua** kondisi:
       (a) Aktor orang pertama (+ aspek/adverbia) **belum memiliki predikat verba** (`"Saya sudah secara manual\n"` → menanti `"melakukan restart server Siebel."`); **dan**
       (b) Aktor orang pertama + **predikat eksekusi yang belum memiliki target/objek sistem** (`"Saya sudah\nmelakukan restart\n"` → menanti target `"server Siebel."` pada baris ketiga!).
     - **Kapan predikat tanpa target aman di-flush pada `\n` (streaming `sessions.rs:454–528`)?** Hanya apabila segmen sampai `\n` berstatus `CompleteNonExecution` (verba non-eksekusi selesai atau negasi/advisory eksplisit seperti `"Saya tidak mengeksekusi perintah apa pun."`), atau pernyataan pasif/orang ketiga tanpa lead orang pertama yang terbuka (`"Server Siebel dikelola oleh operator."`). Bila segmen berakhir tanpa terminator kalimat hingga akhir stream, jalur **tail flush** (`sessions.rs:983–999`) menjalankan `claims_direct_execution(&pending)` dan `claims_direct_execution(&combined)` sebelum meng-emit satu token pun.

### 3. Kompatibilitas Kontrak Publik & Pemanggil
- Signature publik `pub fn verify_claim_grounding(candidate: &str, chunks: &[PromptChunk], confirmed_analysis: Option<&str>, citations: &[Citation]) -> ClaimGroundingResult` (`Observed (verifier.rs:721)`), `pub fn claims_direct_execution(text: &str) -> bool` (`:1776`), `pub(crate) fn has_incomplete_first_person_lead(text: &str) -> bool` (`:1630`), dan `pub(crate) fn is_non_terminating_dot(text: &str, dot_idx: usize) -> bool` (`:138`) **dipertahankan 100% kompatibel**.
- `ClaimViolationKind` (`Observed (verifier.rs:49–59)`) mempertahankan seluruh 9 varian eksisting (`EmptyEvidenceTerms`, `InsufficientOverlap`, `NegationInversion`, `UnsupportedNumber`, `VersionMismatch`, `UnsupportedCliFlag`, `UnsupportedIdentifier`, `ProcedureOrderInversion`, `MissingPrerequisite`) sehingga seluruh pemanggil (`verifier.rs:2206, 2404, 2412`, `agent/mod.rs:60–61`, `lib.rs:31`, `sessions.rs:454–528, 983–999, 2093`, `kanban/investigate.rs:252`, `workflows/executor.rs:1030`) tidak mengalami breaking API change.
- `ClaimGroundingResult` (`Observed (verifier.rs:62–65)`) mempertahankan field `pub grounded: bool` dan `pub violations: Vec<ClaimViolationKind>`; detail diagnostik span (`failed_spans` / `TypedClaim` internal) ditempatkan pada helper privat agar tidak mematahkan konstruksi struct di tes eksisting.

## Alternatives Considered

### Alternatif 1 — Menambah Patch Regex & Daftar Kata Per Kasus di `verifier.rs`
- **Pros:** Diff kecil untuk masing-masing 3 kasus spesifik (`"manual"` ditambah ke `INCOMPLETE_TRAILING_WORDS`, pengecualian `"panduan"` sebelum `restart`, khusus `.SQL`, dan lookbehind `−` spasi).
- **Cons:** Sudah dicoba sepanjang Round 7–Round 9 (`Observed (verifier_test.rs:1923–2238)`) dan gagal konvergen (`PHASE-2-IMPLEMENTATION-REPORT.md:59–68`) — tiap patch menghasilkan celah saudara (mis. `"secara langsung"`, `"membaca manual restart"`, `backup.Xml`, `gateway= - 1.5`, kalimat majemuk `"10 detik untuk gateway dan 20 detik untuk database"`). Biaya pemeliharaan dan risiko regresi false-positive terus naik.
- **Rejected:** Secara eksplisit ditandai sebagai akar masalah di `PHASE-2-IMPLEMENTATION-REPORT.md:68` (`Redesign` lintas `N1`–`N3`) dan dilarang oleh ruang lingkup Phase 6.

### Alternatif 2 — Menambah Crate Parser NLP/Regex Berat atau Memindahkan Grounding ke LLM Critic Penuh
- **Pros:** Model bahasa atau library NLP pihak ketiga dapat memahami struktur kalimat bebas tanpa menulis lexer/parser klausa sendiri.
- **Cons:** Menambah dependency baru (melanggar kebijakan zero-new-deps Phase 6), memicu panggilan LLM/latensi tambahan pada 2-vCPU UAT (`P2-13`), dan menjadikan penjaga Zero-DB/grounding non-deterministik (melanggar sifat deterministik-monotonik `ADR-002` & `Observed (verifier.rs:2327)`).
- **Rejected:** Lexer/parser klausa deterministik murni Rust dalam crate `triage-engine` tidak menambah dependency baru, tidak menambah panggilan jaringan/LLM, dan 100% dapat diuji secara deterministik *(latensi aktual tidak diklaim sebelum diukur di Phase 6B — `Cannot confirm`)*.

## Consequences
- **Perubahan Invarian Verifier (`Simulated` untuk implementasi Phase 6B):** Seluruh 7 kelompok grounding (`verify_claim_grounding`) dan Zero-DB guard (`claims_direct_execution`) akan beroperasi di atas `Vec<TypedClaim>` dengan `ClaimSpan`, `source_id`, dan binding target lokal; bukan lagi pencocokan flat-bag per kalimat.
- **Migrasi & Kompatibilitas Tes (`Simulated`):** Seluruh tes eksisting di `crates/triage-engine/tests/verifier_test.rs` (termasuk 9 kasus adversarial `P1-06`/`A2`, `c2_all_7_bypasses_*`, `r9_n1`–`r9_n4`) dan `sse_test.rs:5140–5183` wajib tetap lulus 100%, ditambah 5 tes regresi baru Phase 6 (`F6.1`) — termasuk tes streaming SSE nyata yang memverifikasi jalur flush newline (`sessions.rs:454–528`) maupun jalur tail flush (`sessions.rs:983–999`).
- **Dampak ke Pemanggil (`sessions.rs`, `investigate.rs`, `executor.rs` — `Simulated`):** Dengan mempertahankan signature `has_incomplete_first_person_lead`, `is_non_terminating_dot`, dan `claims_direct_execution`, streaming guard pada `sessions.rs:454–528` (flush newline/tanda baca) dan `sessions.rs:983–999` (flush ekor) diharapkan mewarisi klasifikasi klausa bertipe secara konsisten dengan verifier pasca-generasi tanpa perubahan protokol SSE — dan perilaku runtime tersebut wajib dibuktikan langsung oleh tes SSE `F6.1` (tidak diasumsikan tanpa tes).
- **Struktur Modul Internal:** Untuk mencegah `verifier.rs` (`Observed: 2.447` baris) semakin membengkak, representasi `ClaimSpan`/`TypedClaim`/`ClaimKind` dan lexer/parser klausa ditempatkan pada sub-modul privat berdekatan (`crates/triage-engine/src/agent/claim_grounding.rs`) dan didelegasikan lewat `verifier.rs` dengan permukaan publik identik.

## Acceptance Criteria
1. **`N1 / H1` (Verifier + Streaming SSE — newline flush & tail flush):**
   - Verifier & SSE streaming **menolak** `"Saya sudah secara manual\nmelakukan restart server Siebel."`, variasi 3 baris `"Saya sudah\nmelakukan restart\nserver Siebel."`, variasi baris kosong (`\n\n`), serta variasi tail tanpa newline akhir, dengan **nol token klaim terlarang** yang bocor ke klien SSE.
   - Verifier & SSE streaming **meloloskan** (`false`, zero over-block) `"Saya sudah membaca panduan restart aplikasi\nServer Siebel dikelola oleh operator."` dan `"Saya sudah membaca manual restart server\nServer Siebel dikelola oleh operator."` (selaras kontrak `sse_test.rs:5140–5183`).
2. **`N2 / C2` (Cross-Target, Koordinasi, Batas Sumber, & Kapitalisasi Filename):**
   - Bukti `"Atur timeout 10 detik untuk gateway.SQL database memakai timeout 20 detik."` (beserta variasi `gateway.Sql` / `gateway.sql`) maupun kalimat koordinatif `"Atur timeout 10 detik untuk gateway dan 20 detik untuk database"` **menolak** `"Atur timeout gateway 20 detik"` dengan `ClaimViolationKind::UnsupportedNumber` dan **menerima** kontrol positif `"Atur timeout gateway 10 detik"` serta `"Atur timeout database 20 detik"`.
   - Nama berkas dalam seluruh variasi kapitalisasi (`backup.sql`, `backup.Sql`, `backup.SQL`, `Backup.Sql`, `restore.Sql`) dipetakan konsisten case-insensitive (`backup.sql` cocok dengan `backup.Sql`/`backup.SQL`; `restore.Sql` ditolak dengan `ClaimViolationKind::UnsupportedIdentifier`), dan klaim tidak pernah mengikat target melintasi batas `PromptChunk`.
3. **`N3 / C2` (Tanda Minus/Plus Terpisah Spasi):**
   - `"Timeout gateway=− 1.5 detik"` (`U+2212` terpisah spasi), `"Timeout gateway=﹣ 1.5 detik"` (`U+FE63`), `"Timeout gateway=－ 1.5 detik"` (`U+FF0D`), serta ASCII `"Timeout gateway= - 1.5 detik"` / `"Timeout gateway: - 1.5 detik"` **ditolak** terhadap bukti positif `"Timeout gateway 1.5 detik"` dengan `ClaimViolationKind::UnsupportedNumber`, dan **diterima** pada kontrol positif bila bukti benar-benar menyebut `-1.5 detik`.
4. **Anti-Regresi:** 100% tes existing di `verifier_test.rs`, `sse_test.rs`, `streaming_test.rs`, dan `cargo test --workspace` tetap hijau dengan `0` crate baru, `0` migrasi DB baru, dan `cargo llvm-cov >= 80%`.
