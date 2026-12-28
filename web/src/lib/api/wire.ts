/**
 * Wire literals from SPEC §0.2. These arrays are the runtime source of truth: the union
 * types are derived from them, so a typo cannot drift between the type and the wire.
 * Nothing here is normalised for display - labels live in the components.
 */

export const SOP_SEGMENTS = ["EBIS", "RETAIL", "WIBS", "GENERAL"] as const;
export const SOURCE_TYPES = ["sop", "domain_pack"] as const;
export const TRIAGE_STAGES = ["INTERVIEW", "ANALYZE", "CONFIRM", "VERDICT"] as const;
export const VERDICT_KINDS = ["grounded", "no_sop_match"] as const;
export const CITATION_STATUSES = ["matched", "no_sop_match", "none"] as const;
export const GROUNDING_STATUSES = ["verified", "unverified", "not_evaluated"] as const;
export const GAP_STATUSES = ["open", "triaged", "resolved", "dismissed"] as const;
export const ASSET_REVIEW_DECISIONS = ["approved", "rejected"] as const;
export const ASSET_REVIEW_STATUSES = ["pending_review", "approved", "rejected"] as const;
export const ASSET_SORTS = ["default", "priority"] as const;
export const AUTOMATION_WORKFLOWS = [
  "sop_freshness_audit",
  "knowledge_consistency_sync",
  "periodic_triage_report_draft",
] as const;
export const APPROVAL_STATUSES = ["pending", "approved", "rejected"] as const;
export const SKILL_PROPOSAL_STATUSES = [
  "pending_benchmark",
  "pending_approval",
  "approved",
  "rejected",
] as const;
export const ROLES = ["user_kantor", "admin_sop"] as const;
export const FEEDBACK_RATINGS = ["helpful", "unhelpful"] as const;
export const FEEDBACK_REASON_CODES = [
  "inaccurate",
  "incomplete",
  "wrong_sop",
  "unsafe_or_off_topic",
  "other",
] as const;
export const DURABLE_JOB_KINDS = [
  "sop_freshness_audit",
  "knowledge_consistency_sync",
  "periodic_triage_report_draft",
  "hermes_eval_cycle",
  "workflow_run",
] as const;
export const DURABLE_JOB_STATUSES = [
  "queued",
  "running",
  "completed",
  "dead_letter",
] as const;

export const KANBAN_COLUMNS = [
  "backlog",
  "in_progress",
  "awaiting_approval",
  "blocked_failed",
  "done",
] as const;
export const KANBAN_PRIORITIES = ["low", "medium", "high", "urgent"] as const;
export const KANBAN_CARD_KINDS = [
  "workflow_task",
  "sop_gap",
  "approval",
  "dead_letter",
  "manual",
] as const;
export const KANBAN_COMMENT_AUTHOR_KINDS = ["human", "ai", "system"] as const;
export const KANBAN_EVENT_KINDS = [
  "card_created",
  "card_updated",
  "card_moved",
  "card_archived",
  "card_investigated",
  "comment_added",
  "checklist_updated",
] as const;
export const WORKFLOW_NODE_KINDS = [
  "manual_trigger",
  "schedule_trigger",
  "sop_freshness_audit",
  "knowledge_consistency_sync",
  "periodic_triage_report_draft",
  "condition_branch",
  "local_ai_summarize",
  "rag_sop_investigate",
  "human_approval_gate",
  "create_kanban_card",
  "internal_webhook",
] as const;
export const WORKFLOW_EDGE_BRANCHES = ["always", "true", "false", "on_error"] as const;
export const WORKFLOW_RUN_STATUSES = [
  "queued",
  "running",
  "waiting_approval",
  "completed",
  "failed",
  "rejected",
] as const;
export const WORKFLOW_NODE_STATUSES = [
  "pending",
  "running",
  "waiting_approval",
  "completed",
  "skipped",
  "failed",
] as const;
export const WORKFLOW_RESUME_DECISIONS = ["approve", "reject"] as const;

/** All 43 error codes from the backend taxonomy (error.rs). */
export const ERROR_CODES = [
  "INVALID_ARGUMENT",
  "INVALID_CREDENTIALS",
  "UNAUTHORIZED",
  "INVALID_REFRESH_TOKEN",
  "REFRESH_REUSE_DETECTED",
  "FORBIDDEN",
  "SESSION_NOT_FOUND",
  "DOCUMENT_NOT_FOUND",
  "ASSET_NOT_FOUND",
  "GAP_NOT_FOUND",
  "STAGE_CONFLICT",
  "STALE_VERSION_REJECTED",
  "SCHEMA_MISMATCH",
  "REVIEW_CONFLICT",
  "SLOT_INCOMPLETE",
  "STAGE_STALLED",
  "LOOP_BUDGET_EXHAUSTED",
  "NO_PROGRESS",
  "SESSION_TOKEN_BUDGET_EXHAUSTED",
  "ACCOUNT_LOCKED",
  "SESSION_LIMIT",
  "RATE_LIMITED",
  "PAYLOAD_TOO_LARGE",
  "ASSET_STORAGE_UNSUPPORTED",
  "DEPENDENCY_UNAVAILABLE",
  "MODEL_UNAVAILABLE",
  "PROVIDER_FALLBACK_EXHAUSTED",
  "TURN_TIMEOUT",
  "AUDIT_CHAIN_BROKEN",
  "TOOL_NOT_ALLOWED",
  "TOOL_VALIDATION_FAILED",
  "CONFIG_INVALID",
  "SOUL_INTEGRITY_MISMATCH",
  "PROPOSAL_NOT_FOUND",
  "PROPOSAL_REVIEW_CONFLICT",
  "PROPOSAL_BENCHMARK_REQUIRED",
  "PROPOSAL_TARGET_FORBIDDEN",
  "APPROVAL_NOT_FOUND",
  "JOB_NOT_FOUND",
  "WORKFLOW_NOT_FOUND",
  "WORKFLOW_RUN_NOT_FOUND",
  "KANBAN_CARD_NOT_FOUND",
  "INTERNAL",
] as const;

export type SopSegment = (typeof SOP_SEGMENTS)[number];
export type SourceType = (typeof SOURCE_TYPES)[number];
export type TriageStage = (typeof TRIAGE_STAGES)[number];
export type VerdictKind = (typeof VERDICT_KINDS)[number];
export type CitationStatus = (typeof CITATION_STATUSES)[number];
export type GroundingStatus = (typeof GROUNDING_STATUSES)[number];
export type GapStatus = (typeof GAP_STATUSES)[number];
export type AssetReviewDecision = (typeof ASSET_REVIEW_DECISIONS)[number];
export type AssetReviewStatus = (typeof ASSET_REVIEW_STATUSES)[number];
export type AssetSort = (typeof ASSET_SORTS)[number];
export type AutomationWorkflowKind = (typeof AUTOMATION_WORKFLOWS)[number];
export type ApprovalStatus = (typeof APPROVAL_STATUSES)[number];
export type SkillProposalStatus = (typeof SKILL_PROPOSAL_STATUSES)[number];
export type Role = (typeof ROLES)[number];
export type FeedbackRating = (typeof FEEDBACK_RATINGS)[number];
export type FeedbackReasonCode = (typeof FEEDBACK_REASON_CODES)[number];
export type DurableJobKind = (typeof DURABLE_JOB_KINDS)[number];
export type DurableJobStatus = (typeof DURABLE_JOB_STATUSES)[number];
export type KanbanColumn = (typeof KANBAN_COLUMNS)[number];
export type KanbanPriority = (typeof KANBAN_PRIORITIES)[number];
export type KanbanCardKind = (typeof KANBAN_CARD_KINDS)[number];
export type KanbanCommentAuthorKind = (typeof KANBAN_COMMENT_AUTHOR_KINDS)[number];
export type KanbanEventKind = (typeof KANBAN_EVENT_KINDS)[number];
export type WorkflowNodeKind = (typeof WORKFLOW_NODE_KINDS)[number];
export type WorkflowEdgeBranch = (typeof WORKFLOW_EDGE_BRANCHES)[number];
export type WorkflowRunStatus = (typeof WORKFLOW_RUN_STATUSES)[number];
export type WorkflowNodeStatus = (typeof WORKFLOW_NODE_STATUSES)[number];
export type WorkflowResumeDecision = (typeof WORKFLOW_RESUME_DECISIONS)[number];
export type ErrorCode = (typeof ERROR_CODES)[number];

/** Narrows an arbitrary backend string to a known code without widening the union. */
export function isErrorCode(value: string): value is ErrorCode {
  return (ERROR_CODES as readonly string[]).includes(value);
}
