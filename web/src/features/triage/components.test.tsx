import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ChatComposer } from "./ChatComposer";
import { GuidedEmptyState } from "./GuidedEmptyState";
import { MessageList } from "./MessageList";
import { PasteLogDrawer } from "./PasteLogDrawer";
import { SessionSidebar } from "./SessionSidebar";
import { SlotTracker } from "./SlotTracker";
import { StageProgressBar } from "./StageProgressBar";
import type { SessionSummaryDto } from "../../lib/api/types";

afterEach(cleanup);

const summary = (over: Partial<SessionSummaryDto> = {}): SessionSummaryDto => ({
  session_id: "11111111-1111-1111-1111-111111111111",
  stage: "INTERVIEW",
  segment: "EBIS",
  turn_count: 2,
  created_at: "2026-12-01T00:00:00Z",
  updated_at: "2026-12-01T00:00:00Z",
  closed_at: null,
  ...over,
});

describe("StageProgressBar", () => {
  it("marks the current stage, completed steps, hint, and shows fast path plus verdict badge", () => {
    render(<StageProgressBar stage="CONFIRM" fastPath verdictKind="grounded" />);
    const current = screen.getByText("Konfirmasi").closest("li");
    expect(current?.getAttribute("aria-current")).toBe("step");
    expect(screen.getAllByText("✓")).toHaveLength(2);
    expect(screen.getByText(/Konfirmasi kecocokan langkah SOP/)).toBeTruthy();
    expect(screen.getByText("Fast Path")).toBeTruthy();
    expect(screen.getByText("Bersitasi SOP")).toBeTruthy();
  });

  it("omits optional badges", () => {
    render(<StageProgressBar stage="INTERVIEW" fastPath={false} verdictKind={null} />);
    expect(screen.queryByText("Fast Path")).toBeNull();
    expect(screen.queryByText("Bersitasi SOP")).toBeNull();
    expect(screen.queryByText("Tanpa SOP (Gap)")).toBeNull();
  });

  it("labels a no-sop-match verdict", () => {
    render(<StageProgressBar stage="VERDICT" fastPath={false} verdictKind="no_sop_match" />);
    expect(screen.getByText("Tanpa SOP (Gap)")).toBeTruthy();
  });
});

describe("SlotTracker", () => {
  it("renders filled values and missing chips", () => {
    render(
      <SlotTracker
        slots={{ segment: "EBIS", environment: "prod", symptom: "error", has_log_paste: true }}
        missing={["symptom", "component"]}
      />,
    );
    expect(screen.getByText("Segment: EBIS")).toBeTruthy();
    expect(screen.getByText("Paste log: ada")).toBeTruthy();
    expect(screen.getByText("Gejala: error")).toBeTruthy();
    expect(screen.getByText("Belum diisi: Komponen")).toBeTruthy();
  });

  it("copes with non-object slots and empty missing list", () => {
    render(<SlotTracker slots={"teks"} missing={[]} />);
    expect(screen.queryByText("Segment: —")).toBeNull();
    expect(screen.queryByText("Paste log: tidak")).toBeNull();
    expect(screen.queryByLabelText("Slot kurang")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Rincian slot" }));
    expect(screen.getByText("Segment: belum diisi")).toBeTruthy();
    expect(screen.getByText("Lampiran log: belum ada")).toBeTruthy();
  });
});

describe("ChatComposer", () => {
  it("counts UTF-8 bytes, not characters, and hides counter below 70%", () => {
    render(<ChatComposer disabled={false} streaming={false} onSend={vi.fn()} onStop={vi.fn()} />);
    const textarea = screen.getByLabelText("Pesan triage");
    fireEvent.change(textarea, { target: { value: "é" } });
    expect(document.getElementById("composer-counter")).toBeNull();
    fireEvent.change(textarea, { target: { value: "é".repeat(5735) } });
    expect(document.getElementById("composer-counter")?.textContent).toBe("11.2 KB · 70%");
  });

  it("sends on Enter but not on Shift+Enter", () => {
    const onSend = vi.fn();
    render(<ChatComposer disabled={false} streaming={false} onSend={onSend} onStop={vi.fn()} />);
    const textarea = screen.getByLabelText("Pesan triage");
    fireEvent.change(textarea, { target: { value: "gejala" } });
    fireEvent.keyDown(textarea, { key: "Enter", shiftKey: true });
    expect(onSend).not.toHaveBeenCalled();
    fireEvent.keyDown(textarea, { key: "Enter" });
    expect(onSend).toHaveBeenCalledWith("gejala");

    fireEvent.change(textarea, { target: { value: "gejala ctrl" } });
    fireEvent.keyDown(textarea, { key: "Enter", ctrlKey: true });
    expect(onSend).toHaveBeenCalledWith("gejala ctrl");

    fireEvent.change(textarea, { target: { value: "gejala meta" } });
    fireEvent.keyDown(textarea, { key: "Enter", metaKey: true });
    expect(onSend).toHaveBeenCalledWith("gejala meta");
  });

  it("refuses an empty message and blocks over-limit input", () => {
    const onSend = vi.fn();
    render(<ChatComposer disabled={false} streaming={false} onSend={onSend} onStop={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Kirim" }));
    expect(onSend).not.toHaveBeenCalled();

    fireEvent.change(screen.getByLabelText("Pesan triage"), { target: { value: "x".repeat(16385) } });
    expect(screen.getByRole("alert").textContent).toContain("melebihi 16 KiB");
    expect((screen.getByRole("button", { name: "Kirim" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("offers stop while streaming and disables the textarea when closed", () => {
    const onStop = vi.fn();
    const { rerender } = render(
      <ChatComposer disabled={false} streaming onSend={vi.fn()} onStop={onStop} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Hentikan" }));
    expect(onStop).toHaveBeenCalledTimes(1);
    expect((screen.getByLabelText("Pesan triage") as HTMLTextAreaElement).disabled).toBe(true);

    rerender(<ChatComposer disabled streaming={false} onSend={vi.fn()} onStop={onStop} />);
    expect((screen.getByLabelText("Pesan triage") as HTMLTextAreaElement).disabled).toBe(true);
  });
});

describe("PasteLogDrawer", () => {
  const base = {
    open: true,
    value: "",
    disabled: false,
    onToggle: vi.fn(),
    onChange: vi.fn(),
    onClear: vi.fn(),
  };

  it("shows the scrub banner and the 200 KiB counter", () => {
    render(<PasteLogDrawer {...base} />);
    expect(screen.getByText(/otomatis di-scrub dari password\/token/)).toBeTruthy();
    expect(screen.getByText("204800 byte tersisa dari 204800")).toBeTruthy();
  });

  it("toggles, edits and clears", () => {
    const onToggle = vi.fn();
    const onChange = vi.fn();
    const onClear = vi.fn();
    const view = render(
      <PasteLogDrawer {...base} onToggle={onToggle} onChange={onChange} onClear={onClear} />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Tutup Paste Log" }));
    expect(onToggle).toHaveBeenCalledTimes(1);
    fireEvent.change(screen.getByLabelText("Paste log"), { target: { value: "ORA-00942" } });
    expect(onChange).toHaveBeenCalledWith("ORA-00942");
    view.rerender(
      <PasteLogDrawer {...base} value="ORA-00942" onToggle={onToggle} onChange={onChange} onClear={onClear} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Kosongkan" }));
    expect(onClear).toHaveBeenCalledTimes(1);
    view.rerender(
      <PasteLogDrawer {...base} value={"y".repeat(204801)} onToggle={onToggle} onChange={onChange} onClear={onClear} />,
    );
    expect(screen.getByRole("alert").textContent).toContain("melebihi 200 KiB");
  });

  it("renders only the toggle when closed", () => {
    render(<PasteLogDrawer {...base} open={false} />);
    expect(screen.getByRole("button", { name: "Buka Paste Log" })).toBeTruthy();
    expect(screen.queryByLabelText("Paste log")).toBeNull();
  });

  it("closes on Escape and restores focus unless a modal dialog is open on top", () => {
    const onClose = vi.fn();
    render(
      <div>
        <PasteLogDrawer {...base} open onClose={onClose} />
        <div role="dialog" aria-modal="true" aria-label="Top modal" />
      </div>,
    );

    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();

    cleanup();
    render(<PasteLogDrawer {...base} open onClose={onClose} />);
    const pasteArea = screen.getByLabelText("Paste log");
    pasteArea.focus();
    fireEvent.keyDown(pasteArea, { key: "a" });
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(pasteArea, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Tutup Paste Log" }));
  });
});

describe("MessageList", () => {
  const message = (over: Record<string, unknown> = {}) => ({
    turn_index: 1,
    role: "user",
    content: "Halo",
    citations: null,
    created_at: "2026-12-01T00:00:00Z",
    ...over,
  });

  it("renders user and assistant messages as text only", () => {
    render(
      <MessageList
        messages={[
          message(),
          message({ turn_index: 2, role: "assistant", content: "<img src=x onerror=alert(1)>" }),
        ]}
        notices={[]}
        failure={null}
        partial={false}
        streaming={false}
        citations={null}
      />,
    );
    expect(screen.getByText("Anda")).toBeTruthy();
    expect(screen.getByText("Asisten")).toBeTruthy();
    expect(screen.queryByRole("img")).toBeNull();
    expect(document.querySelector("script")).toBeNull();
  });

  it("wraps the semantic <ol> message list inside a role=log live region", () => {
    render(
      <MessageList
        messages={[
          message({ turn_index: 1, role: "user", content: "Halo" }),
          message({ turn_index: 2, role: "assistant", content: "Siap membantu" }),
        ]}
        notices={[]}
        failure={null}
        partial={false}
        streaming={false}
        citations={null}
      />,
    );
    const logRegion = screen.getByRole("log");
    expect(logRegion.tagName).toBe("DIV");
    expect(logRegion.getAttribute("aria-live")).toBe("polite");
    expect(logRegion.getAttribute("aria-atomic")).toBe("false");

    const list = logRegion.querySelector("ol");
    expect(list).not.toBeNull();
    expect(list?.getAttribute("role")).toBeNull();
    expect(list?.querySelectorAll(":scope > li")).toHaveLength(2);
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
  });

  it("describes citation envelopes", () => {
    const hit = {
      doc_id: "d",
      source_filename: "SOP.docx",
      segment: "EBIS" as const,
      doc_version: 2,
      section_heading: "Konfigurasi",
      content_sha256: "a".repeat(64),
      asset_ids: [],
    };
    render(
      <MessageList
        messages={[
          message({ turn_index: 2, role: "assistant", citations: { status: "matched", hits: [hit], gap: null } }),
          message({ turn_index: 3, role: "assistant", citations: { status: "no_sop_match", hits: [], gap: null } }),
          message({ turn_index: 4, role: "assistant", citations: { status: "matched", hits: [], gap: null } }),
        ]}
        notices={[]}
        failure={null}
        partial={false}
        streaming={false}
        citations={null}
      />,
    );
    expect(screen.getAllByText("SOP.docx").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("Konfigurasi").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByRole("status", { name: "SOP-Gap" })).toBeTruthy();
  });

  it("maps notices, failures and partial replies and hides live citations until streaming finishes", () => {
    const { rerender } = render(
      <MessageList
        messages={[]}
        notices={[{ code: "ZERO_DB_REFUSAL", message: "ditolak" }, { code: "OTHER", message: "info" }]}
        failure={{ code: "STAGE_CONFLICT", message: "x", reason: "TURN_IN_FLIGHT" }}
        partial
        streaming
        citations={{ status: "matched", hits: [] }}
      />,
    );
    expect(screen.getByText(/advisory-only/)).toBeTruthy();
    expect(screen.getByText(/OTHER: info/)).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toBe("Giliran sebelumnya masih diproses.");
    expect(screen.getByText("Jawaban terpotong — turn bisa diulang.")).toBeTruthy();
    expect(screen.getByText("Mencari referensi SOP yang relevan...")).toBeTruthy();
    expect(screen.queryByRole("list", { name: "Sitasi SOP" })).toBeNull();

    rerender(
      <MessageList
        messages={[]}
        notices={[]}
        failure={null}
        partial={false}
        streaming={false}
        citations={{ status: "matched", hits: [] }}
      />,
    );
    fireEvent.click(screen.getByText("Sumber SOP (0 dokumen · 0 referensi)"));
    expect(screen.getByRole("list", { name: "Sitasi SOP" })).toBeTruthy();
  });

  it("transitions streaming status across search, reading citations, and writing tokens", () => {
    const hit = {
      doc_id: "d-1",
      source_filename: "SOP.docx",
      segment: "EBIS" as const,
      doc_version: 2,
      section_heading: "Slide 1",
      content_sha256: "a".repeat(64),
      asset_ids: [],
    };
    const { rerender } = render(
      <MessageList
        messages={[message({ turn_index: 1, role: "user", content: "Cek error" })]}
        notices={[]}
        failure={null}
        partial={false}
        streaming
        citations={null}
      />,
    );
    expect(screen.getByRole("status").textContent).toContain("Mencari referensi SOP yang relevan...");

    rerender(
      <MessageList
        messages={[message({ turn_index: 1, role: "user", content: "Cek error" })]}
        notices={[]}
        failure={null}
        partial={false}
        streaming
        citations={{ status: "matched", hits: [hit, { ...hit, section_heading: "Slide 2" }] }}
      />,
    );
    expect(screen.getByRole("status").textContent).toContain(
      "Membaca 2 referensi SOP dan menyusun jawaban...",
    );

    rerender(
      <MessageList
        messages={[
          message({ turn_index: 1, role: "user", content: "Cek error" }),
          message({
            turn_index: 1,
            role: "assistant",
            content: "Langkah pertama...",
            persisted: false,
          }),
        ]}
        notices={[]}
        failure={null}
        partial={false}
        streaming
        citations={{ status: "matched", hits: [hit] }}
      />,
    );
    expect(screen.getByRole("status").textContent).toContain("Menulis jawaban...");
  });

  it("keeps semantic <li> children in the notice list and places role=status on inner spans (WCAG list)", () => {
    const { container } = render(
      <MessageList
        messages={[]}
        notices={[
          { code: "ZERO_DB_REFUSAL", message: "advisory saja" },
          { code: "INJECTION_REFUSED", message: "terdeteksi" },
        ]}
        failure={null}
        partial={false}
        streaming={false}
        citations={null}
      />,
    );

    const noticeList = container.querySelector("ul");
    expect(noticeList).not.toBeNull();
    const listItems = noticeList?.querySelectorAll(":scope > li") ?? [];
    expect(listItems).toHaveLength(2);
    for (const item of listItems) {
      expect(item.getAttribute("role")).toBeNull();
      const statusSpan = item.querySelector(':scope > span[role="status"]');
      expect(statusSpan).not.toBeNull();
    }
    expect(screen.getAllByRole("status")).toHaveLength(2);
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
  });

  it("never renders two SOP-Gap banners for the same no-match", () => {
    render(
      <MessageList
        messages={[
          message({
            turn_index: 2,
            role: "assistant",
            citations: { status: "no_sop_match", hits: [], gap: null },
          }),
        ]}
        notices={[]}
        failure={null}
        partial={false}
        streaming={false}
        citations={null}
        verdictKind="no_sop_match"
      />,
    );
    expect(screen.getAllByRole("status", { name: "SOP-Gap" })).toHaveLength(1);
  });

  it("maps timeout failures with the request id and session-closed reasons", () => {
    const { rerender } = render(
      <MessageList
        messages={[]}
        notices={[]}
        failure={{ code: "TURN_TIMEOUT", message: "slow", requestId: "r-9" }}
        partial={false}
        streaming={false}
        citations={{ status: "no_sop_match", hits: [] }}
      />,
    );
    expect(screen.getByRole("alert").textContent).toContain("Jawaban melewati batas waktu");
    expect(screen.getByRole("alert").textContent).toContain("r-9");
    expect(screen.getByText("Tidak ada SOP yang cocok")).toBeTruthy();

    rerender(
      <MessageList
        messages={[]}
        notices={[]}
        failure={{ code: "STAGE_CONFLICT", message: "x", reason: "SESSION_CLOSED" }}
        partial={false}
        streaming={false}
        citations={null}
      />,
    );
    expect(screen.getByRole("alert").textContent).toBe("Sesi sudah ditutup.");

    rerender(
      <MessageList
        messages={[]}
        notices={[]}
        failure={{ code: "STAGE_CONFLICT", message: "x" }}
        partial={false}
        streaming={false}
        citations={null}
      />,
    );
    expect(screen.getByRole("alert").textContent).toBe("Konflik tahap: x");

    rerender(
      <MessageList
        messages={[]}
        notices={[{ code: "REPLY_SANITIZED", message: "disesuaikan" }]}
        failure={{ code: "SESSION_TOKEN_BUDGET_EXHAUSTED", message: "budget habis" }}
        partial={false}
        streaming={false}
        citations={null}
      />,
    );
    expect(screen.getByRole("alert").textContent).toContain("Batas token sesi tercapai");
    expect(screen.getByText(/Jawaban disanitasi: disesuaikan/)).toBeTruthy();
  });

  it("copies assistant answers with Tersalin feedback and hides Copy on streaming drafts", async () => {
    vi.useFakeTimers();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    try {
      const { rerender, unmount } = render(
        <MessageList
          messages={[
            message({ turn_index: 1, role: "user", content: "Cek OHS" }),
            message({ turn_index: 1, role: "assistant", content: "Langkah **restart OHS**", persisted: false }),
          ]}
          notices={[]}
          failure={null}
          partial={false}
          streaming
          citations={null}
        />,
      );
      expect(screen.queryByRole("button", { name: "Salin jawaban" })).toBeNull();

      rerender(
        <MessageList
          messages={[
            message({ turn_index: 1, role: "user", content: "Cek OHS" }),
            message({ turn_index: 1, role: "assistant", content: "Langkah **restart OHS**", persisted: true }),
          ]}
          notices={[]}
          failure={null}
          partial={false}
          streaming={false}
          citations={null}
        />,
      );
      const copyBtn = screen.getByRole("button", { name: "Salin jawaban" });
      await act(async () => {
        fireEvent.click(copyBtn);
        await Promise.resolve();
      });
      expect(screen.getByText("Tersalin")).toBeTruthy();
      expect(writeText).toHaveBeenCalledWith("Langkah **restart OHS**");

      await act(async () => {
        await vi.advanceTimersByTimeAsync(2100);
      });
      expect(screen.getByRole("button", { name: "Salin jawaban" }).textContent).toBe("Salin");

      // Click again and unmount immediately to confirm timer cleanup never throws.
      await act(async () => {
        fireEvent.click(screen.getByRole("button", { name: "Salin jawaban" }));
        await Promise.resolve();
      });
      expect(screen.getByText("Tersalin")).toBeTruthy();
      unmount();
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2100);
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it("renders follow-up suggestion chips, sends on click, and disables while streaming or closed", () => {
    const onSelectSuggestion = vi.fn();
    const { rerender } = render(
      <MessageList
        messages={[message({ turn_index: 1, role: "assistant", content: "Cek quote dulu." })]}
        notices={[]}
        failure={null}
        partial={false}
        streaming={false}
        citations={null}
        suggestions={["Bagaimana cara verifikasi Quote?", "Cek log error OHS?"]}
        onSelectSuggestion={onSelectSuggestion}
      />,
    );
    const chip = screen.getByRole("button", { name: "Bagaimana cara verifikasi Quote?" }) as HTMLButtonElement;
    expect(chip.disabled).toBe(false);
    fireEvent.click(chip);
    expect(onSelectSuggestion).toHaveBeenCalledWith("Bagaimana cara verifikasi Quote?");

    rerender(
      <MessageList
        messages={[message({ turn_index: 1, role: "assistant", content: "Cek quote dulu." })]}
        notices={[]}
        failure={null}
        partial={false}
        streaming
        citations={null}
        suggestions={["Bagaimana cara verifikasi Quote?"]}
        onSelectSuggestion={onSelectSuggestion}
      />,
    );
    expect(
      (screen.getByRole("button", { name: "Bagaimana cara verifikasi Quote?" }) as HTMLButtonElement).disabled,
    ).toBe(true);

    rerender(
      <MessageList
        messages={[message({ turn_index: 1, role: "assistant", content: "Cek quote dulu." })]}
        notices={[]}
        failure={null}
        partial={false}
        streaming={false}
        closed
        citations={null}
        suggestions={["Bagaimana cara verifikasi Quote?"]}
        onSelectSuggestion={onSelectSuggestion}
      />,
    );
    expect(
      (screen.getByRole("button", { name: "Bagaimana cara verifikasi Quote?" }) as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("triage_ui_renders_live_sse_phase_labels_and_clears_on_first_token_or_done", () => {
    const hit = {
      doc_id: "d-phase",
      source_filename: "SOP-EBIS.docx",
      segment: "EBIS" as const,
      doc_version: 3,
      section_heading: "Prosedur",
      content_sha256: "b".repeat(64),
      asset_ids: [],
    };
    const { rerender } = render(
      <MessageList
        messages={[message({ turn_index: 0, role: "user", content: "Cek error EBIS" })]}
        notices={[]}
        failure={null}
        partial={false}
        streaming
        citations={null}
        turnStatus={{ phase: "retrieving_sop", label: "Mencari SOP", turn_index: 0 }}
      />,
    );
    expect(screen.getByRole("status").textContent).toContain("Mencari SOP");

    rerender(
      <MessageList
        messages={[message({ turn_index: 0, role: "user", content: "Cek error EBIS" })]}
        notices={[]}
        failure={null}
        partial={false}
        streaming
        citations={{ status: "matched", hits: [hit] }}
        turnStatus={{ phase: "drafting_answer", label: "Menyusun jawaban", turn_index: 0 }}
      />,
    );
    expect(screen.getByRole("status").textContent).toContain("Menyusun jawaban");

    rerender(
      <MessageList
        messages={[message({ turn_index: 0, role: "user", content: "Cek error EBIS" })]}
        notices={[]}
        failure={null}
        partial={false}
        streaming
        citations={{ status: "matched", hits: [hit] }}
        turnStatus={{
          phase: "verifying_grounding",
          label: "Memverifikasi terhadap SOP",
          turn_index: 0,
        }}
      />,
    );
    expect(screen.getByRole("status").textContent).toContain("Memverifikasi terhadap SOP");

    // Once first token arrives (turnStatus cleared / tokens started), verifying label clears.
    rerender(
      <MessageList
        messages={[
          message({ turn_index: 0, role: "user", content: "Cek error EBIS" }),
          message({
            turn_index: 0,
            role: "assistant",
            content: "Langkah pertama berdasarkan SOP...",
            persisted: false,
          }),
        ]}
        notices={[]}
        failure={null}
        partial={false}
        streaming
        citations={{ status: "matched", hits: [hit] }}
        turnStatus={null}
      />,
    );
    expect(screen.getByRole("status").textContent).not.toContain("Memverifikasi terhadap SOP");
    expect(screen.getByRole("status").textContent).toContain("Menulis jawaban...");

    // When done (streaming=false), status indicator disappears completely.
    rerender(
      <MessageList
        messages={[
          message({ turn_index: 0, role: "user", content: "Cek error EBIS" }),
          message({
            turn_index: 0,
            role: "assistant",
            content: "Langkah pertama berdasarkan SOP...",
            persisted: true,
          }),
        ]}
        notices={[]}
        failure={null}
        partial={false}
        streaming={false}
        citations={{ status: "matched", hits: [hit] }}
        turnStatus={null}
      />,
    );
    expect(screen.queryByText("Memverifikasi terhadap SOP")).toBeNull();
    expect(screen.queryByText("Mencari SOP")).toBeNull();
  });
});

describe("SessionSidebar", () => {
  const base = {
    sessions: [] as SessionSummaryDto[],
    nextCursor: null as string | null,
    includeClosed: false,
    selectedSessionId: undefined as string | undefined,
    loading: false,
    limitNotice: null as string | null,
    onToggleIncludeClosed: vi.fn(),
    onLoadMore: vi.fn(),
    onSelect: vi.fn(),
    onNewSession: vi.fn(),
    onCloseSession: vi.fn(),
  };

  it("shows the empty state and filter buttons", () => {
    render(<SessionSidebar {...base} />);
    expect(screen.getByText(/Belum ada sesi/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Aktif" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.queryByText("Memuat sesi...")).toBeNull();
  });

  it("lists sessions, marks the selected one and closes them", () => {
    const onCloseSession = vi.fn();
    render(
      <SessionSidebar
        {...base}
        sessions={[summary(), summary({ session_id: "22222222-2222-2222-2222-222222222222", closed_at: "x", segment: null })]}
        selectedSessionId="11111111-1111-1111-1111-111111111111"
        onCloseSession={onCloseSession}
      />,
    );
    expect(screen.getByText("Sesi 11111111")).toBeTruthy();
    const closedButton = screen.getByRole("button", { name: /^Tutup sesi 22222222$/ }) as HTMLButtonElement;
    expect(closedButton.disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Tutup sesi 11111111" }));
    expect(onCloseSession).toHaveBeenCalledWith("11111111-1111-1111-1111-111111111111");
  });

  it("switches filters once each and paginates", () => {
    const onToggleIncludeClosed = vi.fn();
    const onLoadMore = vi.fn();
    const { rerender } = render(
      <SessionSidebar {...base} onToggleIncludeClosed={onToggleIncludeClosed} onLoadMore={onLoadMore} nextCursor="c2" />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Aktif" }));
    expect(onToggleIncludeClosed).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Semua" }));
    expect(onToggleIncludeClosed).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Muat lebih banyak" }));
    expect(onLoadMore).toHaveBeenCalledTimes(1);

    rerender(<SessionSidebar {...base} includeClosed onToggleIncludeClosed={onToggleIncludeClosed} />);
    fireEvent.click(screen.getByRole("button", { name: "Aktif" }));
    expect(onToggleIncludeClosed).toHaveBeenCalledTimes(2);
  });

  it("shows the session-limit notice, loading state, and Close All when 2+ sessions are open", () => {
    const onCloseAllOpen = vi.fn();
    render(
      <SessionSidebar
        {...base}
        sessions={[
          summary({ session_id: "11111111-1111-1111-1111-111111111111" }),
          summary({ session_id: "22222222-2222-2222-2222-222222222222" }),
        ]}
        onCloseAllOpen={onCloseAllOpen}
        limitNotice="Batas sesi aktif tercapai"
      />,
    );
    expect(screen.getByRole("alert").textContent).toBe("Batas sesi aktif tercapai");
    expect(screen.getByText("2 aktif")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Tutup Semua" }));
    expect(onCloseAllOpen).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Batal" }));
    fireEvent.click(screen.getByRole("button", { name: "Tutup Semua" }));
    fireEvent.click(screen.getByRole("button", { name: "Yakin (2)" }));
    expect(onCloseAllOpen).toHaveBeenCalledTimes(1);
  });

  it("collapses into icon rail and reveals quick search when 6+ sessions exist", () => {
    const many = Array.from({ length: 6 }, (_, i) =>
      summary({
        session_id: `${String(i + 1).repeat(8)}-0000-0000-0000-000000000000`,
        segment: i === 0 ? "EBIS" : "WIBS",
      }),
    );
    render(<SessionSidebar {...base} sessions={many} />);
    const search = screen.getByRole("searchbox", { name: "Cari sesi" });
    fireEvent.change(search, { target: { value: "EBIS" } });
    expect(screen.getByText("Sesi 11111111")).toBeTruthy();
    expect(screen.queryByText("Sesi 22222222")).toBeNull();

    const toggle = screen.getByRole("button", { name: "Lipat riwayat sesi" });
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(toggle);
    expect(screen.queryByRole("searchbox", { name: "Cari sesi" })).toBeNull();
    const reopen = screen.getByRole("button", { name: "Buka riwayat sesi" });
    expect(reopen.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(reopen);
    expect(screen.getByRole("button", { name: "Lipat riwayat sesi" }).getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole("searchbox", { name: "Cari sesi" })).toBeTruthy();
  });

  it("handles Ctrl+B safely with editable/repeat/shift guards and restores toggle focus", () => {
    const many = Array.from({ length: 6 }, (_, i) =>
      summary({
        session_id: `${String(i + 1).repeat(8)}-0000-0000-0000-000000000000`,
      }),
    );
    render(<SessionSidebar {...base} sessions={many} />);
    const search = screen.getByRole("searchbox", { name: "Cari sesi" });
    search.focus();

    // Ignored inside editable search input, with Shift, or on repeat keydown.
    fireEvent.keyDown(search, { key: "b", ctrlKey: true });
    expect(screen.getByRole("searchbox", { name: "Cari sesi" })).toBeTruthy();

    const collapseBtn = screen.getByRole("button", { name: "Lipat riwayat sesi" });
    expect(collapseBtn.getAttribute("aria-expanded")).toBe("true");
    collapseBtn.focus();
    fireEvent.keyDown(collapseBtn, { key: "b", ctrlKey: true, shiftKey: true });
    expect(screen.getByRole("searchbox", { name: "Cari sesi" })).toBeTruthy();
    fireEvent.keyDown(collapseBtn, { key: "b", ctrlKey: true, repeat: true });
    expect(screen.getByRole("searchbox", { name: "Cari sesi" })).toBeTruthy();

    // Valid Ctrl+B collapses and moves focus to the reopen button; second press expands and restores focus.
    fireEvent.keyDown(collapseBtn, { key: "b", ctrlKey: true });
    const reopenBtn = screen.getByRole("button", { name: "Buka riwayat sesi" });
    expect(reopenBtn.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(reopenBtn);

    fireEvent.keyDown(reopenBtn, { key: "b", ctrlKey: true });
    const expanded = screen.getByRole("button", { name: "Lipat riwayat sesi" });
    expect(expanded.getAttribute("aria-expanded")).toBe("true");
    expect(document.activeElement).toBe(expanded);
  });

  it("restores focus across desktop-mobile breakpoint changes when focus stays in sidebar", () => {
    const originalMatchMedia = window.matchMedia;
    let mobile = false;
    const listeners = new Set<() => void>();
    window.matchMedia = ((query: string) => ({
      get matches() {
        return query.includes("900px") ? mobile : false;
      },
      media: query,
      onchange: null,
      addEventListener: (_type: string, cb: () => void) => {
        listeners.add(cb);
      },
      removeEventListener: (_type: string, cb: () => void) => {
        listeners.delete(cb);
      },
      addListener: () => undefined,
      removeListener: () => undefined,
      dispatchEvent: () => true,
    })) as unknown as typeof window.matchMedia;
    const setMobile = (next: boolean) => {
      mobile = next;
      act(() => {
        for (const cb of listeners) {
          cb();
        }
      });
    };
    try {
      render(<SessionSidebar {...base} sessions={[summary()]} />);
      const collapseBtn = screen.getByRole("button", { name: "Lipat riwayat sesi" });
      collapseBtn.focus();
      fireEvent.click(collapseBtn);
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Buka riwayat sesi" }));

      // Narrow to mobile: effectiveCollapsed becomes false, focus lands on Sesi Baru.
      setMobile(true);
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Sesi Baru" }));

      // Focus an expanded session control on mobile, then widen back to collapsed desktop.
      const sessionBtn = screen.getByRole("button", { name: "Sesi 11111111" });
      sessionBtn.focus();
      setMobile(false);
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Buka riwayat sesi" }));
    } finally {
      window.matchMedia = originalMatchMedia;
    }
  });
});

describe("GuidedEmptyState", () => {
  it("reveals examples after choosing a segment and starts a session", () => {
    const onCreate = vi.fn();
    render(<GuidedEmptyState busy={false} limitNotice={null} onCreate={onCreate} />);

    expect((screen.getByRole("button", { name: "Mulai sesi" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "EBIS" }));
    expect(screen.getByLabelText("Contoh gejala")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Mulai sesi" }));
    expect(onCreate).toHaveBeenCalledWith("EBIS");

    fireEvent.click(
      screen.getByRole("button", { name: "Error ORA-00942 saat membuka form EBIS di prod" }),
    );
    expect(onCreate).toHaveBeenCalledWith("EBIS", "Error ORA-00942 saat membuka form EBIS di prod");
  });

  it("disables controls while busy and shows the limit notice", () => {
    render(<GuidedEmptyState busy limitNotice="Batas sesi" onCreate={vi.fn()} />);
    expect(screen.getByRole("alert").textContent).toBe("Batas sesi");
    expect((screen.getByRole("button", { name: "EBIS" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("lets the user ask a question directly from the hero prompt box", () => {
    const onCreate = vi.fn();
    render(<GuidedEmptyState busy={false} limitNotice={null} onCreate={onCreate} />);

    const prompt = screen.getByLabelText("Tanya SOP atau tulis gejala");
    fireEvent.change(prompt, { target: { value: "cannot update sblprd.s_inv_prof" } });
    fireEvent.keyDown(prompt, { key: "Enter", shiftKey: true });
    expect(onCreate).not.toHaveBeenCalled();

    fireEvent.keyDown(prompt, { key: "Enter" });
    expect(onCreate).toHaveBeenCalledWith("GENERAL", "cannot update sblprd.s_inv_prof");

    fireEvent.click(screen.getByRole("button", { name: "EBIS" }));
    fireEvent.change(prompt, { target: { value: "Error ORA-01407 di prod" } });
    fireEvent.click(screen.getByRole("button", { name: "Tanya AI" }));
    expect(onCreate).toHaveBeenCalledWith("EBIS", "Error ORA-01407 di prod");

    fireEvent.change(prompt, { target: { value: "Error SBL-DAT-00225 via ctrl" } });
    fireEvent.keyDown(prompt, { key: "Enter", ctrlKey: true });
    expect(onCreate).toHaveBeenCalledWith("EBIS", "Error SBL-DAT-00225 via ctrl");
  });

  it("shows categorized quick starters by default, filters by category, and displays segment hints", () => {
    const onCreate = vi.fn();
    render(<GuidedEmptyState busy={false} limitNotice={null} onCreate={onCreate} />);

    // Default cross-segment starters are immediately visible without picking a segment first.
    expect(screen.getByLabelText("Contoh gejala")).toBeTruthy();
    expect(screen.getByText(/Pilih segmen cepat/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Kode Error" }));
    expect(
      screen.getByRole("button", { name: "Error ORA-00942 saat membuka form EBIS di prod" }),
    ).toBeTruthy();
    expect(
      screen.queryByRole("button", { name: "Sinkronisasi retail berhenti di tengah antrean" }),
    ).toBeNull();

    // Clicking a cross-segment starter uses its tagged segment.
    fireEvent.click(
      screen.getByRole("button", { name: "Error ORA-00942 saat membuka form EBIS di prod" }),
    );
    expect(onCreate).toHaveBeenCalledWith("EBIS", "Error ORA-00942 saat membuka form EBIS di prod");

    // Picking a segment pill displays its domain description and resets category filter.
    fireEvent.click(screen.getByRole("button", { name: "WIBS" }));
    expect(screen.getByText(/Wholesale & Carrier/)).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Workflow WIBS tidak berpindah status" }),
    ).toBeTruthy();
  });
});

describe("F7 UI/UX Ergonomics", () => {
  it("f7_sidebar_renders_title_relative_time_and_searches_by_symptom", () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-12-27T12:00:00Z"));
    try {
      const items: SessionSummaryDto[] = Array.from({ length: 6 }, (_, i) =>
        summary({
          session_id: `${String(i + 1).repeat(8)}-0000-0000-0000-000000000000`,
          ...(i === 0 ? { title: "Error ORA-01407 pada Modify Order" } : {}),
          ...(i === 1 ? { symptom_preview: "Quote EBIS stuck saat submit" } : {}),
          updated_at: i === 0 ? "2026-12-27T11:55:00Z" : "2026-12-27T10:00:00Z",
          segment: i === 0 ? "EBIS" : "WIBS",
        }),
      );
      render(
        <SessionSidebar
          sessions={items}
          nextCursor={null}
          includeClosed={false}
          selectedSessionId={undefined}
          loading={false}
          limitNotice={null}
          onToggleIncludeClosed={vi.fn()}
          onLoadMore={vi.fn()}
          onSelect={vi.fn()}
          onNewSession={vi.fn()}
          onCloseSession={vi.fn()}
        />,
      );
      expect(screen.getByText("Error ORA-01407 pada Modify Order")).toBeTruthy();
      expect(screen.getByText("Quote EBIS stuck saat submit")).toBeTruthy();
      expect(screen.getByText("Sesi 33333333")).toBeTruthy();
      expect(screen.getByText(/5 mnt lalu/)).toBeTruthy();
      expect(screen.getAllByText(/2 jam lalu/).length).toBeGreaterThanOrEqual(1);

      const search = screen.getByRole("searchbox", { name: "Cari sesi" });
      fireEvent.change(search, { target: { value: "stuck saat submit" } });
      expect(screen.getByText("Quote EBIS stuck saat submit")).toBeTruthy();
      expect(screen.queryByText("Error ORA-01407 pada Modify Order")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("f7_message_list_syncs_stepper_with_turn_status_timer_and_early_citations", () => {
    vi.useFakeTimers();
    try {
      const hit = {
        doc_id: "d-early",
        source_filename: "SOP-EARLY.pdf",
        segment: "EBIS" as const,
        doc_version: 2,
        section_heading: "Langkah 1",
        content_sha256: "c".repeat(64),
        asset_ids: [],
      };
      const { rerender } = render(
        <MessageList
          messages={[{ turn_index: 1, role: "user", content: "Cek", citations: null, created_at: "2026-12-27T00:00:00Z" }]}
          notices={[]}
          failure={null}
          partial={false}
          streaming
          citations={{ status: "matched", hits: [hit] }}
          turnStatus={{ phase: "verifying_grounding", label: "Memverifikasi terhadap SOP", turn_index: 1 }}
        />,
      );
      const status = screen.getByRole("status");
      expect(status.getAttribute("data-step")).toBe("3");
      expect(status.textContent).toContain("Memverifikasi terhadap SOP");
      expect(status.textContent).toContain("Memeriksa akurasi langkah terhadap SOP resmi");
      expect(status.textContent).toContain("0 dtk");
      // Early citations render neutral preview cards while streaming, NEVER Terverifikasi.
      expect(screen.getAllByText("SOP-EARLY.pdf").length).toBeGreaterThanOrEqual(1);
      expect(screen.getByText(/Referensi SOP · Memverifikasi/)).toBeTruthy();
      expect(screen.queryByText("Terverifikasi")).toBeNull();

      act(() => {
        vi.advanceTimersByTime(4000);
      });
      expect(screen.getByRole("status").textContent).toContain("4 dtk");

      rerender(
        <MessageList
          messages={[
            { turn_index: 1, role: "user", content: "Cek", citations: null, created_at: "2026-12-27T00:00:00Z" },
            { turn_index: 1, role: "assistant", content: "Token...", citations: null, created_at: "2026-12-27T00:00:00Z", persisted: false },
          ]}
          notices={[]}
          failure={null}
          partial={false}
          streaming
          citations={{ status: "matched", hits: [hit] }}
          turnStatus={null}
        />,
      );
      expect(screen.getByRole("status").getAttribute("data-step")).toBe("4");
    } finally {
      vi.useRealTimers();
    }
  });

  it("f7_stage_bar_removes_vonis_and_slot_tracker_is_compact_collapsible", () => {
    render(<StageProgressBar stage="VERDICT" fastPath={false} verdictKind="grounded" />);
    expect(screen.queryByText(/vonis/i)).toBeNull();
    expect(screen.getByText("Info Kendala")).toBeTruthy();
    expect(screen.getByText("Cari SOP")).toBeTruthy();
    expect(screen.getByText("Konfirmasi")).toBeTruthy();
    expect(screen.getByText("Solusi Final")).toBeTruthy();
    expect(screen.getByText(/Solusi final selesai/)).toBeTruthy();

    cleanup();
    render(
      <SlotTracker
        slots={{ segment: "EBIS", environment: "prod", has_log_paste: false }}
        missing={["symptom", "component"]}
      />,
    );
    expect(screen.getByText("Segment: EBIS")).toBeTruthy();
    expect(screen.getByText("Environment: prod")).toBeTruthy();
    expect(screen.getByText("Belum diisi: Gejala")).toBeTruthy();
    expect(screen.getByText("Belum diisi: Komponen")).toBeTruthy();
    expect(screen.queryByText(/Paste log: tidak/i)).toBeNull();
    expect(screen.queryByText(/Komponen: —/i)).toBeNull();

    const toggle = screen.getByRole("button", { name: /Rincian slot/i });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
  });

  it("f7_composer_hides_counter_below_70pct_and_integrates_paste_log_badge", () => {
    // 11468 / 16384 = 69.995% -> hidden
    const { rerender } = render(
      <ChatComposer disabled={false} streaming={false} onSend={vi.fn()} onStop={vi.fn()} />,
    );
    const textarea = screen.getByLabelText("Pesan triage");
    expect(document.getElementById("composer-counter")).toBeNull();

    fireEvent.change(textarea, { target: { value: "a".repeat(11468) } });
    expect(document.getElementById("composer-counter")).toBeNull();

    // 11469 / 16384 = 70.001% -> visible with KB and percent
    fireEvent.change(textarea, { target: { value: "a".repeat(11469) } });
    const counter = document.getElementById("composer-counter");
    expect(counter).not.toBeNull();
    expect(counter?.textContent).toMatch(/11\.2 KB · 70%/);

    rerender(
      <PasteLogDrawer
        open={false}
        value={"line 1\nline 2\nline 3"}
        disabled={false}
        onToggle={vi.fn()}
        onChange={vi.fn()}
        onClear={vi.fn()}
      />,
    );
    expect(screen.getByText("Log terlampir · 3 baris")).toBeTruthy();
  });
});
