// @vitest-environment node
import { describe, expect, it } from "vitest";
import {
  ASSET_REVIEW_DECISIONS,
  ASSET_REVIEW_STATUSES,
  CITATION_STATUSES,
  DURABLE_JOB_KINDS,
  DURABLE_JOB_STATUSES,
  ERROR_CODES,
  GAP_STATUSES,
  ROLES,
  SOP_SEGMENTS,
  SOURCE_TYPES,
  TRIAGE_STAGES,
  VERDICT_KINDS,
  isErrorCode,
} from "./wire";

describe("wire literals", () => {
  it("locks the segment and source-type vocabularies", () => {
    expect([...SOP_SEGMENTS]).toEqual(["EBIS", "RETAIL", "WIBS", "GENERAL"]);
    expect([...SOURCE_TYPES]).toEqual(["sop", "domain_pack"]);
  });

  it("locks stage, verdict and citation statuses", () => {
    expect([...TRIAGE_STAGES]).toEqual(["INTERVIEW", "ANALYZE", "CONFIRM", "VERDICT"]);
    expect([...VERDICT_KINDS]).toEqual(["grounded", "no_sop_match"]);
    expect([...CITATION_STATUSES]).toEqual(["matched", "no_sop_match", "none"]);
  });

  it("locks gap status to the backend vocabulary (triaged, never in_progress)", () => {
    expect([...GAP_STATUSES]).toEqual(["open", "triaged", "resolved", "dismissed"]);
    expect([...GAP_STATUSES]).not.toContain("in_progress");
  });

  it("locks review decisions to approved/rejected", () => {
    expect([...ASSET_REVIEW_DECISIONS]).toEqual(["approved", "rejected"]);
    expect([...ASSET_REVIEW_DECISIONS]).not.toContain("approve");
    expect([...ASSET_REVIEW_DECISIONS]).not.toContain("reject");
    expect([...ASSET_REVIEW_STATUSES]).toEqual(["pending_review", "approved", "rejected"]);
  });

  it("locks roles", () => {
    expect([...ROLES]).toEqual(["user_kantor", "admin_sop"]);
  });

  it("carries exactly the 43 backend error codes in SCREAMING_SNAKE_CASE", () => {
    expect(ERROR_CODES).toHaveLength(43);
    for (const code of ERROR_CODES) {
      expect(code).toMatch(/^[A-Z][A-Z0-9_]*$/);
    }
    expect(ERROR_CODES).toContain("AUDIT_CHAIN_BROKEN");
    expect(ERROR_CODES).toContain("REFRESH_REUSE_DETECTED");
    expect(ERROR_CODES).toContain("JOB_NOT_FOUND");
    expect(ERROR_CODES).toContain("WORKFLOW_NOT_FOUND");
    expect(ERROR_CODES).toContain("WORKFLOW_RUN_NOT_FOUND");
    expect(ERROR_CODES).toContain("KANBAN_CARD_NOT_FOUND");
  });

  it("locks durable job kinds and statuses", () => {
    expect([...DURABLE_JOB_KINDS]).toEqual([
      "sop_freshness_audit",
      "knowledge_consistency_sync",
      "periodic_triage_report_draft",
      "hermes_eval_cycle",
      "workflow_run",
    ]);
    expect([...DURABLE_JOB_STATUSES]).toEqual(["queued", "running", "completed", "dead_letter"]);
  });

  it("narrows known codes and rejects unknown ones", () => {
    expect(isErrorCode("STAGE_CONFLICT")).toBe(true);
    expect(isErrorCode("INTERNAL")).toBe(true);
    expect(isErrorCode("NOT_A_CODE")).toBe(false);
    expect(isErrorCode("")).toBe(false);
  });
});
