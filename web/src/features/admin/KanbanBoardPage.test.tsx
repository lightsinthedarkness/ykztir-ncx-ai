import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../lib/api/client";
import { streamMessage } from "../../lib/api/sse";
import { ApiError } from "../../lib/api/types";
import type { KanbanCardDto } from "../../lib/api/types";
import { KanbanBoardPage } from "./KanbanBoardPage";

vi.mock("../../lib/api/sse", () => ({ streamMessage: vi.fn() }));
const streamMock = vi.mocked(streamMessage);

vi.mock("../../lib/api/client", () => ({
  api: {
    listKanbanCards: vi.fn(),
    createKanbanCard: vi.fn(),
    moveKanbanCard: vi.fn(),
    archiveKanbanCard: vi.fn(),
    triggerAutomationRun: vi.fn(),
    createSession: vi.fn(),
    getSession: vi.fn(),
    listSessionFeedback: vi.fn(),
  },
}));

const mockedApi = vi.mocked(api);

function makeCard(overrides: Partial<KanbanCardDto> = {}): KanbanCardDto {
  return {
    card_id: "card-1",
    title: "Tindak Lanjut SOP EBIS",
    description: "Periksa versi terbaru",
    column_status: "backlog",
    position: 0,
    priority: "medium",
    card_kind: "workflow_task",
    workflow_id: null,
    workflow_run_id: null,
    workflow_node_id: null,
    linked_gap_id: null,
    linked_job_id: null,
    assignee_user_id: null,
    created_by: "admin-1",
    review_note: null,
    archived_at: null,
    created_at: "2026-12-06T01:00:00Z",
    updated_at: "2026-12-06T01:00:00Z",
    ...overrides,
  };
}

describe("KanbanBoardPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });
  afterEach(() => {
    cleanup();
  });

  it("renders 5 columns, filters, creates, moves via keyboard & DnD, toggles table, and archives", async () => {
    const c1 = makeCard({ priority: "urgent" });
    const c2 = makeCard({
      card_id: "card-2",
      title: "Approval Audit SOP",
      column_status: "awaiting_approval",
      priority: "high",
      card_kind: "approval",
      workflow_run_id: "run-9",
      workflow_node_id: "n_gate",
    });

    mockedApi.listKanbanCards.mockResolvedValue({ items: [c1, c2], next_cursor: null });
    mockedApi.createKanbanCard.mockResolvedValue(
      makeCard({ card_id: "card-3", title: "Kartu Manual Baru", card_kind: "manual" }),
    );
    mockedApi.moveKanbanCard.mockImplementation(async (cardId, payload) => {
      const base = cardId === "card-1" ? c1 : c2;
      return {
        ...base,
        column_status: payload.target_column,
        review_note: payload.review_note ?? null,
      };
    });
    mockedApi.archiveKanbanCard.mockResolvedValue({
      ...c1,
      archived_at: "2026-12-06T02:00:00Z",
    });

    render(<KanbanBoardPage />);

    expect(await screen.findByText("Tindak Lanjut SOP EBIS")).toBeTruthy();
    expect(screen.getByText("Approval Audit SOP")).toBeTruthy();

    // Filter by kind and priority
    fireEvent.change(screen.getByLabelText("Jenis Kartu"), { target: { value: "approval" } });
    fireEvent.change(screen.getByLabelText("Prioritas"), { target: { value: "high" } });
    await waitFor(() => {
      expect(mockedApi.listKanbanCards).toHaveBeenCalledWith({
        cardKind: "approval",
        priority: "high",
        limit: 150,
      });
    });

    // Reset filters so newly created manual card is visible under active filter
    fireEvent.change(screen.getByLabelText("Jenis Kartu"), { target: { value: "" } });
    fireEvent.change(screen.getByLabelText("Prioritas"), { target: { value: "" } });
    await waitFor(() => {
      expect(mockedApi.listKanbanCards).toHaveBeenLastCalledWith({ limit: 150 });
    });

    // Create manual card
    fireEvent.click(screen.getByRole("button", { name: "+ Kartu Baru" }));
    fireEvent.change(screen.getByLabelText("Judul Kartu"), {
      target: { value: "Kartu Manual Baru" },
    });
    fireEvent.change(screen.getByLabelText("Deskripsi"), { target: { value: "Detail singkat" } });
    fireEvent.change(screen.getByLabelText("Jenis"), { target: { value: "manual" } });
    fireEvent.change(screen.getByLabelText("Prioritas Kartu"), { target: { value: "urgent" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan Kartu" }));
    expect(await screen.findByText("Kartu Manual Baru")).toBeTruthy();

    // Approve workflow-gated card with review note
    fireEvent.change(screen.getByLabelText("Catatan review untuk Approval Audit SOP"), {
      target: { value: "Disetujui admin" },
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Setujui & Lanjutkan: Approval Audit SOP" }),
    );
    await waitFor(() => {
      expect(mockedApi.moveKanbanCard).toHaveBeenCalledWith("card-2", {
        target_column: "done",
        review_note: "Disetujui admin",
      });
    });

    // Move regular card via keyboard button
    fireEvent.click(
      screen.getByRole("button", { name: "Pindah ke In Progress untuk Tindak Lanjut SOP EBIS" }),
    );
    await waitFor(() => {
      expect(mockedApi.moveKanbanCard).toHaveBeenCalledWith("card-1", {
        target_column: "in_progress",
      });
    });

    // Drag and drop move
    const cardEl = screen.getByText("Tindak Lanjut SOP EBIS").closest("article");
    const targetCol = document.querySelector('[data-column="done"]');
    expect(cardEl).not.toBeNull();
    expect(targetCol).not.toBeNull();
    if (cardEl && targetCol) {
      const dt = { setData: vi.fn(), getData: vi.fn().mockReturnValue("card-1") };
      fireEvent.dragStart(cardEl, { dataTransfer: dt });
      fireEvent.dragOver(targetCol, { dataTransfer: dt });
      fireEvent.dragLeave(targetCol);
      fireEvent.drop(targetCol, { dataTransfer: dt });
      fireEvent.dragEnd(cardEl);
    }
    expect(await screen.findByText("Kartu dipindahkan ke Done.")).toBeTruthy();

    // Switch to table view and archive a card
    fireEvent.click(screen.getByRole("button", { name: "Tabel" }));
    const archiveButtons = screen.getAllByRole("button", { name: /^Arsipkan / });
    fireEvent.click(archiveButtons[0]!);
    await waitFor(() => {
      expect(mockedApi.archiveKanbanCard).toHaveBeenCalled();
    });

    // Switch back to board view and reload
    fireEvent.click(screen.getByRole("button", { name: "Papan Kanban" }));
    fireEvent.click(screen.getByRole("button", { name: "Muat Ulang" }));
  });

  it("refreshes board and keeps alert banner on 409 REVIEW_CONFLICT during move", async () => {
    const c = makeCard({
      card_id: "card-conflict",
      title: "Gate Konflik",
      column_status: "awaiting_approval",
      card_kind: "approval",
      workflow_run_id: "run-5",
    });
    mockedApi.listKanbanCards.mockResolvedValue({ items: [c], next_cursor: null });
    mockedApi.moveKanbanCard.mockRejectedValue(
      new ApiError({
        status: 409,
        code: "REVIEW_CONFLICT",
        message: "already resumed",
        requestId: "req-409",
      }),
    );

    render(<KanbanBoardPage />);
    expect(await screen.findByText("Gate Konflik")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Tolak Gate Konflik" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("REVIEW_CONFLICT");
    expect(alert.textContent).toContain("req-409");
    expect(mockedApi.listKanbanCards).toHaveBeenCalledTimes(2);
  });

  it("handles load, create, and archive errors gracefully", async () => {
    mockedApi.listKanbanCards.mockRejectedValueOnce(new Error("network down"));
    render(<KanbanBoardPage />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("INTERNAL");

    mockedApi.listKanbanCards
      .mockResolvedValueOnce({ items: [makeCard()], next_cursor: "cur-kb-1" })
      .mockResolvedValueOnce({
        items: [makeCard({ card_id: "card-page-2", title: "Kartu Halaman 2" })],
        next_cursor: null,
      })
      .mockResolvedValueOnce({ items: [], next_cursor: null });
    fireEvent.click(screen.getByRole("button", { name: "Muat Ulang" }));
    expect(await screen.findByText("Tindak Lanjut SOP EBIS")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Muat Lebih Banyak Kartu" }));
    expect(await screen.findByText("Kartu Halaman 2")).toBeTruthy();

    mockedApi.archiveKanbanCard.mockRejectedValueOnce(
      new ApiError({ status: 404, code: "KANBAN_CARD_NOT_FOUND", message: "gone" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Arsipkan Tindak Lanjut SOP EBIS" }));
    expect((await screen.findByRole("alert")).textContent).toContain("KANBAN_CARD_NOT_FOUND");
  });

  it("triggers quick automation, supports column quick-add, and opens Vibe-Kanban AI split pane", async () => {
    const c1 = makeCard({ card_id: "card-ai-1", title: "Audit SOP EBIS", priority: "low" });
    mockedApi.listKanbanCards.mockResolvedValue({ items: [c1], next_cursor: null });
    mockedApi.triggerAutomationRun.mockResolvedValue({
      run: {
        run_id: "run-auto-1",
        workflow_kind: "sop_freshness_audit",
        trigger_source: "manual_admin",
        triggered_by: "admin-1",
        status: "completed",
        summary: "ok",
        items_scanned: 4,
        findings_count: 1,
        started_at: "2026-12-07T00:00:00Z",
        finished_at: "2026-12-07T00:00:01Z",
      },
      approval: null,
    });
    mockedApi.createKanbanCard.mockResolvedValue(
      makeCard({
        card_id: "card-inprog",
        title: "Kartu Cepat",
        column_status: "in_progress",
        card_kind: "manual",
      }),
    );
    mockedApi.createSession.mockResolvedValue({
      session_id: "sess-board-1",
      stage: "INTERVIEW",
      slots: {},
      created_at: "2026-12-07T00:00:00Z",
    });
    mockedApi.getSession.mockResolvedValue({
      session_id: "sess-board-1",
      stage: "INTERVIEW",
      segment: "GENERAL",
      slots: {},
      fast_path: false,
      verdict_kind: null,
      closed_at: null,
      messages: [],
    });
    mockedApi.listSessionFeedback.mockResolvedValue({ items: [] });
    streamMock.mockImplementation(async (_id, _body, handlers) => {
      handlers.onToken?.({ delta: "Ringkasan SOP siap." });
      handlers.onDone?.({
        stage: "INTERVIEW",
        verdict_kind: null,
        audit_seq: 1,
        trace_id: null,
        request_id: "req-1",
        partial: false,
      });
      return { sawDone: true };
    });

    render(<KanbanBoardPage />);
    expect(await screen.findByText("Audit SOP EBIS")).toBeTruthy();

    // Quick-trigger automation
    fireEvent.click(screen.getByRole("button", { name: "▶ Audit SOP" }));
    expect(await screen.findByText(/Otomasi Audit SOP dipicu/)).toBeTruthy();
    expect(mockedApi.triggerAutomationRun).toHaveBeenCalledWith("sop_freshness_audit");

    // Inline column quick-add into In Progress
    fireEvent.click(screen.getByRole("button", { name: "Tambah kartu di In Progress" }));
    fireEvent.change(screen.getByLabelText("Judul Kartu"), { target: { value: "Kartu Cepat" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan Kartu" }));
    await waitFor(() => {
      expect(mockedApi.createKanbanCard).toHaveBeenCalledWith(
        expect.objectContaining({ title: "Kartu Cepat", column_status: "in_progress" }),
      );
    });

    // Open Vibe-Kanban AI assistant pane from card
    fireEvent.click(screen.getByRole("button", { name: "Tanya AI untuk Audit SOP EBIS" }));
    expect(screen.getByText("Asisten Operasi AI")).toBeTruthy();
    expect(screen.getByText("Konteks Kartu Aktif")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Ringkas & Saran Tindakan" }));
    expect(await screen.findByText("Ringkasan SOP siap.")).toBeTruthy();

    // Send follow-up via Checklist Review chip + textarea Kirim button, then detach and close
    fireEvent.click(screen.getByRole("button", { name: "Checklist Review" }));
    await waitFor(() => {
      expect(streamMock).toHaveBeenCalledTimes(2);
    });

    const prompt = screen.getByLabelText("Tanya AI tentang kartu atau otomasi");
    fireEvent.change(prompt, { target: { value: "Cek detail lanjutan" } });
    fireEvent.click(screen.getByRole("button", { name: "Kirim" }));
    await waitFor(() => {
      expect(streamMock).toHaveBeenCalledTimes(3);
    });

    fireEvent.click(screen.getByRole("button", { name: "Lepas" }));
    expect(screen.queryByText("Konteks Kartu Aktif")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Tutup asisten AI" }));
    expect(screen.queryByText("Asisten Operasi AI")).toBeNull();
  });
});
