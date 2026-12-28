import type {
  ApprovalStatus,
  AssetReviewDecision,
  AssetReviewStatus,
  AssetSort,
  AutomationWorkflowKind,
  CitationStatus,
  DurableJobKind,
  DurableJobStatus,
  ErrorCode,
  FeedbackRating,
  FeedbackReasonCode,
  GapStatus,
  GroundingStatus,
  KanbanCardKind,
  KanbanColumn,
  KanbanCommentAuthorKind,
  KanbanEventKind,
  KanbanPriority,
  Role,
  SkillProposalStatus,
  SopSegment,
  SourceType,
  TriageStage,
  VerdictKind,
  WorkflowEdgeBranch,
  WorkflowNodeKind,
  WorkflowNodeStatus,
  WorkflowResumeDecision,
  WorkflowRunStatus,
} from "./wire";

export type {
  ApprovalStatus,
  AssetReviewDecision,
  AssetReviewStatus,
  AssetSort,
  AutomationWorkflowKind,
  CitationStatus,
  DurableJobKind,
  DurableJobStatus,
  ErrorCode,
  FeedbackRating,
  FeedbackReasonCode,
  GapStatus,
  GroundingStatus,
  KanbanCardKind,
  KanbanColumn,
  KanbanCommentAuthorKind,
  KanbanEventKind,
  KanbanPriority,
  Role,
  SkillProposalStatus,
  SopSegment,
  SourceType,
  TriageStage,
  VerdictKind,
  WorkflowEdgeBranch,
  WorkflowNodeKind,
  WorkflowNodeStatus,
  WorkflowResumeDecision,
  WorkflowRunStatus,
};

export type JsonValue =
  | null
  | boolean
  | number
  | string
  | JsonValue[]
  | { [key: string]: JsonValue };

export interface SessionUser {
  userId: string;
  username: string;
  role: Role;
}

export interface TokenResponse {
  access_token: string;
  expires_in: number;
  refresh_token: string;
  user: { user_id: string; username: string; role: Role };
}

export interface MeResponse {
  user_id: string;
  username: string;
  role: Role;
  expires_at: string;
}

export interface CitationHit {
  doc_id: string;
  source_filename: string;
  segment: SopSegment;
  doc_version: number;
  section_heading: string;
  content_sha256: string;
  asset_ids: string[];
}

export interface CitationGap {
  gap_id: string;
  segment: SopSegment;
  occurrence_count: number;
}

/**
 * MessageDto.citations is an analysis envelope; HandoverResponse.citations is a flat array.
 * They are intentionally different types (audit finding K8).
 */
export interface MessageCitationsEnvelope {
  status: CitationStatus;
  hits: CitationHit[];
  gap: CitationGap | null;
  grounding_status?: GroundingStatus;
}

export interface CreateSessionRequest {
  segment?: SopSegment;
}

export interface SessionCreatedResponse {
  session_id: string;
  stage: TriageStage;
  slots: JsonValue;
  created_at: string;
}

export interface SessionSummaryDto {
  session_id: string;
  stage: TriageStage;
  segment: SopSegment | null;
  turn_count: number;
  created_at: string;
  updated_at: string;
  closed_at: string | null;
  title?: string | null;
  symptom_preview?: string | null;
}

export interface SessionListResponse {
  items: SessionSummaryDto[];
  next_cursor: string | null;
}

export interface MessageDto {
  turn_index: number;
  role: string;
  content: string;
  citations: MessageCitationsEnvelope | null;
  created_at: string;
  /** Client-only persistence marker: false while streaming or on aborted/partial turns. */
  persisted?: boolean;
}

export interface SessionDetailResponse {
  session_id: string;
  segment: SopSegment | null;
  stage: TriageStage;
  verdict_kind: VerdictKind | null;
  slots: JsonValue;
  fast_path: boolean;
  closed_at: string | null;
  messages: MessageDto[];
}

export interface MessageRequest {
  content: string;
  log_paste?: string;
}

export interface TurnResponse {
  stage: TriageStage;
  previous_stage: TriageStage;
  fast_path: boolean;
  reply: string;
  citations: CitationHit[];
  verdict_kind: VerdictKind | null;
  done: boolean;
}

export interface CloseSessionResponse {
  session_id: string;
  closed_at: string | null;
  already_closed: boolean;
}

export interface HandoverResponse {
  handover_id: string;
  markdown: string;
  citations: CitationHit[];
}

export interface DocumentSummaryDto {
  doc_id: string;
  source_filename: string;
  segment: SopSegment;
  source_type: SourceType;
  active_version: number;
  latest_ingested_version: number;
  valid_from: string;
  is_archived: boolean;
  chunk_count: number;
  updated_at: string;
}

export interface DocumentListResponse {
  items: DocumentSummaryDto[];
  next_cursor: string | null;
}

export interface SimilarDocumentDto {
  doc_id: string;
  source_filename: string;
  segment: SopSegment;
  doc_version: number;
  valid_from: string;
  score: number;
}

export interface SimilarDocumentResponse {
  items: SimilarDocumentDto[];
}

export interface ConsistencyResponse {
  doc_id: string;
  consistent: boolean;
  registry_version: number;
  vector_version: number | null;
}

export interface ArchiveDocumentResponse {
  doc_id: string;
  archived: boolean;
  points_deactivated: number;
}

export interface AssetListParams {
  reviewStatus?: AssetReviewStatus;
  docId?: string;
  segment?: SopSegment;
  includeArchived?: boolean;
  includeInactiveVersions?: boolean;
  sort?: AssetSort;
  includeDocSummary?: boolean;
  limit?: number;
  cursor?: string;
}

export interface AdminPendingCountsResponse {
  pending_assets_count: number;
  open_gaps_count: number;
}

export interface AssetDocPriorityDto {
  doc_id: string;
  source_filename: string;
  segment: SopSegment;
  doc_version: number;
  pending_count: number;
}

export interface AssetSummaryDto {
  doc_is_archived: boolean;
  is_active_version: boolean;
  asset_id: string;
  doc_id: string;
  doc_version: number;
  mime_type: string;
  content_sha256: string;
  caption: string;
  section_heading: string;
  review_status: AssetReviewStatus;
}

export interface AssetListResponse {
  total_matching: number;
  items: AssetSummaryDto[];
  next_cursor: string | null;
  doc_priority_summary?: AssetDocPriorityDto[];
}

export interface ReviewAssetRequest {
  decision: AssetReviewDecision;
  note?: string;
}

/** UI-side input; the wire body omits note when the reviewer left it empty. */
export interface ReviewAssetDecisionInput {
  decision: AssetReviewDecision;
  note?: string;
}

export interface ReviewAssetResponse {
  asset_id: string;
  review_status: AssetReviewStatus;
  reviewed_at: string | null;
  caption_indexed?: boolean;
}

export interface BulkReviewAssetsResponse {
  decision: AssetReviewDecision;
  total: number;
  applied: number;
  caption_indexed?: number;
  caption_suppressed?: number;
  unchanged: number;
  conflicts: number;
  missing: number;
  skipped_out_of_scope: number;
}

export interface GapSummaryDto {
  gap_id: string;
  session_id: string | null;
  segment: SopSegment;
  query_text: string;
  status: GapStatus;
  occurrence_count: number;
  created_at: string;
  updated_at: string;
}

export interface GapListResponse {
  items: GapSummaryDto[];
  next_cursor: string | null;
}

export interface GapPatchRequest {
  status: GapStatus;
}

export interface GapPatchResponse {
  gap_id: string;
  status: GapStatus;
  updated_at: string;
}

export interface AuditRecordDto {
  seq: number;
  event_type: string;
  actor_user_id: string | null;
  session_id: string | null;
  request_id: string;
  payload: JsonValue;
  recorded_at: string;
  prev_hash: string;
  record_hash: string;
}

export interface AuditListResponse {
  items: AuditRecordDto[];
  next_cursor: string | null;
}

export interface AuditVerifyResponse {
  checked: number;
  first_broken_seq: number | null;
  head_hash: string | null;
}

export interface StageEvent {
  stage: TriageStage;
  previous_stage: TriageStage;
  fast_path: boolean;
  turn_index: number;
}

export interface SlotsEvent {
  slots: JsonValue;
  missing: string[];
}

/** Fixed progress phase of one grounded turn (`event: status`, P2-13 / SPEC-F5 D2). */
export type TurnPhase = "retrieving_sop" | "drafting_answer" | "verifying_grounding";

export interface StatusEvent {
  phase: TurnPhase;
  label: string;
  turn_index: number;
}

export interface TokenEvent {
  delta: string;
}

export interface CitationsEvent {
  status: CitationStatus;
  hits: CitationHit[];
}

export interface NoticeEvent {
  code: string;
  message: string;
}

export interface DoneEvent {
  request_id: string;
  trace_id: string | null;
  stage: TriageStage;
  verdict_kind: VerdictKind | null;
  audit_seq: number | null;
  partial: boolean;
  grounding_status?: GroundingStatus;
}

export interface ErrorEvent {
  code: ErrorCode;
  message: string;
  request_id: string;
}

interface ApiErrorInit {
  status: number;
  code: ErrorCode;
  message: string;
  details?: Record<string, unknown> | undefined;
  requestId?: string | undefined;
}

/**
 * Every non-2xx response becomes one of these. AUDIT_CHAIN_BROKEN is the only 5xx that
 * carries details (spec §5.2), so callers may read them without guessing.
 */
export class ApiError extends Error {
  readonly status: number;
  readonly code: ErrorCode;
  readonly details: Record<string, unknown> | undefined;
  readonly requestId: string | undefined;

  constructor(init: ApiErrorInit) {
    super(init.message);
    this.name = "ApiError";
    this.status = init.status;
    this.code = init.code;
    this.details = init.details;
    this.requestId = init.requestId;
  }
}

export interface ErrorBody {
  code: string;
  message: string;
  request_id?: string;
  details?: Record<string, unknown>;
}

export interface ErrorEnvelope {
  error: ErrorBody;
}

export interface AutomationRunDto {
  run_id: string;
  workflow_kind: AutomationWorkflowKind;
  trigger_source: "manual_admin" | "scheduled_daemon";
  triggered_by: string | null;
  status: "running" | "completed" | "failed";
  items_scanned: number;
  findings_count: number;
  summary: string;
  started_at: string;
  finished_at: string | null;
}

export interface AutomationApprovalDto {
  approval_id: string;
  run_id: string;
  workflow_kind: AutomationWorkflowKind;
  title: string;
  draft_markdown: string;
  draft_sha256: string;
  status: ApprovalStatus;
  reviewed_by: string | null;
  review_note: string | null;
  reviewed_at: string | null;
  created_at: string;
}

export interface TriggerAutomationRunResponse {
  run: AutomationRunDto;
  approval: AutomationApprovalDto | null;
}

export interface AutomationRunListResponse {
  items: AutomationRunDto[];
  next_cursor: string | null;
}

export interface AutomationApprovalListResponse {
  items: AutomationApprovalDto[];
  next_cursor: string | null;
}

export interface SkillProposalDto {
  proposal_id: string;
  run_id: string;
  segment: SopSegment;
  target_path: string;
  branch_name: string;
  pr_url: string | null;
  diff_summary: string;
  proposed_content_sha256: string;
  benchmark_passed: boolean;
  benchmark_report_sha256: string | null;
  status: SkillProposalStatus;
  reviewed_by: string | null;
  review_note: string | null;
  reviewed_at: string | null;
  created_at: string;
}

export interface SkillProposalListResponse {
  items: SkillProposalDto[];
  next_cursor: string | null;
}

export interface MemoryHealthReportDto {
  backend: string;
  sidecar_configured: boolean;
  sidecar_reachable: boolean;
  active_edges: number;
  invalidated_edges: number;
  total_episodes: number;
}

export interface TemporalEpisodeDto {
  episode_id: string;
  episode_kind: string;
  segment: SopSegment;
  role_acl: "all_office" | "admin_only";
  source_ref: string;
  summary: string;
  valid_at: string;
  created_at: string;
  sidecar_synced: boolean;
  content_sha256: string;
}

export interface TemporalEpisodeListResponse {
  items: TemporalEpisodeDto[];
  next_cursor: string | null;
}

export interface FeedbackDto {
  feedback_id: string;
  session_id: string;
  turn_index: number;
  user_id: string;
  rating: FeedbackRating;
  reason_code: FeedbackReasonCode | null;
  note: string | null;
  created_at: string;
  updated_at: string;
}

export interface SubmitFeedbackRequest {
  turn_index: number;
  rating: FeedbackRating;
  reason_code?: FeedbackReasonCode;
  note?: string;
}

export interface SessionFeedbackResponse {
  items: FeedbackDto[];
}

export interface AdminFeedbackResponse {
  items: FeedbackDto[];
  next_cursor: string | null;
}

export interface DurableJobDto {
  job_id: string;
  job_kind: DurableJobKind;
  idempotency_key: string;
  payload: JsonValue;
  status: DurableJobStatus;
  priority: number;
  attempts: number;
  max_attempts: number;
  run_after: string;
  leased_by: string | null;
  lease_expires_at: string | null;
  last_error_code: string | null;
  created_at: string;
  updated_at: string;
  finished_at: string | null;
}

export interface DurableJobListResponse {
  items: DurableJobDto[];
  next_cursor: string | null;
}

export interface WorkflowNodePositionDto {
  x: number;
  y: number;
}

export interface WorkflowNodeDto {
  id: string;
  kind: WorkflowNodeKind;
  label: string;
  position: WorkflowNodePositionDto;
  config: Record<string, JsonValue>;
}

export interface WorkflowEdgeDto {
  id: string;
  source: string;
  target: string;
  condition_branch: WorkflowEdgeBranch;
}

export interface WorkflowGraphDto {
  nodes: WorkflowNodeDto[];
  edges: WorkflowEdgeDto[];
}

export interface WorkflowDto {
  workflow_id: string;
  name: string;
  description: string;
  is_active: boolean;
  trigger_kind: WorkflowNodeKind;
  schedule_interval_secs: number | null;
  graph: WorkflowGraphDto;
  version: number;
  created_by: string | null;
  updated_by: string | null;
  created_at: string;
  updated_at: string;
  archived_at: string | null;
}

export interface WorkflowListResponse {
  items: WorkflowDto[];
  next_cursor: string | null;
}

export interface WorkflowRunDto {
  run_id: string;
  workflow_id: string;
  workflow_version: number;
  graph_snapshot: WorkflowGraphDto;
  trigger_source: "manual_admin" | "scheduled_daemon" | "kanban_resume";
  status: WorkflowRunStatus;
  triggered_by: string | null;
  durable_job_id: string | null;
  paused_node_id: string | null;
  summary: string;
  error_code: string | null;
  started_at: string | null;
  finished_at: string | null;
  created_at: string;
  updated_at: string;
}

export interface WorkflowNodeRunDto {
  node_run_id: string;
  run_id: string;
  node_id: string;
  node_kind: WorkflowNodeKind;
  status: WorkflowNodeStatus;
  output_json: JsonValue;
  error_code: string | null;
  started_at: string | null;
  finished_at: string | null;
}

export interface WorkflowRunDetailDto {
  run: WorkflowRunDto;
  node_runs: WorkflowNodeRunDto[];
}

export interface WorkflowRunListResponse {
  items: WorkflowRunDto[];
  next_cursor: string | null;
}

export interface SaveWorkflowRequest {
  name: string;
  description: string;
  is_active: boolean;
  graph: WorkflowGraphDto;
}

export interface UpdateWorkflowRequest extends SaveWorkflowRequest {
  expected_version: number;
}

export interface KanbanCardDto {
  card_id: string;
  title: string;
  description: string;
  column_status: KanbanColumn;
  position: number;
  priority: KanbanPriority;
  card_kind: KanbanCardKind;
  workflow_id: string | null;
  workflow_run_id: string | null;
  workflow_node_id: string | null;
  linked_gap_id: string | null;
  linked_job_id: string | null;
  assignee_user_id: string | null;
  created_by: string | null;
  review_note: string | null;
  labels: string[];
  due_at: string | null;
  chat_session_id: string | null;
  archived_at: string | null;
  created_at: string;
  updated_at: string;
}

export interface KanbanCardListResponse {
  items: KanbanCardDto[];
  next_cursor: string | null;
}

export interface KanbanDraft {
  title: string;
  description: string;
  priority: KanbanPriority;
  card_kind: "manual" | "workflow_task" | "sop_gap";
  labels: string[];
  checklist_items: string[];
  advisory_note: string;
}

export interface CreateKanbanCardRequest {
  title: string;
  description?: string;
  column_status?: KanbanColumn;
  priority?: KanbanPriority;
  card_kind?: KanbanCardKind;
  labels?: string[];
}

export interface MoveKanbanCardRequest {
  target_column: KanbanColumn;
  position?: number;
  review_note?: string;
}

export interface UpdateKanbanCardRequest {
  title?: string;
  description?: string;
  priority?: KanbanPriority;
  labels?: string[];
  due_at?: string | null;
  chat_session_id?: string | null;
}

export interface InvestigateKanbanCardResponse {
  card: KanbanCardDto;
  citation_count: number;
  summary: string;
  used_llm: boolean;
}

export interface KanbanCommentDto {
  comment_id: string;
  card_id: string;
  author_user_id: string | null;
  author_kind: KanbanCommentAuthorKind;
  body: string;
  created_at: string;
}

export interface KanbanCommentListResponse {
  items: KanbanCommentDto[];
}

export interface CreateKanbanCommentRequest {
  body: string;
}

export interface KanbanChecklistItemDto {
  item_id: string;
  card_id: string;
  text: string;
  done: boolean;
  position: number;
  created_at: string;
  updated_at: string;
}

export interface KanbanChecklistListResponse {
  items: KanbanChecklistItemDto[];
}

export interface CreateKanbanChecklistItemRequest {
  text: string;
  position?: number;
}

export interface UpdateKanbanChecklistItemRequest {
  text?: string;
  done?: boolean;
  position?: number;
}

export interface KanbanUpdateEvent {
  event_kind: KanbanEventKind | string;
  card_id: string;
  column_status: KanbanColumn | string;
  at: string;
}
