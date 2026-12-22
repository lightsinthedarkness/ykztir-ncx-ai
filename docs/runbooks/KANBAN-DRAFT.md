# Pratinjau kartu Kanban

Admin SOP memakai `POST /api/v1/admin/kanban/draft-from-chat` dengan pesan wajib dan konteks opsional.

```json
{"message":"Siapkan pemeriksaan manual status layanan","segment":"EBIS"}
```

Tambahkan `card_id` berupa UUID untuk menyertakan judul dan deskripsi kartu yang dibaca dari papan. [Handler](../../crates/triage-engine/src/api/handlers/kanban.rs) membungkus masukan yang disamarkan sebagai data tidak tepercaya. Model utama menerima permintaan tanpa alat dan tanpa fallback. Keluaran harus sesuai [skema](../../crates/triage-engine/src/api/handlers/kanban-draft.schema.json) dan validasi Rust, termasuk larangan label `auto-triage`, jenis khusus sistem dan klaim eksekusi langsung. Keluaran rusak menghasilkan HTTP 503 tanpa menyimpan kartu. Tinjau isi, label, dan langkah secara manual.

Di [panel](../../web/src/features/admin/BoardAssistantPane.tsx), **Batalkan draft** membuang pratinjau. **Setujui & Buat Kartu** memanggil `POST /api/v1/admin/kanban/cards` dengan kolom Backlog. Checklist menjadi teks dalam deskripsi agar persetujuan cukup satu permintaan. Catatan saran hanya tampil di pratinjau. Kartu jenis `workflow_task` tidak menjalankan workflow.

## Dekode terstruktur lokal

Untuk Qwen3-1.7B atau 4B, gunakan model lokal yang tersedia dan nama model yang dilayani. Atur `TRIAGE_MODEL_BASE_URL` ke origin lokal tanpa akhiran `/v1` dan `TRIAGE_MODEL_NAME` ke nama tersebut. [Klien lokal](../../crates/triage-engine/src/agent/provider/local.rs) mengirim `response_format.type=json_schema`, `json_schema.name=kanban_card_draft`, `strict=true`, skema di atas, dan `chat_template_kwargs.enable_thinking=false`. Pertahankan batasan per permintaan pada server bersama agar percakapan biasa tetap tersedia.

Untuk proses [llama-server](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md) khusus pengujian draft, jalankan dari akar repositori dengan berkas GGUF lokal. Opsi `--json-schema-file "$schema"` juga tersedia.

```sh
schema=crates/triage-engine/src/api/handlers/kanban-draft.schema.json
llama-server -m "$GGUF" --host 127.0.0.1 --port 8100 --json-schema "$(cat "$schema")"
```

Untuk [vLLM](https://docs.vllm.ai/en/stable/features/structured_outputs/), jalankan `vllm serve "$MODEL_DIR" --host 127.0.0.1 --port 8100 --served-model-name kanban-qwen` pada host uji yang sesuai. Gunakan `TRIAGE_MODEL_NAME=kanban-qwen` dan `TRIAGE_MODEL_BASE_URL=http://127.0.0.1:8100`. Gunakan format JSON Schema per permintaan yang sudah dikirim klien. Kemampuan backend dan batas token tetap perlu diuji. Parser menolak JSON terpotong, kolom tambahan, dan tipe yang keliru.
