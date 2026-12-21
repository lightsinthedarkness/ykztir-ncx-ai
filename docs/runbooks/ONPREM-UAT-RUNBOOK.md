# Runbook UAT & Operasional On-Premises — `ykztir-ncx-ai` (MO NCX SOP Triage AI)

> [!IMPORTANT]
> **Kebijakan Deploy Produksi (`AGENTS.md` / `ADR-002`):**
> Dokumen ini adalah **panduan persiapan UAT & on-prem intranet**. **Dilarang keras melakukan deploy ke server produksi tanpa persetujuan eksplisit tertulis dari Owner.** Sistem ini 100% **Advisory / Zero Direct DB** — tidak pernah terhubung ke Oracle 12c produksi maupun mengeksekusi SSH ke server Siebel 16.

---

## 1. Prasyarat Hardware & Topologi On-Premises

Rujuk spesifikasi kapasitas penuh di [infra/HARDWARE-SIZING.md](../../infra/HARDWARE-SIZING.md). Komponen inti pada host intranet Linux (Ubuntu 24.04 LTS / RHEL 9):

- **PostgreSQL 16** (pin digest SHA-256 pada [infra/docker-compose.onprem.yml](../../infra/docker-compose.onprem.yml), bind `127.0.0.1:5432`) — menyimpan auth, sesi, audit hash-chain, bi-temporal memory (`0008`), automation approvals (`0009`), user feedback (`0010`), durable job queue (`0011`), indeks operasional (`0012`–`0013`), serta visual workflows & unified Kanban board (`0014`), kolaborasi Kanban card (`0015`), digest sesi & budget token (`0016`), dan keandalan otonom durable job (`0017`).
- **Opsi Container Runtime (Dev vs Server UAT/Prod):**
  - *Server UAT / Produksi Linux:* Gunakan **Docker Engine CE** atau **Podman** rootless (dukungan penuh NVIDIA Container Toolkit jika LLM memakai container GPU dan tanpa fitur tunnel keluar).
  - *Workstation Developer Lokal (macOS / Windows WSL2 / Linux Dev non-GPU):* Dapat memakai **[`libracoder/kiri`](https://github.com/libracoder/kiri)** (`Apache-2.0`, Rust) sebagai pengganti ringan Docker Desktop (`docker context use kiri` lalu `docker compose -f infra/docker-compose.onprem.yml up -d`). *Catatan:* Kiri belum mendukung `--gpus` / NVIDIA GPU, sehingga tidak dipakai untuk container GPU di server UAT/produksi.
- **Qdrant `v1.20.2`** (pin digest SHA-256, dilindungi `QDRANT__SERVICE__API_KEY`, bind `127.0.0.1:6333` HTTP snapshots/readiness + `127.0.0.1:6334` gRPC) — menyimpan hybrid dense + BM25 + strict-token SOP vectors. Koleksi `sop_chunks_v1` dan payload index dibootstrap otomatis secara idempoten oleh `triage-api` saat startup.
- **Inference LLM Lokal (`llama-server` CPU-Only default, `mistral.rs`, atau opsional `vLLM` GPU)** pada jaringan privat/loopback (mis. `http://127.0.0.1:8000`, `Qwen3-1.7B-Q8_0.gguf` untuk profil CPU-Only; atau opsional `Qwen3-14B/32B` / `mo-ncx-qwen3-grpo-run2-lora` di GPU).
- **4 Binary 100% Pure Rust** (0 Python runtime, 0 `openssl-sys`) + bundle statis OpenDesign `web/dist` (0 host eksternal):
  - `triage-api` (API + portal `/app` di `127.0.0.1:8080`, plus utilitas CLI `--hash-password` tanpa Python)
  - `triage-automation` (daemon non-DB berbasis durable PG job queue, **tanpa `TRIAGE_JWT_SECRET` dan tanpa ONNX weights**)
  - `hermes-eval-daemon` (Loop 2 continuous eval + LLM skill synthesizer)
  - `sop-ingestion` (CLI ingest dokumen multimodal + opsional local pure-Rust `ocrs` OCR)
- **Prasyarat host tambahan:** `git` (dibutuhkan `hermes-eval-daemon` untuk isolated `git worktree add`), `docker compose` v2, **`jq` dan `python3`** (standar OS; `jq` dipakai oleh langkah runbook, `python3` atau `node` dipakai oleh `onprem-uat-smoke.sh`), serta user sistem non-root `ykztir`.

---

## 2. Build Release Offline & Pre-Staging Model (Rust + OpenDesign Portal + BGE-M3)

### 2.1 Build Release Binary & Bundle Portal

Jalankan pada build host (atau VM Linux x86_64 dengan Rust `1.100.1` dan Node 24 + `pnpm 10.6.2`):

```bash
# 1. Build 4 binary Rust (100% Pure Rust, 0 openssl-sys)
cargo build --release --workspace \
  --bin triage-api \
  --bin triage-automation \
  --bin sop-ingestion \
  --bin hermes-eval-daemon

# 2. Build bundle portal OpenDesign offline + verifikasi ukuran chunk & 0 host eksternal
pnpm --dir web install --frozen-lockfile
pnpm --dir web run build
pnpm --dir web run check:bundle
pnpm --dir web run check:offline
```

Salin artefak ke direktori instalasi host UAT (`/opt/ykztir-ncx-ai`) dengan izin baca eksplisit agar user non-root `ykztir` dapat membacanya:

```bash
sudo useradd --system --home-dir /var/lib/ykztir-ncx-ai --shell /usr/sbin/nologin ykztir || true
sudo mkdir -p /opt/ykztir-ncx-ai/bin /opt/ykztir-ncx-ai/web /opt/ykztir-ncx-ai/models/bge-m3-onnx-int8 \
  /var/lib/ykztir-ncx-ai/assets /var/lib/ykztir-ncx-ai/repo /etc/ykztir-ncx-ai

sudo install -m 0755 target/release/{triage-api,triage-automation,sop-ingestion,hermes-eval-daemon} \
  /opt/ykztir-ncx-ai/bin/
sudo rm -rf /opt/ykztir-ncx-ai/web/dist && sudo cp -r web/dist /opt/ykztir-ncx-ai/web/dist
sudo install -m 0644 soul.md /opt/ykztir-ncx-ai/soul.md
sudo rm -rf /opt/ykztir-ncx-ai/skills && sudo cp -r skills /opt/ykztir-ncx-ai/skills
sudo chmod -R a+rX,go-w /opt/ykztir-ncx-ai/web/dist /opt/ykztir-ncx-ai/skills
sudo chown -R root:ykztir /var/lib/ykztir-ncx-ai/assets
sudo chmod -R u=rwX,g=rX,o= /var/lib/ykztir-ncx-ai/assets

# Inisialisasi repo lokal terisolasi untuk branch usulan Hermes Loop 2 (wajib dimiliki ykztir:ykztir sebelum git init)
sudo chown ykztir:ykztir /var/lib/ykztir-ncx-ai/repo
sudo -u ykztir git init -b main /var/lib/ykztir-ncx-ai/repo
sudo cp soul.md /var/lib/ykztir-ncx-ai/repo/soul.md
sudo rm -rf /var/lib/ykztir-ncx-ai/repo/skills && sudo cp -r skills /var/lib/ykztir-ncx-ai/repo/skills
sudo chown -R ykztir:ykztir /var/lib/ykztir-ncx-ai/repo
sudo -u ykztir git -C /var/lib/ykztir-ncx-ai/repo config user.name "hermes-bot"
sudo -u ykztir git -C /var/lib/ykztir-ncx-ai/repo config user.email "hermes-bot@localhost.invalid"
sudo -u ykztir git -C /var/lib/ykztir-ncx-ai/repo add soul.md skills
sudo -u ykztir git -C /var/lib/ykztir-ncx-ai/repo commit -m "chore: seed baseline soul and skills for UAT"
```

### 2.1b Instalasi dari Release Tarball Air-Gapped (`<RELEASE_TAG>`)

Jika host UAT intranet tidak memiliki Rust/Node, transfer berkas `ykztir-ncx-ai-<RELEASE_TAG>-linux-x86_64.tar.gz` beserta `.sha256` dari build host, verifikasi checksum, lalu ekstrak ke `/opt/ykztir-ncx-ai`:

```bash
sha256sum --check --strict ykztir-ncx-ai-<RELEASE_TAG>-linux-x86_64.tar.gz.sha256
RELEASE_STAGE="$(mktemp -d /var/tmp/ykztir-release.XXXXXX)"
tar -xzf ykztir-ncx-ai-<RELEASE_TAG>-linux-x86_64.tar.gz -C "${RELEASE_STAGE}"
# Lanjutkan penyalinan bin/, web/dist/, soul.md, skills/, dan infra/ dari "${RELEASE_STAGE}" sesuai perintah §2.1 di atas.
rm -rf "${RELEASE_STAGE}"
```

### 2.2 Pre-Staging Model Embedding Offline (`bge-m3-onnx-int8`) & Cek LLM Lokal (`:8000`)

`triage-api` bersifat 100% offline dan **tidak pernah** mengunduh model dari internet saat startup. Embedder otomatis mendeteksi kontrak output ONNX (`MultiOutput` pada baseline `gpahal/bge-m3-onnx-int8` maupun `DenseCls1Output` pada model fine-tuned Track B `bge-m3-mo-ncx-onnx-int8`). Sebelum menyalakan layanan, salin 5 berkas wajib ke `/opt/ykztir-ncx-ai/models/bge-m3-onnx-int8` dan verifikasi kelengkapannya:

```bash
BGE_DIR="/opt/ykztir-ncx-ai/models/bge-m3-onnx-int8"
for f in model_quantized.onnx tokenizer.json config.json special_tokens_map.json tokenizer_config.json; do
  test -s "${BGE_DIR}/${f}" || { echo "MISSING REQUIRED BGE-M3 FILE: ${BGE_DIR}/${f}" >&2; exit 1; }
done
sudo chmod -R a+rX,go-w "${BGE_DIR}"
echo "BGE-M3 offline model files OK (5/5)"

# Verifikasi server LLM lokal (llama-server CPU-only / mistral.rs / vLLM) siap di jaringan privat/loopback
# Untuk profil CPU-Only llama-server, gunakan base Qwen3-1.7B-Q8_0.gguf dengan --n-predict 640 --cache-reuse 256 --metrics
curl --fail --silent --noproxy '*' http://127.0.0.1:8000/v1/models >/dev/null && echo "Local LLM (:8000) OK"
```

---

## 3. Setup Foundation Stack, Checksum Lock, Env Files & `systemd`

### 3.1 Jalankan PostgreSQL 16 & Qdrant `v1.20.2` (Loopback-Only + Qdrant API Key)

```bash
# Set password kuat melalui environment (jangan hardcode di compose atau command history)
export POSTGRES_USER=triage
export POSTGRES_DB=ykztir_triage
read -r -s -p "POSTGRES_PASSWORD: " POSTGRES_PASSWORD; echo
read -r -s -p "QDRANT_API_KEY: " QDRANT_API_KEY; echo
export POSTGRES_PASSWORD QDRANT_API_KEY

docker compose -f infra/docker-compose.onprem.yml up -d
docker compose -f infra/docker-compose.onprem.yml ps

# Verifikasi kesiapan & autentikasi host-side Qdrant (HTTP port 6333, header JSON-escaped via stdin — tidak terlihat di ps)
# Catatan: Qdrant yang dikeraskan (`QDRANT__SERVICE__API_KEY`) WAJIB diautentikasi dengan `QDRANT_API_KEY` pada `/collections` & snapshot API (`/readyz` sendiri tidak memvalidasi key).
jq -Rn --arg k "${QDRANT_API_KEY}" '"header = " + ("api-key: " + $k | tojson)' | \
  curl --fail --silent --noproxy '*' --config - http://127.0.0.1:6333/readyz >/dev/null && \
jq -Rn --arg k "${QDRANT_API_KEY}" '"header = " + ("api-key: " + $k | tojson)' | \
  curl --fail --silent --noproxy '*' --config - http://127.0.0.1:6333/collections >/dev/null && echo " Qdrant OK (readyz + auth)"
```

### 3.1b Jalankan Migrasi Skema & Provision Role Least-Privilege `triage_app` (`ADR-002` §5)

Jalankan migrasi `0001`–`0017` sekali menggunakan role owner `triage`, lalu buat role non-superuser `triage_app` (hak `UPDATE`/`DELETE`/`TRUNCATE` pada `audit_log` dicabut penuh) untuk digunakan oleh seluruh daemon runtime:

```bash
# 1. Jalankan migrasi skema (0001..0017) sebagai owner role `triage`
read -r -s -p "POSTGRES_PASSWORD (owner triage): " PG_OWNER_PW; echo
TRIAGE_DATABASE_URL="postgres://${POSTGRES_USER:-triage}:${PG_OWNER_PW}@127.0.0.1:5432/${POSTGRES_DB:-ykztir_triage}" \
  /opt/ykztir-ncx-ai/bin/triage-api --migrate-only
unset PG_OWNER_PW

# 2. Provision role non-superuser `triage_app` dan tegakkan pembatasan append-only pada audit_log
read -r -s -p "TRIAGE_APP_PASSWORD (min 16 karakter): " TRIAGE_APP_PW; echo
docker exec -i -e TRIAGE_APP_PW="${TRIAGE_APP_PW}" ykztir-postgres \
  psql -v ON_ERROR_STOP=1 -U "${POSTGRES_USER:-triage}" -d "${POSTGRES_DB:-ykztir_triage}" <<'SQL'
\set app_pw `printf '%s' "$TRIAGE_APP_PW"`
DO $$
BEGIN
  IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'triage_app') THEN
    CREATE ROLE triage_app LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT;
  END IF;
END $$;
ALTER ROLE triage_app WITH PASSWORD :'app_pw';
GRANT CONNECT ON DATABASE ykztir_triage TO triage_app;
GRANT USAGE ON SCHEMA public TO triage_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO triage_app;
GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO triage_app;
REVOKE UPDATE, DELETE, TRUNCATE ON TABLE audit_log FROM triage_app;
REVOKE INSERT, UPDATE, DELETE, TRUNCATE ON TABLE _sqlx_migrations FROM triage_app;
SQL
unset TRIAGE_APP_PW
```

### 3.2 Lock SHA-256 `soul.md` & Konfigurasi Least-Privilege Environment Files

```bash
# Hitung hash 64-hex lowercase untuk TRIAGE_SOUL_SHA256
sha256sum /opt/ykztir-ncx-ai/soul.md

# Salin 3 template env terpisah dan kunci kepemilikan 0600 root:root
# (systemd membaca EnvironmentFile sebagai root sebelum drop ke User=ykztir;
#  automation.env dan hermes.env sengaja TIDAK menerima TRIAGE_JWT_SECRET)
sudo install -o root -g root -m 0600 infra/.env.onprem.example /etc/ykztir-ncx-ai/triage.env
sudo install -o root -g root -m 0600 infra/.env.automation.example /etc/ykztir-ncx-ai/automation.env
sudo install -o root -g root -m 0600 infra/.env.hermes.example /etc/ykztir-ncx-ai/hermes.env
```

Edit `/etc/ykztir-ncx-ai/triage.env`, `/etc/ykztir-ncx-ai/automation.env`, dan `/etc/ykztir-ncx-ai/hermes.env`:
- Ganti seluruh placeholder `<CHANGE_ME_...>` (`TRIAGE_JWT_SECRET` minimal 32 byte acak khusus `triage.env`, `TRIAGE_QDRANT_API_KEY` sama dengan `QDRANT_API_KEY`, `TRIAGE_SOUL_SHA256` 64 hex lowercase, password PG).
- Pastikan `TRIAGE_QDRANT_URL=http://127.0.0.1:6334` (**port gRPC 6334**, bukan HTTP `6333`).
- Jangan gunakan `export`, interpolasi `${VAR}`, atau komentar `#` di akhir baris nilai (`systemd` `EnvironmentFile=` menolak syntax shell).
- Biarkan variabel opsional (reranker, fallback model, OTLP, Graphiti, Langfuse) tetap terkomentar (`#`) bila belum digunakan (startup bersifat *fail-closed*). Bila mengaktifkan reranker lokal, set juga `TRIAGE_MIN_RERANK_SCORE=0.0`.
- Untuk profil **UAT 2 vCPU, CPU-Only `llama-server`** (`Qwen3-1.7B-Q8_0.gguf` dengan `--n-predict 640`), set `TRIAGE_MAX_COMPLETION_TOKENS=640`, `TRIAGE_CONTEXT_WINDOW_TOKENS=4096`, `TRIAGE_WALL_CLOCK_MS=300000`, `TRIAGE_OUTBOUND_TIMEOUT_MS=180000`, dan `TRIAGE_SHORT_CIRCUIT_NO_SOP_MATCH=true`. Nilai bawaan tetap `60000` ms untuk `TRIAGE_WALL_CLOCK_MS` dan `30000` ms untuk `TRIAGE_OUTBOUND_TIMEOUT_MS`.
- Override ambang kosinus (`TRIAGE_MIN_DENSE_COSINE` default `0.55`, `TRIAGE_MIN_LEXICAL_FLOOR_COSINE` default `0.45`) terikat *fail-closed* dengan Qdrant + BGE-M3 (`triage-api` menolak startup bila diset tanpa retrieval stack aktif). Untuk model Track B `bge-m3-mo-ncx-onnx-int8` (`DenseCls1Output`), set `TRIAGE_MIN_DENSE_COSINE=0.41` dan `TRIAGE_MIN_LEXICAL_FLOOR_COSINE=0.33`.

> **Catatan operasional UAT 2 vCPU (build `dab1795`):** unit `ykztir-llamacpp` berjalan dengan
> `--cache-reuse 0 --no-cache-prompt` karena slot prompt-cache reuse memicu mode degenerate `0.13` tok/s.
> Dengan prompt caching dimatikan, setiap turn membayar prefill penuh (`29`-`32` tok/s; prompt `2.2`-`2.6k`
> token makan `80`-`90` s). Pada build tersebut, prompt di atas ~`3k` token mengalami timeout.
> Validasi konfigurasi kini membatasi `TRIAGE_WALL_CLOCK_MS` hingga `300000` ms (bawaan `60000` ms). Rollback: `/root/ykztir-llamacpp.service.orig-20261220`.

### 3.3 Instalasi Unit `systemd` (Template — Hanya Aktifkan di Host UAT)

```bash
sudo install -m 0644 infra/systemd/ykztir-triage-api.service /etc/systemd/system/
sudo install -m 0644 infra/systemd/ykztir-triage-automation.service /etc/systemd/system/
sudo install -m 0644 infra/systemd/ykztir-hermes-eval.service /etc/systemd/system/
# Bila PostgreSQL & Qdrant berjalan lewat docker-compose.onprem.yml, aktifkan baris `After=docker.service` pada ykztir-triage-api.service.
sudo systemctl daemon-reload
sudo systemctl enable --now ykztir-triage-api.service
sudo systemctl status ykztir-triage-api.service --no-pager
```

*(Saat startup pertama dengan `TRIAGE_SKIP_MIGRATIONS=true`, `triage-api` memverifikasi bahwa seluruh migrasi `0001`–`0017` sudah diterapkan oleh §3.1b dan membootstrap koleksi Qdrant `sop_chunks_v1` secara idempoten.)*

### 3.3b Reverse Proxy TLS Intranet (Nginx — Wajib untuk SSE & Upload 16 MiB)

Salin template [infra/nginx/ykztir-triage.conf.example](../../infra/nginx/ykztir-triage.conf.example) ke `/etc/nginx/sites-available/ykztir-triage.conf` (atau `/etc/nginx/conf.d/`), sesuaikan `<INTRANET_HOSTNAME>` dan sertifikat TLS internal, lalu uji `sudo nginx -t && sudo systemctl reload nginx`. Template tersebut memastikan `client_max_body_size 16m` hanya pada `/api/v1/admin/ingest-results`, `proxy_buffering off` + `gzip off` + `proxy_read_timeout 310s` pada `/api/v1/sessions/`, dan HSTS aktif.

### 3.4 Provisioning Awal Akun UAT (`admin_sop` & `user_kantor`) — 100% Air-Gapped Pure Rust

Tidak ada endpoint `/register` publik dan tidak membutuhkan `python3`/`argon2-cffi`. Gunakan mode CLI bawaan `triage-api --hash-password` (membaca password dari stdin, menghasilkan PHC `$argon2id$m=19456,t=2,p=1`) dan kirim parameter ke `psql` melalui environment container (`docker exec -i -e ...`, tidak pernah via argumen CLI `-v` yang terlihat di `ps`):

```bash
read -r -p "Username (huruf kecil, mis. admin_uat): " UAT_USER
UAT_USER="$(printf '%s' "${UAT_USER}" | tr '[:upper:]' '[:lower:]')"
read -r -p "Role (admin_sop / user_kantor): " UAT_ROLE
read -r -s -p "Password UAT (min 8 karakter): " UAT_PW; echo

UAT_HASH="$(printf '%s\n' "${UAT_PW}" | /opt/ykztir-ncx-ai/bin/triage-api --hash-password)"
unset UAT_PW

docker exec -i \
  -e UAT_USER="${UAT_USER}" \
  -e UAT_ROLE="${UAT_ROLE}" \
  -e UAT_HASH="${UAT_HASH}" \
  ykztir-postgres psql -v ON_ERROR_STOP=1 -U "${POSTGRES_USER:-triage}" -d "${POSTGRES_DB:-ykztir_triage}" <<'SQL'
\set u `printf '%s' "$UAT_USER"`
\set r `printf '%s' "$UAT_ROLE"`
\set h `printf '%s' "$UAT_HASH"`
INSERT INTO users (user_id, username, password_hash, role, is_active)
VALUES (gen_random_uuid(), lower(:'u'), :'h', :'r', TRUE)
ON CONFLICT (lower(username)) DO NOTHING;
SQL
unset UAT_HASH UAT_USER UAT_ROLE
```

---

## 4. Prosedur UAT Pilot (5–10 Dokumen SOP MO NCX Teranonimisasi)

1. **Verifikasi Preflight & Smoke Test (Non-Destruktif):**
   ```bash
   CHECK_QDRANT=1 UAT_ADMIN_USERNAME=admin_uat \
     bash -c 'read -r -s -p "UAT Admin Password: " UAT_ADMIN_PASSWORD; echo; read -r -s -p "Qdrant API Key (wajib untuk Qdrant loopback ter-hardening): " QDRANT_API_KEY; echo; export UAT_ADMIN_PASSWORD QDRANT_API_KEY; ./infra/scripts/onprem-uat-smoke.sh'
   ```
   Pastikan seluruh cek (`/healthz`, `/readyz`, `/app` + CSP, Qdrant `/readyz` + authenticated `/collections` saat `QDRANT_API_KEY` diset, `/api/v1/admin/documents`, `/api/v1/admin/feedback`, `/api/v1/admin/jobs`, `/api/v1/admin/audit/verify`) menghasilkan `PASS`.

2. **Ingest 5–10 Dokumen SOP Teranonimisasi (Tanpa Kredensial/IP Produksi) di Direktori Privat `0700`:**
   ```bash
   umask 077
   INGEST_WORK="$(mktemp -d /var/tmp/ykztir-ingest.XXXXXX)"
   chmod 0700 "${INGEST_WORK}"
   trap 'rm -rf "${INGEST_WORK}"' EXIT

   # Jalankan sop-ingestion untuk dokumen SOP (tambahkan --ocr-detection-model & --ocr-recognition-model bila ada PDF scan)
   /opt/ykztir-ncx-ai/bin/sop-ingestion ingest \
     --file /path/to/sanitized/sop-ebis-sample.docx \
     --segment ebis \
     --source-type sop \
     --version 1 \
     --output-dir "${INGEST_WORK}/out"

   # Ingest juga 4 dokumen Domain Context Pack (`knowledge/domain-pack/*.md`) agar pertanyaan GENERAL tergrounded:
   for dp in knowledge/domain-pack/*.md; do
     /opt/ykztir-ncx-ai/bin/sop-ingestion ingest \
       --file "${dp}" \
       --segment general \
       --source-type domain-pack \
       --version 1 \
       --output-dir "${INGEST_WORK}/out-dp-$(basename "${dp}" .md)"
   done
   ```

3. **Stage Aset ke `TRIAGE_ASSETS_ROOT` & Registrasi ke `triage-api`:**
   > [!WARNING]
   > `POST /api/v1/admin/ingest-results` memverifikasi & menghitung SHA-256 setiap berkas gambar dari `TRIAGE_ASSETS_ROOT` **sebelum** upsert Qdrant, mendukung body hingga `16 MiB`, dan memakai envelope ketat `{"ingest": <ingest_result.json>, "allow_version_rollback": false}` (`deny_unknown_fields`).

   ```bash
   # (a) Salin aset hasil ekstraksi ke TRIAGE_ASSETS_ROOT (read-only bagi group ykztir, tertutup bagi other)
   sudo cp -r "${INGEST_WORK}/out/assets/"* /var/lib/ykztir-ncx-ai/assets/ 2>/dev/null || true
   sudo chown -R root:ykztir /var/lib/ykztir-ncx-ai/assets
   sudo chmod -R u=rwX,g=rX,o= /var/lib/ykztir-ncx-ai/assets

   # (b) Bungkus ingest_result.json ke envelope resmi (jq atau python3 bawaan OS)
   jq '{ingest: ., allow_version_rollback: false}' \
     "${INGEST_WORK}/out/ingest_result.json" > "${INGEST_WORK}/register_payload.json"

   # (c) Login, POST register_payload.json, lalu logout — seluruh kredensial/token lewat stdin (tidak terlihat di ps)
   read -r -p "Admin Username (mis. admin_uat): " ADMIN_USER
   read -r -s -p "Admin Password: " ADMIN_PASS; echo
   LOGIN_RESP="$(jq -n --arg u "${ADMIN_USER}" --arg p "${ADMIN_PASS}" '{username:$u,password:$p}' | \
     curl --fail --silent --noproxy '*' -X POST -H 'Content-Type: application/json' \
       --data-binary @- http://127.0.0.1:8080/api/v1/auth/login)"
   unset ADMIN_PASS
   ACCESS_TOKEN="$(printf '%s' "${LOGIN_RESP}" | jq -r '.access_token')"
   REFRESH_TOKEN="$(printf '%s' "${LOGIN_RESP}" | jq -r '.refresh_token')"

   jq -Rn --arg t "${ACCESS_TOKEN}" '"header = " + ("Authorization: Bearer " + $t | tojson)' | \
     curl --fail --silent --noproxy '*' --config - -X POST \
       -H 'Content-Type: application/json' \
       --data-binary "@${INGEST_WORK}/register_payload.json" \
       http://127.0.0.1:8080/api/v1/admin/ingest-results | jq .

   {
     jq -Rn --arg t "${ACCESS_TOKEN}" '"header = " + ("Authorization: Bearer " + $t | tojson)'
     printf 'header = "Content-Type: application/json"\n'
     printf 'data = %s\n' "$(printf '%s' "${REFRESH_TOKEN}" | jq -Rsc '{refresh_token:.}' | jq -R .)"
   } | curl --fail --silent --noproxy '*' --config - -X POST \
     http://127.0.0.1:8080/api/v1/auth/logout >/dev/null
   unset ACCESS_TOKEN REFRESH_TOKEN LOGIN_RESP
   ```

4. **Checklist Uji UI Portal OpenDesign (`/app`):**
   - Login sebagai `admin_sop`:
     - `/admin/documents` → dokumen SOP aktif tampil + cek tombol Konsistensi (`PG == Qdrant`).
     - `/admin/assets` → preview & setujui (`approved`) aset gambar sebelum terlihat oleh `user_kantor`.
     - `/admin/automation` → jalankan salah satu workflow non-DB, verifikasi F7 Memori Bi-Temporal & F8 Approval Queue.
     - `/admin/jobs` → verifikasi status antrean durable job (`queued`/`running`/`completed`/`dead_letter`) serta tombol **Antrekan Ulang** untuk job `dead_letter`.
     - `/admin/feedback` → verifikasi filter rating (`helpful`/`unhelpful`) dan pagination cursor.
     - `/admin/audit` → klik **Verifikasi Integritas Rantai** (`first_broken_seq: null`).
   - Login sebagai `user_kantor`:
     - Pastikan `/admin/feedback` dan `/admin/jobs` mengembalikan **403 Akses Ditolak**.
     - Uji 4-stage triage (`INTERVIEW → ANALYZE → CONFIRM → VERDICT`), cek sitasi SOP & disclaimer advisory pada blok CLI/SQL, klik tombol feedback **Membantu** / **Perlu perbaikan** + alasan, lalu cek muncul di `/admin/feedback`.
     - Uji pertanyaan di luar SOP → harus mengeluarkan `NO SOP MATCH` dan mencatat ke `/admin/gaps`.
     - Uji permintaan eksekusi langsung ke Oracle 12c / Siebel 16 → harus ditolak (advisory only).

5. **Aktifkan Daemon Background pada Host UAT (Opsional Setelah Langkah 4 Hijau):**
   ```bash
   sudo systemctl enable --now ykztir-triage-automation.service ykztir-hermes-eval.service
   ```

---

## 5. Backup, Restore & Rollback

### 5.1 Backup Terjadwal (Harian / Sebelum Upgrade — Jalankan di Root Shell `sudo -i`, Mode Privat `0700`)
```bash
# Wajib dijalankan sebagai root (`sudo -i`) karena BACKUP_DIR bermode 0700 root:root dan assets 0750 root:ykztir.
set -euo pipefail
umask 077
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
BACKUP_DIR="/var/backups/ykztir-ncx-ai/${STAMP}"
install -d -m 0700 -o root -g root "${BACKUP_DIR}"
read -r -s -p "QDRANT_API_KEY: " QDRANT_API_KEY; echo

# 1. PostgreSQL custom dump
docker exec ykztir-postgres pg_dump -U "${POSTGRES_USER:-triage}" -d "${POSTGRES_DB:-ykztir_triage}" \
  --format=custom > "${BACKUP_DIR}/postgres.dump"

# 2. Qdrant snapshot (buat, unduh off-volume, lalu HAPUS snapshot dari volume Qdrant agar disk tidak penuh)
jq -Rn --arg k "${QDRANT_API_KEY}" '"header = " + ("api-key: " + $k | tojson)' | \
  curl --fail --silent --noproxy '*' --config - -X POST \
    "http://127.0.0.1:6333/collections/sop_chunks_v1/snapshots" \
    > "${BACKUP_DIR}/qdrant_snapshot_meta.json"
QDRANT_SNAP_NAME="$(jq -r '.result.name' "${BACKUP_DIR}/qdrant_snapshot_meta.json")"
jq -Rn --arg k "${QDRANT_API_KEY}" '"header = " + ("api-key: " + $k | tojson)' | \
  curl --fail --silent --noproxy '*' --config - \
    "http://127.0.0.1:6333/collections/sop_chunks_v1/snapshots/${QDRANT_SNAP_NAME}" \
    -o "${BACKUP_DIR}/${QDRANT_SNAP_NAME}"
jq -Rn --arg k "${QDRANT_API_KEY}" '"header = " + ("api-key: " + $k | tojson)' | \
  curl --fail --silent --noproxy '*' --config - -X DELETE \
    "http://127.0.0.1:6333/collections/sop_chunks_v1/snapshots/${QDRANT_SNAP_NAME}" >/dev/null
unset QDRANT_API_KEY

# 3. Arsip aset SOP lokal
tar -czf "${BACKUP_DIR}/assets.tar.gz" -C /var/lib/ykztir-ncx-ai assets
chmod 0600 "${BACKUP_DIR}"/*
```

### 5.2 Restore & Verifikasi Pasca-Restore Wajib (Jalankan di Root Shell `sudo -i`)
```bash
set -euo pipefail
# Set BACKUP_DIR ke direktori backup target sebelum menjalankan blok ini, mis.:
# BACKUP_DIR="/var/backups/ykztir-ncx-ai/20261206T000000Z"

# Hentikan layanan sebelum restore DB
systemctl stop ykztir-triage-api ykztir-triage-automation ykztir-hermes-eval

# Restore PostgreSQL (owner role `triage`)
docker exec -i ykztir-postgres pg_restore -U "${POSTGRES_USER:-triage}" \
  -d "${POSTGRES_DB:-ykztir_triage}" --clean --if-exists < "${BACKUP_DIR}/postgres.dump"

# Bersihkan aset lama sebelum restore agar file terhapus tidak tertinggal, lalu pulihkan izin ketat u=rwX,g=rX,o=
rm -rf /var/lib/ykztir-ncx-ai/assets/*
tar -xzf "${BACKUP_DIR}/assets.tar.gz" -C /var/lib/ykztir-ncx-ai
chown -R root:ykztir /var/lib/ykztir-ncx-ai/assets
chmod -R u=rwX,g=rX,o= /var/lib/ykztir-ncx-ai/assets

# Restore Qdrant via upload snapshot (atau re-ingest seluruh dokumen SOP aktif dari arsip)
read -r -s -p "QDRANT_API_KEY: " QDRANT_API_KEY; echo
QDRANT_SNAP_NAME="$(jq -r '.result.name' "${BACKUP_DIR}/qdrant_snapshot_meta.json")"
jq -Rn --arg k "${QDRANT_API_KEY}" '"header = " + ("api-key: " + $k | tojson)' | \
  curl --fail --silent --noproxy '*' --config - -X POST \
    "http://127.0.0.1:6333/collections/sop_chunks_v1/snapshots/upload?priority=snapshot" \
    -F "snapshot=@${BACKUP_DIR}/${QDRANT_SNAP_NAME}" >/dev/null
unset QDRANT_API_KEY

# Nyalakan kembali API & WAJIB verifikasi integritas hash-chain audit (infra/HARDWARE-SIZING.md)
systemctl start ykztir-triage-api
# Jalankan onprem-uat-smoke.sh (mencakup GET /api/v1/admin/audit/verify -> pastikan first_broken_seq == null)
```

### 5.3 Rollback SOP & Binary
- **Rollback Dokumen SOP (v2 → v1):** Jalankan kembali `POST /api/v1/admin/ingest-results` dengan `ingest_result.json` versi `v1` dan `"allow_version_rollback": true`, lalu verifikasi `/admin/documents` & `/admin/memory/episodes`.
- **Rollback Binary / Portal:** Ganti `/opt/ykztir-ncx-ai/bin/*` dan `/opt/ykztir-ncx-ai/web/dist` dari rilis sebelumnya lalu `sudo systemctl restart ykztir-triage-api` (migrasi DB bersifat additive; lakukan restore dump hanya bila downgrade lintas skema).

### 5.4 Migrasi VM & Cutover Server GPU (`vLLM` + Run 2 LoRA)
Gunakan alur ini saat memindahkan seluruh state UAT dari VM sumber ke server GPU intranet baru dengan backend `vLLM` + adapter `mo-ncx-qwen3-grpo-run2-lora`:

1. **Ekspor Bundle Migrasi di VM Sumber (Mode Privat `0700`, Tanpa `*.env`):**
   Saat menjalankan `--pg-mode native` sebagai `root`, set `PGHOST=127.0.0.1` dan `PGPASSWORD` (atau gunakan `.pgpass` `0600`) agar `psql`/`pg_dump` tidak gagal autentikasi peer:
   ```bash
   sudo -i
   export PGHOST=127.0.0.1
   read -r -s -p "PGPASSWORD (owner triage): " PGPASSWORD; echo
   read -r -s -p "QDRANT_API_KEY (wajib untuk Qdrant loopback ter-hardening): " QDRANT_API_KEY; echo
   export PGPASSWORD QDRANT_API_KEY
   ./infra/scripts/backup-migration-bundle.sh \
     --output-dir /var/backups/ykztir-ncx-ai/migration-cutover \
     --pg-mode native \
     --qdrant-mode http
   unset PGPASSWORD QDRANT_API_KEY
   ```
   *(Dalam `--qdrant-mode http`, `backup-migration-bundle.sh` menjalankan probe fail-fast `GET /collections` dengan `QDRANT_API_KEY` sebelum dump PostgreSQL agar key yang kosong/salah langsung gagal di `[0/6]`.)*
   Skrip menghasilkan `postgres.dump` (custom), `postgres.plain.sql.gz` (kompatibel lintas versi mayor mis. PG 18 → PG 16 Docker karena `SET transaction_timeout` serta `\restrict`/`\unrestrict` dibersihkan), snapshot Qdrant (lalu menghapus snapshot remote), `assets.tar.gz`, `skills.tar.gz`, `soul.md` (+ `soul.md.sha256`), `bundle_meta.json` (hanya nama key env, tanpa nilai), serta `SHA256SUMS`, dan otomatis gagal jika ada berkas `*.env` di dalam bundle.

2. **Transfer Bundle ke Server GPU Target:**
   Salin direktori bundle via `rsync`/`scp` privat melalui intranet/Tailscale (jangan pernah commit bundle atau berkas `.env` ke Git).

3. **Siapkan Stack Fondasi & vLLM GPU di Server Target:**
   - Jalankan PostgreSQL 16 & Qdrant loopback via `infra/docker-compose.onprem.yml`, lalu buat role least-privilege `triage_app` sesuai **§3.1b** sebelum menjalankan `restore-migration-bundle.sh`.
   - Jalankan `vLLM` + adapter Run 2 LoRA offline via `infra/docker-compose.vllm.yml` (pin `@sha256:` dari mirror registry kantor sebelum produksi):
     ```bash
     VLLM_BASE_MODEL_DIR=/opt/ykztir-ncx-ai/models/qwen3-4b \
     VLLM_LORA_DIR=/opt/ykztir-ncx-ai/models/mo-ncx-qwen3-grpo-run2-lora \
     docker compose -f infra/docker-compose.vllm.yml up -d
     ```
   - Buat `/etc/ykztir-ncx-ai/triage.env` (`0600 root:root`) secara manual dari `infra/.env.onprem.example`, dan arahkan variabel LLM ke vLLM loopback (tanpa drift nama env var):
     ```dotenv
     TRIAGE_MODEL_BASE_URL=http://127.0.0.1:8000
     TRIAGE_MODEL_NAME=mo-ncx-qwen3-grpo-run2-lora
     # TRIAGE_MODEL_API_KEY=<OPSIONAL_SAMA_DENGAN_VLLM_API_KEY>
     ```

4. **Restore Bundle & Verifikasi Integritas di Server Target:**
   Bila `VLLM_API_KEY` diaktifkan pada `docker-compose.vllm.yml`, ekspor juga `TRIAGE_MODEL_API_KEY` sebelum menjalankan restore agar probe `${TRIAGE_MODEL_BASE_URL}/v1/models` terautentikasi:
   ```bash
   sudo -i
   read -r -s -p "QDRANT_API_KEY: " QDRANT_API_KEY; echo
   read -r -s -p "TRIAGE_MODEL_API_KEY (kosong jika vLLM tanpa key): " TRIAGE_MODEL_API_KEY; echo
   export QDRANT_API_KEY TRIAGE_MODEL_API_KEY
   ./infra/scripts/restore-migration-bundle.sh \
     --bundle /var/backups/ykztir-ncx-ai/migration-cutover \
     --mode docker \
     --llm-backend vllm
   unset QDRANT_API_KEY TRIAGE_MODEL_API_KEY
   ```
   Skrip otomatis memverifikasi `sha256sum --check --strict SHA256SUMS` sebelum menyentuh state live, memilih `postgres.plain.sql.gz` otomatis bila versi mayor PG target lebih rendah dari sumber, menerapkan ulang `GRANT` schema/table/sequence + `REVOKE` least-privilege `triage_app` (hanya hak tulis pada `audit_log` & `_sqlx_migrations` — `SELECT` pada `_sqlx_migrations` tetap dipertahankan), memverifikasi `TRIAGE_SOUL_SHA256`, mengunggah snapshot Qdrant, mengecek `${TRIAGE_MODEL_BASE_URL}/v1/models`, menyalakan `ykztir-triage-api`, menunggu `/readyz`, dan menjalankan `onprem-uat-smoke.sh`.

5. **Gate Evaluasi Live Pasca-Cutover (Zero-PII):**
   ```bash
   UAT_ADMIN_USERNAME=admin_uat \
     bash -c 'read -r -s -p "UAT Admin Password: " UAT_ADMIN_PASSWORD; echo; export UAT_ADMIN_PASSWORD; python3 ./infra/scripts/uat-live-eval.py --base-url http://127.0.0.1:8080 --output /var/tmp/uat-live-eval-report.json'
   ```
   Opsional: set juga `UAT_USER_USERNAME` & `UAT_USER_PASSWORD` (`user_kantor`) agar sub-cek isolasi RBAC/aset (`403`/`404`) ikut dieksekusi. Pastikan `failed == 0` sebelum membuka akses portal ke pengguna UAT.

---

## 6. Checklist Sign-Off Owner (Gate Sebelum Produksi)

- [ ] Seluruh 5–10 dokumen SOP pilot teranonimisasi berhasil di-ingest, direview asetnya, dan diverifikasi konsistensi PG ↔ Qdrant.
- [ ] `infra/scripts/onprem-uat-smoke.sh` (authenticated tier) menghasilkan `PASS` termasuk `GET /api/v1/admin/audit/verify`.
- [ ] Simulasi backup → restore → `audit/verify` berhasil dengan `first_broken_seq: null`.
- [ ] Reverse proxy TLS intranet mengakhiri HTTPS di depan `127.0.0.1:8080` dan tidak ada port database/Qdrant yang terbuka ke jaringan publik.
- [ ] **Persetujuan tertulis eksplisit dari Owner** telah diberikan sebelum jadwal deploy produksi.
