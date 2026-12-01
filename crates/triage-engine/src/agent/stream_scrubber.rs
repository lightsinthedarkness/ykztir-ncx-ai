//! Secret scrubbing for streamed tokens.
//!
//! A streamed delta can split a secret across two deltas ("password=hu" then "nter2"), so
//! the scrubber buffers until a sentence boundary and only then runs `scrub_secrets` over the
//! whole sentence. A size cap keeps the buffer bounded when the model never ends a sentence.

use sop_core::scrub_secrets;

/// Flush as soon as the pending text reaches this many characters.
pub const MAX_PENDING_CHARS: usize = 512;
/// Never emit the last characters of a capped buffer: they may start a secret pattern.
pub const FLUSH_TAIL_GUARD_CHARS: usize = 128;

/// Line- and sentence-buffered secret scrubber for one streamed completion.
#[derive(Debug, Default)]
pub struct SecretStreamScrubber {
    pending: String,
}

impl SecretStreamScrubber {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pending(&self) -> &str {
        &self.pending
    }

    /// Appends a delta and returns the text that is now safe to emit (possibly empty).
    pub fn push(&mut self, delta: &str) -> String {
        self.pending.push_str(delta);
        match self.boundary() {
            Some(cut) => {
                let emitted: String = self.pending.drain(..cut).collect();
                scrub_secrets(&emitted)
            }
            None => String::new(),
        }
    }

    /// Flushes whatever is still buffered, scrubbed.
    pub fn finish(&mut self) -> String {
        let rest = std::mem::take(&mut self.pending);
        scrub_secrets(&rest)
    }

    fn boundary(&self) -> Option<usize> {
        if let Some(cut) = self.sentence_boundary() {
            return Some(cut);
        }
        if self.pending.chars().count() < MAX_PENDING_CHARS {
            return None;
        }
        Some(self.size_boundary())
    }

    /// End of the last complete sentence (punctuation followed by whitespace or end).
    fn sentence_boundary(&self) -> Option<usize> {
        let mut boundary = None;
        let mut chars = self.pending.char_indices().peekable();
        while let Some((index, ch)) = chars.next() {
            if matches!(ch, '\n' | '.' | '!' | '?' | ';') {
                let next = chars.peek().map(|(_, next)| *next);
                if next.is_none_or(char::is_whitespace) {
                    boundary = Some(index + ch.len_utf8());
                }
            }
        }
        boundary
    }

    /// Splits a capped buffer at the last whitespace, keeping a guarded tail.
    fn size_boundary(&self) -> usize {
        let chars = self.pending.chars().count();
        let keep = FLUSH_TAIL_GUARD_CHARS.min(chars / 2);
        let cut_char = chars - keep;
        let mut byte_cut = self.pending.len();
        for (count, (index, _)) in self.pending.char_indices().enumerate() {
            if count == cut_char {
                byte_cut = index;
                break;
            }
        }
        match self.pending[..byte_cut].rfind(char::is_whitespace) {
            Some(index) => index + 1,
            None => byte_cut,
        }
    }
}
