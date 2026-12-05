//! Local offline token counting (`F9-u1-runtime-intelligence`, spec §2.4).
//!
//! Defaults to the deterministic `chars / 4` heuristic when no local `tokenizer.json` path
//! is configured, and supports exact offline BPE/Unigram token counting via Hugging Face
//! `tokenizers` loaded strictly from disk (bounded read, zero network).

use std::fs::File;
use std::io::Read;
use std::path::Path;

use tokenizers::Tokenizer;

use crate::agent::compaction::estimate_tokens;
use crate::error::{TriageError, TriageErrorCode};

/// Hard cap on local `tokenizer.json` file size (32 MiB).
pub const MAX_TOKENIZER_JSON_BYTES: usize = 32 * 1024 * 1024;

/// Token counter injected into [ContextCompactor](crate::agent::compaction::ContextCompactor)
/// and [AgentLoop](crate::agent::agent_loop::AgentLoop).
pub trait TokenCounter: Send + Sync {
    fn count_tokens(&self, text: &str) -> usize;
}

/// Deterministic offline heuristic (`ceil(chars / 4)`).
#[derive(Debug, Clone, Copy, Default)]
pub struct HeuristicTokenCounter;

impl TokenCounter for HeuristicTokenCounter {
    fn count_tokens(&self, text: &str) -> usize {
        estimate_tokens(text)
    }
}

/// Local Hugging Face `tokenizer.json` counter (100% offline, bounded disk load).
pub struct HfTokenizerCounter {
    tokenizer: Tokenizer,
}

impl std::fmt::Debug for HfTokenizerCounter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HfTokenizerCounter").finish_non_exhaustive()
    }
}

impl HfTokenizerCounter {
    /// Loads a local `tokenizer.json` strictly from disk after verifying `is_file()` on the
    /// opened handle (avoiding TOCTOU) and bounding reads at `MAX_TOKENIZER_JSON_BYTES`.
    pub fn from_file(path: &Path) -> Result<Self, TriageError> {
        if !path.is_absolute() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "tokenizer_path must be an absolute path",
            ));
        }
        let file = File::open(path).map_err(|_| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "failed to open local tokenizer.json file",
            )
        })?;
        let metadata = file.metadata().map_err(|_| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "failed to read tokenizer.json metadata",
            )
        })?;
        if !metadata.is_file() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "tokenizer_path must point to a regular file",
            ));
        }
        let cap = u64::try_from(MAX_TOKENIZER_JSON_BYTES).unwrap_or(u64::MAX);
        if metadata.len() > cap {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "tokenizer.json exceeds the 32 MiB size limit",
            ));
        }
        let mut bytes = Vec::new();
        file.take(cap.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|_| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "failed to read local tokenizer.json bytes",
                )
            })?;
        if bytes.len() > MAX_TOKENIZER_JSON_BYTES {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "tokenizer.json exceeds the 32 MiB size limit",
            ));
        }
        Self::from_bytes(&bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, TriageError> {
        let tokenizer = Tokenizer::from_bytes(bytes).map_err(|_| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "local tokenizer.json is not a valid Hugging Face tokenizer",
            )
        })?;
        Ok(Self { tokenizer })
    }
}

impl TokenCounter for HfTokenizerCounter {
    fn count_tokens(&self, text: &str) -> usize {
        if text.is_empty() {
            return 0;
        }
        match self.tokenizer.encode(text, false) {
            Ok(encoding) => encoding.len(),
            Err(_) => estimate_tokens(text),
        }
    }
}
