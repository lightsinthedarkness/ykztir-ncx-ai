import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../lib/api/client";
import { ApiError } from "../../lib/api/types";
import type {
  AutomationApprovalDto,
  AutomationRunDto,
  MemoryHealthReportDto,
  SkillProposalDto,
  TemporalEpisodeDto,
} from "../../lib/api/types";
import { AutomationPage } from "./AutomationPage";

vi.mock("../../lib/api/client", () => ({
  api: {
    listAutomationRuns: vi.fn(),
    listAutomationApprovals: vi.fn(),
    triggerAutomationRun: vi.fn(),
    reviewAutomationApproval: vi.fn(),
    listSkillProposals: vi.fn(),
    reviewSkillProposal: vi.fn(),
    getMemoryHealth: vi.fn(),
    listMemoryEpisodes: vi.fn(),
  },
}));

const sampleRun: AutomationRunDto = {
  run_id: "run-1",
  workflow_kind: "sop_freshness_audit",
  trigger_source: "manual_admin",
  triggered_by: "admin-1",
  status: "completed",
  items_scanned: 5,
  findings_count: 1,
  summary: "1 SOP berumur >= 180 hari",
  started_at: "2026-12-04T10:00:00Z",
  finished_at: "2026-12-04T10:00:01Z",
};

const sampleApproval: AutomationApprovalDto = {
  approval_id: "app-1",
  run_id: "run-1",
  workflow_kind: "sop_freshness_audit",
  title: "Audit Kesegaran SOP: 1 dokumen",
  draft_markdown: "## Temuan\n- `sop-old-1` perlu review",
  draft_sha256: "a".repeat(64),
  status: "pending",
  reviewed_by: null,
  review_note: null,
  reviewed_at: null,
  created_at: "2026-12-04T10:00:01Z",
};

const sampleProposalPendingApproval: SkillProposalDto = {
  proposal_id: "prop-1",
  run_id: "eval-1",
  segment: "EBIS",
  target_path: "skills/ebis.md",
  branch_name: "hermes/ebis-fix-1",
  pr_url: null,
  diff_summary: "Tambahkan langkah cek SBL-EXL-00151",
  proposed_content_sha256: "b".repeat(64),
  benchmark_passed: true,
  benchmark_report_sha256: "c".repeat(64),
  status: "pending_approval",
  reviewed_by: null,
  review_note: null,
  reviewed_at: null,
  created_at: "2026-12-04T09:00:00Z",
};

const sampleProposalPendingBenchmark: SkillProposalDto = {
  ...sampleProposalPendingApproval,
  proposal_id: "prop-2",
  branch_name: "hermes/ebis-bm-2",
  benchmark_passed: false,
  benchmark_report_sha256: null,
  status: "pending_benchmark",
};

const sampleHealth: MemoryHealthReportDto = {
  backend: "postgres",
  sidecar_configured: false,
  sidecar_reachable: false,
  active_edges: 12,
  invalidated_edges: 3,
  total_episodes: 7,
};

const sampleEpisode: TemporalEpisodeDto = {
  episode_id: "ep-1",
  episode_kind: "sop_revision",
  segment: "EBIS",
  role_acl: "all_office",
  source_ref: "doc:sop-1:v2",
  summary: "SOP sop-1 v2 aktif untuk EBIS",
  valid_at: "2026-12-04T08:00:00Z",
  created_at: "2026-12-04T08:00:01Z",
  sidecar_synced: false,
  content_sha256: "d".repeat(64),
};

describe("AutomationPage", () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(api.listAutomationRuns).mockResolvedValue({ items: [sampleRun], next_cursor: null });
    vi.mocked(api.listAutomationApprovals).mockResolvedValue({
      items: [sampleApproval],
      next_cursor: null,
    });
    vi.mocked(api.listSkillProposals).mockResolvedValue({
      items: [sampleProposalPendingApproval, sampleProposalPendingBenchmark],
      next_cursor: null,
    });
    vi.mocked(api.getMemoryHealth).mockResolvedValue(sampleHealth);
    vi.mocked(api.listMemoryEpisodes).mockResolvedValue({
      items: [sampleEpisode],
      next_cursor: null,
    });
  });

  it("renders F7 memory health, F8 runs/approvals, and F6 skill proposals with benchmark gating", async () => {
    render(<AutomationPage />);

    expect(await screen.findByText("postgres")).toBeTruthy();
    expect(screen.getByText("Offline PG")).toBeTruthy();
    expect(screen.getByText("1 SOP berumur >= 180 hari")).toBeTruthy();
    expect(screen.getByText("Audit Kesegaran SOP: 1 dokumen")).toBeTruthy();
    expect(screen.getByText("doc:sop-1:v2")).toBeTruthy();

    const approveSkillButtons = screen.getAllByRole("button", {
      name: "Setujui Skill",
    }) as HTMLButtonElement[];
    expect(approveSkillButtons[0]?.disabled).toBe(false);
    expect(approveSkillButtons[1]?.disabled).toBe(true);
  });

  it("triggers a non-DB automation workflow and approves F8 draft and F6 skill proposal", async () => {
    vi.mocked(api.triggerAutomationRun).mockResolvedValue({
      run: sampleRun,
      approval: sampleApproval,
    });
    vi.mocked(api.reviewAutomationApproval).mockResolvedValue({
      ...sampleApproval,
      status: "approved",
      review_note: "Sudah dicek",
    });
    vi.mocked(api.reviewSkillProposal).mockResolvedValue({
      ...sampleProposalPendingApproval,
      status: "approved",
    });

    render(<AutomationPage />);
    await screen.findByText("Audit Kesegaran SOP: 1 dokumen");

    fireEvent.click(screen.getByRole("button", { name: "Jalankan Audit Kesegaran SOP" }));
    await waitFor(() => {
      expect(api.triggerAutomationRun).toHaveBeenCalledWith("sop_freshness_audit");
    });
    expect((await screen.findByRole("status")).textContent).toContain(
      "Draft masuk antrean persetujuan.",
    );

    fireEvent.change(screen.getByLabelText("Catatan review Audit Kesegaran SOP: 1 dokumen"), {
      target: { value: "Sudah dicek" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Setujui Draft" }));
    await waitFor(() => {
      expect(api.reviewAutomationApproval).toHaveBeenCalledWith("app-1", "approved", "Sudah dicek");
    });
    expect(await screen.findByText("Tidak ada draft otomasi pada status ini.")).toBeTruthy();
    const statusBanner = screen.getByRole("status");
    expect(statusBanner.textContent).toContain("Draft otomasi disetujui.");
    expect(statusBanner.className).toContain("banner");

    fireEvent.change(screen.getByLabelText("Catatan proposal hermes/ebis-fix-1"), {
      target: { value: "Mantap" },
    });
    const approveSkillButtons = screen.getAllByRole("button", { name: "Setujui Skill" });
    fireEvent.click(approveSkillButtons[0]!);
    await waitFor(() => {
      expect(api.reviewSkillProposal).toHaveBeenCalledWith("prop-1", "approved", "Mantap");
    });
  });

  it("handles 409 REVIEW_CONFLICT, filter change, empty states, and sidecar status labels", async () => {
    vi.mocked(api.reviewAutomationApproval).mockRejectedValue(
      new ApiError({
        status: 409,
        code: "REVIEW_CONFLICT",
        message: "already reviewed",
        requestId: "req-409",
      }),
    );
    vi.mocked(api.reviewSkillProposal).mockRejectedValue(
      new ApiError({
        status: 409,
        code: "PROPOSAL_REVIEW_CONFLICT",
        message: "already decided",
      }),
    );

    render(<AutomationPage />);
    await screen.findByText("Audit Kesegaran SOP: 1 dokumen");

    fireEvent.click(screen.getByRole("button", { name: "Tolak Draft" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("REVIEW_CONFLICT");
    expect(alert.textContent).toContain("req-409");

    const rejectSkillButtons = screen.getAllByRole("button", { name: "Tolak Skill" });
    fireEvent.click(rejectSkillButtons[0]!);
    expect((await screen.findByRole("alert")).textContent).toContain("PROPOSAL_REVIEW_CONFLICT");

    vi.mocked(api.listAutomationRuns).mockResolvedValue({ items: [], next_cursor: null });
    vi.mocked(api.listAutomationApprovals).mockResolvedValue({ items: [], next_cursor: null });
    vi.mocked(api.listSkillProposals).mockResolvedValue({ items: [], next_cursor: null });
    vi.mocked(api.listMemoryEpisodes).mockResolvedValue({ items: [], next_cursor: null });
    vi.mocked(api.getMemoryHealth).mockResolvedValue({
      ...sampleHealth,
      sidecar_configured: true,
      sidecar_reachable: true,
    });

    fireEvent.change(screen.getByLabelText("Filter status"), { target: { value: "approved" } });
    await waitFor(() => {
      expect(api.listAutomationApprovals).toHaveBeenCalledWith({
        status: "approved",
        limit: 15,
      });
    });
    expect(await screen.findByText("Aktif")).toBeTruthy();
    expect(screen.getByText("Belum ada riwayat otomasi.")).toBeTruthy();
    expect(screen.getByText("Tidak ada draft otomasi pada status ini.")).toBeTruthy();
    expect(screen.getByText("Belum ada usulan perbaikan skill.")).toBeTruthy();
    expect(screen.getByText("Belum ada episode provenance tercatat.")).toBeTruthy();
  });

  it("surfaces load and trigger failures in the alert banner", async () => {
    vi.mocked(api.listAutomationRuns).mockRejectedValueOnce(new Error("network down"));
    render(<AutomationPage />);
    expect((await screen.findByRole("alert")).textContent).toContain("INTERNAL");

    vi.mocked(api.triggerAutomationRun).mockRejectedValueOnce(
      new ApiError({
        status: 503,
        code: "DEPENDENCY_UNAVAILABLE",
        message: "vector store offline",
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Jalankan Draft Laporan Periodik" }));
    expect((await screen.findByRole("alert")).textContent).toContain("DEPENDENCY_UNAVAILABLE");
  });

  it("makes the scrollable table wrappers focusable, named regions", async () => {
    render(<AutomationPage />);
    await screen.findByText("1 SOP berumur >= 180 hari");

    expect(screen.getAllByRole("region", { name: /Otomasi Pengetahuan Non-DB/ })).toHaveLength(1);
    expect(
      screen.getAllByRole("region", { name: /Episode Memori Bi-Temporal Terbaru/ }),
    ).toHaveLength(1);

    const automationRegion = screen.getByRole("region", {
      name: "Tabel riwayat otomasi non-DB (dapat digulir)",
    });
    expect(automationRegion.tagName).toBe("DIV");
    expect(automationRegion.tabIndex).toBe(0);
    expect(automationRegion.querySelector("table")).not.toBeNull();

    const episodeRegion = screen.getByRole("region", {
      name: "Tabel episode provenance bi-temporal (dapat digulir)",
    });
    expect(episodeRegion.tagName).toBe("DIV");
    expect(episodeRegion.tabIndex).toBe(0);
    expect(episodeRegion.querySelector("table")).not.toBeNull();
  });
});
