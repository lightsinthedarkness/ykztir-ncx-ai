import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AuditPage } from "./AuditPage";
import { parseRange } from "./audit-range";
import { api } from "../../lib/api/client";
import { ApiError } from "../../lib/api/types";
import type { AuditRecordDto } from "../../lib/api/types";

afterEach(cleanup);

const record = (over: Partial<AuditRecordDto> = {}): AuditRecordDto => ({
  seq: 1,
  event_type: "login",
  actor_user_id: "u-1",
  session_id: "s-1",
  request_id: "req-1",
  payload: {},
  recorded_at: "2026-12-01T00:00:00Z",
  prev_hash: "0".repeat(64),
  record_hash: "a".repeat(64),
  ...over,
});

describe("parseRange", () => {
  it("accepts empty and positive integer ranges", () => {
    expect(parseRange("", "")).toEqual({ fromSeq: null, toSeq: null, error: null });
    expect(parseRange("1", "5")).toEqual({ fromSeq: 1, toSeq: 5, error: null });
    expect(parseRange("3", "")).toEqual({ fromSeq: 3, toSeq: null, error: null });
  });

  it("rejects zero, negatives, decimals, letters and reversed ranges", () => {
    for (const value of ["0", "-1", "1.5", "abc", "1e5", "9007199254740992"]) {
      expect(parseRange(value, "").error).toContain("from_seq");
    }
    expect(parseRange("", "0").error).toContain("to_seq");
    expect(parseRange("9", "2").error).toContain("tidak boleh lebih besar");
  });
});

describe("AuditPage", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    vi.spyOn(api, "listAudit").mockResolvedValue({ items: [record()], next_cursor: null });
  });

  it("loads the audit log with the expected columns", async () => {
    render(<AuditPage />);
    await screen.findByText("login");
    expect(api.listAudit).toHaveBeenCalledWith(expect.objectContaining({ limit: 50 }));
    expect(screen.getByText("req-1")).toBeTruthy();
    expect(screen.getByText("s-1")).toBeTruthy();
    expect(screen.getByRole("columnheader", { name: "Hash" })).toBeTruthy();
  });

  it("shows an em dash for missing actor and session", async () => {
    vi.mocked(api.listAudit).mockResolvedValue({
      items: [record({ actor_user_id: null, session_id: null })],
      next_cursor: null,
    });
    render(<AuditPage />);
    await screen.findByText("login");
    expect(screen.getAllByText("—")).toHaveLength(2);
  });

  it("rejects an invalid range before requesting", async () => {
    render(<AuditPage />);
    await screen.findByText("login");
    expect(api.listAudit).toHaveBeenCalledTimes(1);

    fireEvent.change(screen.getByLabelText("from_seq"), { target: { value: "0" } });
    fireEvent.click(screen.getByRole("button", { name: "Terapkan rentang" }));

    expect((await screen.findByRole("alert")).textContent).toContain("from_seq");
    expect(api.listAudit).toHaveBeenCalledTimes(1);
    expect(screen.getByLabelText("from_seq").getAttribute("aria-invalid")).toBe("true");
  });

  it("keeps the active range when a new range is invalid", async () => {
    const list = vi.mocked(api.listAudit);
    render(<AuditPage />);
    await screen.findByText("login");

    fireEvent.change(screen.getByLabelText("from_seq"), { target: { value: "1" } });
    fireEvent.change(screen.getByLabelText("to_seq"), { target: { value: "10" } });
    fireEvent.click(screen.getByRole("button", { name: "Terapkan rentang" }));
    await waitFor(() => {
      expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ fromSeq: 1, toSeq: 10 }));
    });
    const callsAfterValidRange = list.mock.calls.length;

    fireEvent.change(screen.getByLabelText("from_seq"), { target: { value: "0" } });
    fireEvent.click(screen.getByRole("button", { name: "Terapkan rentang" }));

    expect((await screen.findByRole("alert")).textContent).toContain("from_seq");
    expect(list.mock.calls.length).toBe(callsAfterValidRange);
    expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ fromSeq: 1, toSeq: 10 }));
  });

  it("refetches without emptying the table when the same range is re-applied", async () => {
    const list = vi.mocked(api.listAudit);
    render(<AuditPage />);
    await screen.findByText("login");

    fireEvent.change(screen.getByLabelText("from_seq"), { target: { value: "1" } });
    fireEvent.change(screen.getByLabelText("to_seq"), { target: { value: "10" } });
    fireEvent.click(screen.getByRole("button", { name: "Terapkan rentang" }));
    await waitFor(() => {
      expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ fromSeq: 1, toSeq: 10 }));
    });
    const afterFirstApply = list.mock.calls.length;

    fireEvent.click(screen.getByRole("button", { name: "Terapkan rentang" }));
    await waitFor(() => {
      expect(list.mock.calls.length).toBe(afterFirstApply + 1);
    });
    expect(screen.getByText("login")).toBeTruthy();
    expect(screen.queryByText("Tidak ada record audit pada rentang ini.")).toBeNull();
  });

  it("drops a stale verification result after the input changes", async () => {
    let resolveVerify: (value: { checked: number; first_broken_seq: null; head_hash: string }) => void = () => undefined;
    const verify = vi.spyOn(api, "verifyAudit").mockReturnValue(
      new Promise((resolve) => {
        resolveVerify = resolve;
      }),
    );
    render(<AuditPage />);
    await screen.findByText("login");

    fireEvent.click(screen.getByRole("button", { name: "Verifikasi Integritas Rantai" }));
    await waitFor(() => {
      expect(verify).toHaveBeenCalledTimes(1);
    });
    fireEvent.change(screen.getByLabelText("from_seq"), { target: { value: "5" } });

    resolveVerify({ checked: 12, first_broken_seq: null, head_hash: "c".repeat(64) });

    await waitFor(() => {
      const button = screen.getByRole("button", {
        name: "Verifikasi Integritas Rantai",
      }) as HTMLButtonElement;
      expect(button.disabled).toBe(false);
    });
    expect(screen.queryByText(/12 record terverifikasi/)).toBeNull();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("rejects from_seq greater than to_seq", async () => {
    render(<AuditPage />);
    await screen.findByText("login");
    fireEvent.change(screen.getByLabelText("from_seq"), { target: { value: "9" } });
    fireEvent.change(screen.getByLabelText("to_seq"), { target: { value: "2" } });
    fireEvent.click(screen.getByRole("button", { name: "Terapkan rentang" }));
    expect((await screen.findByRole("alert")).textContent).toContain("tidak boleh lebih besar");
  });

  it("applies a valid range and paginates by cursor", async () => {
    const list = vi.mocked(api.listAudit);
    list
      .mockResolvedValueOnce({ items: [record()], next_cursor: "c2" })
      .mockResolvedValueOnce({ items: [record()], next_cursor: "c2" })
      .mockResolvedValue({
        items: [record(), record({ seq: 2, request_id: "req-2" })],
        next_cursor: null,
      });

    render(<AuditPage />);
    await screen.findByText("login");
    fireEvent.change(screen.getByLabelText("from_seq"), { target: { value: "1" } });
    fireEvent.change(screen.getByLabelText("to_seq"), { target: { value: "10" } });
    fireEvent.click(screen.getByRole("button", { name: "Terapkan rentang" }));

    await waitFor(() => {
      expect(list).toHaveBeenCalledWith(expect.objectContaining({ fromSeq: 1, toSeq: 10 }));
    });

    fireEvent.click(await screen.findByRole("button", { name: "Muat lebih banyak" }));
    await screen.findByText("req-2");
    expect(list).toHaveBeenLastCalledWith(
      expect.objectContaining({ fromSeq: 1, toSeq: 10, cursor: "c2" }),
    );
    expect(screen.getAllByText("req-1")).toHaveLength(1);
  });

  it("reports a healthy chain with checked count and head hash", async () => {
    vi.spyOn(api, "verifyAudit").mockResolvedValue({
      checked: 12,
      first_broken_seq: null,
      head_hash: "b".repeat(64),
    });
    render(<AuditPage />);
    await screen.findByText("login");
    fireEvent.click(screen.getByRole("button", { name: "Verifikasi Integritas Rantai" }));

    const status = await screen.findByRole("status");
    expect(status.textContent).toContain("12 record terverifikasi");
    expect(status.textContent).toContain("b".repeat(64));
  });


  it("verifies with a single-sided range", async () => {
    const verify = vi.spyOn(api, "verifyAudit").mockResolvedValue({
      checked: 2,
      first_broken_seq: null,
      head_hash: null,
    });
    render(<AuditPage />);
    await screen.findByText("login");

    fireEvent.change(screen.getByLabelText("from_seq"), { target: { value: "3" } });
    fireEvent.click(screen.getByRole("button", { name: "Verifikasi Integritas Rantai" }));
    await waitFor(() => {
      expect(verify).toHaveBeenLastCalledWith({ fromSeq: 3 });
    });

    fireEvent.change(screen.getByLabelText("from_seq"), { target: { value: "" } });
    fireEvent.change(screen.getByLabelText("to_seq"), { target: { value: "5" } });
    fireEvent.click(screen.getByRole("button", { name: "Verifikasi Integritas Rantai" }));
    await waitFor(() => {
      expect(verify).toHaveBeenLastCalledWith({ toSeq: 5 });
    });
    const status = await screen.findByRole("status");
    expect(status.textContent).toContain("belum ada");
  });

  it("names the broken sequence, checked count and request id on AUDIT_CHAIN_BROKEN", async () => {
    vi.spyOn(api, "verifyAudit").mockRejectedValue(
      new ApiError({
        status: 500,
        code: "AUDIT_CHAIN_BROKEN",
        message: "hash chain broken",
        requestId: "r-7",
        details: { first_broken_seq: 7, checked: 12 },
      }),
    );
    render(<AuditPage />);
    await screen.findByText("login");
    fireEvent.click(screen.getByRole("button", { name: "Verifikasi Integritas Rantai" }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Rantai audit rusak pada seq 7");
    expect(alert.textContent).toContain("Diperiksa 12 record");
    expect(alert.textContent).toContain("r-7");
  });

  it("shows a generic verification failure with the request id", async () => {
    vi.spyOn(api, "verifyAudit").mockRejectedValue(
      new ApiError({ status: 503, code: "DEPENDENCY_UNAVAILABLE", message: "db down", requestId: "r-8" }),
    );
    render(<AuditPage />);
    await screen.findByText("login");
    fireEvent.click(screen.getByRole("button", { name: "Verifikasi Integritas Rantai" }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("DEPENDENCY_UNAVAILABLE");
    expect(alert.textContent).toContain("r-8");
  });
});
