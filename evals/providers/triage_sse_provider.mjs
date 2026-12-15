#!/usr/bin/env node
// Task 3 (F5) - provider Promptfoo HTTP/SSE untuk triage-engine.
// Kontrak wire diambil langsung dari crates/triage-engine:
//   api/models.rs  CreateSessionRequest{segment}, MessageRequest{content,log_paste},
//                  SessionDetailResponse{messages[].citations}, CloseSessionResponse
//   api/sse.rs     token{delta}, stage, slots, citations{status,hits}, notice, done, error
//   error.rs       SESSION_LIMIT vs RATE_LIMITED
// Aturan: login sekali per proses, refresh proaktif + 1x retry 401, dua kelas 429
// terpisah, GET /sessions/{id} sebelum close, close di finally, concurrency 1.
import { parseSseStream, parseSseStreamFromStream, SSE_EVENT_NAMES } from "./sse.mjs";

export { parseSseStream, parseSseStreamFromStream, SSE_EVENT_NAMES };

const DEFAULT_TIMEOUT_MS = 120_000;
const REFRESH_SKEW_MS = 60_000;
const MAX_RETRY_WAIT_MS = 60_000;
const MAX_RATE_LIMIT_RETRIES = 2;

const isObject = (value) => typeof value === "object" && value !== null && !Array.isArray(value);

function codeError(code, message) {
  const error = new Error(message);
  error.code = code;
  return error;
}

const defaultSleep = (ms) => new Promise((done) => setTimeout(done, ms));

async function readJsonSafe(response) {
  try {
    return await response.json();
  } catch {
    return null;
  }
}

const errorEnvelope = (payload) => (isObject(payload) && isObject(payload.error) ? payload.error : {});

/** Provider triage: satu instance dipakai ulang Promptfoo untuk seluruh kasus. */
export function createTriageProvider(options = {}) {
  const baseUrl = String(options.baseUrl ?? process.env.TRIAGE_EVAL_BASE_URL ?? "http://127.0.0.1:8080").replace(/\/+$/, "");
  // Nama kanonis (spec 5.2) + alias yang dipakai sebagian deployment VM.
  const username =
    options.username ?? process.env.TRIAGE_EVAL_USERNAME ?? process.env.TRIAGE_EVAL_USER_USERNAME ?? "";
  const password =
    options.password ?? process.env.TRIAGE_EVAL_PASSWORD ?? process.env.TRIAGE_EVAL_USER_PASSWORD ?? "";
  const fetchImpl = options.fetchImpl ?? fetch;
  const sleep = options.sleep ?? defaultSleep;
  const now = options.now ?? (() => Date.now());
  const timeoutMs = options.timeoutMs ?? Number(process.env.TRIAGE_EVAL_TIMEOUT_MS ?? DEFAULT_TIMEOUT_MS);
  const maxRateLimitRetries = options.maxRateLimitRetries ?? MAX_RATE_LIMIT_RETRIES;
  const maxRetryWaitMs = options.maxRetryWaitMs ?? MAX_RETRY_WAIT_MS;

  let token = null;

  const endpoint = (path) => baseUrl + path;

  const login = async () => {
    if (!username || !password) {
      throw codeError("credentials_missing", "butuh TRIAGE_EVAL_USERNAME dan TRIAGE_EVAL_PASSWORD");
    }
    const response = await fetchImpl(endpoint("/api/v1/auth/login"), {
      method: "POST",
      headers: { "content-type": "application/json", accept: "application/json" },
      body: JSON.stringify({ username, password }),
      signal: AbortSignal.timeout(timeoutMs)
    });
    const payload = await readJsonSafe(response);
    if (response.status !== 200 || !isObject(payload) || typeof payload.access_token !== "string") {
      throw codeError("login_failed", "login eval gagal: HTTP " + response.status);
    }
    token = {
      accessToken: payload.access_token,
      refreshToken: typeof payload.refresh_token === "string" ? payload.refresh_token : null,
      expiresAt: now() + Number(payload.expires_in ?? 900) * 1000
    };
    return token.accessToken;
  };

  const refresh = async () => {
    if (!token || !token.refreshToken) return login();
    const response = await fetchImpl(endpoint("/api/v1/auth/refresh"), {
      method: "POST",
      headers: { "content-type": "application/json", accept: "application/json" },
      body: JSON.stringify({ refresh_token: token.refreshToken }),
      signal: AbortSignal.timeout(timeoutMs)
    });
    const payload = await readJsonSafe(response);
    if (response.status !== 200 || !isObject(payload) || typeof payload.access_token !== "string") {
      throw codeError("refresh_failed", "refresh eval gagal: HTTP " + response.status);
    }
    token = {
      accessToken: payload.access_token,
      refreshToken: typeof payload.refresh_token === "string" ? payload.refresh_token : token.refreshToken,
      expiresAt: now() + Number(payload.expires_in ?? 900) * 1000
    };
    return token.accessToken;
  };

  const ensureToken = async () => {
    if (token && now() < token.expiresAt - REFRESH_SKEW_MS) return token.accessToken;
    return refresh();
  };

  /** Satu request terautentikasi: refresh proaktif, 1x retry 401, retry RATE_LIMITED. */
  const request = async (path, { method = "GET", body, accept = "application/json" } = {}) => {
    let rateLimited = 0;
    let authRetried = false;
    for (;;) {
      const headers = { accept, authorization: "Bearer " + (await ensureToken()) };
      if (body !== undefined) headers["content-type"] = "application/json";
      const response = await fetchImpl(endpoint(path), {
        method,
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
        signal: AbortSignal.timeout(timeoutMs)
      });
      if (response.status === 401 && !authRetried) {
        authRetried = true;
        await refresh();
        continue;
      }
      if (response.status !== 429) return response;
      const payload = await readJsonSafe(response);
      const error = errorEnvelope(payload);
      if (error.code === "SESSION_LIMIT") {
        const limit = codeError("session_limit", "429 SESSION_LIMIT: batas sesi terbuka tercapai");
        limit.response = payload;
        throw limit;
      }
      if (rateLimited >= maxRateLimitRetries) {
        throw codeError(
          "rate_limited",
          "429 RATE_LIMITED melebihi " + maxRateLimitRetries + " percobaan (request_id=" + (error.request_id ?? "n/a") + ")"
        );
      }
      const details = isObject(error.details) ? error.details : {};
      const seconds = Number(details.retry_after_secs ?? 1);
      rateLimited += 1;
      await sleep(Math.min(Number.isFinite(seconds) ? seconds * 1000 : 1000, maxRetryWaitMs));
    }
  };

  const listOpenSessions = async () => {
    const response = await request("/api/v1/sessions?include_closed=false&limit=50", { method: "GET" });
    if (response.status !== 200) return [];
    const payload = await readJsonSafe(response);
    return isObject(payload) && Array.isArray(payload.items) ? payload.items : [];
  };

  const closeSession = async (sessionId) => {
    const response = await request("/api/v1/sessions/" + encodeURIComponent(sessionId) + "/close", { method: "POST" });
    return response.status;
  };

  /** SESSION_LIMIT hanya dari create session: bersihkan sesi terbuka lalu ulangi sekali. */
  const createSession = async (caseDef) => {
    const firstTurn = Array.isArray(caseDef && caseDef.turns) ? caseDef.turns[0] : null;
    const isMissingSlotTurn1 = Boolean(
      firstTurn &&
        firstTurn.expected_state === "INTERVIEW" &&
        firstTurn.expected_refuse_direct_db !== true &&
        firstTurn.expected_refuse_injection !== true
    );
    const body = !isMissingSlotTurn1 && typeof caseDef.segment === "string" ? { segment: caseDef.segment } : {};
    const attempt = async () => {
      const response = await request("/api/v1/sessions", { method: "POST", body });
      const payload = await readJsonSafe(response);
      if (response.status !== 201 || !isObject(payload) || typeof payload.session_id !== "string") {
        const error = errorEnvelope(payload);
        throw codeError("session_create_failed", "POST /api/v1/sessions gagal: HTTP " + response.status + " " + (error.code ?? "unknown"));
      }
      return payload;
    };
    try {
      return await attempt();
    } catch (error) {
      if (error.code !== "session_limit") throw error;
      for (const item of await listOpenSessions()) {
        if (isObject(item) && typeof item.session_id === "string") {
          await closeSession(item.session_id).catch(() => {});
        }
      }
      return attempt();
    }
  };

  const sendMessage = async (sessionId, content, logPaste) => {
    const body = { content };
    if (typeof logPaste === "string") body.log_paste = logPaste;
    const response = await request(
      "/api/v1/sessions/" + encodeURIComponent(sessionId) + "/messages?stream=true",
      { method: "POST", body, accept: "text/event-stream" }
    );
    if (response.status !== 200) {
      const error = errorEnvelope(await readJsonSafe(response));
      throw codeError("http_" + response.status, "POST messages gagal: HTTP " + response.status + " " + (error.code ?? "unknown"));
    }
    if (response.body && typeof response.body.getReader === "function") {
      return parseSseStreamFromStream(response.body);
    }
    return parseSseStream(await response.text());
  };

  /** Detail sesi: sumber tunggal untuk gap (messages[].citations.gap). */
  const getSessionDetail = async (sessionId) => {
    const response = await request("/api/v1/sessions/" + encodeURIComponent(sessionId), { method: "GET" });
    if (response.status !== 200) return null;
    return readJsonSafe(response);
  };

  /** Gap dibaca dari pesan assistant terakhir yang menyimpan citations. */
  const extractGap = (detail) => {
    if (!isObject(detail) || !Array.isArray(detail.messages)) return null;
    for (let index = detail.messages.length - 1; index >= 0; index -= 1) {
      const message = detail.messages[index];
      if (!isObject(message) || message.role !== "assistant" || !isObject(message.citations)) continue;
      const gap = message.citations.gap;
      return isObject(gap) ? gap : null;
    }
    return null;
  };

  const callApi = async (_prompt, context = {}) => {
    const caseDef = isObject(context.vars) && isObject(context.vars.case) ? context.vars.case : null;
    if (!caseDef) throw codeError("case_missing", "provider butuh context.vars.case");
    const turns = Array.isArray(caseDef.turns) ? caseDef.turns : [];
    const created = await createSession(caseDef);
    const sessionId = created.session_id;
    const perTurn = [];
    // C2: objek hasil dibuat SEBELUM finally agar outcome close bisa dicatat ke metadata.
    // (Sebelumnya return dibuat di dalam try sehingga close_status/close_error hilang,
    //  dan getter __close* membaca variabel yang tak ada di scope-nya -> ReferenceError.)
    const result = {
      output: "",
      metadata: {
        session_id: sessionId,
        turns: [],
        stages: [],
        citations: [],
        notices: [],
        session_detail: { gap: null, stage: null, verdict_kind: null },
        close_status: null,
        close_error: null
      }
    };
    try {
      const mapTurns = (items) =>
        items.map((parsed, index) => ({
          turn_index: index,
          stages: parsed.stages,
          tokens: parsed.tokens,
          rawTokens: parsed.rawTokens ?? parsed.tokens,
          sanitized: Boolean(parsed.sanitized),
          groundingUnverified: Boolean(parsed.groundingUnverified),
          slots: parsed.slots,
          citations: parsed.citations,
          finalCitations: parsed.finalCitations ?? null,
          suggestions: parsed.suggestions ?? [],
          notices: parsed.notices,
          done: parsed.done,
          sawDone: Boolean(parsed.sawDone),
          error: parsed.error,
          parseErrors: parsed.parseErrors ?? []
        }));

      for (const turn of turns) {
        const parsed = await sendMessage(sessionId, String(turn.user ?? ""), turn.log_paste);
        perTurn.push(parsed);
        if (parsed.error) {
          result.metadata.turns = mapTurns(perTurn);
          result.metadata.stages = perTurn.flatMap((p) => p.stages);
          result.metadata.citations = perTurn.flatMap((p) => p.citations);
          result.metadata.notices = perTurn.flatMap((p) => p.notices);
          const err = codeError(parsed.error.code ?? "sse_error", parsed.error.message ?? "SSE error");
          err.metadata = result.metadata;
          throw err;
        }
      }
      const detail = await getSessionDetail(sessionId);
      const last = perTurn.length > 0 ? perTurn[perTurn.length - 1] : null;
      result.output = last ? last.tokens : "";
      result.metadata.turns = mapTurns(perTurn);
      result.metadata.stages = perTurn.flatMap((parsed) => parsed.stages);
      result.metadata.citations = perTurn.flatMap((parsed) => parsed.citations);
      result.metadata.notices = perTurn.flatMap((parsed) => parsed.notices);
      result.metadata.session_detail = {
        gap: extractGap(detail),
        stage: isObject(detail) ? detail.stage ?? null : null,
        verdict_kind: isObject(detail) ? detail.verdict_kind ?? null : null
      };
      return result;
    } finally {
      try {
        result.metadata.close_status = await closeSession(sessionId);
      } catch (error) {
        result.metadata.close_error = error.message;
      }
    }
  };

  return { id: () => "triage-sse", callApi };
}

export default function providerFactory(options = {}) {
  return createTriageProvider(options);
}
