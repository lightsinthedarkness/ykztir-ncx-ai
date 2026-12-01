import { authFetch, parseErrorEnvelope } from "./auth-fetch";
import type {
  ArchiveDocumentResponse,
  AssetListResponse,
  AssetReviewStatus,
  AuditListResponse,
  AuditVerifyResponse,
  CloseSessionResponse,
  ConsistencyResponse,
  DocumentListResponse,
  GapListResponse,
  GapPatchResponse,
  GapStatus,
  HandoverResponse,
  MeResponse,
  ReviewAssetDecisionInput,
  ReviewAssetResponse,
  SessionCreatedResponse,
  SessionDetailResponse,
  SessionListResponse,
  SimilarDocumentResponse,
  SopSegment,
  SourceType,
  TokenResponse,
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
};

