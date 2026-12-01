import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { GapsPage } from "./GapsPage";
import { api } from "../../lib/api/client";
import { GAP_STATUSES } from "../../lib/api/wire";
import { ApiError } from "../../lib/api/types";
import type { GapSummaryDto } from "../../lib/api/types";

afterEach(cleanup);

const gap = (over: Partial<GapSummaryDto> = {}): GapSummaryDto => ({
  gap_id: "gap-1",
  session_id: "s-1",
  segment: "EBIS",
  query_text: "Error ORA-00942 saat buka form",
  status: "open",
  occurrence_count: 3,
  created_at: "2026-12-01T00:00:00Z",
  updated_at: "2026-12-01T01:00:00Z",
  ...over,
});

describe("GapsPage", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    vi.spyOn(api, "listGaps").mockResolvedValue({ items: [gap()], next_cursor: null });
  });

  it("loads the backlog and renders the row", async () => {
    render(<GapsPage />);
    await screen.findByText("Error ORA-00942 saat buka form");
    expect(api.listGaps).toHaveBeenCalledWith(expect.objectContaining({ limit: 25 }));
    expect(screen.getByText("3")).toBeTruthy();
    expect(screen.getByRole("columnheader", { name: "Gap ID" })).toBeTruthy();
  });

  it("filters by status and segment", async () => {
    render(<GapsPage />);
    await screen.findByText("Error ORA-00942 saat buka form");

    fireEvent.change(screen.getByLabelText("Status"), { target: { value: "triaged" } });
    await waitFor(() => {
      expect(api.listGaps).toHaveBeenCalledWith(expect.objectContaining({ status: "triaged" }));
    });

    fireEvent.change(screen.getByLabelText("Segmen"), { target: { value: "WIBS" } });
    await waitFor(() => {
      expect(api.listGaps).toHaveBeenCalledWith(expect.objectContaining({ segment: "WIBS" }));
    });
  });

  it("paginates by cursor and deduplicates gap ids", async () => {
    const list = vi.mocked(api.listGaps);
    list
      .mockResolvedValueOnce({ items: [gap()], next_cursor: "c2" })
      .mockResolvedValue({ items: [gap(), gap({ gap_id: "gap-2", query_text: "Gap kedua" })], next_cursor: null });

    render(<GapsPage />);
    await screen.findByText("Error ORA-00942 saat buka form");
    fireEvent.click(screen.getByRole("button", { name: "Muat lebih banyak" }));

    await screen.findByText("Gap kedua");
    expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ cursor: "c2" }));
    expect(screen.getAllByText("Error ORA-00942 saat buka form")).toHaveLength(1);
  });

  it("sends only wire gap statuses and never in_progress", async () => {
    const update = vi.spyOn(api, "updateGap").mockResolvedValue({
      gap_id: "gap-1",
      status: "triaged",
      updated_at: "2026-12-01T02:00:00Z",
    });
    render(<GapsPage />);
    await screen.findByText("Error ORA-00942 saat buka form");

    fireEvent.change(screen.getByLabelText("Ubah status gap gap-1"), { target: { value: "triaged" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan status gap-1" }));

    await waitFor(() => {
      expect(update).toHaveBeenCalledWith("gap-1", "triaged");
    });
    expect((GAP_STATUSES as readonly string[]).includes("triaged")).toBe(true);
    expect((api.updateGap as unknown as { mock: { calls: [string, string][] } }).mock.calls.every(
      (call) => (GAP_STATUSES as readonly string[]).includes(call[1]),
    )).toBe(true);
    expect(screen.getByRole("button", { name: "Simpan status gap-1" })).toBeTruthy();
  });

  it("supports resolved and dismissed transitions", async () => {
    const update = vi.spyOn(api, "updateGap").mockImplementation(async (id, status) => ({
      gap_id: id,
      status,
      updated_at: "2026-12-01T03:00:00Z",
    }));
    render(<GapsPage />);
    await screen.findByText("Error ORA-00942 saat buka form");

    const saveButton = () =>
      document.querySelector('button[aria-label="Simpan status gap-1"]') as HTMLButtonElement;

    fireEvent.change(screen.getByLabelText("Ubah status gap gap-1"), { target: { value: "resolved" } });
    fireEvent.click(saveButton());
    await waitFor(() => {
      expect(update).toHaveBeenLastCalledWith("gap-1", "resolved");
    });

    fireEvent.change(screen.getByLabelText("Ubah status gap gap-1"), { target: { value: "dismissed" } });
    await waitFor(() => {
      expect(saveButton().disabled).toBe(false);
    });
    fireEvent.click(saveButton());
    await waitFor(() => {
      expect(update).toHaveBeenLastCalledWith("gap-1", "dismissed");
    });
  });

  it("guards against a double submit", async () => {
    let resolveUpdate: (value: { gap_id: string; status: "triaged"; updated_at: string }) => void = () => undefined;
    const update = vi.spyOn(api, "updateGap").mockReturnValue(
      new Promise((resolve) => {
        resolveUpdate = resolve;
      }),
    );
    render(<GapsPage />);
    await screen.findByText("Error ORA-00942 saat buka form");
    fireEvent.change(screen.getByLabelText("Ubah status gap gap-1"), { target: { value: "triaged" } });
    const save = screen.getByRole("button", { name: "Simpan status gap-1" });
    fireEvent.click(save);
    fireEvent.click(save);

    expect(update).toHaveBeenCalledTimes(1);
    resolveUpdate({ gap_id: "gap-1", status: "triaged", updated_at: "2026-12-01T04:00:00Z" });
    await waitFor(() => {
      expect(screen.getByLabelText("Ubah status gap gap-1")).toBeTruthy();
    });
  });

  it("shows an update failure with the request id", async () => {
    vi.spyOn(api, "updateGap").mockRejectedValue(
      new ApiError({ status: 404, code: "GAP_NOT_FOUND", message: "gone", requestId: "r-4" }),
    );
    render(<GapsPage />);
    await screen.findByText("Error ORA-00942 saat buka form");
    fireEvent.change(screen.getByLabelText("Ubah status gap gap-1"), { target: { value: "resolved" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan status gap-1" }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("GAP_NOT_FOUND");
    expect(alert.textContent).toContain("r-4");
  });

  it("shows an empty state", async () => {
    vi.mocked(api.listGaps).mockResolvedValue({ items: [], next_cursor: null });
    render(<GapsPage />);
    expect(await screen.findByText("Tidak ada gap pada filter ini.")).toBeTruthy();
  });

  it("removes the deleted row when updateGap returns 404 GAP_NOT_FOUND", async () => {
    vi.spyOn(api, "updateGap").mockRejectedValue(
      new ApiError({
        status: 404,
        code: "GAP_NOT_FOUND",
        message: "gap sudah dihapus",
        requestId: "req-gap-404",
      }),
    );
    render(<GapsPage />);
    await screen.findByText("gap-1");

    fireEvent.change(screen.getByLabelText("Ubah status gap gap-1"), {
      target: { value: "triaged" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Simpan status gap-1" }));
    expect((await screen.findByRole("alert")).textContent).toContain("req-gap-404");
    expect(screen.queryByText("gap-1")).toBeNull();
  });
});
