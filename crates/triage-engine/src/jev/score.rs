//! Exception E1 `Score` primitive for Loop 2 synthetic/redacted evaluation
//! (`CONSTRAINTS.md` §4: all Jev outbound calls live strictly under `crates/triage-engine/src/jev/**`).
//!
//! [`RedactedEvalSummary`] structurally prohibits raw SOP text, user transcripts, IP addresses,
//! or credentials from ever crossing the wire.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sop_core::{scrub_secrets, SopSegment};

use crate::error::{TriageError, TriageErrorCode};
use crate::http_client::read_bounded_body;

use super::client::{JevClient, JEV_ENDPOINT_PATH, MAX_JEV_RESPONSE_BYTES};

pub const MAX_JEV_SCORE_PAYLOAD_BYTES: usize = 4 * 1024;

/// Strictly structural, privacy-safe summary of one triage session for Exception E1 `Score`.
/// Contains only enums, counts, and booleans — never raw SOP text, logs, IPs, or secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RedactedEvalSummary {
    pub schema_version: u8,
    pub segment: SopSegment,
    pub message_count: u32,
    pub had_error: bool,
    pub had_gap: bool,
    pub had_refusal: bool,
    pub had_post_confirm_correction: bool,
    pub citation_count: u32,
    pub has_advisory_disclaimer: bool,
}

impl RedactedEvalSummary {
    pub fn to_bounded_json(&self) -> Result<String, TriageError> {
        let serialized = serde_json::to_string(self).map_err(|_| {
            TriageError::new(
                TriageErrorCode::Internal,
                "failed to serialize RedactedEvalSummary",
            )
        })?;
        if serialized.len() > MAX_JEV_SCORE_PAYLOAD_BYTES {
            return Err(TriageError::new(
                TriageErrorCode::PayloadTooLarge,
                "RedactedEvalSummary exceeds 4 KiB E1 cap",
            ));
        }
        Ok(serialized)
    }
}

/// Calibrated score returned by Jev `/v1/systemone` in `Score` mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JevScoreVerdict {
    pub faithfulness_score: f32,
    pub discipline_ok: bool,
    pub advisory_only_ok: bool,
    pub reason: String,
}

#[derive(Debug, Deserialize)]
struct JevScoreRaw {
    faithfulness_score: f32,
    discipline_ok: bool,
    advisory_only_ok: bool,
    #[serde(default)]
    reason: String,
}

impl JevClient {
    /// Evaluates a strictly redacted session summary via Exception E1 `Score`.
    /// Fails closed when `enabled == false` or upstream returns malformed/out-of-range scores.
    pub async fn score(
        &self,
        summary: &RedactedEvalSummary,
    ) -> Result<JevScoreVerdict, TriageError> {
        if !self.enabled() {
            return Err(TriageError::new(
                TriageErrorCode::ModelUnavailable,
                "Jev E1 score is disabled",
            ));
        }
        let summary_json = summary.to_bounded_json()?;
        let body = json!({
            "model": &self.config().model,
            "mode": "score",
            "payload": serde_json::from_str::<serde_json::Value>(&summary_json).unwrap_or_default(),
        });
        let url = format!(
            "{}{}",
            self.config().base_url.trim_end_matches('/'),
            JEV_ENDPOINT_PATH
        );
        let mut resp = self
            .http_client()
            .post(&url)
            .bearer_auth(&self.config().api_key)
            .json(&body)
            .send()
            .await
            .map_err(|_| {
                TriageError::new(
                    TriageErrorCode::ModelUnavailable,
                    "Jev E1 score request failed",
                )
            })?;
        if !resp.status().is_success() {
            return Err(TriageError::new(
                TriageErrorCode::ModelUnavailable,
                format!("Jev E1 score returned HTTP {}", resp.status().as_u16()),
            ));
        }
        let bytes = read_bounded_body(&mut resp, MAX_JEV_RESPONSE_BYTES).await?;
        let raw: JevScoreRaw = serde_json::from_slice(&bytes).map_err(|_| {
            TriageError::new(
                TriageErrorCode::ModelUnavailable,
                "Jev E1 score returned malformed JSON",
            )
        })?;
        if !raw.faithfulness_score.is_finite() || !(0.0..=1.0).contains(&raw.faithfulness_score) {
            return Err(TriageError::new(
                TriageErrorCode::ModelUnavailable,
                "Jev E1 faithfulness_score out of 0.0..=1.0 range",
            ));
        }
        let reason = scrub_secrets(&raw.reason).chars().take(500).collect();
        Ok(JevScoreVerdict {
            faithfulness_score: raw.faithfulness_score,
            discipline_ok: raw.discipline_ok,
            advisory_only_ok: raw.advisory_only_ok,
            reason,
        })
    }
}
