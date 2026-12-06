# Runbook UAT & Operasional On-Premises — `ykztir-ncx-ai` (MO NCX SOP Triage AI)

> [!IMPORTANT]
> **Kebijakan Deploy Produksi (`AGENTS.md` / `ADR-002`):**
> Dokumen ini adalah **panduan persiapan UAT & on-prem intranet**. **Dilarang keras melakukan deploy ke server produksi tanpa persetujuan eksplisit tertulis dari Owner.** Sistem ini 100% **Advisory / Zero Direct DB** — tidak pernah terhubung ke Oracle 12c produksi maupun mengeksekusi SSH ke server Siebel 16.

---

## 1. Prasyarat Hardware & Topologi On-Premises

Rujuk spesifikasi kapasitas penuh di [infra/HARDWARE-SIZING.md](../../infra/HARDWARE-SIZING.md). Komponen inti pada host intranet Linux (Ubuntu 24.04 LTS / RHEL 9):

- **PostgreSQL 16** (pin digest SHA-256 pada [infra/docker-compose.onprem.yml](../../infra/docker-compose.onprem.yml), bind `127.0.0.1:5432`) — menyimpan auth, sesi, audit hash-chain, bi-temporal memory (`0008`), automation approvals (`0009`), user feedback (`0010`), dan durable job queue (`0011`).
- **Qdrant `v1.20.2`** (bind `127.0.0.1:6333` HTTP snapshots/readiness + `127.0.0.1:6334` gRPC) — menyimpan hybrid dense + BM25 + strict-token SOP vectors.
- **Inference LLM Lokal (`mistral.rs` / `vLLM`)** pada jaringan privat/loopback (mis. `http://127.0.0.1:8000`, `Qwen3-14B/32B` + opsional `Qwen2.5-VL-7B`).
- **4 Binary 100% Pure Rust** (0 Python runtime, 0 `openssl-sys`) + bundle statis OpenDesign `web/dist` (0 host eksternal):
  - `triage-api` (API + portal `/app` di `127.0.0.1:8080`, dibelakang reverse proxy TLS intranet)
  - `triage-automation` (daemon non-DB berbasis durable PG job queue)
  - `hermes-eval-daemon` (Loop 2 continuous eval + LLM skill synthesizer)
  - `sop-ingestion` (CLI ingest dokumen multimodal + opsional local pure-Rust `ocrs` OCR)
- **Prasyarat host tambahan:** `git` (dibutuhkan `hermes-eval-daemon` untuk isolated `git worktree add`), `docker compose` v2, dan user sistem non-root `ykztir`.

---

## 2. Build Release Offline (Rust + OpenDesign Web Portal)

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

Salin artefak ke direktori instalasi host UAT (`/opt/ykztir-ncx-ai`):

```bash
sudo useradd --system --home-dir /var/lib/ykztir-ncx-ai --shell /usr/sbin/nologin ykztir
sudo mkdir -p /opt/ykztir-ncx-ai/bin /opt/ykztir-ncx-ai/web /opt/ykztir-ncx-ai/models \
  /var/lib/ykztir-ncx-ai/assets /var/lib/ykztir-ncx-ai/repo /etc/ykztir-ncx-ai

sudo install -m 0755 target/release/{triage-api,triage-automation,sop-ingestion,hermes-eval-daemon} \
  /opt/ykztir-ncx-ai/bin/
sudo rm -rf /opt/ykztir-ncx-ai/web/dist && sudo cp -r web/dist /opt/ykztir-ncx-ai/web/dist
sudo cp soul.md /opt/ykztir-ncx-ai/soul.md
sudo rm -rf /opt/ykztir-ncx-ai/skills && sudo cp -r skills /opt/ykztir-ncx-ai/skills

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

---

## 3. Setup Foundation Stack, Checksum Lock, Env Files & `systemd`

### 3.1 Jalankan PostgreSQL 16 & Qdrant `v1.20.2` (Loopback-Only)

```bash
# Set password kuat melalui environment (jangan hardcode di compose)
export POSTGRES_USER=triage
export POSTGRES_DB=ykztir_triage
read -r -s -p "POSTGRES_PASSWORD: " POSTGRES_PASSWORD; echo
export POSTGRES_PASSWORD

docker compose -f infra/docker-compose.onprem.yml up -d
docker compose -f infra/docker-compose.onprem.yml ps

# Verifikasi kesiapan host-side Qdrant (HTTP port 6333)
curl --fail --silent --noproxy '*' http://127.0.0.1:6333/readyz && echo " Qdrant OK"
```

### 3.2 Lock SHA-256 `soul.md` & Konfigurasi Least-Privilege Environment Files

```bash
# Hitung hash 64-hex lowercase untuk TRIAGE_SOUL_SHA256
sha256sum /opt/ykztir-ncx-ai/soul.md

# Salin template env dan kunci kepemilikan 0600 root:root
# (systemd membaca EnvironmentFile sebagai root sebelum drop ke User=ykztir)
sudo install -o root -g root -m 0600 infra/.env.onprem.example /etc/ykztir-ncx-ai/triage.env
sudo install -o root -g root -m 0600 infra/.env.hermes.example /etc/ykztir-ncx-ai/hermes.env
```

Edit `/etc/ykztir-ncx-ai/triage.env` dan `/etc/ykztir-ncx-ai/hermes.env`:
- Ganti seluruh placeholder `<CHANGE_ME_...>` (`TRIAGE_JWT_SECRET` minimal 32 byte acak, `TRIAGE_SOUL_SHA256` 64 hex lowercase, password PG).
- Pastikan `TRIAGE_QDRANT_URL=http://127.0.0.1:6334` (**port gRPC 6334**, bukan HTTP `6333`).
- Jangan gunakan `export`, interpolasi `${VAR}`, atau komentar `#` di akhir baris nilai (`systemd` `EnvironmentFile=` menolak syntax shell).
- Biarkan variabel opsional (reranker, fallback model, OTLP, Graphiti, Langfuse) tetap terkomentar (`#`) bila belum digunakan (startup bersifat *fail-closed*).

### 3.3 Instalasi Unit `systemd` (Template — Hanya Aktifkan di Host UAT)

```bash
sudo install -m 0644 infra/systemd/ykztir-triage-api.service /etc/systemd/system/
sudo install -m 0644 infra/systemd/ykztir-triage-automation.service /etc/systemd/system/
sudo install -m 0644 infra/systemd/ykztir-hermes-eval.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now ykztir-triage-api.service
sudo systemctl status ykztir-triage-api.service --no-pager
```

*(Saat startup pertama, `triage-api` menjalankan seluruh migrasi embedded `0001`–`0011` secara otomatis.)*

### 3.4 Provisioning Awal Akun UAT (`admin_sop` & `user_kantor`)

Tidak ada endpoint `/register` publik. Password pada tabel `users` wajib memakai format PHC **`$argon2id$`** (`m=19456,t=2,p=1` sesuai `crates/triage-engine/src/auth/password.rs`). Buat hash tanpa menyimpan password plaintext di shell history:

```bash
# Contoh pembuatan hash Argon2id interaktif via python3 (argon2-cffi) atau utilitas internal argon2:
#   python3 -c 'import getpass; from argon2 import PasswordHasher; print(PasswordHasher(time_cost=2, memory_cost=19456, parallelism=1).hash(getpass.getpass()))'
read -r -p "Username (mis. admin_uat): " UAT_USER
read -r -p "Role (admin_sop / user_kantor): " UAT_ROLE
read -r -s -p "Argon2id PHC Hash (\$argon2id\$...): " UAT_HASH; echo

docker exec -i ykztir-postgres psql -U "${POSTGRES_USER:-triage}" -d "${POSTGRES_DB:-ykztir_triage}" \
  -v u="${UAT_USER}" -v r="${UAT_ROLE}" -v h="${UAT_HASH}" <<'SQL'
INSERT INTO users (user_id, username, password_hash, role, is_active)
VALUES (gen_random_uuid(), :'u', :'h', :'r', TRUE)
ON CONFLICT (username) DO NOTHING;
SQL
unset UAT_HASH
```

---

## 4. Prosedur UAT Pilot (5–10 Dokumen SOP MO NCX Teranonimisasi)

1. **Verifikasi Preflight & Smoke Test (Non-Destruktif):**
   ```bash
   CHECK_QDRANT=1 UAT_ADMIN_USERNAME=admin_uat \
     bash -c 'read -r -s -p "UAT Admin Password: " UAT_ADMIN_PASSWORD; echo; export UAT_ADMIN_PASSWORD; ./infra/scripts/onprem-uat-smoke.sh'
   ```
   Pastikan seluruh cek (`/healthz`, `/readyz`, `/app` + CSP, Qdrant `/readyz`, `/api/v1/admin/documents`, `/api/v1/admin/feedback`, `/api/v1/admin/jobs`, `/api/v1/admin/audit/verify`) menghasilkan `PASS`.

2. **Ingest 5–10 Dokumen SOP Teranonimisasi (Tanpa Kredensial/IP Produksi):**
   ```bash
   # Jalankan sop-ingestion (tambahkan --ocr-detection-model & --ocr-recognition-model bila ada PDF scan)
   /opt/ykztir-ncx-ai/bin/sop-ingestion ingest \
     --file /tmp/uat-sops/sop-ebis-sample.docx \
     --segment ebis \
     --version 1 \
     --output-dir /tmp/uat-out/sop-ebis-sample
   ```

3. **Stage Aset ke `TRIAGE_ASSETS_ROOT` & Registrasi ke `triage-api`:**
   > [!WARNING]
   > `POST /api/v1/admin/ingest-results` memverifikasi & menghitung SHA-256 setiap berkas gambar dari `TRIAGE_ASSETS_ROOT` **sebelum** upsert Qdrant, dan memakai envelope ketat `{"ingest": <ingest_result.json>, "allow_version_rollback": false}` (`deny_unknown_fields`).

   ```bash
   # (a) Salin aset hasil ekstraksi ke TRIAGE_ASSETS_ROOT (read-only bagi triage-api)
   sudo cp -r /tmp/uat-out/sop-ebis-sample/assets/* /var/lib/ykztir-ncx-ai/assets/ 2>/dev/null || true
   sudo chown -R root:ykztir /var/lib/ykztir-ncx-ai/assets
   sudo chmod -R a+rX,go-w /var/lib/ykztir-ncx-ai/assets

   # (b) Bungkus ingest_result.json ke envelope resmi
   python3 -c '
   import json, sys
   ingest = json.load(open(sys.argv[1], encoding="utf-8"))
   json.dump({"ingest": ingest, "allow_version_rollback": False}, open(sys.argv[2], "w", encoding="utf-8"))
   ' /tmp/uat-out/sop-ebis-sample/ingest_result.json /tmp/uat-out/sop-ebis-sample/register_payload.json

   # (c) Kirim register_payload.json dengan token Bearer admin via stdin (`curl --config -`)
   ```

4. **Checklist Uji UI Portal OpenDesign (`/app`):**
   - Login sebagai `admin_sop`:
     - `/admin/documents` → dokumen SOP aktif tampil + cek tombol Konsistensi (`PG == Qdrant`).
     - `/admin/assets` → preview & setujui (`approved`) aset gambar sebelum terlihat oleh `user_kantor`.
     - `/admin/automation` → jalankan salah satu workflow non-DB, verifikasi F7 Memori Bi-Temporal & F8 Approval Queue.
     - `/admin/jobs` → verifikasi status antrean durable job (`queued`/`running`/`completed`/`dead_letter`) serta tombol **Antrekan Ulang** untuk job `dead_letter`.
     - `/admin/feedback` → verifikasi filter rating (`helpful`/`unhelpful`) dan pagination cursor.
     - `/admin/audit` → klik **Verifikasi Hash Chain** (`first_broken_seq: null`).
   - Login sebagai `user_kantor`:
     - Pastikan `/admin/feedback` dan `/admin/jobs` mengembalikan **403 Akses Ditolak**.
     - Uji 4-stage triage (`INTERVIEW → ANALYZE → CONFIRM → VERDICT`), cek sitasi SOP & disclaimer advisory pada blok CLI/SQL, klik tombol feedback `👍` / `👎` + alasan, lalu cek muncul di `/admin/feedback`.
     - Uji pertanyaan di luar SOP → harus mengeluarkan `NO SOP MATCH` dan mencatat ke `/admin/gaps`.
     - Uji permintaan eksekusi langsung ke Oracle 12c / Siebel 16 → harus ditolak (advisory only).

5. **Aktifkan Daemon Background pada Host UAT (Opsional Setelah Langkah 4 Hijau):**
   ```bash
   sudo systemctl enable --now ykztir-triage-automation.service ykztir-hermes-eval.service
   ```

---

## 5. Backup, Restore & Rollback

### 5.1 Backup Terjadwal (Harian / Sebelum Upgrade)
```bash
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
BACKUP_DIR="/var/backups/ykztir-ncx-ai/${STAMP}"
mkdir -p "${BACKUP_DIR}"

# 1. PostgreSQL custom dump
docker exec ykztir-postgres pg_dump -U "${POSTGRES_USER:-triage}" -d "${POSTGRES_DB:-ykztir_triage}" \
  --format=custom > "${BACKUP_DIR}/postgres.dump"

# 2. Qdrant snapshot (buat lalu unduh berkas .snapshot off-volume via HTTP API port 6333)
curl --fail --silent --noproxy '*' -X POST \
  "http://127.0.0.1:6333/collections/sop_chunks_v1/snapshots" \
  > "${BACKUP_DIR}/qdrant_snapshot_meta.json"
QDRANT_SNAP_NAME="$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["result"]["name"])' "${BACKUP_DIR}/qdrant_snapshot_meta.json")"
curl --fail --silent --noproxy '*' \
  "http://127.0.0.1:6333/collections/sop_chunks_v1/snapshots/${QDRANT_SNAP_NAME}" \
  -o "${BACKUP_DIR}/${QDRANT_SNAP_NAME}"

# 3. Arsip aset SOP lokal
tar -czf "${BACKUP_DIR}/assets.tar.gz" -C /var/lib/ykztir-ncx-ai assets
```

### 5.2 Restore & Verifikasi Pasca-Restore Wajib
```bash
# Hentikan layanan sebelum restore DB
sudo systemctl stop ykztir-triage-api ykztir-triage-automation ykztir-hermes-eval

# Restore PostgreSQL
docker exec -i ykztir-postgres pg_restore -U "${POSTGRES_USER:-triage}" \
  -d "${POSTGRES_DB:-ykztir_triage}" --clean --if-exists < "${BACKUP_DIR}/postgres.dump"

# Restore aset SOP
sudo tar -xzf "${BACKUP_DIR}/assets.tar.gz" -C /var/lib/ykztir-ncx-ai

# Restore Qdrant (pilih salah satu: unggah kembali .snapshot via
# POST http://127.0.0.1:6333/collections/sop_chunks_v1/snapshots/upload,
# atau re-ingest seluruh dokumen SOP aktif dari sumber arsip)

# Nyalakan kembali API & WAJIB verifikasi integritas hash-chain audit (infra/HARDWARE-SIZING.md)
sudo systemctl start ykztir-triage-api
# Jalankan onprem-uat-smoke.sh (mencakup GET /api/v1/admin/audit/verify -> pastikan first_broken_seq == null)
```

### 5.3 Rollback SOP & Binary
- **Rollback Dokumen SOP (v2 → v1):** Jalankan kembali `POST /api/v1/admin/ingest-results` dengan `ingest_result.json` versi `v1` dan `"allow_version_rollback": true`, lalu verifikasi `/admin/documents` & `/admin/memory/episodes`.
- **Rollback Binary / Portal:** Ganti `/opt/ykztir-ncx-ai/bin/*` dan `/opt/ykztir-ncx-ai/web/dist` dari rilis sebelumnya lalu `sudo systemctl restart ykztir-triage-api` (migrasi DB bersifat additive; lakukan restore dump hanya bila downgrade lintas skema).

---

## 6. Checklist Sign-Off Owner (Gate Sebelum Produksi)

- [ ] Seluruh 5–10 dokumen SOP pilot teranonimisasi berhasil di-ingest, direview asetnya, dan diverifikasi konsistensi PG ↔ Qdrant.
- [ ] `infra/scripts/onprem-uat-smoke.sh` (authenticated tier) menghasilkan `PASS` termasuk `GET /api/v1/admin/audit/verify`.
- [ ] Simulasi backup → restore → `audit/verify` berhasil dengan `first_broken_seq: null`.
- [ ] Reverse proxy TLS intranet mengakhiri HTTPS di depan `127.0.0.1:8080` dan tidak ada port database/Qdrant yang terbuka ke jaringan publik.
- [ ] **Persetujuan tertulis eksplisit dari Owner** telah diberikan sebelum jadwal deploy produksi.
