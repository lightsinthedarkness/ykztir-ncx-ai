import { useState } from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../lib/api/client";
import { ApiError } from "../../lib/api/types";
import type { WorkflowDto, WorkflowRunDetailDto } from "../../lib/api/types";
import { defaultConfigFor, templateAuditApprovalKanban } from "./workflow-templates";
import { WorkflowsPage } from "./WorkflowsPage";

vi.mock("@xyflow/react", () => ({
  useNodesState: <T,>(initial: T[]) => {
    const [nodes, setNodes] = useState<T[]>(initial);
    const onNodesChange = () => {};
    return [nodes, setNodes, onNodesChange] as const;
  },
  ReactFlow: ({
    nodes,
    edges,
    forceColorMode,
    onNodesChange,
    onNodeClick,
    onNodeDragStop,
    onNodesDelete,
    onEdgesDelete,
    onConnect,
    onPaneClick,
    children,
  }: {
    nodes: Array<{ id: string; position: { x: number; y: number }; data: { label: React.ReactNode } }>;
    edges: Array<{ id: string; label?: string }>;
    forceColorMode?: string;
    onNodesChange?: (changes: unknown) => void;
    onNodeClick?: (e: unknown, node: { id: string }) => void;
    onNodeDragStop?: (e: unknown, node: { id: string; position: { x: number; y: number } }) => void;
    onNodesDelete?: (deleted: Array<{ id: string }>) => void;
    onEdgesDelete?: (deleted: Array<{ id: string }>) => void;
    onConnect?: (conn: { source: string; target: string }) => void;
    onPaneClick?: () => void;
    children?: React.ReactNode;
  }) => (
    <div data-testid="mock-xyflow" data-color-mode={forceColorMode ?? "light"}>
      {nodes.map((n) => (
        <button key={n.id} type="button" onClick={() => onNodeClick?.({}, n)}>
          {n.data.label}
        </button>
      ))}
      <button
        type="button"
        onClick={() => {
          onNodesChange?.([{ type: "position", id: "n_trig", position: { x: 120, y: 90 } }]);
          onNodeDragStop?.({}, { id: "n_trig", position: { x: 120, y: 90 } });
        }}
      >
        Simulasi Drag
      </button>
      <button type="button" onClick={() => onConnect?.({ source: "n_trig", target: "n_card" })}>
        Simulasi Connect
      </button>
      <button type="button" onClick={() => onEdgesDelete?.(edges.slice(0, 1))}>
        Simulasi DelEdge
      </button>
      <button type="button" onClick={() => onNodesDelete?.(nodes.slice(-1))}>
        Simulasi DelNode
      </button>
      <button type="button" onClick={() => onPaneClick?.()}>
        Clear Select
      </button>
      {children}
    </div>
  ),
  Background: () => <div data-testid="xy-bg" />,
  Controls: () => <div data-testid="xy-controls" />,
  MiniMap: () => <div data-testid="xy-minimap" />,
}));

vi.mock("../../lib/api/client", () => ({
  api: {
    listWorkflows: vi.fn(),
    createWorkflow: vi.fn(),
    updateWorkflow: vi.fn(),
    archiveWorkflow: vi.fn(),
    triggerWorkflowRun: vi.fn(),
    listWorkflowRuns: vi.fn(),
    getWorkflowRun: vi.fn(),
    resumeWorkflowRun: vi.fn(),
  },
}));

const mockedApi = vi.mocked(api);

function sampleFixtures(): { savedWf: WorkflowDto; waitingRun: WorkflowRunDetailDto } {
  const tpl = templateAuditApprovalKanban();
  const savedWf: WorkflowDto = {
    workflow_id: "wf-1",
    name: tpl.name,
    description: tpl.description,
    is_active: true,
    trigger_kind: "manual_trigger",
    schedule_interval_secs: null,
    graph: tpl.graph,
    version: 1,
    created_by: "admin-1",
    updated_by: "admin-1",
    created_at: "2026-12-06T01:00:00Z",
    updated_at: "2026-12-06T01:00:00Z",
    archived_at: null,
  };
  const waitingRun: WorkflowRunDetailDto = {
    run: {
      run_id: "run-1000-0000",
      workflow_id: "wf-1",
      workflow_version: 1,
      graph_snapshot: tpl.graph,
      trigger_source: "manual_admin",
      status: "waiting_approval",
      triggered_by: "admin-1",
      durable_job_id: null,
      paused_node_id: "n_gate",
      summary: "Menunggu persetujuan",
      error_code: null,
      started_at: "2026-12-06T01:01:00Z",
      finished_at: null,
      created_at: "2026-12-06T01:01:00Z",
      updated_at: "2026-12-06T01:01:00Z",
    },
    node_runs: [
      {
        node_run_id: "nr-1",
        run_id: "run-1000-0000",
        node_id: "n_audit",
        node_kind: "sop_freshness_audit",
        status: "completed",
        output_json: { findings_count: 1 },
        error_code: null,
        started_at: "2026-12-06T01:01:00Z",
        finished_at: "2026-12-06T01:01:01Z",
      },
      {
        node_run_id: "nr-2",
        run_id: "run-1000-0000",
        node_id: "n_gate",
        node_kind: "human_approval_gate",
        status: "waiting_approval",
        output_json: {},
        error_code: null,
        started_at: "2026-12-06T01:01:01Z",
        finished_at: null,
      },
      {
        node_run_id: "nr-3",
        run_id: "run-1000-0000",
        node_id: "n_card",
        node_kind: "create_kanban_card",
        status: "failed",
        output_json: {},
        error_code: "INTERNAL",
        started_at: "2026-12-06T01:01:02Z",
        finished_at: "2026-12-06T01:01:02Z",
      },
      {
        node_run_id: "nr-4",
        run_id: "run-1000-0000",
        node_id: "n_trig",
        node_kind: "manual_trigger",
        status: "skipped",
        output_json: { skipped: true },
        error_code: null,
        started_at: "2026-12-06T01:01:00Z",
        finished_at: "2026-12-06T01:01:00Z",
      },
    ],
  };
  return { savedWf, waitingRun };
}

describe("WorkflowsPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });
  afterEach(() => {
    cleanup();
  });

  it("edits schema-driven node config forms across common node kinds", async () => {
    mockedApi.listWorkflows.mockResolvedValue({ items: [], next_cursor: null });
    mockedApi.listWorkflowRuns.mockResolvedValue({ items: [], next_cursor: null });

    render(<WorkflowsPage />);
    expect(await screen.findByRole("heading", { name: "Workflow Visual" })).toBeTruthy();

    fireEvent.click(screen.getByText("Template: Laporan Periodik + Kanban"));

    fireEvent.click(screen.getByText("+ Investigasi SOP RAG"));
    fireEvent.change(screen.getByLabelText("Query Investigasi SOP"), {
      target: { value: "SBL-EXL-00151" },
    });
    fireEvent.change(screen.getByLabelText("Filter Segmen SOP"), { target: { value: "EBIS" } });
    fireEvent.change(screen.getByLabelText("Jumlah Referensi (top_k)"), {
      target: { value: "7" },
    });
    fireEvent.change(screen.getByLabelText("Jumlah Referensi (top_k)"), { target: { value: "" } });

    fireEvent.click(screen.getByText("+ Ringkasan AI Lokal"));
    fireEvent.change(screen.getByLabelText("Instruksi Ringkasan AI"), {
      target: { value: "Ringkas singkat 3 poin" },
    });
    fireEvent.change(screen.getByLabelText("Maks Token Output"), { target: { value: "384" } });

    fireEvent.click(screen.getByText("+ Kondisi (IF/ELSE)"));
    fireEvent.change(screen.getByLabelText("Field Path Output"), {
      target: { value: "citation_count" },
    });
    const compareInput = screen.getByLabelText("Nilai Pembanding");
    fireEvent.change(compareInput, { target: { value: "3" } });
    fireEvent.change(compareInput, { target: { value: "true" } });
    fireEvent.change(compareInput, { target: { value: "false" } });
    fireEvent.change(compareInput, { target: { value: "EBIS" } });
    fireEvent.change(compareInput, { target: { value: "" } });
    fireEvent.change(screen.getByLabelText("Operator Kondisi"), { target: { value: "non_empty" } });
    expect(screen.queryByLabelText("Nilai Pembanding")).toBeNull();

    fireEvent.click(screen.getByText("+ Webhook Internal"));
    fireEvent.change(screen.getByLabelText("URL Webhook Internal"), {
      target: { value: "http://127.0.0.1:9000/hook" },
    });

    fireEvent.click(screen.getByText("+ Trigger Jadwal"));
    fireEvent.change(screen.getByLabelText("Interval Jadwal (detik)"), {
      target: { value: "1800" },
    });

    fireEvent.click(screen.getByText("+ Audit Kesegaran SOP"));
    fireEvent.change(screen.getByLabelText("Batas Usang SOP (hari)"), {
      target: { value: "90" },
    });

    fireEvent.click(screen.getByText("+ Trigger Manual"));
    expect(screen.getByText(/tidak memerlukan konfigurasi tambahan/)).toBeTruthy();

    fireEvent.click(screen.getByText("+ Gerbang Approval"));
    fireEvent.change(screen.getByLabelText("Judul Kartu Approval"), {
      target: { value: "Setujui SOP" },
    });
  });

  it("toggles between structured form and raw JSON mode with validation", async () => {
    mockedApi.listWorkflows.mockResolvedValue({ items: [], next_cursor: null });
    mockedApi.listWorkflowRuns.mockResolvedValue({ items: [], next_cursor: null });

    render(<WorkflowsPage />);
    expect(await screen.findByRole("heading", { name: "Workflow Visual" })).toBeTruthy();

    fireEvent.click(screen.getByText("+ Buat Kartu Kanban"));
    fireEvent.change(screen.getByLabelText("Label Node"), { target: { value: "Kartu Baru" } });
    fireEvent.change(screen.getByLabelText("Judul Kartu Kanban"), {
      target: { value: "Kartu Form" },
    });
    fireEvent.change(screen.getByLabelText("Kolom Awal"), {
      target: { value: "blocked_failed" },
    });
    fireEvent.change(screen.getByLabelText("Node Sumber (Opsional)"), {
      target: { value: "n_trig" },
    });

    fireEvent.click(screen.getByRole("button", { name: "JSON Mentah" }));
    const configBox = screen.getByLabelText("Config JSON") as HTMLTextAreaElement;
    expect(configBox.value).toContain("Kartu Form");
    expect(configBox.value).toContain("blocked_failed");

    fireEvent.change(configBox, { target: { value: "not-json" } });
    fireEvent.click(screen.getByText("Terapkan Config"));
    expect((await screen.findByRole("alert")).textContent).toContain("Format JSON");
    fireEvent.click(screen.getByRole("button", { name: "Form Terstruktur" }));
    expect(screen.getByLabelText("Config JSON")).toBeTruthy();

    fireEvent.change(configBox, { target: { value: "[]" } });
    fireEvent.click(screen.getByText("Terapkan Config"));
    expect((await screen.findByRole("alert")).textContent).toContain("objek JSON");
    fireEvent.click(screen.getByRole("button", { name: "Form Terstruktur" }));
    expect(screen.getByLabelText("Config JSON")).toBeTruthy();

    fireEvent.change(configBox, { target: { value: '{"title":"Ok","source_node_id":"ext_1"}' } });
    fireEvent.click(screen.getByText("Terapkan Config"));
    expect((await screen.findByRole("status")).textContent).toContain("Config node diperbarui");

    fireEvent.click(screen.getByRole("button", { name: "Form Terstruktur" }));
    expect((screen.getByLabelText("Judul Kartu Kanban") as HTMLInputElement).value).toBe("Ok");
    fireEvent.click(screen.getByText("Hapus Node"));
  });

  it("handles canvas drag/connect/delete, creates & updates workflow", async () => {
    const { savedWf } = sampleFixtures();
    mockedApi.listWorkflows.mockResolvedValue({ items: [], next_cursor: null });
    mockedApi.listWorkflowRuns.mockResolvedValue({ items: [], next_cursor: null });
    mockedApi.createWorkflow.mockResolvedValue(savedWf);
    mockedApi.updateWorkflow.mockResolvedValue({ ...savedWf, version: 2 });

    render(<WorkflowsPage />);
    expect(await screen.findByRole("heading", { name: "Workflow Visual" })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Simulasi Drag" }));
    fireEvent.click(screen.getByRole("button", { name: "Simulasi Connect" }));
    fireEvent.click(screen.getByRole("button", { name: "Simulasi DelEdge" }));
    fireEvent.click(screen.getByRole("button", { name: "Simulasi DelNode" }));
    fireEvent.click(screen.getByRole("button", { name: "Clear Select" }));
    fireEvent.click(screen.getByRole("button", { name: "Template: Audit + Approval + Kanban" }));

    fireEvent.change(screen.getByLabelText("n_trig → n_audit"), { target: { value: "on_error" } });
    document.documentElement.dataset.theme = "dark";
    await waitFor(() => {
      expect(screen.getByTestId("mock-xyflow").getAttribute("data-color-mode")).toBe("dark");
    });
    document.documentElement.dataset.theme = "light";
    fireEvent.change(screen.getByLabelText("Nama Workflow"), { target: { value: "Audit Baru" } });
    fireEvent.change(screen.getByLabelText("Deskripsi"), { target: { value: "Desk" } });
    fireEvent.click(screen.getByLabelText("Aktif (jadwal otomatis)"));

    mockedApi.listWorkflows.mockResolvedValue({ items: [savedWf], next_cursor: null });
    fireEvent.click(screen.getByRole("button", { name: "Simpan Workflow" }));
    expect(await screen.findByText(/v1.*berhasil disimpan/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Simpan Workflow" }));
    await waitFor(() => {
      expect(mockedApi.updateWorkflow).toHaveBeenCalledTimes(1);
    });
  });

  it("selects saved workflow, triggers run, inspects nodes, resumes approval, and archives", async () => {
    const { savedWf, waitingRun } = sampleFixtures();
    mockedApi.listWorkflows.mockResolvedValue({ items: [savedWf], next_cursor: null });
    mockedApi.listWorkflowRuns.mockResolvedValue({ items: [waitingRun.run], next_cursor: null });
    mockedApi.triggerWorkflowRun.mockResolvedValue(waitingRun);
    mockedApi.getWorkflowRun.mockResolvedValue(waitingRun);
    mockedApi.resumeWorkflowRun.mockResolvedValue({
      ...waitingRun,
      run: { ...waitingRun.run, status: "completed" },
    });
    mockedApi.archiveWorkflow.mockResolvedValue({
      ...savedWf,
      archived_at: "2026-12-06T02:00:00Z",
    });

    render(<WorkflowsPage />);
    const savedBtn = await screen.findByRole("button", { name: /Audit SOP -> Approval -> Kanban/ });
    fireEvent.click(savedBtn);

    fireEvent.click(screen.getByRole("button", { name: "Jalankan Workflow" }));
    expect(await screen.findByText(/Eksekusi workflow: status waiting_approval/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Lihat Node" }));
    await waitFor(() => {
      expect(mockedApi.getWorkflowRun).toHaveBeenCalledWith("run-1000-0000");
    });

    fireEvent.click(screen.getByRole("button", { name: "Setujui" }));
    expect(await screen.findByText(/Approval disetujui/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Tolak" }));
    expect(await screen.findByText(/Approval ditolak/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Arsipkan" }));
    expect(await screen.findByText("Workflow diarsipkan.")).toBeTruthy();

    // Cursor pagination & 409 conflict reload paths
    mockedApi.listWorkflowRuns
      .mockResolvedValueOnce({ items: [waitingRun.run], next_cursor: "cur-1" })
      .mockResolvedValueOnce({
        items: [{ ...waitingRun.run, run_id: "run-2000-0000", status: "completed" }],
        next_cursor: null,
      });
    mockedApi.resumeWorkflowRun.mockRejectedValueOnce(
      new ApiError({ status: 409, code: "REVIEW_CONFLICT", message: "stale" }),
    );
    fireEvent.click(savedBtn);
    const moreBtn = await screen.findByRole("button", { name: "Muat Lebih Banyak Riwayat" });
    fireEvent.click(moreBtn);
    expect(await screen.findByText("run-2000")).toBeTruthy();

    expect(defaultConfigFor("manual_trigger", null)).toEqual({});
    expect(defaultConfigFor("condition_branch", null)).toMatchObject({ source_node_id: "n_trig" });
    expect(defaultConfigFor("local_ai_summarize", null)).toMatchObject({
      source_node_id: "n_trig",
    });
  });
});
