//! `triage-engine` — on-prem 4-stage SOP triage API, non-DB knowledge automation
//! and Office 2-tier RBAC (Module #3, Design 2.5 / ADR-002 / ADR-003).
//!
//! Current surface: validated configuration, error taxonomy with a single HTTP mapping,
//! transport DTOs, the hardened outbound HTTP client, the 4-stage triage state machine with
//! its deterministic router, the SQLx repositories with the hash-chained audit log, and the
//! embedded migrations.

pub mod agent;
pub mod api;
pub mod assets;
pub mod audit;
pub mod auth;
pub mod automation;
pub mod config;
pub mod db;
pub mod error;
pub mod http_client;
pub mod jev;
pub mod jobs;
pub mod kanban;
pub mod mcp;
pub mod memory;
pub mod models;
pub mod retrieval;
pub mod state;
pub mod telemetry;
pub mod workflows;

pub use agent::{
    claims_direct_execution, estimate_tokens, format_system_prompt_prefix, frame_sop_chunk,
    frame_untrusted_log_paste, is_valid_sha256_hex, parse_skill_frontmatter,
    skill_filename_for_segment, skill_target_path_for_segment, strip_think_blocks,
    validate_skill_target_path, AgentLoop, ChatMessage, ChatRole, CompactionInput,
    CompactionOutcome, CompletionRequest, CompletionResponse, CompletionStream, ContextCompactor,
    ConversationTurn, GroundingVerifier, HeuristicTokenCounter, HfTokenizerCounter,
    LlmGroundingVerifier, LoadedPromptContext, LocalModelClient, LoopClock, LoopOutcome,
    LoopToolExecutor, LoopToolResult, MonotonicClock, OpenAiCompatConfig, OpenAiFunctionDef,
    OpenAiToolDef, ParseOutcome, ParsedToolCall, PromptChunk, ProviderChain, ProviderFallback,
    ReceiptChain, ResponseFormat, SecretStreamScrubber, SessionDigest, SkillFrontmatter,
    SkillLoader, StreamSideChannel, ThinkStripper, TokenCounter, TokenSink, TokenUsage, ToolCall,
    ToolCallParser, ToolObservation, ToolParseError, ToolReceipt, ToolSpec, TriageModelClient,
    TurnInput, TurnRole, VerificationOutcome, VerificationRequest, VerifierJudgment,
    ALLOWED_SKILL_TARGETS, GROUNDING_UNVERIFIED_CODE, MAX_ARGUMENTS_BYTES, MAX_DIGEST_BULLETS,
    MAX_JSON_DEPTH, MAX_JSON_KEYS, MAX_PENDING_CHARS, MAX_SKILL_BYTES, MAX_SOUL_BYTES,
    MAX_THINK_BYTES, MAX_TOKENIZER_JSON_BYTES, PROVIDER_CHAIN, STREAM_CHANNEL_CAPACITY,
};
pub use api::{run_api, ApiState};
pub use assets::{
    read_local_asset, resolve_local_asset_path, resolve_within_root, validate_mime_type, AssetGate,
    AuthorizedAsset, LocalAsset, LocalAssetGate, MAX_ASSET_BYTES, SUPPORTED_MIME_TYPES,
};
pub use audit::chain::{
    build_record, compute_record_hash, genesis_hash, truncate_to_millis, verify_records,
    AuditAppend, AuditChain, AuditRecord, AuditStore, AuditVerifyReport, InMemoryAuditStore,
};
pub use audit::events::ChainedAuditSink;
pub use audit::store_postgres::PostgresAuditStore;
pub use audit::{AuditEvent, AuditEventKind, AuditSink, InMemoryAuditSink};
pub use auth::jwt::{AccessClaims, JwtConfig, JwtSigner};
pub use auth::middleware::{AppState, AuthUser, RequireAdmin};
pub use auth::password::Argon2Config;
pub use auth::ratelimit::RateLimiter;
pub use auth::rbac::{Principal, Role};
pub use auth::AuthService;
pub use config::{
    AgentLoopConfig, AutomationConfig, LockoutConfig, RateLimitConfig, TriageConfig,
    DEFAULT_JWT_AUDIENCE, DEFAULT_JWT_ISSUER, MAX_ACCESS_TOKEN_TTL_SECS,
    MAX_REFRESH_TOKEN_TTL_SECS, MIN_JWT_SECRET_BYTES,
};
pub use db::pool::Database;
pub use db::repositories::assets::{
    AssetFilter, AssetRecord, AssetRepository, AssetSummary, AssetUpsert, InMemoryAssetRepository,
    ReviewDecision, ReviewOutcome, SqlxAssetRepository,
};
pub use db::repositories::documents::{
    DocumentFilter, DocumentPromotion, DocumentRecord, DocumentRepository, DocumentSummary,
    InMemoryDocumentRepository, SqlxDocumentRepository, VersionDecision,
};
pub use db::repositories::feedback::{
    FeedbackAdminFilter, FeedbackPage, FeedbackRating, FeedbackReasonCode, FeedbackRecord,
    FeedbackRepository, InMemoryFeedbackRepository, SqlxFeedbackRepository, UpsertFeedback,
    MAX_FEEDBACK_NOTE_CHARS,
};
pub use db::repositories::gaps::{
    GapFilter, GapRecord, GapRepository, GapStatus, InMemoryGapRepository, SqlxGapRepository,
};
pub use db::repositories::hermes::{
    EvalFindingRecord, EvalRunRecord, EvalRunStatus, FailureCategory, HermesRepository,
    InMemoryHermesRepository, ProposalDecision, ProposalFilter, SampleBucket, SkillProposalRecord,
    SkillProposalStatus, SqlxHermesRepository,
};
pub use db::repositories::refresh_tokens::SqlxRefreshTokenRepository;
pub use db::repositories::sessions::{
    InMemorySessionRepository, NewHandover, NewMessage, NewSession, SessionRecord,
    SessionRepository, SessionSummary, SqlxSessionRepository, StageAdvance,
};
pub use db::repositories::users::SqlxUserRepository;
pub use db::{
    InMemoryRefreshTokenRepository, Page, PageCursor, RefreshTokenRecord, RefreshTokenRepository,
    UserRecord, UserRepository,
};
pub use error::{TriageError, TriageErrorCode};
pub use http_client::{
    build_outbound_client, build_pinned_https_client, build_pinned_local_client,
    is_allowed_private_ip, read_bounded_body, OutboundClientConfig,
};
pub use jev::{
    JevAnswer, JevClient, JevConfig, JevPayload, JevScoreVerdict, QuestionType,
    RedactedEvalSummary, SlotPresenceFlags,
};
pub use jobs::{
    retry_backoff_secs, scrub_json_value, DurableJobFilter, DurableJobKind, DurableJobPage,
    DurableJobRecord, DurableJobRepository, DurableJobStatus, EnqueueJobInput, EnqueueJobOutcome,
    InMemoryDurableJobRepository, SqlxDurableJobRepository, DEFAULT_JOB_LEASE_SECS,
    DEFAULT_JOB_MAX_ATTEMPTS, HERMES_JOB_LEASE_SECS, MAX_JOBS_PER_CYCLE, MAX_JOB_PAYLOAD_BYTES,
};
pub use mcp::{
    run_mcp, tool_specs, McpPrincipal, RegistryToolExecutor, ToolRegistry, TriageMcpServer,
    TOOL_WHITELIST,
};
pub use models::{ErrorBody, ErrorEnvelope, HealthResponse, IngestRegisterRequest};
pub use retrieval::{
    gap_query_hash, map_memory_error, RetrievalService, StaticRetriever, TurnRetrieval,
};
pub use state::{
    Citation, Confirmation, ConfirmedAnalysis, Environment, HeuristicRouter,
    HybridStructuredRouter, RecordedGap, RefusalKind, RouterDecision, RouterRequest, SlotName,
    SlotPatch, StageNotice, StageSignal, StateMachine, StateMachineConfig, StructuredRouter,
    Transition, TriageSlots, TriageStage, TriageState, VerdictKind, MAX_ROUTER_INPUT_CHARS,
};

pub use telemetry::init_logging;

pub use kanban::{
    CreateKanbanCardInput, InMemoryKanbanRepository, KanbanCardFilter, KanbanCardKind,
    KanbanCardPage, KanbanCardRecord, KanbanColumn, KanbanPriority, KanbanRepository,
    KanbanResumeRequest, KanbanService, MoveCardInput, SqlxKanbanRepository, UpdateCardInput,
    WorkflowResumeDecision, WorkflowResumer,
};
pub use workflows::{
    validate_and_scrub_graph, AllowedOrigin, ConditionOperator, CreateWorkflowInput, EdgeBranch,
    InMemoryWorkflowRepository, ResumeWorkflowRunInput, SqlxWorkflowRepository,
    TriggerWorkflowRunInput, UpdateWorkflowInput, WorkflowEdge, WorkflowFilter, WorkflowGraph,
    WorkflowNode, WorkflowNodeKind, WorkflowNodePosition, WorkflowNodeRunRecord,
    WorkflowNodeStatus, WorkflowPage, WorkflowRecord, WorkflowRepository, WorkflowRunDetail,
    WorkflowRunFilter, WorkflowRunPage, WorkflowRunRecord, WorkflowRunStatus, WorkflowService,
    WorkflowTriggerSource,
};

/// Crate/binary identity used in logs, traces and the health payload.
pub const APP_NAME: &str = "triage-engine";

/// Embedded additive migrations (`0001`–`0014`): auth, triage, registry, audit chain,
/// confirmation counters, Hermes eval, bi-temporal memory, automation, feedback, durable jobs,
/// indexes, and visual workflows + unified Kanban board.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");
