//! Secret scrubbing for streamed tokens.
//!
//! A streamed delta can split a secret across two deltas ("password=hu" then "nter2"), so
//! the scrubber buffers until a sentence boundary and only then runs `scrub_secrets` over the
//! whole sentence. Punctuation only flushes when the next character is real whitespace, and
//! an unclosed multi-line block (PEM, XML Password) blocks every flush until its closer
//! arrives, because scrubbing it line by line would let the body through.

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
        // A line-by-line flush would make the PEM/XML body visible to the regex engine as
        // separate fragments, so hold everything until the block closes or the stream ends.
        if self.has_unclosed_block() {
            return None;
        }
        if let Some(cut) = self.sentence_boundary() {
            return Some(cut);
        }
        if self.pending.chars().count() < MAX_PENDING_CHARS {
            return None;
        }
        Some(self.size_boundary())
    }

    /// True while a PEM or XML Password opener still has no matching closer.
    fn has_unclosed_block(&self) -> bool {
        let lower = self.pending.to_ascii_lowercase();
        match (lower.rfind("-----begin "), lower.rfind("-----end ")) {
            (Some(open), Some(close)) if open > close => return true,
            (Some(_), None) => return true,
            _ => {}
        }
        match (lower.rfind("<password"), lower.rfind("</password")) {
            (Some(open), Some(close)) if open > close => true,
            (Some(_), None) => true,
            _ => false,
        }
    }

    /// End of the last complete sentence or line.
    ///
    /// Punctuation only counts when a real whitespace follows it: at the end of the current
    /// buffer the next delta may still continue the secret ("password=abc!" + "def").
    fn sentence_boundary(&self) -> Option<usize> {
        let mut boundary = None;
        let mut chars = self.pending.char_indices().peekable();
        while let Some((index, ch)) = chars.next() {
            if ch == '\n' {
                boundary = Some(index + ch.len_utf8());
                continue;
            }
            if matches!(ch, '.' | '!' | '?' | ';') {
                let next = chars.peek().map(|(_, next)| *next);
                if next.is_some_and(char::is_whitespace) {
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
        // char_indices().rev() keeps multi-byte whitespace (NBSP, ideographic space) aligned
        // so the drain below can never split a codepoint.
        self.pending[..byte_cut]
            .char_indices()
            .rev()
            .find(|(_, ch)| ch.is_whitespace())
            .map(|(index, ch)| index + ch.len_utf8())
            .unwrap_or(byte_cut)
    }
}
