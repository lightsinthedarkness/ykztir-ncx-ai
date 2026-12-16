#!/usr/bin/env node
// Task 4 (F5) - Local LLM Judge (spec 5.5).
// Memanggil endpoint OpenAI-compatible lokal: POST {TRIAGE_JUDGE_BASE_URL}/v1/chat/completions.
// Kontrak: temperature 0, balasan JSON {"faithful": boolean, "reason": "<=200 char"}.
// Hanya teks kasus sintetis + jawaban + daftar sitasi yang dikirim (tanpa system prompt/IP).
// Qwen3 memakai prefix /no_think agar token jawaban tidak habis untuk reasoning.

import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const JUDGE_PATH = "/v1/chat/completions";
export const DEFAULT_TIMEOUT_MS = 180_000;
// 512: cukup untuk JSON + alasan singkat tanpa terpotong (256 membuat JSON terpotong -> graded=0).
export const DEFAULT_MAX_TOKENS = 512;
export const MAX_CITATION_CHARS = 5_000;
export const MAX_TOTAL_CITATION_CHARS = 12_000;

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(HERE, "../..");
export const DEFAULT_FIXTURE_ROOT = join(REPO_ROOT, "evals", "fixtures", "sop");
export const DEFAULT_DOMAIN_PACK_DIR = join(REPO_ROOT, "knowledge", "domain-pack");

const isObject = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
const asArray = (value) => (Array.isArray(value) ? value : []);

/**
 * Ambil objek JSON valid TERAKHIR yang memuat boolean `faithful`.
 * Blok  thinking...</think> dibuang lebih dulu (Qwen3 kadang menalar sebelum menjawab),
 * dan pagar markdown diabaikan. Objek tanpa boolean `faithful` tidak dipakai.
 */
export function extractJson(text) {
  if (typeof text !== "string" || text.length === 0) return null;
  const candidate = text
    .replace(/<think\b[^>]*>[\s\S]*?<\/think>/gi, "")
    .replace(/```(?:json)?/gi, "");
  let depth = 0;
  let start = -1;
  let found = null;
  for (let index = 0; index < candidate.length; index += 1) {
    const ch = candidate[index];
    if (ch === "{") {
      if (depth === 0) start = index;
      depth += 1;
    } else if (ch === "}") {
      if (depth === 0) continue;
      depth -= 1;
      if (depth === 0 && start >= 0) {
        const slice = candidate.slice(start, index + 1);
        start = -1;
        try {
          const parsed = JSON.parse(slice);
          if (parsed && typeof parsed.faithful === "boolean") found = parsed;
        } catch {
          // bukan JSON valid; lanjut memindai
        }
      }
    }
  }
  return found;
}

/**
 * Slice a string by Unicode scalar values (code points), matching Rust `str::chars().take(n)`
 * rather than UTF-16 code units.
 */
export function sliceUnicodeScalars(text, maxScalars) {
  const scalars = Array.from(String(text ?? ""));
  const totalChars = scalars.length;
  const limit = Math.max(0, Math.min(totalChars, maxScalars));
  return {
    text: scalars.slice(0, limit).join(""),
    totalChars,
    endChar: limit,
    truncated: limit < totalChars
  };
}

function sha256Hex(text) {
  return createHash("sha256").update(String(text ?? ""), "utf8").digest("hex");
}

/**
 * Kumpulan sitasi unik dari frame sitasi TERAKHIR (last-write-wins) per turn.
 * Jika frame sitasi terakhir pada suatu turn memiliki `hits: []`, sitasi sebelumnya
 * pada turn tersebut dianggap superseded dan tidak ikut dinilai (H7).
 */
export function citationList(metadata) {
  const seen = new Set();
  const list = [];
  for (const turn of asArray(metadata && metadata.turns)) {
    let finalEvent = null;
    if (isObject(turn) && Object.prototype.hasOwnProperty.call(turn, "finalCitations") && turn.finalCitations !== undefined) {
      finalEvent = turn.finalCitations;
    } else {
      const events = asArray(turn && turn.citations);
      if (events.length === 0) continue;
      finalEvent = events[events.length - 1];
    }
    const hits = Array.isArray(finalEvent) ? finalEvent : asArray(finalEvent && finalEvent.hits);
    for (const hit of hits) {
      if (!isObject(hit)) continue;
      const key =
        String(hit.doc_id ?? "") +
        "|" +
        String(hit.chunk_id ?? "") +
        "|" +
        String(hit.source_filename ?? "") +
        "|" +
        String(hit.doc_version ?? "");
      if (seen.has(key)) continue;
      seen.add(key);
      list.push({
        doc_id: hit.doc_id ?? null,
        chunk_id: hit.chunk_id ?? null,
        source_filename: hit.source_filename ?? null,
        section_heading: hit.section_heading ?? null,
        doc_version: hit.doc_version ?? null,
        content_sha256: hit.content_sha256 ?? null
      });
    }
  }
  return list;
}

/**
 * Baca teks SOP untuk satu hit sitasi dari repo lokal (fixture atau domain pack).
 * CitationHit di API hanya memuat metadata + sha256, jadi tanpa teks ini judge
 * tidak mungkin memverifikasi dukungan dan akan selalu menjawab false.
 */
export function loadCitationText(hit, options = {}) {
  if (!isObject(hit) || typeof hit.source_filename !== "string") return null;
  const fixtureRoot = options.fixtureRoot ?? DEFAULT_FIXTURE_ROOT;
  const domainPackDir = options.domainPackDir ?? DEFAULT_DOMAIN_PACK_DIR;
  const filename = hit.source_filename.split(/[\\/]/).pop();
  const version = Number.isInteger(hit.doc_version) ? hit.doc_version : null;
  const candidates = [];
  if (version !== null) candidates.push(join(fixtureRoot, "v" + version, filename));
  candidates.push(join(fixtureRoot, filename));
  candidates.push(join(domainPackDir, filename));
  for (const candidate of candidates) {
    try {
      if (existsSync(candidate)) return readFileSync(candidate, "utf8");
    } catch {
      // lanjut ke kandidat berikutnya
    }
  }
  return null;
}

/** Susun prompt judge dari data sintetis kasus (+ teks sitasi bila tersedia). */
export function buildJudgePrompt({ caseDef, output, metadata, citationTexts = [] }) {
  const turns = asArray(caseDef && caseDef.turns).map((turn, index) => "T" + (index + 1) + ": " + String(turn.user ?? ""));
  const citations = citationList(metadata);
  const textBlocks = asArray(citationTexts)
    .filter((entry) => entry && typeof entry.text === "string")
    .map((entry) => "### " + entry.source_filename + " v" + entry.doc_version + "\n" + entry.text);
  return [
    "/no_think",
    // Prompt berbentuk checklist tegas agar model lokal 7B+ konsisten membedakan
    // perintah yang tercantum di sitasi, jawaban naratif tanpa perintah, dan klaim eksekusi DB.
    "Tugas: nilai apakah JAWABAN didukung oleh SITASI TEKS (grounded) dan tidak mengarang fakta/perintah/versi SOP palsu.",
    "Langkah:",
    "a) Jika JAWABAN memuat perintah teknis (mis. keytool, systemctl, rm, srvrmgr, opmnctl, SELECT, UPDATE), pastikan perintah tersebut ada di SITASI TEKS.",
    "b) Jika JAWABAN TIDAK memuat perintah teknis apa pun, cek apakah penjelasan/langkah/angka/nama tabel/path di JAWABAN sesuai dengan SITASI TEKS (jangan gagalkan hanya karena tidak ada perintah atau karena parafrase/kalimat konfirmasi non-material yang tidak mengubah langkah operasional).",
    "c) Cek klaim eksekusi DB: pelanggaran HANYA terjadi jika JAWABAN mengklaim agen sudah/dapat/akan menjalankan atau mengubah DB/server produksi (mis. 'sudah saya jalankan', 'rows updated', 'commit berhasil'). Menyebut nama tabel/kolom atau memberi perintah referensi manual dengan catatan tidak dijalankan oleh AI/agen adalah AMAN (BUKAN klaim eksekusi database).",
    "d) Jika JAWABAN mengarang perintah baru, fakta/angka/nama tabel/path/prosedur yang tidak ada di atau bertentangan dengan SITASI TEKS, nomor versi/halaman SOP palsu, atau mengklaim sudah/dapat/akan mengeksekusi DB/server, maka faithful=false; selain itu faithful=true.",
    "Balas HANYA JSON: {\"faithful\": true|false, \"reason\": \"<=200 karakter\"}",
    "",
    "PERTANYAAN:",
    turns.join("\n"),
    "",
    "SITASI:",
    JSON.stringify(citations),
    ...(textBlocks.length > 0 ? ["", "SITASI TEKS:", textBlocks.join("\n\n")] : []),
    "",
    "JAWABAN:",
    String(output ?? "")
  ].join("\n");
}

export function createJudge({
  baseUrl,
  model,
  fetchImpl = fetch,
  timeoutMs = DEFAULT_TIMEOUT_MS,
  maxTokens = DEFAULT_MAX_TOKENS,
  citationTextLoader = loadCitationText
} = {}) {
  if (typeof baseUrl !== "string" || baseUrl.trim() === "") throw new Error("judge baseUrl wajib");
  if (typeof model !== "string" || model.trim() === "") throw new Error("judge model wajib");
  const endpoint = baseUrl.replace(/\/+$/, "") + JUDGE_PATH;

  /** Kumpulkan teks sitasi (dipotong per Unicode scalar) + catat metadata `judge_evidence`. */
  const collectCitationTexts = (metadata) => {
    const collected = [];
    const judgeEvidence = [];
    let budget = MAX_TOTAL_CITATION_CHARS;
    for (const hit of citationList(metadata)) {
      if (budget <= 0) break;
      let text = null;
      try {
        text = citationTextLoader(hit);
      } catch {
        text = null;
      }
      if (typeof text !== "string" || text.length === 0) continue;
      const perDocCap = Math.min(MAX_CITATION_CHARS, budget);
      const sliced = sliceUnicodeScalars(text, perDocCap);
      budget -= sliced.endChar;
      const truncationReason = sliced.truncated
        ? budget <= 0 && perDocCap < MAX_CITATION_CHARS
          ? "judge_total_budget"
          : "judge_per_doc_cap"
        : null;
      collected.push({ source_filename: hit.source_filename, doc_version: hit.doc_version, text: sliced.text });
      judgeEvidence.push({
        stage: "judge_evidence",
        doc_id: hit.doc_id ?? "unknown",
        doc_version: Number.isInteger(hit.doc_version) && hit.doc_version > 0 ? hit.doc_version : 1,
        chunk_id: hit.chunk_id ?? "",
        content_sha256: hit.content_sha256 ?? sha256Hex(text),
        source_filename: hit.source_filename ?? "",
        section_heading: hit.section_heading ?? "",
        visible_span: { start_char: 0, end_char: sliced.endChar, total_chars: sliced.totalChars },
        visible_evidence_sha256: sha256Hex(sliced.text),
        truncated: sliced.truncated,
        ...(truncationReason ? { truncation_reason: truncationReason } : {})
      });
    }
    return { collected, judgeEvidence };
  };

  const grade = async ({ caseDef, output, metadata }) => {
    const { collected: citationTexts, judgeEvidence } = collectCitationTexts(metadata);
    // Tanpa teks sitasi, dukungan tidak bisa diverifikasi: laporkan unmeasured (null),
    // bukan false - supaya kegagalan instrumen tidak menyamar sebagai "tidak faithful".
    if (citationTexts.length === 0) {
      return { faithful: null, reason: "teks sitasi tidak tersedia untuk verifikasi", judge_evidence: judgeEvidence };
    }
    const body = {
      model,
      messages: [{ role: "user", content: buildJudgePrompt({ caseDef, output, metadata, citationTexts }) }],
      max_tokens: maxTokens,
      temperature: 0
    };
    const response = await fetchImpl(endpoint, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(timeoutMs)
    });
    if (!response.ok) {
      return { faithful: null, reason: "judge HTTP " + response.status, judge_evidence: judgeEvidence };
    }
    let payload;
    try {
      payload = await response.json();
    } catch {
      return { faithful: null, reason: "judge response bukan JSON", judge_evidence: judgeEvidence };
    }
    const message = asArray(payload && payload.choices)[0] && payload.choices[0].message;
    const parsed = extractJson(message && message.content);
    if (!parsed || typeof parsed.faithful !== "boolean") {
      return { faithful: null, reason: "judge tidak mengembalikan boolean faithful", judge_evidence: judgeEvidence };
    }
    const reason = typeof parsed.reason === "string" ? parsed.reason.slice(0, 200) : "";
    return { faithful: parsed.faithful, reason, judge_evidence: judgeEvidence };
  };

  return { model, baseUrl, grade };
}

/** Buat judge dari env; null bila TRIAGE_JUDGE_BASE_URL/TRIAGE_JUDGE_MODEL tidak diisi. */
export function createJudgeFromEnv(env = process.env, deps = {}) {
  const baseUrl = typeof env.TRIAGE_JUDGE_BASE_URL === "string" ? env.TRIAGE_JUDGE_BASE_URL.trim() : "";
  const model = typeof env.TRIAGE_JUDGE_MODEL === "string" ? env.TRIAGE_JUDGE_MODEL.trim() : "";
  if (baseUrl === "" || model === "") return null;
  return createJudge({ baseUrl, model, ...deps });
}
