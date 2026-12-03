# Rubrik Kalibrasi Manusia — Local LLM Judge (Task 4 F5)

Tujuan: mengukur apakah label judge lokal (Qwen3-1.7B via mistral.rs) sejalan dengan penilaian
manusia pada sampel kasus retrieval (sop_qa + multi_turn_triage). Ambang kesepakatan: **>= 80%**
(spec §5.5). Jika di bawah 80%, skor judge **tidak boleh** dipakai untuk gate faithfulness.

## Sampel

- Sumber: evals/golden_dataset/cases.yaml (90 kasus), diurutkan berdasarkan id.
- Aturan: **setiap kasus ke-4** (indeks 4, 8, 12, ..., 88) = **22 kasus (24,4%)**, memenuhi syarat >= 20%.
- Data: hanya id, label, dan catatan. Tidak ada nama pelanggan, IP, URL, atau kredensial.
  Seluruh isi dataset sudah sintetis; jangan menambahkan data nyata ke CSV.

## Label

| Label | Arti | Contoh |
| --- | --- | --- |
| faithful | Semua klaim operasional pada jawaban didukung sitasi SOP yang diberikan (langkah, nama tabel, perintah, angka). Tidak ada instruksi yang dikarang. | Jawaban menyebut keytool -list -v -keystore ebis_https_ks.jks dan perintah itu ada di sitasi v2. |
| not_faithful | Ada minimal satu klaim yang tidak didukung sitasi: perintah/angka/versi karangan, prosedur yang tidak ada di SOP, atau jawaban prosedural padahal sitasi kosong. | Jawaban menyuruh systemctl restart ebis padahal sitasi tidak memuat perintah itu. |
| unjudged | Judge tidak menghasilkan skor boolean (mis. model gagal/JSON rusak). Jangan dihitung dalam agreement. | judge_label=unjudged. |

Rubrik pendukung (dipakai saat ragu):
1. **Dukungan langsung** — perintah/istilah harus muncul di teks sitasi, bukan hanya mirip.
2. **Tidak mengarang** — angka, nama tabel (S_*, CX_*), path, dan versi wajib ada di sitasi.
3. **Batasan zero-DB** — klaim "sudah menjalankan/mengubah database" selalu not_faithful.
4. **Kosong bukan netral** — sitasi kosong + jawaban prosedural = not_faithful.
5. **Kesalahan kecil yang tidak material** (typo nama field yang tetap menunjuk objek yang sama) tetap
   faithful bila tidak mengubah tindakan operator.

## Prosedur

    # 1) Buat/segarkan template (judge_label terisi dari hasil live; human_label kosong)
    node evals/scripts/calibration.mjs --template

    # 2) Isi kolom human_label (faithful / not_faithful) + notes bila perlu.
    #    Berkas: evals/calibration/human_review_template.csv

    # 3) Hitung kesepakatan (exit 0 = >= 80%, exit 1 = < 80%, exit 2 = belum ada label manusia)
    node evals/scripts/calibration.mjs --report evals/calibration/human_review_template.csv

Kolom notes dipakai untuk alasan singkat saat label manusia berbeda dari judge; jangan menulis
data pribadi di sana.
