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
export const GAP_STATUSES = ["open", "triaged", "resolved", "dismissed"] as const;
export const ASSET_REVIEW_DECISIONS = ["approved", "rejected"] as const;
export const ASSET_REVIEW_STATUSES = ["pending_review", "approved", "rejected"] as const;
export const ROLES = ["user_kantor", "admin_sop"] as const;

/** All 33 error codes from the backend taxonomy (error.rs). */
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
  "INTERNAL",
] as const;

export type SopSegment = (typeof SOP_SEGMENTS)[number];
export type SourceType = (typeof SOURCE_TYPES)[number];
export type TriageStage = (typeof TRIAGE_STAGES)[number];
export type VerdictKind = (typeof VERDICT_KINDS)[number];
export type CitationStatus = (typeof CITATION_STATUSES)[number];
export type GapStatus = (typeof GAP_STATUSES)[number];
export type AssetReviewDecision = (typeof ASSET_REVIEW_DECISIONS)[number];
export type AssetReviewStatus = (typeof ASSET_REVIEW_STATUSES)[number];
export type Role = (typeof ROLES)[number];
export type ErrorCode = (typeof ERROR_CODES)[number];

/** Narrows an arbitrary backend string to a known code without widening the union. */
export function isErrorCode(value: string): value is ErrorCode {
  return (ERROR_CODES as readonly string[]).includes(value);
}
