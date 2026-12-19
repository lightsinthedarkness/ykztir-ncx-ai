import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanupAll } from "../../lib/cleanup-registry";
import { clearSession, setSession } from "../../lib/auth/store";
import type { SessionDetailResponse, TokenResponse } from "../../lib/api/types";
import { MessageList } from "./MessageList";
import { useTriageSession } from "./useTriageSession";

const SESSION_ID = "22222222-2222-2222-2222-222222222222";
const encoder = new TextEncoder();

const tokens: TokenResponse = {
  access_token: "access-status-test",
  refresh_token: "refresh-status-test",
  expires_in: 900,
  user: { user_id: "user-1", username: "engineer", role: "user_kantor" },
};

const sessionDetail: SessionDetailResponse = {
  session_id: SESSION_ID,
  segment: "EBIS",
  stage: "INTERVIEW",
  verdict_kind: null,
  slots: { segment: "EBIS" },
  fast_path: false,
  closed_at: null,
  messages: [],
};

function createControlledSseStream() {
  let controllerRef: ReadableStreamDefaultController<Uint8Array> | null = null;
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      controllerRef = controller;
    },
  });
  return {
    response: new Response(stream, {
      status: 200,
      headers: { "Content-Type": "text/event-stream" },
    }),
    push(frame: string) {
      if (controllerRef === null) {
        throw new Error("SSE stream controller not ready");
      }
      controllerRef.enqueue(encoder.encode(frame));
    },
    close() {
      controllerRef?.close();
    },
  };
}

function StatusHarness() {
  const session = useTriageSession(SESSION_ID);
  return (
    <div>
      <button
        type="button"
        onClick={() => {
          void session.sendTurn("Cek error ORA-00942 di segmen EBIS");
        }}
      >
        Kirim Uji
      </button>
      <div data-testid="loaded-session">{session.loadedSessionId ?? "loading"}</div>
      <div data-testid="turn-status-phase">{session.turnStatus?.phase ?? "none"}</div>
      <div data-testid="turn-stage">{session.stage}</div>
      <div data-testid="streaming-state">{session.streaming ? "yes" : "no"}</div>
      <MessageList
        messages={session.messages}
        notices={session.notices}
        failure={session.failure}
        partial={session.partial}
        streaming={session.streaming}
        citations={session.citations}
        turnStatus={session.turnStatus}
      />
    </div>
  );
}

function installFetchStub(sseResponse: Response) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.endsWith(`/api/v1/sessions/${SESSION_ID}`)) {
        return new Response(JSON.stringify(sessionDetail), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url.endsWith(`/api/v1/sessions/${SESSION_ID}/feedback`)) {
        return new Response(JSON.stringify({ items: [] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url.endsWith(`/api/v1/sessions/${SESSION_ID}/messages`)) {
        return sseResponse;
      }
      throw new Error(`Unexpected fetch URL: ${url}`);
    }),
  );
}

describe("useTriageSession SSE status parity", () => {
  beforeEach(() => {
    cleanupAll();
    clearSession();
    vi.unstubAllGlobals();
    setSession(tokens, 0);
  });

  afterEach(() => {
    cleanup();
    cleanupAll();
    clearSession();
    vi.unstubAllGlobals();
  });

  it("triage_ui_consumes_status_events_from_stream_message_and_clears_lifecycle", async () => {
    const sse = createControlledSseStream();
    installFetchStub(sse.response);

    render(<StatusHarness />);
    await waitFor(() => {
      expect(screen.getByTestId("loaded-session").textContent).toBe(SESSION_ID);
    });

    fireEvent.click(screen.getByRole("button", { name: "Kirim Uji" }));
    await waitFor(() => {
      expect(screen.getByTestId("streaming-state").textContent).toBe("yes");
    });

    act(() => {
      sse.push(
        'event: status\ndata: {"phase":"retrieving_sop","label":"Mencari SOP","turn_index":0}\n\n',
      );
    });
    await waitFor(() => {
      expect(screen.getByTestId("turn-status-phase").textContent).toBe("retrieving_sop");
      expect(screen.getByRole("status").textContent).toContain("Mencari SOP");
    });

    // Unknown phase values must be ignored safely without clobbering the active status label.
    // Follow with a `stage` frame so we synchronize on the stream actually having processed both.
    act(() => {
      sse.push(
        'event: status\ndata: {"phase":"unknown_phase","label":"Fase Tidak Dikenal","turn_index":0}\n\n' +
          'event: stage\ndata: {"stage":"ANALYZE","previous_stage":"INTERVIEW","fast_path":false,"turn_index":0}\n\n',
      );
    });
    await waitFor(() => {
      expect(screen.getByTestId("turn-stage").textContent).toBe("ANALYZE");
    });
    expect(screen.getByTestId("turn-status-phase").textContent).toBe("retrieving_sop");
    expect(screen.getByRole("status").textContent).toContain("Mencari SOP");

    act(() => {
      sse.push(
        'event: status\ndata: {"phase":"drafting_answer","label":"Menyusun jawaban","turn_index":0}\n\n',
      );
    });
    await waitFor(() => {
      expect(screen.getByTestId("turn-status-phase").textContent).toBe("drafting_answer");
      expect(screen.getByRole("status").textContent).toContain("Menyusun jawaban");
    });

    act(() => {
      sse.push(
        'event: status\ndata: {"phase":"verifying_grounding","label":"Memverifikasi terhadap SOP","turn_index":0}\n\n',
      );
    });
    await waitFor(() => {
      expect(screen.getByTestId("turn-status-phase").textContent).toBe("verifying_grounding");
      expect(screen.getByRole("status").textContent).toContain("Memverifikasi terhadap SOP");
    });

    // First token clears turnStatus while streaming continues.
    act(() => {
      sse.push('event: token\ndata: {"delta":"Langkah 1: periksa SOP aktif."}\n\n');
    });
    await waitFor(() => {
      expect(screen.getByTestId("turn-status-phase").textContent).toBe("none");
      expect(screen.getByRole("status").textContent).not.toContain("Memverifikasi terhadap SOP");
      expect(screen.getByRole("status").textContent).toContain("Menulis jawaban...");
    });

    // Terminal done clears streaming and status indicator completely.
    act(() => {
      sse.push(
        'event: done\ndata: {"request_id":"r-1","trace_id":null,"stage":"CONFIRM","verdict_kind":"grounded","audit_seq":null,"partial":false}\n\n',
      );
      sse.close();
    });
    await waitFor(() => {
      expect(screen.getByTestId("streaming-state").textContent).toBe("no");
      expect(screen.getByTestId("turn-status-phase").textContent).toBe("none");
      expect(screen.queryByRole("status")).toBeNull();
    });
  });

  it("clears turnStatus on error, REPLY_SANITIZED without prior token, and tokenless done", async () => {
    // Case 1: event: error clears turnStatus immediately even before done arrives.
    const errSse = createControlledSseStream();
    installFetchStub(errSse.response);
    render(<StatusHarness />);
    await waitFor(() => {
      expect(screen.getByTestId("loaded-session").textContent).toBe(SESSION_ID);
    });

    fireEvent.click(screen.getByRole("button", { name: "Kirim Uji" }));
    act(() => {
      errSse.push(
        'event: status\ndata: {"phase":"retrieving_sop","label":"Mencari SOP","turn_index":0}\n\n',
      );
    });
    await waitFor(() => {
      expect(screen.getByTestId("turn-status-phase").textContent).toBe("retrieving_sop");
    });

    act(() => {
      errSse.push(
        'event: error\ndata: {"code":"TURN_TIMEOUT","message":"timeout","request_id":"r-err"}\n\n',
      );
    });
    await waitFor(() => {
      expect(screen.getByTestId("turn-status-phase").textContent).toBe("none");
    });

    act(() => {
      errSse.push(
        'event: done\ndata: {"request_id":"r-err","trace_id":null,"stage":"INTERVIEW","verdict_kind":null,"audit_seq":null,"partial":true}\n\n',
      );
      errSse.close();
    });
    await waitFor(() => {
      expect(screen.getByTestId("streaming-state").textContent).toBe("no");
    });
    cleanup();

    // Case 2: REPLY_SANITIZED without any prior token clears turnStatus immediately.
    const sanSse = createControlledSseStream();
    installFetchStub(sanSse.response);
    render(<StatusHarness />);
    await waitFor(() => {
      expect(screen.getByTestId("loaded-session").textContent).toBe(SESSION_ID);
    });
    fireEvent.click(screen.getByRole("button", { name: "Kirim Uji" }));
    await waitFor(() => {
      expect(screen.getByTestId("streaming-state").textContent).toBe("yes");
    });
    act(() => {
      sanSse.push(
        'event: status\ndata: {"phase":"verifying_grounding","label":"Memverifikasi terhadap SOP","turn_index":0}\n\n',
      );
    });
    await waitFor(() => {
      expect(screen.getByTestId("turn-status-phase").textContent).toBe("verifying_grounding");
    });

    act(() => {
      sanSse.push(
        'event: notice\ndata: {"code":"REPLY_SANITIZED","message":"Panduan advisory-only terverifikasi."}\n\n',
      );
    });
    await waitFor(() => {
      expect(screen.getByTestId("turn-status-phase").textContent).toBe("none");
    });

    act(() => {
      sanSse.push(
        'event: done\ndata: {"request_id":"r-san","trace_id":null,"stage":"CONFIRM","verdict_kind":"grounded","audit_seq":null,"partial":false}\n\n',
      );
      sanSse.close();
    });
    await waitFor(() => {
      expect(screen.getByTestId("streaming-state").textContent).toBe("no");
    });
    cleanup();

    // Case 3: done without any token clears turnStatus.
    const doneSse = createControlledSseStream();
    installFetchStub(doneSse.response);
    render(<StatusHarness />);
    await waitFor(() => {
      expect(screen.getByTestId("loaded-session").textContent).toBe(SESSION_ID);
    });
    fireEvent.click(screen.getByRole("button", { name: "Kirim Uji" }));
    await waitFor(() => {
      expect(screen.getByTestId("streaming-state").textContent).toBe("yes");
    });
    act(() => {
      doneSse.push(
        'event: status\ndata: {"phase":"retrieving_sop","label":"Mencari SOP","turn_index":0}\n\n',
      );
    });
    await waitFor(() => {
      expect(screen.getByTestId("turn-status-phase").textContent).toBe("retrieving_sop");
    });
    act(() => {
      doneSse.push(
        'event: done\ndata: {"request_id":"r-done","trace_id":null,"stage":"INTERVIEW","verdict_kind":null,"audit_seq":null,"partial":false}\n\n',
      );
      doneSse.close();
    });
    await waitFor(() => {
      expect(screen.getByTestId("turn-status-phase").textContent).toBe("none");
      expect(screen.getByTestId("streaming-state").textContent).toBe("no");
    });
  });
});
