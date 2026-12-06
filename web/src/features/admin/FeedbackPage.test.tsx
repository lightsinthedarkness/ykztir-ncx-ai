import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../lib/api/client";
import { ApiError } from "../../lib/api/types";
import type { FeedbackDto } from "../../lib/api/types";
import { FeedbackPage } from "./FeedbackPage";

vi.mock("../../lib/api/client", () => ({
  api: {
    listAdminFeedback: vi.fn(),
  },
}));

const fb1: FeedbackDto = {
  feedback_id: "fb-1",
  session_id: "sess-1",
  turn_index: 1,
  user_id: "user-1",
  rating: "helpful",
  reason_code: null,
  note: null,
  created_at: "2026-12-06T08:00:00Z",
  updated_at: "2026-12-06T08:00:00Z",
};

const fb2: FeedbackDto = {
  feedback_id: "fb-2",
  session_id: "sess-2",
  turn_index: 3,
  user_id: "user-2",
  rating: "unhelpful",
  reason_code: "wrong_sop",
  note: "Sitasi masih merujuk ke dokumen lama",
  created_at: "2026-12-06T08:05:00Z",
  updated_at: "2026-12-06T08:05:00Z",
};

describe("FeedbackPage", () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("loads feedback, paginates with deduplication, and filters by rating", async () => {
    vi.mocked(api.listAdminFeedback)
      .mockResolvedValueOnce({ items: [fb1], next_cursor: "cur-1" })
      .mockResolvedValueOnce({ items: [fb1, fb2], next_cursor: null })
      .mockResolvedValueOnce({ items: [fb2], next_cursor: null });

    render(<FeedbackPage />);

    expect(await screen.findByText("sess-1 #1")).toBeTruthy();
    expect(screen.getByText("Membantu")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Muat lebih banyak" }));
    expect(await screen.findByText("Sitasi masih merujuk ke dokumen lama")).toBeTruthy();
    expect(screen.getAllByText("sess-1 #1")).toHaveLength(1);
    expect(screen.getByText("SOP tidak tepat")).toBeTruthy();

    fireEvent.change(screen.getByLabelText("Rating"), { target: { value: "unhelpful" } });
    await waitFor(() => {
      expect(api.listAdminFeedback).toHaveBeenLastCalledWith({
        rating: "unhelpful",
        limit: 25,
      });
    });
    expect(screen.queryByText("sess-1 #1")).toBeNull();
    expect(screen.getByText("sess-2 #3")).toBeTruthy();
  });

  it("renders empty state, refreshes, and surfaces errors with request id", async () => {
    vi.mocked(api.listAdminFeedback)
      .mockResolvedValueOnce({ items: [], next_cursor: null })
      .mockRejectedValueOnce(
        new ApiError({
          status: 503,
          code: "DEPENDENCY_UNAVAILABLE",
          message: "db offline",
          requestId: "req-fb-503",
        }),
      );

    render(<FeedbackPage />);
    expect(await screen.findByText("Belum ada feedback pada filter ini.")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Muat Ulang" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("DEPENDENCY_UNAVAILABLE");
    expect(alert.textContent).toContain("req-fb-503");
  });

  it("ignores stale responses when filter changes mid-flight", async () => {
    let resolveFirst: (value: { items: FeedbackDto[]; next_cursor: string | null }) => void =
      () => undefined;
    vi.mocked(api.listAdminFeedback)
      .mockReturnValueOnce(
        new Promise((resolve) => {
          resolveFirst = resolve;
        }),
      )
      .mockResolvedValueOnce({ items: [fb2], next_cursor: null });

    render(<FeedbackPage />);
    fireEvent.change(screen.getByLabelText("Rating"), { target: { value: "unhelpful" } });
    expect(await screen.findByText("sess-2 #3")).toBeTruthy();

    resolveFirst({ items: [fb1], next_cursor: null });
    await waitFor(() => {
      expect(screen.queryByText("sess-1 #1")).toBeNull();
    });
  });
});
