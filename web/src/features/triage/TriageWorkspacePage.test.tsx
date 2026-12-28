import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RouterProvider, createMemoryRouter } from "react-router-dom";
import { TriageWorkspacePage } from "./TriageWorkspacePage";
import { api } from "../../lib/api/client";
import { ApiError } from "../../lib/api/types";
import type { SessionDetailResponse, SessionSummaryDto } from "../../lib/api/types";
import { streamMessage } from "../../lib/api/sse";
import { clearSession } from "../../lib/auth/store";

vi.mock("../../lib/api/sse", () => ({ streamMessage: vi.fn() }));
const streamMock = vi.mocked(streamMessage);

const SESSION_ID = "11111111-1111-1111-1111-111111111111";

const summary = (over: Partial<SessionSummaryDto> = {}): SessionSummaryDto => ({
  session_id: SESSION_ID,
  stage: "INTERVIEW",
  segment: "EBIS",
  turn_count: 1,
  created_at: "2026-12-01T00:00:00Z",
  updated_at: "2026-12-01T00:00:00Z",
  closed_at: null,
  ...over,
});

const detail = (over: Partial<SessionDetailResponse> = {}): SessionDetailResponse => ({
  session_id: SESSION_ID,
  segment: "EBIS",
  stage: "INTERVIEW",
  verdict_kind: null,
  slots: { segment: "EBIS" },
  fast_path: false,
  closed_at: null,
  messages: [
    { turn_index: 1, role: "user", content: "Halo", citations: null, created_at: "2026-12-01T00:00:00Z" },
  ],
  ...over,
});

const hit = {
  doc_id: "d-1",
  source_filename: "SOP EBIS.docx",
  segment: "EBIS" as const,
  doc_version: 2,
  section_heading: "Konfigurasi",
  content_sha256: "a".repeat(64),
  asset_ids: [],
};

function renderAt(path: string) {
  const router = createMemoryRouter(
    [
      { path: "/triage", element: <TriageWorkspacePage /> },
      { path: "/triage/:sessionId", element: <TriageWorkspacePage /> },
    ],
    { initialEntries: [path] },
  );
  render(<RouterProvider router={router} />);
  return router;
}

async function sendMessage(text: string) {
  fireEvent.change(screen.getByLabelText("Pesan triage"), { target: { value: text } });
  fireEvent.click(screen.getByRole("button", { name: "Kirim" }));
}

describe("TriageWorkspacePage", () => {
  beforeEach(() => {
    clearSession();
    vi.restoreAllMocks();
    streamMock.mockReset();
    vi.spyOn(api, "listSessions").mockResolvedValue({ items: [], next_cursor: null });
    vi.spyOn(api, "getSession").mockResolvedValue(detail());
    vi.spyOn(api, "listSessionFeedback").mockResolvedValue({ items: [] });
    vi.spyOn(api, "submitSessionFeedback").mockResolvedValue({
      feedback_id: "fb-1",
      session_id: SESSION_ID,
      turn_index: 0,
      user_id: "u-1",
      rating: "helpful",
      reason_code: null,
      note: null,
      created_at: "2026-12-06T00:00:00Z",
      updated_at: "2026-12-06T00:00:00Z",
    });
    vi.spyOn(api, "closeSession").mockResolvedValue({
      session_id: SESSION_ID,
      closed_at: "2026-12-01T01:00:00Z",
      already_closed: false,
    });
    vi.spyOn(api, "createSession").mockResolvedValue({
      session_id: "new-session-id",
      stage: "INTERVIEW",
      slots: {},
      created_at: "2026-12-01T00:00:00Z",
    });
  });

  afterEach(() => {
    cleanup();
  });

  it("lists sessions, toggles the filter and paginates by cursor", async () => {
    const list = vi.mocked(api.listSessions);
    list
      .mockResolvedValueOnce({ items: [summary()], next_cursor: "c2" })
      .mockResolvedValue({ items: [summary({ session_id: "other" })], next_cursor: "c2" });

    renderAt("/triage");
    await screen.findByText("Sesi 11111111");
    expect(screen.getByRole("heading", { name: "Mulai Triage SOP" })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Semua" }));
    await waitFor(() => {
      expect(list).toHaveBeenCalledWith(expect.objectContaining({ includeClosed: true }));
    });

    fireEvent.click(screen.getByRole("button", { name: "Muat lebih banyak" }));
    await waitFor(() => {
      expect(list).toHaveBeenCalledWith(expect.objectContaining({ cursor: "c2" }));
    });
  });

  it("creates a session from a segment chip", async () => {
    const create = vi.mocked(api.createSession);
    const router = renderAt("/triage");
    await screen.findByRole("heading", { name: "Mulai Triage SOP" });

    fireEvent.click(screen.getByRole("button", { name: "EBIS" }));
    fireEvent.click(screen.getByRole("button", { name: "Mulai sesi" }));

    await waitFor(() => {
      expect(create).toHaveBeenCalledWith("EBIS");
    });
    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/triage/new-session-id");
    });
  });

  it("sends the first message of a sample symptom after creating the session", async () => {
    vi.mocked(api.getSession).mockResolvedValue(detail({ session_id: "new-session-id" }));
    streamMock.mockResolvedValue({ sawDone: false });
    renderAt("/triage");
    await screen.findByRole("heading", { name: "Mulai Triage SOP" });

    fireEvent.click(screen.getByRole("button", { name: "EBIS" }));
    fireEvent.click(
      screen.getByRole("button", { name: "Error ORA-00942 saat membuka form EBIS di prod" }),
    );

    await waitFor(() => {
      expect(streamMock).toHaveBeenCalledWith(
        "new-session-id",
        { content: "Error ORA-00942 saat membuka form EBIS di prod" },
        expect.anything(),
        expect.anything(),
      );
    });
  });

  it("surfaces the 429 SESSION_LIMIT notice", async () => {
    vi.mocked(api.createSession).mockRejectedValue(
      new ApiError({ status: 429, code: "SESSION_LIMIT", message: "at most 3 sessions may stay open" }),
    );
    renderAt("/triage");
    await screen.findByRole("heading", { name: "Mulai Triage SOP" });

    fireEvent.click(screen.getByRole("button", { name: "RETAIL" }));
    fireEvent.click(screen.getByRole("button", { name: "Mulai sesi" }));

    const alerts = await screen.findAllByRole("alert");
    expect(alerts.some((alert) => (alert.textContent ?? "").includes("Batas sesi aktif"))).toBe(true);
  });

  it("renders a live turn: stage, slots, tokens, citations and notices", async () => {
    renderAt("/triage/" + SESSION_ID);
    await screen.findByRole("list", { name: "Slot terisi" });

    streamMock.mockImplementation(async (_id, _body, handlers) => {
      handlers.onStage?.({ stage: "ANALYZE", previous_stage: "INTERVIEW", fast_path: true, turn_index: 2 });
      handlers.onSlots?.({
        slots: { segment: "EBIS", environment: "prod", symptom: "gejala" },
        missing: ["component"],
      });
      handlers.onToken?.({ delta: "Halo " });
      handlers.onToken?.({ delta: "dunia" });
      handlers.onCitations?.({ status: "matched", hits: [hit] });
      handlers.onNotice?.({ code: "ZERO_DB_REFUSAL", message: "ditolak" });
      handlers.onDone?.({
        request_id: "r-1",
        trace_id: null,
        stage: "VERDICT",
        verdict_kind: "grounded",
        audit_seq: null,
        partial: false,
      });
      return { sawDone: true };
    });

    await sendMessage("gejala EBIS");

    await screen.findByText("Halo dunia");
    expect(screen.getByText("Fast Path")).toBeTruthy();
    expect(screen.getByText("Bersitasi SOP")).toBeTruthy();
    expect(screen.getByText("Environment: prod")).toBeTruthy();
    expect(screen.getByText("Belum diisi: Komponen")).toBeTruthy();
    expect(screen.getAllByText("SOP EBIS.docx").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText("Konfigurasi")).toBeTruthy();
    expect(streamMock).toHaveBeenCalledWith(
      SESSION_ID,
      { content: "gejala EBIS" },
      expect.anything(),
      expect.anything(),
    );
  });

  it("marks a partial reply and shows the in-turn error", async () => {
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");

    streamMock.mockImplementation(async (_id, _body, handlers) => {
      handlers.onError?.({ code: "TURN_TIMEOUT", message: "slow", request_id: "r-2" });
      handlers.onDone?.({ request_id: "r-2", trace_id: null, stage: "ANALYZE", verdict_kind: null, audit_seq: null, partial: true });
      return { sawDone: true };
    });

    await sendMessage("halo");

    expect((await screen.findByRole("alert")).textContent).toContain("r-2");
    expect(screen.getByText("Jawaban terpotong — turn bisa diulang.")).toBeTruthy();
  });

  it("explains a pre-turn TURN_IN_FLIGHT conflict", async () => {
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");
    streamMock.mockRejectedValue(
      new ApiError({
        status: 409,
        code: "STAGE_CONFLICT",
        message: "turn in flight",
        details: { reason: "TURN_IN_FLIGHT" },
      }),
    );

    await sendMessage("halo");

    expect((await screen.findByRole("alert")).textContent).toBe(
      "Giliran sebelumnya masih diproses.",
    );
  });

  it("locks the composer when the session is already closed", async () => {
    vi.mocked(api.getSession).mockResolvedValue(detail({ closed_at: "2026-12-01T01:00:00Z" }));
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");

    expect((screen.getByLabelText("Pesan triage") as HTMLTextAreaElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Kirim" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("stops a running turn with the AbortController", async () => {
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");
    streamMock.mockImplementation(
      (_id, _body, _handlers, options) =>
        new Promise((_resolve, reject) => {
          options?.signal?.addEventListener("abort", () => {
            reject(new DOMException("aborted", "AbortError"));
          });
        }),
    );

    await sendMessage("halo");
    fireEvent.click(await screen.findByRole("button", { name: "Hentikan" }));

    await waitFor(() => {
      expect(screen.queryByRole("button", { name: "Hentikan" })).toBeNull();
    });
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("attaches the paste log to the next turn and clears it", async () => {
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");
    streamMock.mockResolvedValue({ sawDone: false });

    fireEvent.click(screen.getByRole("button", { name: "Buka Paste Log" }));
    fireEvent.change(screen.getByLabelText("Paste log"), { target: { value: "ORA-00942 stack" } });
    await sendMessage("tolong analisa log");

    await waitFor(() => {
      expect(streamMock).toHaveBeenCalledWith(
        SESSION_ID,
        { content: "tolong analisa log", log_paste: "ORA-00942 stack" },
        expect.anything(),
        expect.anything(),
      );
    });
    await waitFor(() => {
      expect(screen.queryByLabelText("Paste log")).toBeNull();
    });
  });

  it("closes a session and reloads it when it is the open one", async () => {
    const close = vi.mocked(api.closeSession);
    vi.mocked(api.listSessions).mockResolvedValue({ items: [summary()], next_cursor: null });
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");

    fireEvent.click(screen.getByRole("button", { name: "Tutup sesi 11111111" }));

    await waitFor(() => {
      expect(close).toHaveBeenCalledWith(SESSION_ID);
    });
    await waitFor(() => {
      expect(vi.mocked(api.getSession).mock.calls.length).toBeGreaterThanOrEqual(2);
    });
  });

  it("shows a failed session load", async () => {
    vi.mocked(api.getSession).mockRejectedValue(
      new ApiError({ status: 404, code: "SESSION_NOT_FOUND", message: "session not found", requestId: "r-3" }),
    );
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText(/SESSION_NOT_FOUND/);
  });


  it("navigates from the sidebar to a session and back to a new one", async () => {
    vi.mocked(api.listSessions).mockResolvedValue({ items: [summary()], next_cursor: null });
    const router = renderAt("/triage");
    await screen.findByText("Sesi 11111111");

    fireEvent.click(screen.getByRole("button", { name: "Sesi 11111111" }));
    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/triage/" + SESSION_ID);
    });

    fireEvent.click(screen.getByRole("button", { name: "Sesi Baru" }));
    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/triage");
    });
  });

  it("clears the paste log without sending", async () => {
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");

    fireEvent.click(screen.getByRole("button", { name: "Buka Paste Log" }));
    fireEvent.change(screen.getByLabelText("Paste log"), { target: { value: "log" } });
    fireEvent.click(screen.getByRole("button", { name: "Kosongkan" }));

    expect((screen.getByLabelText("Paste log") as HTMLTextAreaElement).value).toBe("");
  });


  it("aborts the previous stream when switching sessions", async () => {
    const other = "22222222-2222-2222-2222-222222222222";
    vi.mocked(api.getSession).mockImplementation((id: string) =>
      Promise.resolve(
        id === SESSION_ID
          ? detail()
          : detail({
              session_id: other,
              messages: [
                { turn_index: 1, role: "user", content: "Hanya sesi B", citations: null, created_at: "2026-12-01T00:00:00Z" },
              ],
            }),
      ),
    );
    let aborted = false;
    streamMock.mockImplementation(
      (_id, _body, _handlers, options) =>
        new Promise((_resolve, reject) => {
          options?.signal?.addEventListener("abort", () => {
            aborted = true;
            reject(new DOMException("aborted", "AbortError"));
          });
        }),
    );
    const router = renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");
    await sendMessage("halo");

    await act(async () => {
      await router.navigate("/triage/" + other);
    });

    await waitFor(() => {
      expect(aborted).toBe(true);
    });
    expect(await screen.findByText("Hanya sesi B")).toBeTruthy();
    expect(screen.queryByText(/Mencari referensi SOP|Membaca .* referensi SOP|Menulis jawaban/)).toBeNull();
  });

  it("locks the composer after a pre-turn SESSION_CLOSED conflict", async () => {
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");
    streamMock.mockRejectedValue(
      new ApiError({
        status: 409,
        code: "STAGE_CONFLICT",
        message: "the session is closed",
        details: { reason: "SESSION_CLOSED" },
      }),
    );

    await sendMessage("halo");

    await screen.findByText("Sesi sudah ditutup.");
    expect((screen.getByLabelText("Pesan triage") as HTMLTextAreaElement).disabled).toBe(true);
  });

  it("reports a 413 payload rejection", async () => {
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");
    streamMock.mockRejectedValue(
      new ApiError({ status: 413, code: "PAYLOAD_TOO_LARGE", message: "content exceeds 16 KiB" }),
    );

    await sendMessage("halo");

    expect((await screen.findByRole("alert")).textContent).toContain("Pesan melebihi batas ukuran");
  });

  it("blocks sending while the paste log exceeds 200 KiB and keeps the log", async () => {
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");
    fireEvent.click(screen.getByRole("button", { name: "Buka Paste Log" }));
    fireEvent.change(screen.getByLabelText("Paste log"), { target: { value: "y".repeat(204801) } });

    fireEvent.change(screen.getByLabelText("Pesan triage"), { target: { value: "halo" } });
    fireEvent.click(screen.getByRole("button", { name: "Kirim" }));

    expect(streamMock).not.toHaveBeenCalled();
    expect((screen.getByLabelText("Paste log") as HTMLTextAreaElement).value.length).toBe(204801);
  });

  it("does not send a whitespace-only paste log", async () => {
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");
    streamMock.mockResolvedValue({ sawDone: false });
    fireEvent.click(screen.getByRole("button", { name: "Buka Paste Log" }));
    fireEvent.change(screen.getByLabelText("Paste log"), { target: { value: "   " } });

    await sendMessage("halo");

    await waitFor(() => {
      expect(streamMock).toHaveBeenCalledWith(
        SESSION_ID,
        { content: "halo" },
        expect.anything(),
        expect.anything(),
      );
    });
  });

  it("offers a session reload on a partial reply", async () => {
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");
    streamMock.mockImplementation(async (_id, _body, handlers) => {
      handlers.onDone?.({ request_id: "r", trace_id: null, stage: "ANALYZE", verdict_kind: null, audit_seq: null, partial: true });
      return { sawDone: true };
    });

    await sendMessage("halo");
    const reload = await screen.findByRole("button", { name: "Muat ulang sesi" });
    const before = vi.mocked(api.getSession).mock.calls.length;
    fireEvent.click(reload);

    await waitFor(() => {
      expect(vi.mocked(api.getSession).mock.calls.length).toBeGreaterThan(before);
    });
  });

  it("deduplicates sessions appended by pagination", async () => {
    const list = vi.mocked(api.listSessions);
    list
      .mockResolvedValueOnce({ items: [summary()], next_cursor: "c2" })
      .mockResolvedValue({ items: [summary()], next_cursor: null });
    renderAt("/triage");
    await screen.findByText("Sesi 11111111");

    fireEvent.click(screen.getByRole("button", { name: "Muat lebih banyak" }));

    await waitFor(() => {
      expect(list).toHaveBeenCalledTimes(2);
    });
    expect(screen.getAllByText("Sesi 11111111")).toHaveLength(1);
  });


  it("enables the handover button only at VERDICT and opens the modal", async () => {
    vi.mocked(api.getSession).mockResolvedValue(detail({ stage: "INTERVIEW" }));
    const handover = vi.spyOn(api, "createHandover").mockResolvedValue({
      handover_id: "h-1",
      markdown: "## Ringkasan handover",
      citations: [],
    });
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");
    expect(
      (screen.getByRole("button", { name: "Buat Handover Note" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    cleanup();

    vi.mocked(api.getSession).mockResolvedValue(detail({ stage: "VERDICT", verdict_kind: "grounded" }));
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");
    const button = screen.getByRole("button", { name: "Buat Handover Note" }) as HTMLButtonElement;
    expect(button.disabled).toBe(false);

    fireEvent.click(button);

    expect(await screen.findByRole("heading", { name: "Ringkasan handover" })).toBeTruthy();
    expect(handover).toHaveBeenCalledWith(SESSION_ID);
    fireEvent.keyDown(screen.getByRole("dialog", { name: "Handover Note" }), { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });
  });

  it("creates only one session on a double click", async () => {
    let resolveCreate: (value: { session_id: string; stage: "INTERVIEW"; slots: Record<string, never>; created_at: string }) => void = () => undefined;
    const create = vi.mocked(api.createSession).mockReturnValue(
      new Promise((resolve) => {
        resolveCreate = resolve;
      }),
    );
    renderAt("/triage");
    await screen.findByRole("heading", { name: "Mulai Triage SOP" });

    fireEvent.click(screen.getByRole("button", { name: "EBIS" }));
    const start = screen.getByRole("button", { name: "Mulai sesi" });
    fireEvent.click(start);
    fireEvent.click(start);

    expect(create).toHaveBeenCalledTimes(1);
    resolveCreate({ session_id: "new-session-id", stage: "INTERVIEW", slots: {}, created_at: "2026-12-01T00:00:00Z" });
    await waitFor(() => {
      expect(create).toHaveBeenCalledTimes(1);
    });
  });

  it("reconciles backend turn_index on streamed replies for immediate feedback and hides controls on partial turns", async () => {
    vi.mocked(api.getSession).mockResolvedValue(detail({ messages: [] }));
    streamMock.mockImplementationOnce(async (_sid, _body, handlers) => {
      handlers.onStage?.({ stage: "ANALYZE", previous_stage: "INTERVIEW", fast_path: false, turn_index: 0 });
      handlers.onToken?.({ delta: "Langkah " });
      handlers.onToken?.({ delta: "verifikasi OHS." });
      handlers.onDone?.({
        request_id: "req-1",
        trace_id: null,
        stage: "ANALYZE",
        verdict_kind: null,
        audit_seq: null,
        partial: false,
      });
      return { sawDone: true };
    });

    renderAt("/triage/" + SESSION_ID);
    await screen.findByLabelText("Pesan triage");
    await sendMessage("EBIS prod gagal login OHS");

    expect(await screen.findByText("Langkah verifikasi OHS.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Membantu" }));
    await waitFor(() => {
      expect(api.submitSessionFeedback).toHaveBeenCalledWith(SESSION_ID, {
        turn_index: 0,
        rating: "helpful",
      });
    });

    // Partial/aborted second turn must NOT render feedback controls for that unpersisted turn.
    streamMock.mockImplementationOnce(async (_sid, _body, handlers) => {
      handlers.onStage?.({ stage: "CONFIRM", previous_stage: "ANALYZE", fast_path: false, turn_index: 1 });
      handlers.onToken?.({ delta: "Jawaban terpotong" });
      return { sawDone: false };
    });
    await sendMessage("lanjut");
    expect(await screen.findByText("Jawaban terpotong")).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "Membantu" })).toHaveLength(1);

    // Retrying turn 1 after a partial/aborted turn prunes the stale unpersisted turn so no
    // duplicate turn_index, duplicate token concatenation, or duplicate FeedbackControls occur.
    streamMock.mockImplementationOnce(async (_sid, _body, handlers) => {
      handlers.onStage?.({ stage: "CONFIRM", previous_stage: "ANALYZE", fast_path: false, turn_index: 1 });
      handlers.onToken?.({ delta: "Jawaban ulang " });
      handlers.onToken?.({ delta: "lengkap." });
      handlers.onDone?.({
        request_id: "req-2",
        trace_id: null,
        stage: "CONFIRM",
        verdict_kind: null,
        audit_seq: null,
        partial: false,
      });
      return { sawDone: true };
    });
    await sendMessage("lanjut ulang");
    expect(await screen.findByText("Jawaban ulang lengkap.")).toBeTruthy();
    expect(screen.queryByText("Jawaban terpotong")).toBeNull();
    expect(screen.getAllByRole("button", { name: "Membantu" })).toHaveLength(2);
  });

  it("retains live citations on prior turn across subsequent send and marks mid-stream abort as partial", async () => {
    vi.mocked(api.getSession).mockResolvedValueOnce(detail({ messages: [] }));
    streamMock.mockImplementationOnce(async (_sid, _body, handlers) => {
      handlers.onStage?.({ stage: "CONFIRM", previous_stage: "ANALYZE", fast_path: false, turn_index: 0 });
      handlers.onToken?.({ delta: "Analisis OHS selesai." });
      handlers.onCitations?.({
        status: "matched",
        hits: [
          {
            doc_id: "sop-ohs-1",
            source_filename: "sop_ohs.docx",
            segment: "EBIS",
            doc_version: 1,
            section_heading: "Restart OHS",
            content_sha256: "a".repeat(64),
            asset_ids: [],
          },
        ],
      });
      handlers.onDone?.({
        request_id: "req-cit-1",
        trace_id: null,
        stage: "CONFIRM",
        verdict_kind: null,
        audit_seq: null,
        partial: false,
      });
      return { sawDone: true };
    });

    renderAt("/triage/" + SESSION_ID);
    await screen.findByLabelText("Pesan triage");
    await sendMessage("OHS error");
    expect((await screen.findAllByText(/sop_ohs\.docx/)).length).toBeGreaterThanOrEqual(1);

    // Send a second turn that emits a token and is aborted mid-stream by the user:
    // Turn 0 citation must remain visible, and mid-stream abort must surface the partial banner.
    streamMock.mockImplementationOnce(
      (_sid, _body, handlers, options) =>
        new Promise((_resolve, reject) => {
          handlers.onStage?.({ stage: "VERDICT", previous_stage: "CONFIRM", fast_path: false, turn_index: 1 });
          handlers.onToken?.({ delta: "Sebagian jawaban..." });
          options?.signal?.addEventListener("abort", () => {
            reject(new DOMException("aborted", "AbortError"));
          });
        }),
    );
    await sendMessage("Ya sesuai");
    expect(await screen.findByText("Sebagian jawaban...")).toBeTruthy();
    expect(screen.getAllByText(/sop_ohs\.docx/).length).toBeGreaterThanOrEqual(1);

    fireEvent.click(await screen.findByRole("button", { name: "Hentikan" }));
    await waitFor(() => {
      expect(screen.queryByRole("button", { name: "Hentikan" })).toBeNull();
    });
    expect(screen.getByRole("button", { name: /Muat ulang/i })).toBeTruthy();
  });

  it("closes all open sessions across pages with bounded concurrency", async () => {
    const page1 = [
      summary({ session_id: "aaaaaaaa-0000-0000-0000-000000000001" }),
      summary({ session_id: "aaaaaaaa-0000-0000-0000-000000000002" }),
      summary({ session_id: "aaaaaaaa-0000-0000-0000-000000000003" }),
      summary({ session_id: "aaaaaaaa-0000-0000-0000-000000000004" }),
    ];
    const page2 = [
      summary({ session_id: "aaaaaaaa-0000-0000-0000-000000000005" }),
      summary({ session_id: "aaaaaaaa-0000-0000-0000-000000000006" }),
    ];
    const list = vi.mocked(api.listSessions);
    list
      .mockResolvedValueOnce({ items: page1, next_cursor: "cursor-page-2" })
      .mockResolvedValueOnce({ items: page2, next_cursor: null })
      .mockResolvedValue({ items: [], next_cursor: null });

    let inFlight = 0;
    let maxInFlight = 0;
    const closedIds: string[] = [];
    vi.mocked(api.closeSession).mockImplementation(async (id: string) => {
      inFlight += 1;
      maxInFlight = Math.max(maxInFlight, inFlight);
      await new Promise((resolve) => setTimeout(resolve, 10));
      closedIds.push(id);
      inFlight -= 1;
      return { session_id: id, closed_at: "2026-12-01T01:00:00Z", already_closed: false };
    });

    renderAt("/triage");
    await screen.findByRole("button", { name: "Tutup Semua" });

    fireEvent.click(screen.getByRole("button", { name: "Tutup Semua" }));
    fireEvent.click(screen.getByRole("button", { name: "Yakin (4)" }));

    await waitFor(() => {
      expect(closedIds).toHaveLength(6);
    });
    expect(maxInFlight).toBeLessThanOrEqual(3);
    expect(new Set(closedIds)).toEqual(new Set([...page1, ...page2].map((s) => s.session_id)));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("retries 429 RATE_LIMITED during Tutup Semua and continues on partial failure", async () => {
    const items = [
      summary({ session_id: "bbbbbbbb-0000-0000-0000-000000000001" }),
      summary({ session_id: "bbbbbbbb-0000-0000-0000-000000000002" }),
      summary({ session_id: "bbbbbbbb-0000-0000-0000-000000000003" }),
    ];
    vi.mocked(api.listSessions)
      .mockResolvedValueOnce({ items, next_cursor: null })
      .mockResolvedValue({ items: [], next_cursor: null });

    let rateLimitedOnce = false;
    const succeeded: string[] = [];
    vi.mocked(api.closeSession).mockImplementation(async (id: string) => {
      if (id.endsWith("0001") && !rateLimitedOnce) {
        rateLimitedOnce = true;
        throw new ApiError({
          status: 429,
          code: "RATE_LIMITED",
          message: "rate limit exceeded",
          details: { retry_after_secs: 0.05 },
        });
      }
      if (id.endsWith("0002")) {
        throw new ApiError({
          status: 500,
          code: "INTERNAL",
          message: "close failed",
          requestId: "req-close-err",
        });
      }
      succeeded.push(id);
      return { session_id: id, closed_at: "2026-12-01T01:00:00Z", already_closed: false };
    });

    renderAt("/triage");
    await screen.findByRole("button", { name: "Tutup Semua" });

    fireEvent.click(screen.getByRole("button", { name: "Tutup Semua" }));
    fireEvent.click(screen.getByRole("button", { name: "Yakin (3)" }));

    await waitFor(() => {
      expect(succeeded).toHaveLength(2);
    });
    expect(succeeded).toContain("bbbbbbbb-0000-0000-0000-000000000001");
    expect(succeeded).toContain("bbbbbbbb-0000-0000-0000-000000000003");
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("INTERNAL");
    expect(alert.textContent).toContain("req-close-err");
  });

  it("renders SSE suggestions chips after a turn and sends follow-up in 1 click", async () => {
    renderAt("/triage/" + SESSION_ID);
    await screen.findByRole("list", { name: "Slot terisi" });

    streamMock
      .mockImplementationOnce(async (_id, _body, handlers) => {
        handlers.onStage?.({ stage: "CONFIRM", previous_stage: "ANALYZE", fast_path: false, turn_index: 2 });
        handlers.onToken?.({ delta: "Langkah cek Quote EBIS." });
        handlers.onCitations?.({ status: "matched", hits: [hit] });
        handlers.onSuggestions?.({
          items: ["Cek status Order AO di Siebel?", "Periksa log error OHS?"],
        });
        handlers.onDone?.({
          request_id: "r-sug-1",
          trace_id: null,
          stage: "CONFIRM",
          verdict_kind: "grounded",
          audit_seq: null,
          partial: false,
        });
        return { sawDone: true };
      })
      .mockImplementationOnce(async (_id, _body, handlers) => {
        handlers.onStage?.({ stage: "VERDICT", previous_stage: "CONFIRM", fast_path: false, turn_index: 3 });
        handlers.onToken?.({ delta: "Order AO selesai diverifikasi." });
        handlers.onDone?.({
          request_id: "r-sug-2",
          trace_id: null,
          stage: "VERDICT",
          verdict_kind: "grounded",
          audit_seq: null,
          partial: false,
        });
        return { sawDone: true };
      });

    await sendMessage("Cara buat Quote EBIS");
    const chip = await screen.findByRole("button", { name: "Cek status Order AO di Siebel?" });
    expect(screen.getByLabelText("Ringkasan tahap dan slot").getAttribute("data-stage")).toBe("CONFIRM");

    fireEvent.click(chip);
    await screen.findByText("Order AO selesai diverifikasi.");
    expect(streamMock).toHaveBeenNthCalledWith(
      2,
      SESSION_ID,
      { content: "Cek status Order AO di Siebel?" },
      expect.anything(),
      expect.anything(),
    );
    expect(screen.queryByRole("button", { name: "Cek status Order AO di Siebel?" })).toBeNull();
    expect(screen.getByLabelText("Ringkasan tahap dan slot").getAttribute("data-stage")).toBe("VERDICT");
  });

  it("replaces streamed assistant draft on REPLY_SANITIZED notice without leaking raw reply into banner", async () => {
    renderAt("/triage/" + SESSION_ID);
    await screen.findByLabelText("Pesan triage");

    streamMock
      .mockImplementationOnce(async (_id, _body, handlers) => {
        handlers.onStage?.({ stage: "CONFIRM", previous_stage: "ANALYZE", fast_path: false, turn_index: 2 });
        handlers.onToken?.({ delta: "DRAFT UNSANITIZED LEAK" });
        handlers.onNotice?.({
          code: "REPLY_SANITIZED",
          message: "Jawaban aman sesuai SOP (advisory-only).",
        });
        handlers.onDone?.({
          request_id: "r-san-1",
          trace_id: null,
          stage: "CONFIRM",
          verdict_kind: "grounded",
          audit_seq: null,
          partial: false,
        });
        return { sawDone: true };
      })
      .mockImplementationOnce(async (_id, _body, handlers) => {
        handlers.onStage?.({ stage: "VERDICT", previous_stage: "CONFIRM", fast_path: false, turn_index: 3 });
        // REPLY_SANITIZED arriving before any token event also creates the sanitized message cleanly.
        handlers.onNotice?.({
          code: "REPLY_SANITIZED",
          message: "Jawaban aman tanpa token awal.",
        });
        handlers.onDone?.({
          request_id: "r-san-2",
          trace_id: null,
          stage: "VERDICT",
          verdict_kind: "grounded",
          audit_seq: null,
          partial: false,
        });
        return { sawDone: true };
      });

    await sendMessage("uji sanitasi");
    expect(await screen.findByText("Jawaban aman sesuai SOP (advisory-only).")).toBeTruthy();
    expect(screen.queryByText("DRAFT UNSANITIZED LEAK")).toBeNull();
    expect(
      screen.getByText(/Jawaban disanitasi: Jawaban disesuaikan agar sesuai kebijakan keamanan/),
    ).toBeTruthy();

    await sendMessage("uji sanitasi tanpa token");
    expect(await screen.findByText("Jawaban aman tanpa token awal.")).toBeTruthy();
  });

  it("supports / shortcut to focus composer and Escape to close PasteLogDrawer", async () => {
    renderAt("/triage");
    const welcomePrompt = await screen.findByLabelText("Tanya SOP atau tulis gejala");
    expect(document.activeElement).not.toBe(welcomePrompt);

    fireEvent.keyDown(document.body, { key: "/" });
    expect(document.activeElement).toBe(welcomePrompt);
    cleanup();

    renderAt("/triage/" + SESSION_ID);
    const composer = await screen.findByLabelText("Pesan triage");
    expect(document.activeElement).not.toBe(composer);

    // Pressing / with modifier key does not focus composer.
    fireEvent.keyDown(document.body, { key: "/", ctrlKey: true });
    expect(document.activeElement).not.toBe(composer);

    // Pressing / when not focused on an input focuses the chat composer.
    fireEvent.keyDown(document.body, { key: "/" });
    expect(document.activeElement).toBe(composer);

    // Pressing / while a modal dialog is open does not steal focus back to composer.
    const modal = document.createElement("div");
    modal.setAttribute("role", "dialog");
    modal.setAttribute("aria-modal", "true");
    document.body.appendChild(modal);
    composer.blur();
    fireEvent.keyDown(document.body, { key: "/" });
    expect(document.activeElement).not.toBe(composer);
    document.body.removeChild(modal);

    // Open PasteLogDrawer, focus its textarea, verify / does NOT steal focus, and Escape closes drawer.
    fireEvent.click(screen.getByRole("button", { name: "Buka Paste Log" }));
    const pasteArea = screen.getByLabelText("Paste log");
    pasteArea.focus();
    fireEvent.keyDown(pasteArea, { key: "/" });
    expect(document.activeElement).toBe(pasteArea);

    fireEvent.keyDown(pasteArea, { key: "Escape" });
    expect(screen.queryByLabelText("Paste log")).toBeNull();
  });

  it("f7_confirm_quick_actions_and_handover_tooltip_highlight", async () => {
    vi.mocked(api.getSession).mockResolvedValue(detail({ stage: "CONFIRM", verdict_kind: "grounded" }));
    streamMock.mockResolvedValue({ sawDone: true });
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");

    const handoverBtn = screen.getByRole("button", { name: "Buat Handover Note" }) as HTMLButtonElement;
    expect(handoverBtn.disabled).toBe(true);
    expect(handoverBtn.getAttribute("title")).toMatch(/Solusi Final/i);
    const describedBy = handoverBtn.getAttribute("aria-describedby");
    expect(describedBy).toBeTruthy();

    const quickConfirm = screen.getByRole("button", { name: "Ya, sesuai — Buat Solusi Final" });
    const quickCorrect = screen.getByRole("button", { name: "Koreksi Gejala / Tambah Detail" });
    expect(quickConfirm).toBeTruthy();
    expect(quickCorrect).toBeTruthy();

    fireEvent.click(quickCorrect);
    expect(document.activeElement).toBe(screen.getByLabelText("Pesan triage"));
    expect(streamMock).not.toHaveBeenCalled();

    fireEvent.click(quickConfirm);
    await waitFor(() => {
      expect(streamMock).toHaveBeenCalledWith(
        SESSION_ID,
        { content: "Ya, sesuai — Buat Solusi Final" },
        expect.anything(),
        expect.anything(),
      );
    });
    cleanup();

    vi.mocked(api.getSession).mockResolvedValue(detail({ stage: "VERDICT", verdict_kind: "grounded" }));
    renderAt("/triage/" + SESSION_ID);
    await screen.findByText("Halo");
    expect(screen.queryByRole("button", { name: "Ya, sesuai — Buat Solusi Final" })).toBeNull();
    const activeHandover = screen.getByRole("button", { name: "Buat Handover Note" }) as HTMLButtonElement;
    expect(activeHandover.disabled).toBe(false);
    expect(activeHandover.getAttribute("data-highlight")).toBe("true");
  });
});
