# Runbook Observability Langfuse (Tailscale-Only) — `oracle-vm`

> [!WARNING]
> **DEPRECATED / DECOMMISSIONED (`2026-12-29`):** Host `oracle-vm` sudah **tidak berhubungan** dengan `ykztir-ncx-ai` dan tidak lagi dipakai untuk Langfuse UAT. Variabel usang `TRIAGE_LANGFUSE_HOST` telah dihapus dari `lightvela-vm:/etc/ykztir-ncx-ai/triage.env` (backup `0600` di `/var/backups/ykztir-ncx-ai/triage.env.bak-pre-langfuse-rm`). Saat ini `TRIAGE_OTLP_ENDPOINT` tidak diset sehingga tracing OTel/LLM berjalan sebagai **no-op** (`crates/triage-engine/src/telemetry.rs:164`). Dokumen ini dipertahankan hanya sebagai arsip historis.

> [!IMPORTANT]
> **Isolasi Host & Keamanan (`CONSTRAINTS.md` / `ADR-002`):**
> - Host `oracle-vm` menjalankan layanan lain (`oci-worker.service` dan container `oci-worker-mysql` pada `127.0.0.1:3306` / port `6699`). **Dilarang** menghentikan, me-restart, atau mengubah unit/container tersebut saat mengelola stack Langfuse.
> - Port web Langfuse **wajib** di-bind khusus ke alamat Tailscale host (`<ORACLE_VM_TAILSCALE_IP>:3000:3000`) dan **tidak pernah** ke `0.0.0.0`.
> - Seluruh kredensial, password database, `ENCRYPTION_KEY`, dan API key project disimpan hanya di berkas `.env` berizin `0600` di host target; **dilarang** dicetak ke log, terminal, laporan, atau repositori git.

---

## 1. Arsitektur & Topologi

- **Host Langfuse:** `oracle-vm` (`8 OCPU / 62 GiB RAM`), direktori runtime `/opt/ykztir-langfuse/` (izin direktori `0700`, milik `root:root`).
- **Stack Container (`ykztir-langfuse`, profile `langfuse`):** 6 container dari template [infra/docker-compose.langfuse.yml](../../infra/docker-compose.langfuse.yml) dengan pin digest SHA-256:
  1. `ykztir-langfuse-web-1` (`langfuse/langfuse:4.101.0`, bind `<ORACLE_VM_TAILSCALE_IP>:3000->3000/tcp`)
  2. `ykztir-langfuse-worker-1` (`langfuse/langfuse-worker:4.101.0`)
  3. `ykztir-langfuse-postgres-1` (`postgres:16`)
  4. `ykztir-langfuse-clickhouse-1` (`clickhouse/clickhouse-server:26.3.62.3`)
  5. `ykztir-langfuse-redis-1` (`redis:7.4.7`, `requirepass` hex)
  6. `ykztir-langfuse-minio-1` (`cgr.dev/chainguard/minio`)
- **Sumber Trace:** `triage-api` di UAT `lightvela-vm` (`crates/triage-engine/src/telemetry.rs`), mengirim span OTLP/HTTP protobuf melalui `HardenedOtlpClient` (`build_pinned_local_client`, hanya mengizinkan loopback/RFC1918/Tailscale CGNAT `100.64.0.0/10`) dengan `BatchSpanProcessor` pada runtime `TokioCurrentThread` terdedikasi.
- **Kebijakan Redaksi (`CONSTRAINTS.md §1`):** `sanitized_attributes` membuang seluruh key terlarang (`prompt`, `chat`, `log_paste`, `authorization`, `password`, `secret`, `token`, dll.), memvalidasi tipe ketat untuk metrik numerik/boolean, membatasi ukuran atribut `<= 2 KiB`, dan menjalankan `sop_core::scrub_secrets` sebelum span meninggalkan proses.

---

## 2. Provisioning `/opt/ykztir-langfuse/` di `oracle-vm`

1. Pastikan `oci-worker.service` dan `oci-worker-mysql` aktif serta port `3000` belum digunakan.
2. Buat `/opt/ykztir-langfuse/` (`chmod 700`) berisi `compose.yaml` (turunan [infra/docker-compose.langfuse.yml](../../infra/docker-compose.langfuse.yml)) dengan:
   - `ports: ["<ORACLE_VM_TAILSCALE_IP>:3000:3000"]`
   - `NEXTAUTH_URL: http://<ORACLE_VM_TAILSCALE_IP>:3000`
   - `AUTH_DISABLE_SIGNUP: "true"`
   - Headless init variables: `LANGFUSE_INIT_ORG_ID`, `LANGFUSE_INIT_ORG_NAME`, `LANGFUSE_INIT_PROJECT_ID`, `LANGFUSE_INIT_PROJECT_NAME`, `LANGFUSE_INIT_PROJECT_PUBLIC_KEY`, `LANGFUSE_INIT_PROJECT_SECRET_KEY`, `LANGFUSE_INIT_USER_EMAIL`, `LANGFUSE_INIT_USER_PASSWORD`.
3. Buat `/opt/ykztir-langfuse/.env` (`chmod 600`) dengan nilai hex acak independen untuk `LF_SALT`, `LF_ENCRYPTION_KEY` (64 hex), `LF_NEXTAUTH_SECRET`, `LF_PG_PASSWORD` (URI-safe), `LF_CH_PASSWORD`, `LF_REDIS_PASSWORD` (hex saja), `LF_MINIO_USER`, `LF_MINIO_PASSWORD`, serta kredensial init proyek `ykztir-ncx-uat`.
4. Jalankan stack:
   ```bash
   sudo docker compose -f /opt/ykztir-langfuse/compose.yaml --env-file /opt/ykztir-langfuse/.env --profile langfuse up -d
   ```
5. Verifikasi seluruh 6 container berstatus `healthy`, endpoint kesehatan mengembalikan `200`, dan layanan existing tetap utuh:
   ```bash
   sudo docker ps --format 'table {{.Names}}\t{{.Status}}\t{{.Ports}}'
   curl -fsS http://<ORACLE_VM_TAILSCALE_IP>:3000/api/public/health
   systemctl is-active oci-worker.service
   ```

---

## 3. Menghubungkan `triage-api` di `lightvela-vm`

1. Cadangkan `/etc/ykztir-ncx-ai/triage.env` dan binary `/opt/ykztir-ncx-ai/bin/triage-api` ke `/var/backups/ykztir-ncx-ai/ops-real-deploy/` sebelum perubahan.
2. Pastikan konektivitas Tailscale dari `lightvela-vm`:
   ```bash
   curl -fsS http://<ORACLE_VM_TAILSCALE_IP>:3000/api/public/health
   ```
3. Tambahkan 3 variabel berikut ke `/etc/ykztir-ncx-ai/triage.env` (`chmod 600`, pastikan **ASCII murni tanpa UTF-8 BOM**):
   ```dotenv
   TRIAGE_OTLP_ENDPOINT=http://<ORACLE_VM_TAILSCALE_IP>:3000/api/public/otel/v1/traces
   TRIAGE_LANGFUSE_HOST=http://<ORACLE_VM_TAILSCALE_IP>:3000
   OTEL_EXPORTER_OTLP_TRACES_HEADERS=Authorization=Basic%20<BASE64_PUBLIC_KEY_COLON_SECRET_KEY>
   ```
   > [!NOTE]
   > Jangan masukkan kredensial ke dalam URL endpoint. `opentelemetry-otlp` membaca `OTEL_EXPORTER_OTLP_TRACES_HEADERS` dan melakukan percent-decoding pada `%20`. Hindari menempelkan UTF-8 BOM pada awal nilai header karena `http::HeaderValue` akan menolak byte non-ASCII dan memicu HTTP `401`.
4. Restart `ykztir-triage-api` dan cek kesiapan:
   ```bash
   sudo systemctl restart ykztir-triage-api
   curl -fsS http://<UAT_VM_TAILSCALE_IP>:8080/healthz
   curl -fsS http://<UAT_VM_TAILSCALE_IP>:8080/readyz
   ```

---

## 4. Verifikasi Pengiriman Trace (Langfuse v4 `events_only`)

Pada Langfuse v4.101.0 mode `events_only`, endpoint baca publik v1 `/api/public/traces` mengembalikan `404`; gunakan endpoint v2 **`/api/public/v2/observations`** dengan autentikasi Basic (`LANGFUSE_INIT_PROJECT_PUBLIC_KEY:LANGFUSE_INIT_PROJECT_SECRET_KEY`) yang dibaca langsung dari `/opt/ykztir-langfuse/.env` tanpa mencetak nilainya ke terminal:

```bash
# Verifikasi di oracle-vm (kredensial dibaca dari file 0600, tidak dicetak)
sudo python3 - <<'PY'
import base64, json, urllib.request
env = dict(line.strip().split("=", 1) for line in open("/opt/ykztir-langfuse/.env") if "=" in line and not line.startswith("#"))
auth = base64.b64encode(f"{env['LANGFUSE_INIT_PROJECT_PUBLIC_KEY']}:{env['LANGFUSE_INIT_PROJECT_SECRET_KEY']}".encode()).decode()
req = urllib.request.Request("http://<ORACLE_VM_TAILSCALE_IP>:3000/api/public/v2/observations?limit=10", headers={"Authorization": "Basic " + auth})
data = json.loads(urllib.request.urlopen(req, timeout=15).read().decode()).get("data", [])
print("observations_count=", len(data), "names=", [o.get("name") for o in data[:10]])
PY
```

Kriteria lulus:
- `journalctl -u ykztir-triage-api` tidak menunjukkan `BatchSpanProcessor.Flush.ExportError`.
- Span `triage.turn`, `triage.router`, `retrieval.hybrid`, `llm.completion`, dan/atau `triage.verifier` tercatat pada `/api/public/v2/observations`.
- Nol kebocoran kredensial, token, prompt mentah, maupun PII pada payload observasi.

---

## 5. Prosedur Rollback

### 5.1 Memutus OTel di `lightvela-vm` (Tanpa Menyentuh `oracle-vm`)
```bash
sudo cp -a /var/backups/ykztir-ncx-ai/ops-real-deploy/triage.env /etc/ykztir-ncx-ai/triage.env
sudo chmod 600 /etc/ykztir-ncx-ai/triage.env
sudo systemctl restart ykztir-triage-api
curl -fsS http://<UAT_VM_TAILSCALE_IP>:8080/readyz
```
(Jika perlu rollback binary `triage-api`, pulihkan `/var/backups/ykztir-ncx-ai/ops-real-deploy/triage-api.pre-o1` ke `/opt/ykztir-ncx-ai/bin/triage-api` lalu restart `ykztir-triage-api`.)

### 5.2 Menghentikan Stack Langfuse di `oracle-vm` (Aman untuk `oci-worker`)
```bash
sudo docker compose -f /opt/ykztir-langfuse/compose.yaml --env-file /opt/ykztir-langfuse/.env --profile langfuse down
systemctl is-active oci-worker.service
sudo docker ps --filter name=oci-worker-mysql
```
> Volume data (`pg`, `ch`, `queue`, `objects`) tetap dipertahankan kecuali operator secara sadar menambahkan `-v`.
