import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../lib/api/client";
import { ApiError } from "../../lib/api/types";
import type { DurableJobDto } from "../../lib/api/types";
import { JobsPage } from "./JobsPage";

vi.mock("../../lib/api/client", () => ({
  api: {
    listAdminJobs: vi.fn(),
    requeueDurableJob: vi.fn(),
  },
}));

const deadJob: DurableJobDto = {
  job_id: "job-dead-1",
  job_kind: "hermes_eval_cycle",
  idempotency_key: "hermes_eval_cycle:100",
  payload: { lookback_hours: 24 },
  status: "dead_letter",
  priority: 0,
  attempts: 3,
  max_attempts: 3,
  run_after: "2026-12-06T08:00:00Z",
  leased_by: "hermes-eval-daemon:1:abcd1234",
  lease_expires_at: null,
  last_error_code: "MODEL_UNAVAILABLE",
  created_at: "2026-12-06T08:00:00Z",
  updated_at: "2026-12-06T08:02:00Z",
  finished_at: "2026-12-06T08:02:00Z",
};

const runningJob: DurableJobDto = {
  ...deadJob,
  job_id: "job-run-2",
  job_kind: "sop_freshness_audit",
  idempotency_key: "sop_freshness_audit:100",
  status: "running",
  attempts: 1,
  leased_by: "triage-automation:2:efgh5678",
  last_error_code: null,
  finished_at: null,
};

const queuedJob: DurableJobDto = {
  ...deadJob,
  job_id: "job-q-3",
  job_kind: "periodic_triage_report_draft",
  idempotency_key: "periodic_triage_report_draft:100",
  status: "queued",
  attempts: 0,
  leased_by: null,
  last_error_code: null,
  finished_at: null,
};

describe("JobsPage", () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("loads jobs, paginates with deduplication, filters by status & kind, and requeues dead_letter", async () => {
    vi.mocked(api.listAdminJobs)
      .mockResolvedValueOnce({ items: [deadJob, runningJob], next_cursor: "cur-j1" })
      .mockResolvedValueOnce({ items: [runningJob, queuedJob], next_cursor: null })
      .mockResolvedValueOnce({ items: [deadJob], next_cursor: null });

    vi.mocked(api.requeueDurableJob)
      .mockResolvedValueOnce({
        ...deadJob,
        status: "queued",
        attempts: 0,
        leased_by: null,
        last_error_code: null,
        finished_at: null,
      })
      .mockResolvedValueOnce({
        ...deadJob,
        status: "queued",
        attempts: 0,
        leased_by: null,
        last_error_code: null,
        finished_at: null,
      });

    render(<JobsPage />);

    expect(await screen.findByText("hermes_eval_cycle:100")).toBeTruthy();
    expect(screen.getByText("hermes-eval-daemon:1:abcd1234 · MODEL_UNAVAILABLE")).toBeTruthy();
    expect(screen.getByText("triage-automation:2:efgh5678")).toBeTruthy();

    // Paginate & deduplicate
    fireEvent.click(screen.getByRole("button", { name: "Muat lebih banyak" }));
    expect(await screen.findByText("periodic_triage_report_draft:100")).toBeTruthy();
    expect(screen.getAllByText("sop_freshness_audit:100")).toHaveLength(1);

    // Requeue while showing all statuses -> row updates in place
    fireEvent.click(screen.getByRole("button", { name: "Antrekan ulang job job-dead-1" }));
    expect((await screen.findByRole("status")).textContent).toContain("job-dead-1");
    expect(screen.queryByRole("button", { name: "Antrekan ulang job job-dead-1" })).toBeNull();

    // Filter to dead_letter -> requeue removes row from dead_letter view
    fireEvent.change(screen.getByLabelText("Status"), { target: { value: "dead_letter" } });
    expect(
      await screen.findByRole("button", { name: "Antrekan ulang job job-dead-1" }),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Antrekan ulang job job-dead-1" }));
    await waitFor(() => {
      expect(screen.getByText("Belum ada job pada filter ini.")).toBeTruthy();
    });
  });

  it("blocks same-tick double clicks and preserves 409 REVIEW_CONFLICT alert after refresh", async () => {
    let rejectRequeue: (err: unknown) => void = () => undefined;
    vi.mocked(api.listAdminJobs)
      .mockResolvedValueOnce({ items: [deadJob], next_cursor: null })
      .mockResolvedValueOnce({ items: [], next_cursor: null });
    vi.mocked(api.requeueDurableJob).mockReturnValueOnce(
      new Promise((_, reject) => {
        rejectRequeue = reject;
      }),
    );

    render(<JobsPage />);
    const btn = await screen.findByRole("button", { name: "Antrekan ulang job job-dead-1" });
    fireEvent.click(btn);
    fireEvent.click(btn);
    expect(api.requeueDurableJob).toHaveBeenCalledTimes(1);

    rejectRequeue(
      new ApiError({
        status: 409,
        code: "REVIEW_CONFLICT",
        message: "active job already exists",
        requestId: "req-409-job",
      }),
    );

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("REVIEW_CONFLICT");
    expect(alert.textContent).toContain("req-409-job");
    expect(api.listAdminJobs).toHaveBeenCalledTimes(2);
  });

  it("filters by job_kind, handles error-only display, non-conflict requeue error, and stale responses", async () => {
    const errorOnlyJob: DurableJobDto = {
      ...deadJob,
      job_id: "job-err-only",
      leased_by: null,
      last_error_code: "LEASE_EXPIRED",
    };
    let resolveFirst: (value: { items: DurableJobDto[]; next_cursor: string | null }) => void =
      () => undefined;
    vi.mocked(api.listAdminJobs)
      .mockReturnValueOnce(
        new Promise((resolve) => {
          resolveFirst = resolve;
        }),
      )
      .mockResolvedValueOnce({ items: [errorOnlyJob], next_cursor: null })
      .mockRejectedValueOnce(new Error("offline"));
    vi.mocked(api.requeueDurableJob).mockRejectedValueOnce(new Error("boom"));

    render(<JobsPage />);
    fireEvent.change(screen.getByLabelText("Jenis Job"), {
      target: { value: "hermes_eval_cycle" },
    });
    expect(await screen.findByText("LEASE_EXPIRED")).toBeTruthy();

    resolveFirst({ items: [runningJob], next_cursor: null });
    await waitFor(() => {
      expect(screen.queryByText("sop_freshness_audit:100")).toBeNull();
    });

    fireEvent.click(screen.getByRole("button", { name: "Antrekan ulang job job-err-only" }));
    expect((await screen.findByRole("alert")).textContent).toContain("INTERNAL");

    fireEvent.click(screen.getByRole("button", { name: "Muat Ulang" }));
    expect((await screen.findByRole("alert")).textContent).toContain("INTERNAL");
  });

  it("refreshes and shows 404 JOB_NOT_FOUND alert when requeuing a vanished job", async () => {
    vi.mocked(api.listAdminJobs)
      .mockResolvedValueOnce({ items: [deadJob], next_cursor: null })
      .mockResolvedValueOnce({ items: [], next_cursor: null });
    vi.mocked(api.requeueDurableJob).mockRejectedValueOnce(
      new ApiError({
        status: 404,
        code: "JOB_NOT_FOUND",
        message: "durable job not found",
        requestId: "req-404-job",
      }),
    );

    render(<JobsPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Antrekan ulang job job-dead-1" }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("JOB_NOT_FOUND");
    expect(alert.textContent).toContain("req-404-job");
    expect(api.listAdminJobs).toHaveBeenCalledTimes(2);
  });

  it("ignores stale requeue settlement after the active filter changes", async () => {
    let resolveRequeue: (value: DurableJobDto) => void = () => undefined;
    vi.mocked(api.listAdminJobs)
      .mockResolvedValueOnce({ items: [deadJob], next_cursor: null })
      .mockResolvedValueOnce({ items: [runningJob], next_cursor: null });
    vi.mocked(api.requeueDurableJob).mockReturnValueOnce(
      new Promise((resolve) => {
        resolveRequeue = resolve;
      }),
    );

    render(<JobsPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Antrekan ulang job job-dead-1" }));

    // Change filter while requeue is still in flight
    fireEvent.change(screen.getByLabelText("Status"), { target: { value: "running" } });
    expect(await screen.findByText("sop_freshness_audit:100")).toBeTruthy();

    resolveRequeue({ ...deadJob, status: "queued", attempts: 0 });
    await waitFor(() => {
      expect(screen.queryByRole("status")).toBeNull();
    });
    expect(screen.getByText("sop_freshness_audit:100")).toBeTruthy();
  });
});
