import { authFetch, parseErrorEnvelope } from "./auth-fetch";
import type {
  AdminFeedbackResponse,
  ApprovalStatus,
  ArchiveDocumentResponse,
  AssetListResponse,
  AssetReviewDecision,
  AssetReviewStatus,
  AuditListResponse,
  AuditVerifyResponse,
  AutomationApprovalDto,
  AutomationApprovalListResponse,
  AutomationRunListResponse,
  AutomationWorkflowKind,
  CloseSessionResponse,
  ConsistencyResponse,
  CreateKanbanCardRequest,
  DocumentListResponse,
  DurableJobDto,
  DurableJobKind,
  DurableJobListResponse,
  DurableJobStatus,
  FeedbackDto,
  FeedbackRating,
  GapListResponse,
  GapPatchResponse,
  GapStatus,
  HandoverResponse,
  UpdateKanbanCardRequest,
  InvestigateKanbanCardResponse,
  KanbanCardDto,
  KanbanCardKind,
  KanbanCardListResponse,
  KanbanColumn,
  KanbanPriority,
  MeResponse,
  MemoryHealthReportDto,
  MoveKanbanCardRequest,
  ReviewAssetDecisionInput,
  ReviewAssetResponse,
  SaveWorkflowRequest,
  SessionCreatedResponse,
  SessionDetailResponse,
  SessionFeedbackResponse,
  SessionListResponse,
  SimilarDocumentResponse,
  SkillProposalDto,
  SkillProposalListResponse,
  SkillProposalStatus,
  SopSegment,
  SourceType,
  SubmitFeedbackRequest,
  TemporalEpisodeListResponse,
  TokenResponse,
  TriggerAutomationRunResponse,
  UpdateWorkflowRequest,
  WorkflowDto,
  WorkflowListResponse,
  WorkflowResumeDecision,
  WorkflowRunDetailDto,
  WorkflowRunListResponse,
  WorkflowRunStatus,
} from "./types";

type QueryValue = string | number | boolean | undefined;

function withQuery(path: string, params: Record<string, QueryValue>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value === undefined || value === false || value === "") {
      continue;
    }
    search.set(key, String(value));
  }
  const query = search.toString();
  return query.length > 0 ? path + "?" + query : path;
}

function jsonInit(method: string, payload: unknown): RequestInit {
  return {
    method,
    headers: { "Content-Type": "application/json", Accept: "application/json" },
    body: JSON.stringify(payload),
  };
}

async function requestJson<T>(path: string, init: RequestInit = {}): Promise<T> {
  const response = await authFetch(path, init);
  if (!response.ok) {
    throw await parseErrorEnvelope(response);
  }
  if (response.status === 204) {
    return undefined as T;
  }
  return (await response.json()) as T;
}

export const api = {
  login(username: string, password: string): Promise<TokenResponse> {
    return requestJson<TokenResponse>(
      "/api/v1/auth/login",
      jsonInit("POST", { username, password }),
    );
  },

  refresh(refreshToken: string): Promise<TokenResponse> {
    return requestJson<TokenResponse>(
      "/api/v1/auth/refresh",
      jsonInit("POST", { refresh_token: refreshToken }),
    );
  },

  logout(refreshToken?: string): Promise<void> {
    const payload = refreshToken === undefined ? {} : { refresh_token: refreshToken };
    return requestJson<void>("/api/v1/auth/logout", jsonInit("POST", payload));
  },

  me(): Promise<MeResponse> {
    return requestJson<MeResponse>("/api/v1/auth/me", {
      headers: { Accept: "application/json" },
    });
  },

  createSession(segment?: SopSegment): Promise<SessionCreatedResponse> {
    const payload = segment === undefined ? {} : { segment };
    return requestJson<SessionCreatedResponse>(
      "/api/v1/sessions",
      jsonInit("POST", payload),
    );
  },

  listSessions(params: {
    limit?: number;
    cursor?: string;
    includeClosed?: boolean;
  } = {}): Promise<SessionListResponse> {
    return requestJson<SessionListResponse>(
      withQuery("/api/v1/sessions", {
        limit: params.limit,
        cursor: params.cursor,
        include_closed: params.includeClosed === true ? true : undefined,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  getSession(sessionId: string, afterTurn?: number): Promise<SessionDetailResponse> {
    return requestJson<SessionDetailResponse>(
      withQuery("/api/v1/sessions/" + encodeURIComponent(sessionId), {
        after_turn: afterTurn,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  closeSession(sessionId: string): Promise<CloseSessionResponse> {
    return requestJson<CloseSessionResponse>(
      "/api/v1/sessions/" + encodeURIComponent(sessionId) + "/close",
      { method: "POST", headers: { Accept: "application/json" } },
    );
  },

  createHandover(sessionId: string): Promise<HandoverResponse> {
    return requestJson<HandoverResponse>(
      "/api/v1/sessions/" + encodeURIComponent(sessionId) + "/handover",
      { method: "POST", headers: { Accept: "application/json" } },
    );
  },

  listDocuments(params: {
    segment?: SopSegment;
    sourceType?: SourceType;
    q?: string;
    includeArchived?: boolean;
    limit?: number;
    cursor?: string;
  } = {}): Promise<DocumentListResponse> {
    return requestJson<DocumentListResponse>(
      withQuery("/api/v1/admin/documents", {
        segment: params.segment,
        source_type: params.sourceType,
        q: params.q,
        include_archived: params.includeArchived === true ? true : undefined,
        limit: params.limit,
        cursor: params.cursor,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  similarDocuments(params: {
    title: string;
    segment?: SopSegment;
    limit?: number;
  }): Promise<SimilarDocumentResponse> {
    return requestJson<SimilarDocumentResponse>(
      withQuery("/api/v1/admin/documents/similar", {
        title: params.title,
        segment: params.segment,
        limit: params.limit,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  documentConsistency(docId: string): Promise<ConsistencyResponse> {
    return requestJson<ConsistencyResponse>(
      "/api/v1/admin/documents/" + encodeURIComponent(docId) + "/consistency",
      { headers: { Accept: "application/json" } },
    );
  },

  archiveDocument(docId: string): Promise<ArchiveDocumentResponse> {
    return requestJson<ArchiveDocumentResponse>(
      "/api/v1/admin/documents/" + encodeURIComponent(docId) + "/archive",
      { method: "POST", headers: { Accept: "application/json" } },
    );
  },

  listAssets(params: {
    reviewStatus?: AssetReviewStatus;
    docId?: string;
    limit?: number;
    cursor?: string;
  } = {}): Promise<AssetListResponse> {
    return requestJson<AssetListResponse>(
      withQuery("/api/v1/admin/assets", {
        review_status: params.reviewStatus,
        doc_id: params.docId,
        limit: params.limit,
        cursor: params.cursor,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  reviewAsset(
    assetId: string,
    input: ReviewAssetDecisionInput,
  ): Promise<ReviewAssetResponse> {
    const note = input.note?.trim() ?? "";
    const payload =
      note.length === 0
        ? { decision: input.decision }
        : { decision: input.decision, note };
    return requestJson<ReviewAssetResponse>(
      "/api/v1/admin/assets/" + encodeURIComponent(assetId) + "/review",
      jsonInit("POST", payload),
    );
  },

  listGaps(params: {
    status?: GapStatus;
    segment?: SopSegment;
    limit?: number;
    cursor?: string;
  } = {}): Promise<GapListResponse> {
    return requestJson<GapListResponse>(
      withQuery("/api/v1/admin/gaps", {
        status: params.status,
        segment: params.segment,
        limit: params.limit,
        cursor: params.cursor,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  updateGap(gapId: string, status: GapStatus): Promise<GapPatchResponse> {
    return requestJson<GapPatchResponse>(
      "/api/v1/admin/gaps/" + encodeURIComponent(gapId),
      jsonInit("PATCH", { status }),
    );
  },

  listAudit(params: {
    fromSeq?: number;
    toSeq?: number;
    limit?: number;
    cursor?: string;
  } = {}): Promise<AuditListResponse> {
    return requestJson<AuditListResponse>(
      withQuery("/api/v1/admin/audit", {
        from_seq: params.fromSeq,
        to_seq: params.toSeq,
        limit: params.limit,
        cursor: params.cursor,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  verifyAudit(params: { fromSeq?: number; toSeq?: number } = {}): Promise<AuditVerifyResponse> {
    return requestJson<AuditVerifyResponse>(
      withQuery("/api/v1/admin/audit/verify", {
        from_seq: params.fromSeq,
        to_seq: params.toSeq,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  triggerAutomationRun(
    workflowKind: AutomationWorkflowKind,
    staleDays?: number,
  ): Promise<TriggerAutomationRunResponse> {
    const payload: { workflow_kind: AutomationWorkflowKind; stale_days?: number } = {
      workflow_kind: workflowKind,
    };
    if (staleDays !== undefined) {
      payload.stale_days = staleDays;
    }
    return requestJson<TriggerAutomationRunResponse>(
      "/api/v1/admin/automation/runs",
      jsonInit("POST", payload),
    );
  },

  listAutomationRuns(params: {
    workflowKind?: AutomationWorkflowKind;
    limit?: number;
    cursor?: string;
  } = {}): Promise<AutomationRunListResponse> {
    return requestJson<AutomationRunListResponse>(
      withQuery("/api/v1/admin/automation/runs", {
        workflow_kind: params.workflowKind,
        limit: params.limit,
        cursor: params.cursor,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  listAutomationApprovals(params: {
    status?: ApprovalStatus;
    workflowKind?: AutomationWorkflowKind;
    limit?: number;
    cursor?: string;
  } = {}): Promise<AutomationApprovalListResponse> {
    return requestJson<AutomationApprovalListResponse>(
      withQuery("/api/v1/admin/automation/approvals", {
        status: params.status,
        workflow_kind: params.workflowKind,
        limit: params.limit,
        cursor: params.cursor,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  reviewAutomationApproval(
    approvalId: string,
    decision: AssetReviewDecision,
    reviewNote?: string,
  ): Promise<AutomationApprovalDto> {
    const trimmed = reviewNote?.trim();
    const payload =
      trimmed !== undefined && trimmed.length > 0
        ? { decision, review_note: trimmed }
        : { decision };
    return requestJson<AutomationApprovalDto>(
      "/api/v1/admin/automation/approvals/" + encodeURIComponent(approvalId) + "/review",
      jsonInit("POST", payload),
    );
  },

  listSkillProposals(params: {
    status?: SkillProposalStatus;
    segment?: SopSegment;
    limit?: number;
    cursor?: string;
  } = {}): Promise<SkillProposalListResponse> {
    return requestJson<SkillProposalListResponse>(
      withQuery("/api/v1/admin/skill-proposals", {
        status: params.status,
        segment: params.segment,
        limit: params.limit,
        cursor: params.cursor,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  reviewSkillProposal(
    proposalId: string,
    decision: AssetReviewDecision,
    reviewNote?: string,
  ): Promise<SkillProposalDto> {
    const trimmed = reviewNote?.trim();
    const payload =
      trimmed !== undefined && trimmed.length > 0 ? { decision, note: trimmed } : { decision };
    return requestJson<SkillProposalDto>(
      "/api/v1/admin/skill-proposals/" + encodeURIComponent(proposalId) + "/review",
      jsonInit("POST", payload),
    );
  },

  getMemoryHealth(): Promise<MemoryHealthReportDto> {
    return requestJson<MemoryHealthReportDto>("/api/v1/admin/memory/health", {
      headers: { Accept: "application/json" },
    });
  },

  listMemoryEpisodes(params: {
    episodeKind?: string;
    segment?: SopSegment;
    limit?: number;
    cursor?: string;
  } = {}): Promise<TemporalEpisodeListResponse> {
    return requestJson<TemporalEpisodeListResponse>(
      withQuery("/api/v1/admin/memory/episodes", {
        episode_kind: params.episodeKind,
        segment: params.segment,
        limit: params.limit,
        cursor: params.cursor,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  submitSessionFeedback(
    sessionId: string,
    payload: SubmitFeedbackRequest,
  ): Promise<FeedbackDto> {
    return requestJson<FeedbackDto>(
      "/api/v1/sessions/" + encodeURIComponent(sessionId) + "/feedback",
      jsonInit("POST", payload),
    );
  },

  listSessionFeedback(sessionId: string): Promise<SessionFeedbackResponse> {
    return requestJson<SessionFeedbackResponse>(
      "/api/v1/sessions/" + encodeURIComponent(sessionId) + "/feedback",
      { headers: { Accept: "application/json" } },
    );
  },

  listAdminFeedback(params: {
    rating?: FeedbackRating;
    limit?: number;
    cursor?: string;
  } = {}): Promise<AdminFeedbackResponse> {
    return requestJson<AdminFeedbackResponse>(
      withQuery("/api/v1/admin/feedback", {
        rating: params.rating,
        limit: params.limit,
        cursor: params.cursor,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  listAdminJobs(params: {
    status?: DurableJobStatus;
    jobKind?: DurableJobKind;
    limit?: number;
    cursor?: string;
  } = {}): Promise<DurableJobListResponse> {
    return requestJson<DurableJobListResponse>(
      withQuery("/api/v1/admin/jobs", {
        status: params.status,
        job_kind: params.jobKind,
        limit: params.limit,
        cursor: params.cursor,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  requeueDurableJob(jobId: string): Promise<DurableJobDto> {
    return requestJson<DurableJobDto>(
      "/api/v1/admin/jobs/" + encodeURIComponent(jobId) + "/requeue",
      { method: "POST", headers: { Accept: "application/json" } },
    );
  },

  listWorkflows(params: {
    includeArchived?: boolean;
    limit?: number;
    cursor?: string;
  } = {}): Promise<WorkflowListResponse> {
    return requestJson<WorkflowListResponse>(
      withQuery("/api/v1/admin/workflows", {
        include_archived: params.includeArchived,
        limit: params.limit,
        cursor: params.cursor,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  createWorkflow(payload: SaveWorkflowRequest): Promise<WorkflowDto> {
    return requestJson<WorkflowDto>("/api/v1/admin/workflows", jsonInit("POST", payload));
  },

  updateWorkflow(workflowId: string, payload: UpdateWorkflowRequest): Promise<WorkflowDto> {
    return requestJson<WorkflowDto>(
      "/api/v1/admin/workflows/" + encodeURIComponent(workflowId),
      jsonInit("PUT", payload),
    );
  },

  archiveWorkflow(workflowId: string): Promise<WorkflowDto> {
    return requestJson<WorkflowDto>(
      "/api/v1/admin/workflows/" + encodeURIComponent(workflowId) + "/archive",
      { method: "POST", headers: { Accept: "application/json" } },
    );
  },

  triggerWorkflowRun(workflowId: string): Promise<WorkflowRunDetailDto> {
    return requestJson<WorkflowRunDetailDto>(
      "/api/v1/admin/workflows/" + encodeURIComponent(workflowId) + "/runs",
      { method: "POST", headers: { Accept: "application/json" } },
    );
  },

  listWorkflowRuns(params: {
    workflowId?: string;
    status?: WorkflowRunStatus;
    limit?: number;
    cursor?: string;
  } = {}): Promise<WorkflowRunListResponse> {
    return requestJson<WorkflowRunListResponse>(
      withQuery("/api/v1/admin/workflow-runs", {
        workflow_id: params.workflowId,
        status: params.status,
        limit: params.limit,
        cursor: params.cursor,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  getWorkflowRun(runId: string): Promise<WorkflowRunDetailDto> {
    return requestJson<WorkflowRunDetailDto>(
      "/api/v1/admin/workflow-runs/" + encodeURIComponent(runId),
      { headers: { Accept: "application/json" } },
    );
  },

  resumeWorkflowRun(
    runId: string,
    decision: WorkflowResumeDecision,
    reviewNote?: string,
  ): Promise<WorkflowRunDetailDto> {
    const trimmed = reviewNote?.trim() ?? "";
    const payload =
      trimmed.length === 0 ? { decision } : { decision, review_note: trimmed };
    return requestJson<WorkflowRunDetailDto>(
      "/api/v1/admin/workflow-runs/" + encodeURIComponent(runId) + "/resume",
      jsonInit("POST", payload),
    );
  },

  listKanbanCards(params: {
    columnStatus?: KanbanColumn;
    cardKind?: KanbanCardKind;
    priority?: KanbanPriority;
    includeArchived?: boolean;
    limit?: number;
    cursor?: string;
  } = {}): Promise<KanbanCardListResponse> {
    return requestJson<KanbanCardListResponse>(
      withQuery("/api/v1/admin/kanban/cards", {
        column_status: params.columnStatus,
        card_kind: params.cardKind,
        priority: params.priority,
        include_archived: params.includeArchived,
        limit: params.limit,
        cursor: params.cursor,
      }),
      { headers: { Accept: "application/json" } },
    );
  },

  createKanbanCard(payload: CreateKanbanCardRequest): Promise<KanbanCardDto> {
    return requestJson<KanbanCardDto>("/api/v1/admin/kanban/cards", jsonInit("POST", payload));
  },

  updateKanbanCard(cardId: string, payload: UpdateKanbanCardRequest): Promise<KanbanCardDto> {
    return requestJson<KanbanCardDto>(
      "/api/v1/admin/kanban/cards/" + encodeURIComponent(cardId),
      jsonInit("PATCH", payload),
    );
  },

  investigateKanbanCard(cardId: string): Promise<InvestigateKanbanCardResponse> {
    return requestJson<InvestigateKanbanCardResponse>(
      "/api/v1/admin/kanban/cards/" + encodeURIComponent(cardId) + "/investigate",
      { method: "POST", headers: { Accept: "application/json" } },
    );
  },

  moveKanbanCard(cardId: string, payload: MoveKanbanCardRequest): Promise<KanbanCardDto> {
    return requestJson<KanbanCardDto>(
      "/api/v1/admin/kanban/cards/" + encodeURIComponent(cardId) + "/move",
      jsonInit("POST", payload),
    );
  },

  archiveKanbanCard(cardId: string): Promise<KanbanCardDto> {
    return requestJson<KanbanCardDto>(
      "/api/v1/admin/kanban/cards/" + encodeURIComponent(cardId) + "/archive",
      { method: "POST", headers: { Accept: "application/json" } },
    );
  },
};

