import type { JsonValue, WorkflowGraphDto, WorkflowNodeKind } from "../../lib/api/types";

export const NODE_KIND_LABEL: Record<WorkflowNodeKind, string> = {
  manual_trigger: "Trigger Manual",
  schedule_trigger: "Trigger Jadwal",
  sop_freshness_audit: "Audit Kesegaran SOP",
  knowledge_consistency_sync: "Sinkron Konsistensi",
  periodic_triage_report_draft: "Draft Laporan Triage",
  condition_branch: "Kondisi (IF/ELSE)",
  local_ai_summarize: "Ringkasan AI Lokal",
  rag_sop_investigate: "Investigasi SOP RAG",
  human_approval_gate: "Gerbang Approval",
  create_kanban_card: "Buat Kartu Kanban",
  internal_webhook: "Webhook Internal",
};

export function defaultConfigFor(
  kind: WorkflowNodeKind,
  prevNodeId: string | null,
): Record<string, JsonValue> {
  switch (kind) {
    case "schedule_trigger":
      return { interval_secs: 3600 };
    case "sop_freshness_audit":
      return { stale_days: 180 };
    case "condition_branch":
      return {
        source_node_id: prevNodeId ?? "n_trig",
        field_path: "findings_count",
        operator: "gte",
        compare_value: 0,
      };
    case "local_ai_summarize":
      return {
        source_node_id: prevNodeId ?? "n_trig",
        instruction: "Ringkas temuan otomasi SOP berikut secara singkat.",
        max_tokens: 256,
      };
    case "rag_sop_investigate":
      return {
        query: "{{summary}}",
        top_k: 5,
      };
    case "human_approval_gate":
      return {
        title: "Persetujuan Admin SOP",
        description: "{{summary}}",
        priority: "high",
      };
    case "create_kanban_card":
      return {
        title: "Tindak Lanjut Workflow",
        description: "{{summary}}",
        column_status: "backlog",
        priority: "medium",
        card_kind: "workflow_task",
      };
    case "internal_webhook":
      return { url: "" };
    default:
      return {};
  }
}

export function templateAuditApprovalKanban(): {
  name: string;
  description: string;
  graph: WorkflowGraphDto;
} {
  return {
    name: "Audit SOP -> Approval -> Kanban",
    description:
      "Audit kesegaran SOP, tahan untuk persetujuan admin, lalu buat kartu tindak lanjut.",
    graph: {
      nodes: [
        {
          id: "n_trig",
          kind: "manual_trigger",
          label: "Trigger Manual",
          position: { x: 40, y: 80 },
          config: {},
        },
        {
          id: "n_audit",
          kind: "sop_freshness_audit",
          label: "Audit Kesegaran SOP",
          position: { x: 260, y: 80 },
          config: { stale_days: 180 },
        },
        {
          id: "n_gate",
          kind: "human_approval_gate",
          label: "Approval Admin SOP",
          position: { x: 500, y: 80 },
          config: { title: "Review Hasil Audit SOP", description: "{{summary}}", priority: "high" },
        },
        {
          id: "n_card",
          kind: "create_kanban_card",
          label: "Buat Kartu Tindak Lanjut",
          position: { x: 740, y: 80 },
          config: {
            title: "Tindak Lanjut Audit SOP",
            description: "{{summary}}",
            column_status: "backlog",
            priority: "medium",
            card_kind: "workflow_task",
          },
        },
      ],
      edges: [
        { id: "e1", source: "n_trig", target: "n_audit", condition_branch: "always" },
        { id: "e2", source: "n_audit", target: "n_gate", condition_branch: "always" },
        { id: "e3", source: "n_gate", target: "n_card", condition_branch: "always" },
      ],
    },
  };
}

export function nextUniqueNodeId(
  kind: WorkflowNodeKind,
  existingIds: ReadonlySet<string>,
  seqRef: { current: number },
): string {
  const prefix = "n_" + kind.slice(0, 6) + "_";
  let candidate = "";
  do {
    seqRef.current += 1;
    candidate = prefix + String(seqRef.current);
  } while (existingIds.has(candidate));
  return candidate;
}

export function nextUniqueEdgeId(
  existingIds: ReadonlySet<string>,
  seqRef: { current: number },
): string {
  let candidate = "";
  do {
    seqRef.current += 1;
    candidate = "e_" + String(seqRef.current);
  } while (existingIds.has(candidate));
  return candidate;
}

export function templateReportKanban(): {
  name: string;
  description: string;
  graph: WorkflowGraphDto;
} {
  return {
    name: "Laporan Periodik -> Kanban",
    description: "Susun draft laporan triage terjadwal lalu kirim tugas review ke papan Kanban.",
    graph: {
      nodes: [
        {
          id: "n_sched",
          kind: "schedule_trigger",
          label: "Jadwal Harian",
          position: { x: 40, y: 80 },
          config: { interval_secs: 86400 },
        },
        {
          id: "n_rep",
          kind: "periodic_triage_report_draft",
          label: "Draft Laporan Triage",
          position: { x: 280, y: 80 },
          config: {},
        },
        {
          id: "n_card",
          kind: "create_kanban_card",
          label: "Kartu Review Laporan",
          position: { x: 540, y: 80 },
          config: {
            title: "Review Laporan Triage Periodik",
            description: "{{summary}}",
            column_status: "backlog",
            priority: "medium",
            card_kind: "workflow_task",
          },
        },
      ],
      edges: [
        { id: "e1", source: "n_sched", target: "n_rep", condition_branch: "always" },
        { id: "e2", source: "n_rep", target: "n_card", condition_branch: "always" },
      ],
    },
  };
}
