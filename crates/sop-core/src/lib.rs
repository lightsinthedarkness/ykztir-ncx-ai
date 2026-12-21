pub mod error;
pub mod evidence;
pub mod models;
pub mod scrubber;

pub use error::{SopIngestionError, SopIngestionErrorCode};
pub use evidence::{
    visible_slice_and_hash, visible_slice_audit_for_existing, EvidenceExclusionReason,
    EvidenceRecord, EvidenceStage, EvidenceTrailSummary, EvidenceTruncationReason,
    TurnEvidenceTrail, UnicodeScalarSpan, VisibleSliceAudit,
};
pub use models::{
    AssetReviewStatus, BlockType, CaptionStatus, ExtractedAsset, IngestResult, ParsedBlock,
    ParsedDocument, ParsedImage, SopChunk, SopMetadata, SopSegment, SourceType,
};
pub use scrubber::{scrub_secrets, REDACTED_EMAIL, REDACTED_NIK, REDACTED_PHONE, REDACTED_SECRET};

use sha2::{Digest, Sha256};
use std::fmt::Write;
use std::path::Path;

pub fn sha256_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn sha256_text(text: &str) -> String {
    sha256_bytes(text.as_bytes())
}

/// Canonical prefix for synthetic chunks emitted when a document has images/assets
/// but zero extractable text blocks (H10).
pub const IMAGE_ONLY_PLACEHOLDER_PREFIX: &str = "[Image-backed SOP document:";

/// Formats the canonical placeholder content for an image-only SOP document.
pub fn format_image_only_placeholder(heading: &str) -> String {
    format!("{IMAGE_ONLY_PLACEHOLDER_PREFIX} {heading}]")
}

/// Returns `true` when chunk content is empty or an explicit image-only placeholder
/// (either the canonical `[Image-backed SOP document: ...]` marker or a legacy `[...visual...]` marker).
pub fn is_image_only_placeholder(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with(IMAGE_ONLY_PLACEHOLDER_PREFIX) && trimmed.ends_with(']') {
        return true;
    }
    trimmed.starts_with('[')
        && trimmed.ends_with(']')
        && trimmed.to_ascii_lowercase().contains("visual")
}

fn segment_prefix(segment: SopSegment) -> &'static str {
    match segment {
        SopSegment::Ebis => "ebis",
        SopSegment::Retail => "retail",
        SopSegment::Wibs => "wibs",
        SopSegment::General => "general",
    }
}

fn sanitize_slug(raw: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        "doc".to_string()
    } else {
        slug
    }
}

/// Deterministic, Windows-safe, non-colliding document ID capped at <= 64 chars:
/// `{seg}-{slug_trunc}-{ext}-{hash6}`
pub fn make_doc_id(segment: SopSegment, filename: &str) -> String {
    let seg = segment_prefix(segment);
    let path = Path::new(filename);
    let basename = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    let stem = Path::new(basename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(basename);
    let ext_raw = Path::new(basename)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("noext");
    let mut ext = sanitize_slug(ext_raw);
    if ext.len() > 8 {
        ext.truncate(8);
    }

    let hash_full = sha256_text(&format!("{seg}:{}", basename.to_ascii_lowercase()));
    let hash6 = &hash_full[..6];

    let fixed_overhead = seg.len() + 1 + 1 + ext.len() + 1 + hash6.len();
    let max_slug_len = 64usize.saturating_sub(fixed_overhead).max(1);

    let mut slug = sanitize_slug(stem);
    if slug.len() > max_slug_len {
        slug.truncate(max_slug_len);
        while slug.ends_with('-') {
            slug.pop();
        }
        if slug.is_empty() {
            slug.push('d');
        }
    }

    format!("{seg}-{slug}-{ext}-{hash6}")
}
