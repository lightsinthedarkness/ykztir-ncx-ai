//! `hermes-eval` — Loop 2 Continuous Auto-Evaluation & Skill Evolution Daemon
//! (`F6-hermes-eval-loop`, 100% Pure Rust, Zero Direct DB / Zero Auto-Merge).

pub mod config;
pub mod sampler;
pub mod source;

pub use config::{
    HermesConfig, DEFAULT_BATCH_LIMIT, DEFAULT_EVALUATOR_VERSION, DEFAULT_MIN_CLUSTER_SIZE,
    DEFAULT_PASS_SAMPLE_RATE_BPS, MAX_PASS_SAMPLE_RATE_BPS, MIN_INTERVAL_SECS,
    MIN_PASS_SAMPLE_RATE_BPS,
};
pub use sampler::{SampledTrace, TraceCandidate, TraceSampler};
pub use source::{
    LangfuseSourceConfig, LangfuseTraceSource, PostgresTraceSource, StaticTraceSource, TraceSource,
    MAX_LANGFUSE_RESPONSE_BYTES,
};
