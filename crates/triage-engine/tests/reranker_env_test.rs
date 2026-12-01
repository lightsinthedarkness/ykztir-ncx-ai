//! Gate: the env-driven local reranker switch in the production retrieval stack.
//!
//! The child process sets the real environment because the workspace forbids mutating
//! process globals with std::env::set_var; the probe asserts the production builder fails
//! closed with CONFIG_INVALID on a partial reranker pair.

use triage_engine::api::build_retrieval_stack;
use triage_engine::TriageErrorCode;

/// Runs only in the child process spawned below, which sets the partial environment.
#[test]
fn partial_reranker_env_probe() {
    if std::env::var("TRIAGE_RERANKER_MODEL_PATH").is_err() {
        return;
    }
    assert!(matches!(
        build_retrieval_stack(),
        Err(error) if error.code == TriageErrorCode::ConfigInvalid
    ));
}

#[test]
fn build_retrieval_stack_rejects_a_partial_reranker_env() {
    let exe = std::env::current_exe().expect("current test executable");
    let output = std::process::Command::new(exe)
        .args(["--exact", "partial_reranker_env_probe", "--nocapture"])
        .env("TRIAGE_RERANKER_MODEL_PATH", "/tmp/reranker.onnx")
        .env_remove("TRIAGE_RERANKER_TOKENIZER_DIR")
        .env_remove("TRIAGE_QDRANT_URL")
        .env_remove("TRIAGE_BGE_MODEL_PATH")
        .env_remove("TRIAGE_BGE_TOKENIZER_DIR")
        .output()
        .expect("spawn the child probe");
    assert!(output.status.success(), "child probe failed: {output:?}");
}
