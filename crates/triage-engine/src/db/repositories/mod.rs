//! SQL adapters and offline fakes for the five repository ports (spec §12).
//!
//! Every adapter is thin glue over runtime `sqlx::query` calls (Decision D2) so the offline
//! suite never needs a database; the domain rules live in the traits, the fakes and the
//! service layer.

use sop_core::{AssetReviewStatus, SopSegment, SourceType};

use crate::error::{TriageError, TriageErrorCode};

pub mod assets;
pub mod documents;
pub mod feedback;
pub mod gaps;
pub mod hermes;
pub mod refresh_tokens;
pub mod sessions;
pub mod users;

pub fn segment_to_str(segment: SopSegment) -> &'static str {
    match segment {
        SopSegment::Ebis => "EBIS",
        SopSegment::Retail => "RETAIL",
        SopSegment::Wibs => "WIBS",
        SopSegment::General => "GENERAL",
    }
}

pub fn parse_segment(raw: &str) -> Result<SopSegment, TriageError> {
    match raw {
        "EBIS" => Ok(SopSegment::Ebis),
        "RETAIL" => Ok(SopSegment::Retail),
        "WIBS" => Ok(SopSegment::Wibs),
        "GENERAL" => Ok(SopSegment::General),
        _ => Err(TriageError::new(
            TriageErrorCode::Internal,
            "database returned an unknown SopSegment",
        )),
    }
}

pub fn source_type_to_str(source_type: SourceType) -> &'static str {
    match source_type {
        SourceType::Sop => "sop",
        SourceType::DomainPack => "domain_pack",
    }
}

pub fn parse_source_type(raw: &str) -> Result<SourceType, TriageError> {
    match raw {
        "sop" => Ok(SourceType::Sop),
        "domain_pack" => Ok(SourceType::DomainPack),
        _ => Err(TriageError::new(
            TriageErrorCode::Internal,
            "database returned an unknown SourceType",
        )),
    }
}

pub fn review_status_to_str(status: AssetReviewStatus) -> &'static str {
    match status {
        AssetReviewStatus::PendingReview => "pending_review",
        AssetReviewStatus::Approved => "approved",
        AssetReviewStatus::Rejected => "rejected",
    }
}

pub fn parse_review_status(raw: &str) -> Result<AssetReviewStatus, TriageError> {
    match raw {
        "pending_review" => Ok(AssetReviewStatus::PendingReview),
        "approved" => Ok(AssetReviewStatus::Approved),
        "rejected" => Ok(AssetReviewStatus::Rejected),
        _ => Err(TriageError::new(
            TriageErrorCode::Internal,
            "database returned an unknown AssetReviewStatus",
        )),
    }
}
