import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { FeedbackDto } from "../../lib/api/types";
import { FeedbackControls } from "./FeedbackControls";

const savedDto = (over: Partial<FeedbackDto> = {}): FeedbackDto => ({
  feedback_id: "fb-1",
  session_id: "sess-1",
  turn_index: 0,
  user_id: "user-1",
  rating: "helpful",
  reason_code: null,
  note: null,
  created_at: "2026-12-06T00:00:00Z",
  updated_at: "2026-12-06T00:00:00Z",
  ...over,
});

describe("FeedbackControls", () => {
  afterEach(() => {
    cleanup();
  });

  it("submits helpful immediately and renders saved status", async () => {
    const onSubmit = vi.fn().mockResolvedValue(savedDto({ rating: "helpful" }));
    render(<FeedbackControls turnIndex={2} existing={undefined} onSubmit={onSubmit} />);

    fireEvent.click(screen.getByRole("button", { name: "Membantu" }));
    await waitFor(() => {
      expect(onSubmit).toHaveBeenCalledWith({ turn_index: 2, rating: "helpful" });
    });
    expect((await screen.findByRole("status")).textContent).toContain("Masukan tersimpan.");
  });

  it("opens unhelpful form, enforces 500-char cap, submits reason + note, and supports cancel", async () => {
    const onSubmit = vi
      .fn()
      .mockResolvedValue(
        savedDto({ rating: "unhelpful", reason_code: "wrong_sop", note: "Versi lama" }),
      );
    render(<FeedbackControls turnIndex={1} existing={undefined} onSubmit={onSubmit} />);

    fireEvent.click(screen.getByRole("button", { name: "Perlu perbaikan" }));
    const select = screen.getByLabelText("Alasan (opsional)");
    const noteBox = screen.getByLabelText("Catatan (opsional, maks 500 karakter)");

    // Cancel closes the form without submitting.
    fireEvent.click(screen.getByRole("button", { name: "Batal" }));
    expect(screen.queryByLabelText("Alasan (opsional)")).toBeNull();

    // Reopen and verify > 500 chars disables submit button.
    fireEvent.click(screen.getByRole("button", { name: "Perlu perbaikan" }));
    fireEvent.change(screen.getByLabelText("Catatan (opsional, maks 500 karakter)"), {
      target: { value: "x".repeat(501) },
    });
    expect((screen.getByRole("button", { name: "Kirim masukan" }) as HTMLButtonElement).disabled).toBe(true);

    // Fix note & pick reason, then submit.
    fireEvent.change(select.isConnected ? select : screen.getByLabelText("Alasan (opsional)"), {
      target: { value: "wrong_sop" },
    });
    fireEvent.change(
      noteBox.isConnected ? noteBox : screen.getByLabelText("Catatan (opsional, maks 500 karakter)"),
      { target: { value: "  Versi lama  " } },
    );
    fireEvent.click(screen.getByRole("button", { name: "Kirim masukan" }));
    await waitFor(() => {
      expect(onSubmit).toHaveBeenCalledWith({
        turn_index: 1,
        rating: "unhelpful",
        reason_code: "wrong_sop",
        note: "Versi lama",
      });
    });
    expect((await screen.findByRole("status")).textContent).toContain("Masukan tersimpan.");
  });

  it("shows alert on submit failure for both helpful and unhelpful", async () => {
    const onSubmit = vi.fn().mockRejectedValue(new Error("network"));
    render(
      <FeedbackControls
        turnIndex={0}
        existing={savedDto({ rating: "unhelpful", reason_code: "incomplete", note: "kurang" })}
        onSubmit={onSubmit}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Membantu" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Gagal menyimpan masukan");

    fireEvent.click(screen.getByRole("button", { name: "Perlu perbaikan" }));
    fireEvent.click(screen.getByRole("button", { name: "Kirim masukan" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Gagal menyimpan masukan");
  });
});
