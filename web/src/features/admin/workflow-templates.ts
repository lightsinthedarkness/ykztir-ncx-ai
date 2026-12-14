import type { JsonValue, WorkflowGraphDto, WorkflowNodeKind } from "../../lib/api/types";

export const EDGE_BRANCH_LABEL: Record<string, string> = {
  always: "always (selalu saat sukses)",
  true: "true (kondisi terpenuhi)",
  false: "false (kondisi tidak terpenuhi)",
  on_error: "on_error (fallback saat gagal)",
};

export type ConfigFieldSpec =
  | {
      key: string;
      label: string;
      type: "text" | "url" | "textarea";
      placeholder?: string;
      required?: boolean;
      maxLength?: number;
      hint?: string;
    }
  | {
      key: string;
      label: string;
      type: "number";
      min: number;
      max: number;
      defaultValue: number;
      hint?: string;
    }
  | {
      key: string;
      label: string;
      type: "select";
      options: ReadonlyArray<{ value: string; label: string }>;
      allowEmpty?: boolean;
      emptyLabel?: string;
    }
  | {
      key: string;
      label: string;
      type: "node_ref";
      required?: boolean;
    }
  | {
      key: string;
      label: string;
      type: "compare_value";
      hint?: string;
    };

const PRIORITY_OPTIONS = [
  { value: "low", label: "Low" },
  { value: "medium", label: "Medium" },
  { value: "high", label: "High" },
  { value: "urgent", label: "Urgent" },
] as const;

const SEGMENT_OPTIONS = [
  { value: "EBIS", label: "EBIS" },
  { value: "RETAIL", label: "RETAIL" },
  { value: "WIBS", label: "WIBS" },
  { value: "GENERAL", label: "GENERAL" },
] as const;

const CONDITION_OPERATOR_OPTIONS = [
  { value: "eq", label: "eq (sama dengan)" },
  { value: "neq", label: "neq (tidak sama)" },
  { value: "gt", label: "gt (lebih besar)" },
  { value: "gte", label: "gte (lebih besar / sama)" },
  { value: "lt", label: "lt (lebih kecil)" },
  { value: "lte", label: "lte (lebih kecil / sama)" },
  { value: "contains", label: "contains (mengandung teks)" },
  { value: "non_empty", label: "non_empty (tidak kosong)" },
] as const;

const KANBAN_COLUMN_OPTIONS = [
  { value: "backlog", label: "Backlog" },
  { value: "in_progress", label: "In Progress" },
  { value: "awaiting_approval", label: "Awaiting Approval" },
  { value: "blocked_failed", label: "Blocked / Failed" },
] as const;

const KANBAN_KIND_OPTIONS = [
  { value: "workflow_task", label: "Workflow Task" },
  { value: "sop_gap", label: "SOP Gap" },
  { value: "manual", label: "Manual" },
] as const;

const MAX_RETRIES_FIELD: ConfigFieldSpec = {
  key: "max_retries",
  label: "Maks Retry (0–3)",
  type: "number",
  min: 0,
  max: 3,
  defaultValue: 0,
  hint: "Hanya mengulang error sementara (timeout / dependency unavailable).",
};

export const NODE_CONFIG_SCHEMAS: Record<WorkflowNodeKind, ReadonlyArray<ConfigFieldSpec>> = {
  manual_trigger: [],
  schedule_trigger: [
    {
      key: "interval_secs",
      label: "Interval Jadwal (detik)",
      type: "number",
      min: 300,
      max: 604800,
      defaultValue: 3600,
      hint: "Rentang 300 dtk (5 mnt) hingga 604800 dtk (7 hari).",
    },
  ],
  sop_freshness_audit: [
    {
      key: "stale_days",
      label: "Batas Usang SOP (hari)",
      type: "number",
      min: 1,
      max: 3650,
      defaultValue: 180,
      hint: "SOP lebih tua dari jumlah hari ini ditandai perlu review.",
    },
    MAX_RETRIES_FIELD,
  ],
  knowledge_consistency_sync: [MAX_RETRIES_FIELD],
  periodic_triage_report_draft: [MAX_RETRIES_FIELD],
  condition_branch: [
    { key: "source_node_id", label: "Node Sumber (Upstream)", type: "node_ref", required: true },
    {
      key: "field_path",
      label: "Field Path Output",
      type: "text",
      placeholder: "findings_count",
      required: true,
      maxLength: 128,
      hint: "1–4 segmen dipisah titik (contoh: findings_count atau citation_count).",
    },
    { key: "operator", label: "Operator Kondisi", type: "select", options: CONDITION_OPERATOR_OPTIONS },
    {
      key: "compare_value",
      label: "Nilai Pembanding",
      type: "compare_value",
      hint: "Angka, boolean (true/false), atau teks. Diabaikan saat operator non_empty.",
    },
  ],
  local_ai_summarize: [
    { key: "source_node_id", label: "Node Sumber (Upstream)", type: "node_ref", required: true },
    {
      key: "instruction",
      label: "Instruksi Ringkasan AI",
      type: "textarea",
      placeholder: "Ringkas temuan otomasi SOP berikut secara singkat.",
      required: true,
      maxLength: 1000,
    },
    {
      key: "max_tokens",
      label: "Maks Token Output",
      type: "number",
      min: 64,
      max: 1024,
      defaultValue: 512,
      hint: "Rentang 64–1024 token (model lokal, advisory-only).",
    },
    MAX_RETRIES_FIELD,
  ],
  rag_sop_investigate: [
    {
      key: "query",
      label: "Query Investigasi SOP",
      type: "text",
      placeholder: "{{summary}} atau kode error NCX",
      required: true,
      maxLength: 500,
      hint: "Mendukung template {{summary}}, {{run_id}}, {{nodes.<id>.<field>}}.",
    },
    {
      key: "segment",
      label: "Filter Segmen SOP",
      type: "select",
      options: SEGMENT_OPTIONS,
      allowEmpty: true,
      emptyLabel: "Semua Segmen",
    },
    {
      key: "top_k",
      label: "Jumlah Referensi (top_k)",
      type: "number",
      min: 1,
      max: 10,
      defaultValue: 5,
    },
    { key: "source_node_id", label: "Node Sumber (Opsional)", type: "node_ref" },
    MAX_RETRIES_FIELD,
  ],
  human_approval_gate: [
    {
      key: "title",
      label: "Judul Kartu Approval",
      type: "text",
      placeholder: "Persetujuan Admin SOP",
      required: true,
      maxLength: 200,
    },
    {
      key: "description",
      label: "Deskripsi Approval",
      type: "textarea",
      placeholder: "{{summary}}",
      maxLength: 2000,
    },
    { key: "priority", label: "Prioritas", type: "select", options: PRIORITY_OPTIONS },
    { key: "source_node_id", label: "Node Sumber (Opsional)", type: "node_ref" },
  ],
  create_kanban_card: [
    {
      key: "title",
      label: "Judul Kartu Kanban",
      type: "text",
      placeholder: "Tindak Lanjut Workflow",
      required: true,
      maxLength: 200,
    },
    {
      key: "description",
      label: "Deskripsi Kartu",
      type: "textarea",
      placeholder: "{{summary}}",
      maxLength: 2000,
    },
    { key: "column_status", label: "Kolom Awal", type: "select", options: KANBAN_COLUMN_OPTIONS },
    { key: "priority", label: "Prioritas", type: "select", options: PRIORITY_OPTIONS },
    { key: "card_kind", label: "Jenis Kartu", type: "select", options: KANBAN_KIND_OPTIONS },
    { key: "source_node_id", label: "Node Sumber (Opsional)", type: "node_ref" },
  ],
  internal_webhook: [
    {
      key: "url",
      label: "URL Webhook Internal",
      type: "url",
      placeholder: "Endpoint internal allowlist (skema http/https)",
      required: true,
      maxLength: 500,
      hint: "Wajib masuk TRIAGE_WORKFLOW_WEBHOOK_ALLOWLIST (tanpa kredensial di URL).",
    },
    { key: "source_node_id", label: "Node Sumber (Opsional)", type: "node_ref" },
    MAX_RETRIES_FIELD,
  ],
};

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
