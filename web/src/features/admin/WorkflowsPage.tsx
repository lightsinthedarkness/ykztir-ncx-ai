import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AdminPageHeader } from "./AdminPageHeader";
import { api } from "../../lib/api/client";
import { ApiError } from "../../lib/api/types";
import { WORKFLOW_EDGE_BRANCHES, WORKFLOW_NODE_KINDS } from "../../lib/api/wire";
import type {
  JsonValue,
  WorkflowDto,
  WorkflowEdgeBranch,
  WorkflowGraphDto,
  WorkflowNodeDto,
  WorkflowNodeKind,
  WorkflowNodeStatus,
  WorkflowResumeDecision,
  WorkflowRunDetailDto,
  WorkflowRunDto,
} from "../../lib/api/types";
import type { StreamFailure } from "../triage/types";
import { toFailure } from "../triage/useTriageSession";
import adminStyles from "./admin.module.css";
import { WorkflowCanvas } from "./WorkflowCanvas";
import { WorkflowNodeConfigForm } from "./WorkflowsPage.configForm";
import {
  defaultConfigFor,
  EDGE_BRANCH_LABEL,
  nextUniqueEdgeId,
  nextUniqueNodeId,
  NODE_KIND_LABEL,
  templateAuditApprovalKanban,
  templateReportKanban,
} from "./workflow-templates";
import styles from "./WorkflowsPage.module.css";

function failureText(failure: StreamFailure): string {
  const suffix =
    failure.requestId === undefined ? "" : " (ID permintaan: " + failure.requestId + ")";
  return failure.code + ": " + failure.message + suffix;
}

export function WorkflowsPage() {
  const initialTemplate = useMemo(() => templateAuditApprovalKanban(), []);
  const [workflows, setWorkflows] = useState<WorkflowDto[]>([]);
  const [selectedWorkflowId, setSelectedWorkflowId] = useState<string | null>(null);
  const [version, setVersion] = useState<number>(1);
  const [name, setName] = useState(initialTemplate.name);
  const [description, setDescription] = useState(initialTemplate.description);
  const [isActive, setIsActive] = useState(true);
  const [graph, setGraph] = useState<WorkflowGraphDto>(initialTemplate.graph);
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [configMode, setConfigMode] = useState<"form" | "json">("form");
  const [configDraft, setConfigDraft] = useState<string>("{}");
  const [runs, setRuns] = useState<WorkflowRunDto[]>([]);
  const [runsNextCursor, setRunsNextCursor] = useState<string | null>(null);
  const [activeRunDetail, setActiveRunDetail] = useState<WorkflowRunDetailDto | null>(null);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<StreamFailure | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const busyRef = useRef(false);
  const generationRef = useRef(0);
  const inspectGenRef = useRef(0);
  const idSeqRef = useRef(0);

  const selectWorkflowRecord = useCallback((wf: WorkflowDto) => {
    setSelectedWorkflowId(wf.workflow_id);
    setVersion(wf.version);
    setName(wf.name);
    setDescription(wf.description);
    setIsActive(wf.is_active);
    setGraph(wf.graph);
    setSelectedNodeId(null);
    setActiveRunDetail(null);
  }, []);

  const loadAll = useCallback(async (focusWorkflowId?: string | null) => {
    const reqGen = ++generationRef.current;
    setLoading(true);
    setFailure(null);
    try {
      const [wfPage, runPage] = await Promise.all([
        api.listWorkflows({ limit: 50 }),
        api.listWorkflowRuns(
          focusWorkflowId ? { workflowId: focusWorkflowId, limit: 20 } : { limit: 20 },
        ),
      ]);
      if (generationRef.current !== reqGen) {
        return;
      }
      setWorkflows(wfPage.items);
      setRuns(runPage.items);
      setRunsNextCursor(runPage.next_cursor);
    } catch (caught) {
      if (generationRef.current === reqGen) {
        setFailure(toFailure(caught));
      }
    } finally {
      if (generationRef.current === reqGen) {
        setLoading(false);
      }
    }
  }, []);

  const loadMoreRuns = async () => {
    if (runsNextCursor === null || loading) {
      return;
    }
    const reqGen = ++generationRef.current;
    setLoading(true);
    setFailure(null);
    try {
      const params: { workflowId?: string; limit: number; cursor: string } = {
        limit: 20,
        cursor: runsNextCursor,
      };
      if (selectedWorkflowId !== null) {
        params.workflowId = selectedWorkflowId;
      }
      const page = await api.listWorkflowRuns(params);
      if (generationRef.current !== reqGen) {
        return;
      }
      setRuns((prev) => {
        const seen = new Set(prev.map((r) => r.run_id));
        return [...prev, ...page.items.filter((r) => !seen.has(r.run_id))];
      });
      setRunsNextCursor(page.next_cursor);
    } catch (caught) {
      if (generationRef.current === reqGen) {
        setFailure(toFailure(caught));
      }
    } finally {
      if (generationRef.current === reqGen) {
        setLoading(false);
      }
    }
  };

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  const selectedNode = useMemo(
    () => graph.nodes.find((n) => n.id === selectedNodeId) ?? null,
    [graph.nodes, selectedNodeId],
  );

  const selectedNodeConfig = selectedNode?.config ?? null;
  useEffect(() => {
    if (selectedNodeId !== null && selectedNodeConfig !== null) {
      setConfigDraft(JSON.stringify(selectedNodeConfig, null, 2));
    }
  }, [selectedNodeId, selectedNodeConfig]);

  const nodeStatuses = useMemo(() => {
    const map: Record<string, WorkflowNodeStatus> = {};
    if (activeRunDetail !== null) {
      for (const nr of activeRunDetail.node_runs) {
        map[nr.node_id] = nr.status;
      }
    }
    return map;
  }, [activeRunDetail]);

  const loadTemplate = (tpl: { name: string; description: string; graph: WorkflowGraphDto }) => {
    setSelectedWorkflowId(null);
    setVersion(1);
    setName(tpl.name);
    setDescription(tpl.description);
    setIsActive(true);
    setGraph(tpl.graph);
    setSelectedNodeId(null);
    setActiveRunDetail(null);
    setNotice("Template dimuat ke canvas. Klik Simpan Workflow untuk menyimpan.");
  };

  const addNode = (kind: WorkflowNodeKind) => {
    const existingNodeIds = new Set(graph.nodes.map((n) => n.id));
    const existingEdgeIds = new Set(graph.edges.map((e) => e.id));
    const idx = graph.nodes.length + 1;
    const id = nextUniqueNodeId(kind, existingNodeIds, idSeqRef);
    const lastNode = graph.nodes[graph.nodes.length - 1] ?? null;
    const newNode: WorkflowNodeDto = {
      id,
      kind,
      label: NODE_KIND_LABEL[kind],
      position: { x: 80 + (idx % 4) * 220, y: 120 + Math.floor(idx / 4) * 140 },
      config: defaultConfigFor(kind, lastNode?.id ?? null),
    };
    const nextEdges =
      lastNode !== null && !kind.endsWith("_trigger")
        ? [
            ...graph.edges,
            {
              id: nextUniqueEdgeId(existingEdgeIds, idSeqRef),
              source: lastNode.id,
              target: id,
              condition_branch: "always" as WorkflowEdgeBranch,
            },
          ]
        : graph.edges;
    setGraph({ nodes: [...graph.nodes, newNode], edges: nextEdges });
    setSelectedNodeId(id);
  };

  const updateSelectedNodeLabel = (nextLabel: string) => {
    if (selectedNodeId === null) {
      return;
    }
    setGraph((prev) => ({
      ...prev,
      nodes: prev.nodes.map((n) => (n.id === selectedNodeId ? { ...n, label: nextLabel } : n)),
    }));
  };

  const updateSelectedNodeConfig = useCallback(
    (nextConfig: Record<string, JsonValue>) => {
      if (selectedNodeId === null) {
        return;
      }
      setFailure(null);
      setGraph((prev) => ({
        ...prev,
        nodes: prev.nodes.map((n) => (n.id === selectedNodeId ? { ...n, config: nextConfig } : n)),
      }));
      setConfigDraft(JSON.stringify(nextConfig, null, 2));
    },
    [selectedNodeId],
  );

  const switchConfigMode = (nextMode: "form" | "json") => {
    if (nextMode === configMode) {
      return;
    }
    if (nextMode === "form" && selectedNodeId !== null) {
      try {
        const parsed: unknown = JSON.parse(configDraft);
        if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
          setFailure({ code: "INVALID_ARGUMENT", message: "Config node harus berupa objek JSON." });
          return;
        }
        setFailure(null);
        setGraph((prev) => ({
          ...prev,
          nodes: prev.nodes.map((n) =>
            n.id === selectedNodeId ? { ...n, config: parsed as Record<string, JsonValue> } : n,
          ),
        }));
      } catch {
        setFailure({ code: "INVALID_ARGUMENT", message: "Format JSON config node tidak valid." });
        return;
      }
    }
    setConfigMode(nextMode);
  };

  const applyNodeConfigDraft = () => {
    if (selectedNodeId === null) {
      return;
    }
    try {
      const parsed: unknown = JSON.parse(configDraft);
      if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
        setFailure({ code: "INVALID_ARGUMENT", message: "Config node harus berupa objek JSON." });
        return;
      }
      setFailure(null);
      setGraph((prev) => ({
        ...prev,
        nodes: prev.nodes.map((n) =>
          n.id === selectedNodeId ? { ...n, config: parsed as Record<string, JsonValue> } : n,
        ),
      }));
      setNotice("Config node diperbarui.");
    } catch {
      setFailure({ code: "INVALID_ARGUMENT", message: "Format JSON config node tidak valid." });
    }
  };

  const deleteSelectedNode = () => {
    if (selectedNodeId === null) {
      return;
    }
    setGraph((prev) => ({
      nodes: prev.nodes.filter((n) => n.id !== selectedNodeId),
      edges: prev.edges.filter((e) => e.source !== selectedNodeId && e.target !== selectedNodeId),
    }));
    setSelectedNodeId(null);
  };

  const updateEdgeBranch = (edgeId: string, branch: WorkflowEdgeBranch) => {
    setGraph((prev) => ({
      ...prev,
      edges: prev.edges.map((e) => (e.id === edgeId ? { ...e, condition_branch: branch } : e)),
    }));
  };

  const saveWorkflow = async () => {
    if (busyRef.current) {
      return;
    }
    let graphToSave = graph;
    if (selectedNodeId !== null && configMode === "json") {
      try {
        const parsed: unknown = JSON.parse(configDraft);
        if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
          setFailure({ code: "INVALID_ARGUMENT", message: "Config node harus berupa objek JSON." });
          return;
        }
        graphToSave = {
          ...graph,
          nodes: graph.nodes.map((n) =>
            n.id === selectedNodeId ? { ...n, config: parsed as Record<string, JsonValue> } : n,
          ),
        };
        setGraph(graphToSave);
      } catch {
        setFailure({ code: "INVALID_ARGUMENT", message: "Format JSON config node tidak valid." });
        return;
      }
    }
    busyRef.current = true;
    setBusy(true);
    setFailure(null);
    setNotice(null);
    try {
      const saved =
        selectedWorkflowId === null
          ? await api.createWorkflow({ name, description, is_active: isActive, graph: graphToSave })
          : await api.updateWorkflow(selectedWorkflowId, {
              expected_version: version,
              name,
              description,
              is_active: isActive,
              graph: graphToSave,
            });
      selectWorkflowRecord(saved);
      setNotice("Workflow '" + saved.name + "' (v" + saved.version + ") berhasil disimpan.");
      await loadAll(saved.workflow_id);
    } catch (caught) {
      if (caught instanceof ApiError && caught.code === "REVIEW_CONFLICT") {
        await loadAll(selectedWorkflowId);
      }
      setFailure(toFailure(caught));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const runSelectedWorkflow = async () => {
    if (busyRef.current || selectedWorkflowId === null) {
      return;
    }
    busyRef.current = true;
    setBusy(true);
    setFailure(null);
    setNotice(null);
    try {
      const detail = await api.triggerWorkflowRun(selectedWorkflowId);
      setActiveRunDetail(detail);
      setNotice("Eksekusi workflow: status " + detail.run.status + ".");
      await loadAll(selectedWorkflowId);
    } catch (caught) {
      setFailure(toFailure(caught));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const archiveSelected = async () => {
    if (busyRef.current || selectedWorkflowId === null) {
      return;
    }
    busyRef.current = true;
    setBusy(true);
    setFailure(null);
    setNotice(null);
    try {
      await api.archiveWorkflow(selectedWorkflowId);
      setSelectedWorkflowId(null);
      setNotice("Workflow diarsipkan.");
      await loadAll(null);
    } catch (caught) {
      setFailure(toFailure(caught));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const inspectRun = async (runId: string) => {
    const reqGen = ++inspectGenRef.current;
    setFailure(null);
    try {
      const detail = await api.getWorkflowRun(runId);
      if (inspectGenRef.current === reqGen) {
        setActiveRunDetail(detail);
      }
    } catch (caught) {
      if (inspectGenRef.current === reqGen) {
        setFailure(toFailure(caught));
      }
    }
  };

  const resumeRun = async (runId: string, decision: WorkflowResumeDecision) => {
    const gate = runs.find((run) => run.run_id === runId)?.paused_node_id;
    if (!gate || busyRef.current) {
      return;
    }
    busyRef.current = true;
    setBusy(true);
    setFailure(null);
    setNotice(null);
    try {
      const detail = await api.resumeWorkflowRun(runId, decision, gate);
      setActiveRunDetail(detail);
      setNotice(
        decision === "approve"
          ? "Approval disetujui; status run: " + detail.run.status
          : "Approval ditolak; status run: " + detail.run.status,
      );
      await loadAll(selectedWorkflowId);
    } catch (caught) {
      if (caught instanceof ApiError && caught.code === "REVIEW_CONFLICT") {
        await loadAll(selectedWorkflowId);
      }
      setFailure(toFailure(caught));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  return (
    <section className={adminStyles.page}>
      <AdminPageHeader
        group="Automation"
        groupTo="/admin/board"
        title="Workflow Visual"
        description="Rancang alur otomasi SOP, hubungkan node persetujuan, dan jalankan simulasi atau eksekusi aman."
      />
      <div className={adminStyles.filters}>
        <button
          type="button"
          className={adminStyles.button}
          onClick={() => loadTemplate(templateAuditApprovalKanban())}
        >
          Template: Audit + Approval + Kanban
        </button>
        <button
          type="button"
          className={adminStyles.button}
          onClick={() => loadTemplate(templateReportKanban())}
        >
          Template: Laporan Periodik + Kanban
        </button>
        <button
          type="button"
          className={adminStyles.buttonPrimary}
          disabled={busy}
          onClick={() => void saveWorkflow()}
        >
          {busy ? "Menyimpan..." : "Simpan Workflow"}
        </button>
        <button
          type="button"
          className={adminStyles.buttonPrimary}
          disabled={busy || selectedWorkflowId === null}
          onClick={() => void runSelectedWorkflow()}
        >
          Jalankan Workflow
        </button>
        {selectedWorkflowId !== null ? (
          <button
            type="button"
            className={adminStyles.button}
            disabled={busy}
            onClick={() => void archiveSelected()}
          >
            Arsipkan
          </button>
        ) : null}
      </div>

      {notice !== null ? (
        <div role="status" className={adminStyles.banner + " " + adminStyles.bannerOk}>
          {notice}
        </div>
      ) : null}
      {failure !== null ? (
        <div role="alert" className={adminStyles.banner + " " + adminStyles.bannerError}>
          {failureText(failure)}
        </div>
      ) : null}

      <div className={styles.layout}>
        <aside className={styles.panel}>
          <h2 className={styles.panelTitle}>Daftar Workflow</h2>
          <div className={styles.list}>
            {!loading && workflows.length === 0 ? (
              <p className={styles.muted}>Belum ada workflow tersimpan.</p>
            ) : (
              workflows.map((wf) => (
                <button
                  key={wf.workflow_id}
                  type="button"
                  className={
                    wf.workflow_id === selectedWorkflowId
                      ? styles.listItem + " " + styles.listItemActive
                      : styles.listItem
                  }
                  onClick={() => {
                    selectWorkflowRecord(wf);
                    void loadAll(wf.workflow_id);
                  }}
                >
                  <strong>{wf.name}</strong>
                  <span className={styles.muted}>
                    v{wf.version} · {wf.is_active ? "Aktif" : "Nonaktif"} · {wf.graph.nodes.length}{" "}
                    node
                  </span>
                </button>
              ))
            )}
          </div>

          <h2 className={styles.panelTitle}>Tambah Node Non-DB</h2>
          <div className={styles.paletteGrid}>
            {WORKFLOW_NODE_KINDS.map((kind) => (
              <button
                key={kind}
                type="button"
                className={adminStyles.button}
                onClick={() => addNode(kind)}
              >
                + {NODE_KIND_LABEL[kind]}
              </button>
            ))}
          </div>
        </aside>

        <div className={styles.panel}>
          <div className={adminStyles.filters}>
            <div className={adminStyles.field}>
              <label htmlFor="wf-name">Nama Workflow</label>
              <input
                id="wf-name"
                type="text"
                className={adminStyles.input}
                value={name}
                onChange={(e) => setName(e.target.value)}
              />
            </div>
            <div className={adminStyles.field}>
              <label htmlFor="wf-desc">Deskripsi</label>
              <input
                id="wf-desc"
                type="text"
                className={adminStyles.input}
                value={description}
                onChange={(e) => setDescription(e.target.value)}
              />
            </div>
            <label className={adminStyles.checkbox}>
              <input
                type="checkbox"
                checked={isActive}
                onChange={(e) => setIsActive(e.target.checked)}
              />
              Aktif (jadwal otomatis)
            </label>
          </div>

          <WorkflowCanvas
            graph={graph}
            selectedNodeId={selectedNodeId}
            nodeStatuses={nodeStatuses}
            onSelectNode={setSelectedNodeId}
            onChangeGraph={setGraph}
          />
        </div>

        <aside className={styles.panel}>
          <h2 className={styles.panelTitle}>Inspektor Node</h2>
          {selectedNode === null ? (
            <p className={styles.muted}>Pilih node pada canvas untuk mengubah label &amp; config.</p>
          ) : (
            <>
              <p className={styles.muted}>
                ID: <code>{selectedNode.id}</code> ({NODE_KIND_LABEL[selectedNode.kind]})
              </p>
              <div className={adminStyles.field}>
                <label htmlFor="wf-node-label">Label Node</label>
                <input
                  id="wf-node-label"
                  type="text"
                  className={adminStyles.input}
                  value={selectedNode.label}
                  onChange={(e) => updateSelectedNodeLabel(e.target.value)}
                />
              </div>
              <div
                className={styles.modeToggle}
                role="group"
                aria-label="Mode editor konfigurasi node"
              >
                <button
                  type="button"
                  aria-pressed={configMode === "form"}
                  className={
                    configMode === "form"
                      ? styles.modeBtn + " " + styles.modeBtnActive
                      : styles.modeBtn
                  }
                  onClick={() => switchConfigMode("form")}
                >
                  Form Terstruktur
                </button>
                <button
                  type="button"
                  aria-pressed={configMode === "json"}
                  className={
                    configMode === "json"
                      ? styles.modeBtn + " " + styles.modeBtnActive
                      : styles.modeBtn
                  }
                  onClick={() => switchConfigMode("json")}
                >
                  JSON Mentah
                </button>
              </div>
              {configMode === "form" ? (
                <WorkflowNodeConfigForm
                  node={selectedNode}
                  allNodes={graph.nodes}
                  onChangeConfig={updateSelectedNodeConfig}
                />
              ) : (
                <div className={adminStyles.field}>
                  <label htmlFor="wf-node-config">Config JSON</label>
                  <textarea
                    id="wf-node-config"
                    className={styles.textarea}
                    value={configDraft}
                    onChange={(e) => setConfigDraft(e.target.value)}
                  />
                </div>
              )}
              <div className={adminStyles.actions}>
                {configMode === "json" ? (
                  <button
                    type="button"
                    className={adminStyles.buttonPrimary}
                    onClick={applyNodeConfigDraft}
                  >
                    Terapkan Config
                  </button>
                ) : null}
                <button type="button" className={adminStyles.button} onClick={deleteSelectedNode}>
                  Hapus Node
                </button>
              </div>
            </>
          )}

          {graph.edges.length > 0 ? (
            <>
              <h2 className={styles.panelTitle}>Koneksi Edge</h2>
              {graph.edges.map((edge) => (
                <div key={edge.id} className={adminStyles.field}>
                  <label htmlFor={"edge-" + edge.id}>
                    {edge.source} → {edge.target}
                  </label>
                  <select
                    id={"edge-" + edge.id}
                    className={adminStyles.select}
                    value={edge.condition_branch}
                    onChange={(e) =>
                      updateEdgeBranch(edge.id, e.target.value as WorkflowEdgeBranch)
                    }
                  >
                    {WORKFLOW_EDGE_BRANCHES.map((br) => (
                      <option key={br} value={br}>
                        {EDGE_BRANCH_LABEL[br] ?? br}
                      </option>
                    ))}
                  </select>
                </div>
              ))}
            </>
          ) : null}
        </aside>
      </div>

      <div className={adminStyles.tableWrap}>
        <table className={adminStyles.table}>
          <thead>
            <tr>
              <th scope="col">Run ID</th>
              <th scope="col">Status</th>
              <th scope="col">Ringkasan</th>
              <th scope="col">Aksi</th>
            </tr>
          </thead>
          <tbody>
            {!loading && runs.length === 0 ? (
              <tr>
                <td colSpan={4}>Belum ada riwayat eksekusi workflow.</td>
              </tr>
            ) : (
              runs.map((run) => (
                <tr key={run.run_id}>
                  <td className={adminStyles.mono}>{run.run_id.slice(0, 8)}</td>
                  <td>
                    <span className={adminStyles.badge}>{run.status}</span>
                  </td>
                  <td>{run.summary || "-"}</td>
                  <td>
                    <div className={adminStyles.actions}>
                      <button
                        type="button"
                        className={adminStyles.button}
                        onClick={() => void inspectRun(run.run_id)}
                      >
                        Lihat Node
                      </button>
                      {run.status === "waiting_approval" ? (
                        <>
                          <button
                            type="button"
                            className={adminStyles.buttonPrimary}
                            disabled={busy}
                            onClick={() => void resumeRun(run.run_id, "approve")}
                          >
                            Setujui
                          </button>
                          <button
                            type="button"
                            className={adminStyles.button}
                            disabled={busy}
                            onClick={() => void resumeRun(run.run_id, "reject")}
                          >
                            Tolak
                          </button>
                        </>
                      ) : null}
                    </div>
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>
      {activeRunDetail !== null ? (
        <div className={adminStyles.tableWrap} aria-label="Inspeksi Output Node Workflow">
          <h2 className={styles.panelTitle}>
            Output Node Run {activeRunDetail.run.run_id.slice(0, 8)} ({activeRunDetail.run.status})
          </h2>
          <table className={adminStyles.table}>
            <thead>
              <tr>
                <th scope="col">Node</th>
                <th scope="col">Jenis</th>
                <th scope="col">Status</th>
                <th scope="col">Output / Error</th>
              </tr>
            </thead>
            <tbody>
              {activeRunDetail.node_runs.map((nr) => (
                <tr key={nr.node_run_id}>
                  <td className={adminStyles.mono}>{nr.node_id}</td>
                  <td>{NODE_KIND_LABEL[nr.node_kind] ?? nr.node_kind}</td>
                  <td>
                    <span className={adminStyles.badge}>{nr.status}</span>
                  </td>
                  <td className={adminStyles.mono}>
                    {(() => {
                      const raw =
                        nr.error_code !== null
                          ? nr.error_code + " · " + JSON.stringify(nr.output_json)
                          : JSON.stringify(nr.output_json);
                      return raw.length > 240 ? raw.slice(0, 240) + "…" : raw;
                    })()}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : null}
      {runsNextCursor !== null ? (
        <div className={adminStyles.actions}>
          <button
            type="button"
            className={adminStyles.button}
            disabled={loading}
            onClick={() => void loadMoreRuns()}
          >
            Muat Lebih Banyak Riwayat
          </button>
        </div>
      ) : null}
    </section>
  );
}
