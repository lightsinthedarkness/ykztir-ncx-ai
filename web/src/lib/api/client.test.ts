// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "./client";
import { clearSession, setSession } from "../auth/store";
import { activeCounts, cleanupAll } from "../cleanup-registry";
import { ApiError, type KanbanUpdateEvent, type TokenResponse } from "./types";

const tokens: TokenResponse = {
  access_token: "access-1",
  refresh_token: "refresh-1",
  expires_in: 900,
  user: { user_id: "user-1", username: "engineer", role: "user_kantor" },
};

function jsonOk(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

interface Call {
  url: string;
  init: RequestInit;
}

function stubFetch(response: Response | (() => Response)): Call[] {
  const calls: Call[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init: RequestInit = {}) => {
      calls.push({ url, init });
      return typeof response === "function" ? response() : response.clone();
    }),
  );
  return calls;
}

function bodyOf(call: Call): unknown {
  const raw = call.init.body;
  return typeof raw === "string" ? JSON.parse(raw) : raw;
}

describe("api client", () => {
  beforeEach(() => {
    cleanupAll();
    clearSession();
    vi.unstubAllGlobals();
  });

  it("logs in with username and password", async () => {
    const calls = stubFetch(jsonOk(tokens));
    const result = await api.login("engineer", "secret");
    expect(result.access_token).toBe("access-1");
    expect(calls[0]?.url).toBe("/api/v1/auth/login");
    expect(calls[0]?.init.method).toBe("POST");
    expect(bodyOf(calls[0]!)).toEqual({ username: "engineer", password: "secret" });
  });

  it("refreshes, logs out (204) and reads /me", async () => {
    stubFetch(jsonOk(tokens));
    await api.refresh("refresh-1");

    stubFetch(new Response(null, { status: 204 }));
    await expect(api.logout()).resolves.toBeUndefined();
    await expect(api.logout("refresh-1")).resolves.toBeUndefined();

    stubFetch(jsonOk({ user_id: "u", username: "n", role: "user_kantor", expires_at: "x" }));
    const me = await api.me();
    expect(me.username).toBe("n");
  });

  it("creates sessions with and without a segment", async () => {
    const calls = stubFetch(jsonOk({ session_id: "s", stage: "INTERVIEW", slots: {}, created_at: "x" }));
    await api.createSession("EBIS");
    await api.createSession();
    expect(calls[0]?.url).toBe("/api/v1/sessions");
    expect(bodyOf(calls[0]!)).toEqual({ segment: "EBIS" });
    expect(bodyOf(calls[1]!)).toEqual({});
  });

  it("lists sessions with cursor and include_closed only when true", async () => {
    const calls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listSessions({ limit: 25, cursor: "abc", includeClosed: true });
    await api.listSessions({ includeClosed: false });
    expect(calls[0]?.url).toBe("/api/v1/sessions?limit=25&cursor=abc&include_closed=true");
    expect(calls[1]?.url).toBe("/api/v1/sessions");
  });

  it("reads a session with after_turn and closes/handovers it", async () => {
    const calls = stubFetch(jsonOk({ session_id: "s" }));
    await api.getSession("s-1", 3);
    expect(calls[0]?.url).toBe("/api/v1/sessions/s-1?after_turn=3");

    stubFetch(jsonOk({ session_id: "s-1", closed_at: null, already_closed: true }));
    const closed = await api.closeSession("s-1");
    expect(closed.already_closed).toBe(true);

    stubFetch(jsonOk({ handover_id: "h", markdown: "#", citations: [] }));
    const handover = await api.createHandover("s-1");
    expect(handover.citations).toEqual([]);
  });

  it("lists documents with every filter", async () => {
    const calls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listDocuments({
      segment: "RETAIL",
      sourceType: "domain_pack",
      q: "https",
      includeArchived: true,
      limit: 10,
      cursor: "c1",
    });
    expect(calls[0]?.url).toBe(
      "/api/v1/admin/documents?segment=RETAIL&source_type=domain_pack&q=https&include_archived=true&limit=10&cursor=c1",
    );
  });

  it("looks up similar documents and consistency, then archives", async () => {
    const calls = stubFetch(jsonOk({ items: [] }));
    await api.similarDocuments({ title: "SOP HTTPS", segment: "EBIS", limit: 5 });
    expect(calls[0]?.url).toBe(
      "/api/v1/admin/documents/similar?title=SOP+HTTPS&segment=EBIS&limit=5",
    );

    stubFetch(jsonOk({ doc_id: "d", consistent: true, registry_version: 2, vector_version: 2 }));
    const consistency = await api.documentConsistency("d-1");
    expect(consistency.consistent).toBe(true);

    stubFetch(jsonOk({ doc_id: "d-1", archived: true, points_deactivated: 4 }));
    const archived = await api.archiveDocument("d-1");
    expect(archived.points_deactivated).toBe(4);
  });

  it("serializes_asset_list_archive_and_version_query_flags", async () => {
    const calls = stubFetch(jsonOk({ items: [], next_cursor: null, total_matching: 0 }));
    await api.listAssets({ includeArchived: true, includeInactiveVersions: false });
    await api.listAssets({ includeArchived: false, includeInactiveVersions: true });
    expect(calls.map(({ url }) => url)).toEqual([
      "/api/v1/admin/assets?include_archived=true&include_inactive_versions=false",
      "/api/v1/admin/assets?include_archived=false&include_inactive_versions=true",
    ]);
  });

  it("lists assets and reviews them with and without a note", async () => {
    const calls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listAssets({
      reviewStatus: "pending_review",
      docId: "d-1",
      segment: "EBIS",
      sort: "priority",
      includeDocSummary: true,
      limit: 5,
    });
    expect(calls[0]?.url).toBe(
      "/api/v1/admin/assets?review_status=pending_review&doc_id=d-1&segment=EBIS&sort=priority&include_doc_summary=true&limit=5",
    );

    const countsCalls = stubFetch(jsonOk({ pending_assets_count: 12, open_gaps_count: 3 }));
    const counts = await api.getAdminPendingCounts();
    expect(countsCalls[0]?.url).toBe("/api/v1/admin/pending-counts");
    expect(counts).toEqual({ pending_assets_count: 12, open_gaps_count: 3 });

    const reviewCalls = stubFetch(
      jsonOk({ asset_id: "a", review_status: "approved", reviewed_at: null }),
    );
    await api.reviewAsset("a-1", { decision: "approved" });
    await api.reviewAsset("a-1", { decision: "rejected", note: "blur" });
    expect(bodyOf(reviewCalls[0]!)).toEqual({ decision: "approved" });
    expect(bodyOf(reviewCalls[1]!)).toEqual({ decision: "rejected", note: "blur" });
    expect(reviewCalls[0]?.url).toBe("/api/v1/admin/assets/a-1/review");
  });

  it("lists gaps and patches one with the wire status", async () => {
    const calls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listGaps({ status: "triaged", segment: "WIBS", limit: 10, cursor: "c" });
    expect(calls[0]?.url).toBe(
      "/api/v1/admin/gaps?status=triaged&segment=WIBS&limit=10&cursor=c",
    );

    const patchCalls = stubFetch(jsonOk({ gap_id: "g", status: "resolved", updated_at: "x" }));
    await api.updateGap("g-1", "resolved");
    expect(patchCalls[0]?.url).toBe("/api/v1/admin/gaps/g-1");
    expect(patchCalls[0]?.init.method).toBe("PATCH");
    expect(bodyOf(patchCalls[0]!)).toEqual({ status: "resolved" });
  });

  it("lists audit records by sequence and verifies the chain", async () => {
    const calls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listAudit({ fromSeq: 1, toSeq: 50, limit: 25, cursor: "c" });
    expect(calls[0]?.url).toBe("/api/v1/admin/audit?from_seq=1&to_seq=50&limit=25&cursor=c");

    stubFetch(jsonOk({ checked: 10, first_broken_seq: null, head_hash: "abc" }));
    const verified = await api.verifyAudit({ fromSeq: 1 });
    expect(verified.head_hash).toBe("abc");
  });

  it("sends the bearer header when a session exists", async () => {
    setSession(tokens, 0);
    const calls = stubFetch(jsonOk({ checked: 0, first_broken_seq: null, head_hash: null }));
    await api.verifyAudit();
    expect(new Headers(calls[0]?.init.headers).get("Authorization")).toBe("Bearer access-1");
  });

  it("throws a structured ApiError for non-2xx responses", async () => {
    stubFetch(
      new Response(
        JSON.stringify({ error: { code: "GAP_NOT_FOUND", message: "gone", request_id: "r-1" } }),
        { status: 404, headers: { "Content-Type": "application/json" } },
      ),
    );
    await expect(api.updateGap("missing", "triaged")).rejects.toMatchObject({
      name: "ApiError",
      code: "GAP_NOT_FOUND",
      status: 404,
      requestId: "r-1",
    });
    await expect(api.updateGap("missing", "triaged")).rejects.toBeInstanceOf(ApiError);
  });
});

describe("api client hardening", () => {
  beforeEach(() => {
    cleanupAll();
    clearSession();
    vi.unstubAllGlobals();
  });

  it("encodes path ids that contain reserved characters", async () => {
    const calls = stubFetch(jsonOk({ doc_id: "d", consistent: true, registry_version: 1, vector_version: 1 }));
    await api.documentConsistency("doc/1?a=b");
    expect(calls[0]?.url).toBe("/api/v1/admin/documents/doc%2F1%3Fa%3Db/consistency");
  });

  it("posts the handover without a body and trims the review note", async () => {
    const handoverCalls = stubFetch(jsonOk({ handover_id: "h", markdown: "#", citations: [] }));
    await api.createHandover("s-1");
    expect(handoverCalls[0]?.init.body).toBeUndefined();
    expect(handoverCalls[0]?.url).toBe("/api/v1/sessions/s-1/handover");

    const reviewCalls = stubFetch(
      jsonOk({ asset_id: "a", review_status: "approved", reviewed_at: null }),
    );
    await api.reviewAsset("a-1", { decision: "approved", note: "   " });
    await api.reviewAsset("a-1", { decision: "approved", note: "  blur  " });
    expect(bodyOf(reviewCalls[0]!)).toEqual({ decision: "approved" });
    expect(bodyOf(reviewCalls[1]!)).toEqual({ decision: "approved", note: "blur" });
  });

  it("surfaces AUDIT_CHAIN_BROKEN details from the 500 response", async () => {
    stubFetch(
      new Response(
        JSON.stringify({
          error: {
            code: "AUDIT_CHAIN_BROKEN",
            message: "the audit hash chain is broken",
            request_id: "r-9",
            details: { first_broken_seq: 7, checked: 9 },
          },
        }),
        { status: 500, headers: { "Content-Type": "application/json" } },
      ),
    );

    await expect(api.verifyAudit({ fromSeq: 1 })).rejects.toMatchObject({
      code: "AUDIT_CHAIN_BROKEN",
      status: 500,
      requestId: "r-9",
      details: { first_broken_seq: 7, checked: 9 },
    });
  });

  it("calls Phase 2b/2c/3 automation, skill proposal, and temporal memory endpoints", async () => {
    setSession(tokens);
    const runCalls = stubFetch(jsonOk({ run: { run_id: "r-1" }, approval: null }, 201));
    await api.triggerAutomationRun("sop_freshness_audit", 90);
    await api.triggerAutomationRun("periodic_triage_report_draft");
    expect(runCalls[0]?.url).toBe("/api/v1/admin/automation/runs");
    expect(bodyOf(runCalls[0]!)).toEqual({
      workflow_kind: "sop_freshness_audit",
      stale_days: 90,
    });
    expect(bodyOf(runCalls[1]!)).toEqual({ workflow_kind: "periodic_triage_report_draft" });

    const listRunCalls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listAutomationRuns({ workflowKind: "sop_freshness_audit", limit: 10 });
    expect(listRunCalls[0]?.url).toBe(
      "/api/v1/admin/automation/runs?workflow_kind=sop_freshness_audit&limit=10",
    );

    const listAppCalls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listAutomationApprovals({ status: "pending", limit: 15 });
    expect(listAppCalls[0]?.url).toBe(
      "/api/v1/admin/automation/approvals?status=pending&limit=15",
    );

    const revAppCalls = stubFetch(jsonOk({ approval_id: "a-1", status: "approved" }));
    await api.reviewAutomationApproval("a/1", "approved", "  ok  ");
    await api.reviewAutomationApproval("a-2", "rejected", "   ");
    expect(revAppCalls[0]?.url).toBe("/api/v1/admin/automation/approvals/a%2F1/review");
    expect(bodyOf(revAppCalls[0]!)).toEqual({ decision: "approved", review_note: "ok" });
    expect(bodyOf(revAppCalls[1]!)).toEqual({ decision: "rejected" });

    const propCalls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listSkillProposals({ status: "pending_approval", segment: "EBIS", limit: 10 });
    expect(propCalls[0]?.url).toBe(
      "/api/v1/admin/skill-proposals?status=pending_approval&segment=EBIS&limit=10",
    );

    const revPropCalls = stubFetch(jsonOk({ proposal_id: "p-1", status: "approved" }));
    await api.reviewSkillProposal("p/1", "approved", " verified ");
    await api.reviewSkillProposal("p-2", "rejected");
    expect(revPropCalls[0]?.url).toBe("/api/v1/admin/skill-proposals/p%2F1/review");
    expect(bodyOf(revPropCalls[0]!)).toEqual({ decision: "approved", note: "verified" });
    expect(bodyOf(revPropCalls[1]!)).toEqual({ decision: "rejected" });

    const memCalls = stubFetch(
      jsonOk({
        backend: "postgres",
        sidecar_configured: false,
        sidecar_reachable: false,
        active_edges: 3,
        invalidated_edges: 1,
        total_episodes: 2,
      }),
    );
    await api.getMemoryHealth();
    expect(memCalls[0]?.url).toBe("/api/v1/admin/memory/health");

    const epCalls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listMemoryEpisodes({ episodeKind: "sop_revision", segment: "EBIS", limit: 10 });
    expect(epCalls[0]?.url).toBe(
      "/api/v1/admin/memory/episodes?episode_kind=sop_revision&segment=EBIS&limit=10",
    );

    const fbPostCalls = stubFetch(jsonOk({ feedback_id: "fb-1", turn_index: 0, rating: "helpful" }));
    await api.submitSessionFeedback("s/1", { turn_index: 0, rating: "helpful" });
    expect(fbPostCalls[0]?.url).toBe("/api/v1/sessions/s%2F1/feedback");
    expect(bodyOf(fbPostCalls[0]!)).toEqual({ turn_index: 0, rating: "helpful" });

    const fbListCalls = stubFetch(jsonOk({ items: [] }));
    await api.listSessionFeedback("s/1");
    expect(fbListCalls[0]?.url).toBe("/api/v1/sessions/s%2F1/feedback");

    const fbAdminCalls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listAdminFeedback({ rating: "unhelpful", limit: 20, cursor: "c1" });
    expect(fbAdminCalls[0]?.url).toBe(
      "/api/v1/admin/feedback?rating=unhelpful&limit=20&cursor=c1",
    );

    const jobsCalls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listAdminJobs({
      status: "dead_letter",
      jobKind: "hermes_eval_cycle",
      limit: 15,
      cursor: "jcur",
    });
    expect(jobsCalls[0]?.url).toBe(
      "/api/v1/admin/jobs?status=dead_letter&job_kind=hermes_eval_cycle&limit=15&cursor=jcur",
    );

    const reqCalls = stubFetch(jsonOk({ job_id: "job-1", status: "queued" }));
    await api.requeueDurableJob("job/1");
    expect(reqCalls[0]?.url).toBe("/api/v1/admin/jobs/job%2F1/requeue");
    expect(reqCalls[0]?.init.method).toBe("POST");
  });

  it("calls F15 visual workflow and kanban admin endpoints", async () => {
    const emptyGraph = { nodes: [], edges: [] };
    const listWfCalls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listWorkflows({ includeArchived: true, limit: 10, cursor: "c1" });
    expect(listWfCalls[0]?.url).toBe("/api/v1/admin/workflows?include_archived=true&limit=10&cursor=c1");

    const createWfCalls = stubFetch(jsonOk({ workflow_id: "wf-1" }));
    await api.createWorkflow({ name: "W", description: "", is_active: true, graph: emptyGraph });
    expect(createWfCalls[0]?.url).toBe("/api/v1/admin/workflows");
    expect(createWfCalls[0]?.init.method).toBe("POST");

    const updateWfCalls = stubFetch(jsonOk({ workflow_id: "wf-1" }));
    await api.updateWorkflow("wf/1", {
      expected_version: 1,
      name: "W2",
      description: "",
      is_active: false,
      graph: emptyGraph,
    });
    expect(updateWfCalls[0]?.url).toBe("/api/v1/admin/workflows/wf%2F1");
    expect(updateWfCalls[0]?.init.method).toBe("PUT");

    const archWfCalls = stubFetch(jsonOk({ workflow_id: "wf-1" }));
    await api.archiveWorkflow("wf-1");
    expect(archWfCalls[0]?.url).toBe("/api/v1/admin/workflows/wf-1/archive");

    const trigCalls = stubFetch(jsonOk({ run: { run_id: "r1" }, node_runs: [] }));
    await api.triggerWorkflowRun("wf-1");
    expect(trigCalls[0]?.url).toBe("/api/v1/admin/workflows/wf-1/runs");

    const listRunsCalls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listWorkflowRuns({ workflowId: "wf-1", status: "waiting_approval", limit: 5 });
    expect(listRunsCalls[0]?.url).toBe(
      "/api/v1/admin/workflow-runs?workflow_id=wf-1&status=waiting_approval&limit=5",
    );

    const getRunCalls = stubFetch(jsonOk({ run: { run_id: "r1" }, node_runs: [] }));
    await api.getWorkflowRun("r1");
    expect(getRunCalls[0]?.url).toBe("/api/v1/admin/workflow-runs/r1");

    const resumeCalls = stubFetch(jsonOk({ run: { run_id: "r1" }, node_runs: [] }));
    await api.resumeWorkflowRun("r1", "approve", "g1", "ok", "key");
    expect(resumeCalls[0]?.url).toBe("/api/v1/admin/workflow-runs/r1/resume");
    expect(JSON.parse(String(resumeCalls[0]?.init.body))).toEqual({
      decision: "approve",
      expected_node_id: "g1",
      review_note: "ok",
      approval_idempotency_key: "key",
    });

    const listCardsCalls = stubFetch(jsonOk({ items: [], next_cursor: null }));
    await api.listKanbanCards({
      columnStatus: "backlog",
      cardKind: "workflow_task",
      priority: "high",
      limit: 50,
    });
    expect(listCardsCalls[0]?.url).toBe(
      "/api/v1/admin/kanban/cards?column_status=backlog&card_kind=workflow_task&priority=high&limit=50",
    );

    const draftCalls = stubFetch(jsonOk({ title: "T" }));
    await api.draftKanbanCard({ message: "Buat draft" });
    expect(draftCalls[0]?.url).toBe("/api/v1/admin/kanban/draft-from-chat");

    const createCardCalls = stubFetch(jsonOk({ card_id: "c1" }));
    await api.createKanbanCard({ title: "T" });
    expect(createCardCalls[0]?.url).toBe("/api/v1/admin/kanban/cards");

    const moveCardCalls = stubFetch(jsonOk({ card_id: "c1" }));
    await api.moveKanbanCard("c1", { target_column: "done" });
    expect(moveCardCalls[0]?.url).toBe("/api/v1/admin/kanban/cards/c1/move");

    const archCardCalls = stubFetch(jsonOk({ card_id: "c1" }));
    await api.archiveKanbanCard("c1");
    expect(archCardCalls[0]?.url).toBe("/api/v1/admin/kanban/cards/c1/archive");

    const updCardCalls = stubFetch(jsonOk({ card_id: "c1", labels: ["auto-triage"], due_at: null }));
    await api.updateKanbanCard("c/1", {
      title: "Updated",
      labels: ["auto-triage"],
      due_at: null,
      chat_session_id: "sess-1",
    });
    expect(updCardCalls[0]?.url).toBe("/api/v1/admin/kanban/cards/c%2F1");
    expect(updCardCalls[0]?.init.method).toBe("PATCH");
    expect(bodyOf(updCardCalls[0]!)).toEqual({
      title: "Updated",
      labels: ["auto-triage"],
      due_at: null,
      chat_session_id: "sess-1",
    });

    const invCalls = stubFetch(jsonOk({ card: { card_id: "c1" }, citation_count: 2, summary: "ok", used_llm: false }));
    await api.investigateKanbanCard("c/1");
    expect(invCalls[0]?.url).toBe("/api/v1/admin/kanban/cards/c%2F1/investigate");
    expect(invCalls[0]?.init.method).toBe("POST");

    const listCmCalls = stubFetch(jsonOk({ items: [] }));
    await api.listKanbanComments("c/1");
    expect(listCmCalls[0]?.url).toBe("/api/v1/admin/kanban/cards/c%2F1/comments");

    const addCmCalls = stubFetch(jsonOk({ comment_id: "cm-1", body: "Halo" }, 201));
    await api.createKanbanComment("c/1", { body: "Halo" });
    expect(addCmCalls[0]?.url).toBe("/api/v1/admin/kanban/cards/c%2F1/comments");
    expect(addCmCalls[0]?.init.method).toBe("POST");
    expect(bodyOf(addCmCalls[0]!)).toEqual({ body: "Halo" });

    const listClCalls = stubFetch(jsonOk({ items: [] }));
    await api.listKanbanChecklist("c/1");
    expect(listClCalls[0]?.url).toBe("/api/v1/admin/kanban/cards/c%2F1/checklist");

    const addClCalls = stubFetch(jsonOk({ item_id: "it-1", text: "Cek log", done: false }, 201));
    await api.createKanbanChecklistItem("c/1", { text: "Cek log" });
    expect(addClCalls[0]?.url).toBe("/api/v1/admin/kanban/cards/c%2F1/checklist");
    expect(addClCalls[0]?.init.method).toBe("POST");
    expect(bodyOf(addClCalls[0]!)).toEqual({ text: "Cek log" });

    const patchClCalls = stubFetch(jsonOk({ item_id: "it-1", text: "Cek log", done: true }));
    await api.updateKanbanChecklistItem("c/1", "it/1", { done: true });
    expect(patchClCalls[0]?.url).toBe("/api/v1/admin/kanban/cards/c%2F1/checklist/it%2F1");
    expect(patchClCalls[0]?.init.method).toBe("PATCH");
    expect(bodyOf(patchClCalls[0]!)).toEqual({ done: true });

    const delClCalls = stubFetch(new Response(null, { status: 204 }));
    await expect(api.deleteKanbanChecklistItem("c/1", "it/1")).resolves.toBeUndefined();
    expect(delClCalls[0]?.url).toBe("/api/v1/admin/kanban/cards/c%2F1/checklist/it%2F1");
    expect(delClCalls[0]?.init.method).toBe("DELETE");

    stubFetch(
      new Response(
        JSON.stringify({ error: { code: "KANBAN_CARD_NOT_FOUND", message: "missing" } }),
        { status: 404, headers: { "Content-Type": "application/json" } },
      ),
    );
    await expect(api.deleteKanbanChecklistItem("c1", "missing")).rejects.toMatchObject({
      code: "KANBAN_CARD_NOT_FOUND",
      status: 404,
    });
  });

  it("streams Kanban SSE updates with bearer header (never query JWT) and cleans up", async () => {
    setSession(tokens, 0);
    const encoder = new TextEncoder();
    const ssePayload =
      ": keep-alive\r\n\r\n" +
      'event: other\r\ndata: {"ignored":true}\r\n\r\n' +
      "event: kanban_update\r\ndata: not-json\r\n\r\n" +
      'event: kanban_update\r\ndata: {"event_kind":123}\r\n\r\n' +
      'event: kanban_update\r\ndata: {"event_kind":"card_updated","card_id":"c-1","column_status":"in_progress","at":"2026-12-14T10:00:00Z"}\r\n\r\n' +
      'event: kanban_update\ndata: {"event_kind":"comment_added",\ndata: "card_id":"c-1","column_status":"in_progress","at":"2026-12-14T10:01:00Z"}';

    const fetchMock = vi.fn(async () => {
      const bytes = encoder.encode(ssePayload);
      const mid = Math.floor(bytes.length / 2);
      const stream = new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(bytes.slice(0, mid));
          controller.enqueue(bytes.slice(mid));
          controller.close();
        },
      });
      return new Response(stream, {
        status: 200,
        headers: { "Content-Type": "text/event-stream" },
      });
    });
    vi.stubGlobal("fetch", fetchMock);

    const opened = vi.fn();
    const received: KanbanUpdateEvent[] = [];
    await api.streamKanbanEvents({
      onOpen: opened,
      onUpdate: (ev) => received.push(ev),
    });

    const [url, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toBe("/api/v1/admin/kanban/events");
    expect(url).not.toContain("access-1");
    expect(url).not.toContain("token");
    expect(new Headers(init.headers).get("Authorization")).toBe("Bearer access-1");
    expect(new Headers(init.headers).get("Accept")).toBe("text/event-stream");
    expect(opened).toHaveBeenCalledTimes(1);
    expect(received).toHaveLength(2);
    expect(received[0]?.event_kind).toBe("card_updated");
    expect(received[1]?.event_kind).toBe("comment_added");
    expect(activeCounts().controllers).toBe(0);
  });

  it("handles Kanban SSE errors, null body, pre-aborted signal, and mid-stream abort", async () => {
    const preAborted = new AbortController();
    preAborted.abort();
    const fetchNever = vi.fn();
    vi.stubGlobal("fetch", fetchNever);
    await expect(
      api.streamKanbanEvents({ onUpdate: vi.fn() }, { signal: preAborted.signal }),
    ).rejects.toThrow(/aborted/i);
    expect(fetchNever).not.toHaveBeenCalled();
    expect(activeCounts().controllers).toBe(0);

    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(
            JSON.stringify({ error: { code: "FORBIDDEN", message: "admin only" } }),
            { status: 403, headers: { "Content-Type": "application/json" } },
          ),
      ),
    );
    await expect(api.streamKanbanEvents({ onUpdate: vi.fn() })).rejects.toMatchObject({
      code: "FORBIDDEN",
      status: 403,
    });
    expect(activeCounts().controllers).toBe(0);

    vi.stubGlobal("fetch", vi.fn(async () => new Response(null, { status: 200 })));
    await expect(api.streamKanbanEvents({ onUpdate: vi.fn() })).rejects.toMatchObject({
      code: "INTERNAL",
      status: 0,
    });
    expect(activeCounts().controllers).toBe(0);

    const external = new AbortController();
    const encoder = new TextEncoder();
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        const stream = new ReadableStream<Uint8Array>({
          start(controller) {
            controller.enqueue(
              encoder.encode(
                'event: kanban_update\ndata: {"event_kind":"card_moved","card_id":"c-9","column_status":"done","at":"2026-12-14T10:02:00Z"}\n\n',
              ),
            );
            external.signal.addEventListener("abort", () => {
              controller.close();
            });
          },
        });
        return new Response(stream, { status: 200 });
      }),
    );
    const updates: KanbanUpdateEvent[] = [];
    const running = api.streamKanbanEvents(
      {
        onUpdate: (ev) => {
          updates.push(ev);
          external.abort();
        },
      },
      { signal: external.signal },
    );
    await expect(running).resolves.toBeUndefined();
    expect(updates).toHaveLength(1);
    expect(activeCounts().controllers).toBe(0);
  });
});

