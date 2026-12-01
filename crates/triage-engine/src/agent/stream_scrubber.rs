//! Secret scrubbing for streamed tokens.
//!
//! A streamed delta can split a secret across two deltas ("password=hu" then "nter2"), so
//! the scrubber buffers until a sentence boundary and only then runs `scrub_secrets` over the
//! whole sentence. Punctuation only flushes when the next character is real whitespace, and
//! an unclosed multi-line block (PEM, XML Password including namespace prefixes) blocks every
//! flush until its complete closer arrives, never draining earlier than the closer's end.

use sop_core::scrub_secrets;

/// Flush as soon as the pending text reaches this many characters.
pub const MAX_PENDING_CHARS: usize = 512;
/// Never emit the last characters of a capped buffer: they may start a secret pattern.
pub const FLUSH_TAIL_GUARD_CHARS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockState {
    None,
    Unclosed,
    ClosedThrough(usize),
}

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
        // separate fragments, so hold everything until the complete closer arrives and never
        // cut earlier than the closing marker's end.
        match self.block_state() {
            BlockState::Unclosed => return None,
            BlockState::ClosedThrough(min_cut) => {
                return Some(
                    self.sentence_boundary()
                        .map_or(min_cut, |cut| cut.max(min_cut)),
                );
            }
            BlockState::None => {}
        }
        if let Some(cut) = self.sentence_boundary() {
            return Some(cut);
        }
        if self.pending.chars().count() < MAX_PENDING_CHARS {
            return None;
        }
        Some(self.size_boundary())
    }

    /// Evaluates PEM and XML Password block state on `self.pending`.
    /// `to_ascii_lowercase` preserves exact UTF-8 byte offsets.
    fn block_state(&self) -> BlockState {
        let lower = self.pending.to_ascii_lowercase();
        let pem = pem_block_state(&lower);
        let xml = xml_password_block_state(&lower);
        match (pem, xml) {
            (BlockState::Unclosed, _) | (_, BlockState::Unclosed) => BlockState::Unclosed,
            (BlockState::ClosedThrough(a), BlockState::ClosedThrough(b)) => {
                BlockState::ClosedThrough(a.max(b))
            }
            (BlockState::ClosedThrough(a), BlockState::None)
            | (BlockState::None, BlockState::ClosedThrough(a)) => BlockState::ClosedThrough(a),
            (BlockState::None, BlockState::None) => BlockState::None,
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

/// Checks `-----begin ...` vs complete `-----end ...private key-----` closing marker.
fn pem_block_state(lower: &str) -> BlockState {
    let Some(open) = lower.rfind("-----begin ") else {
        return BlockState::None;
    };
    let tail = &lower[open..];
    let Some(rel_end) = tail.rfind("-----end ") else {
        return BlockState::Unclosed;
    };
    let end_tail = &tail[rel_end..];
    let suffix = "private key-----";
    match end_tail.find(suffix) {
        Some(rel_suffix) => BlockState::ClosedThrough(open + rel_end + rel_suffix + suffix.len()),
        None => BlockState::Unclosed,
    }
}

fn is_ns_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
}

/// Skips an optional XML namespace prefix (`ns:`) at the start of `s`.
fn strip_optional_ns(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && is_ns_byte(bytes[i]) {
        i += 1;
    }
    if i > 0 && bytes.get(i) == Some(&b':') {
        &s[i + 1..]
    } else {
        s
    }
}

/// Checks non-self-closing `<(?:ns:)?password...>` vs complete `</(?:ns:)?password>`.
fn xml_password_block_state(lower: &str) -> BlockState {
    let mut last_open_after_gt: Option<usize> = None;
    let mut offset = 0;
    while let Some(rel_lt) = lower[offset..].find('<') {
        let lt = offset + rel_lt;
        let after_lt = &lower[lt + 1..];
        if !after_lt.starts_with('/') {
            let name_part = strip_optional_ns(after_lt);
            if let Some(after_pw) = name_part.strip_prefix("password") {
                match after_pw.as_bytes().first().copied() {
                    None => return BlockState::Unclosed,
                    Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n') => {
                        match lower[lt + 1..].find('>') {
                            None => return BlockState::Unclosed,
                            Some(rel_gt) => {
                                let gt = lt + 1 + rel_gt;
                                let is_self_closing =
                                    lower.as_bytes().get(gt.saturating_sub(1)) == Some(&b'/');
                                if !is_self_closing {
                                    last_open_after_gt = Some(gt + 1);
                                }
                            }
                        }
                    }
                    Some(b'/') => {
                        // Self-closing `<Password/>` (or partial `<Password/`): never opens a block.
                    }
                    Some(_) => {}
                }
            }
        }
        offset = lt + 1;
    }

    let Some(search_start) = last_open_after_gt else {
        return BlockState::None;
    };

    // Find the last complete `</(?:ns:)?password>` after the opening tag.
    let mut close_end: Option<usize> = None;
    let mut scan = search_start;
    while let Some(rel_close) = lower[scan..].find("</") {
        let close_start = scan + rel_close;
        let after_slash = &lower[close_start + 2..];
        let name_part = strip_optional_ns(after_slash);
        if name_part.starts_with("password>") {
            let consumed = (after_slash.len() - name_part.len()) + "password>".len();
            close_end = Some(close_start + 2 + consumed);
        }
        scan = close_start + 2;
    }

    match close_end {
        Some(end) => BlockState::ClosedThrough(end),
        None => BlockState::Unclosed,
    }
}
