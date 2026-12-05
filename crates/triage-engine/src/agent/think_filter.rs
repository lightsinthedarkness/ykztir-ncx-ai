//! Streaming and non-streaming `<think>...</think>` stripper for local reasoning models
//! (e.g., Qwen3-14B/32B via `mistral.rs` / `vLLM`).
//!
//! Uses O(1) memory rolling tail buffers and ASCII-only case-insensitive byte matching so
//! split deltas across UTF-8 characters never panic, internal reasoning never leaks to
//! `TokenSink`, and prose after `</think>` streams immediately without stalling TTFT.

use crate::error::{TriageError, TriageErrorCode};

/// Hard cap on discarded reasoning bytes inside `<think>...</think>` blocks per completion.
pub const MAX_THINK_BYTES: usize = 64 * 1024;

const OPEN_TAG: &[u8] = b"<think>";
const CLOSE_TAG: &[u8] = b"</think>";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StripState {
    Outside,
    Inside,
}

#[derive(Debug)]
pub struct ThinkStripper {
    state: StripState,
    pending: String,
    think_bytes: usize,
    max_think_bytes: usize,
}

impl Default for ThinkStripper {
    fn default() -> Self {
        Self::new()
    }
}

impl ThinkStripper {
    pub fn new() -> Self {
        Self::with_max_think_bytes(MAX_THINK_BYTES)
    }

    pub fn with_max_think_bytes(max_think_bytes: usize) -> Self {
        Self {
            state: StripState::Outside,
            pending: String::new(),
            think_bytes: 0,
            max_think_bytes,
        }
    }

    /// Consumes one streamed delta and returns only visible prose outside `<think>...</think>`.
    pub fn push(&mut self, delta: &str) -> Result<String, TriageError> {
        if delta.is_empty() {
            return Ok(String::new());
        }
        self.pending.push_str(delta);
        let mut out = String::new();
        loop {
            match self.state {
                StripState::Outside => {
                    let Some(lt_pos) = self.pending.as_bytes().iter().position(|&b| b == b'<')
                    else {
                        out.push_str(&self.pending);
                        self.pending.clear();
                        break;
                    };
                    if lt_pos > 0 {
                        out.push_str(&self.pending[..lt_pos]);
                        self.pending.drain(..lt_pos);
                    }
                    let bytes = self.pending.as_bytes();
                    if bytes.len() >= OPEN_TAG.len() {
                        if bytes[..OPEN_TAG.len()].eq_ignore_ascii_case(OPEN_TAG) {
                            self.pending.drain(..OPEN_TAG.len());
                            self.state = StripState::Inside;
                        } else {
                            out.push('<');
                            self.pending.drain(..1);
                        }
                    } else if OPEN_TAG[..bytes.len()].eq_ignore_ascii_case(bytes) {
                        // Hold at most OPEN_TAG.len() - 1 = 6 ASCII bytes waiting for tag completion.
                        break;
                    } else {
                        out.push('<');
                        self.pending.drain(..1);
                    }
                }
                StripState::Inside => {
                    let Some(lt_pos) = self.pending.as_bytes().iter().position(|&b| b == b'<')
                    else {
                        self.account_think_bytes(self.pending.len())?;
                        self.pending.clear();
                        break;
                    };
                    if lt_pos > 0 {
                        self.account_think_bytes(lt_pos)?;
                        self.pending.drain(..lt_pos);
                    }
                    let bytes = self.pending.as_bytes();
                    if bytes.len() >= CLOSE_TAG.len() {
                        if bytes[..CLOSE_TAG.len()].eq_ignore_ascii_case(CLOSE_TAG) {
                            self.pending.drain(..CLOSE_TAG.len());
                            self.state = StripState::Outside;
                        } else {
                            self.account_think_bytes(1)?;
                            self.pending.drain(..1);
                        }
                    } else if CLOSE_TAG[..bytes.len()].eq_ignore_ascii_case(bytes) {
                        // Hold at most CLOSE_TAG.len() - 1 = 7 ASCII bytes waiting for closer.
                        break;
                    } else {
                        self.account_think_bytes(1)?;
                        self.pending.drain(..1);
                    }
                }
            }
        }
        Ok(out)
    }

    /// Flushes any trailing non-think text at stream end; unclosed `<think>` tails are dropped.
    pub fn finish(&mut self) -> Result<String, TriageError> {
        match self.state {
            StripState::Outside => Ok(std::mem::take(&mut self.pending)),
            StripState::Inside => {
                let remaining = self.pending.len();
                self.pending.clear();
                self.account_think_bytes(remaining)?;
                Ok(String::new())
            }
        }
    }

    fn account_think_bytes(&mut self, added: usize) -> Result<(), TriageError> {
        self.think_bytes = self.think_bytes.saturating_add(added);
        if self.think_bytes > self.max_think_bytes {
            return Err(TriageError::new(
                TriageErrorCode::ModelUnavailable,
                "model reasoning block exceeded bound",
            ));
        }
        Ok(())
    }
}

/// Non-streaming equivalent of [ThinkStripper], enforcing the same `MAX_THINK_BYTES` bound.
pub fn strip_think_blocks(text: &str) -> Result<String, TriageError> {
    let mut stripper = ThinkStripper::new();
    let mut out = stripper.push(text)?;
    out.push_str(&stripper.finish()?);
    Ok(out)
}
