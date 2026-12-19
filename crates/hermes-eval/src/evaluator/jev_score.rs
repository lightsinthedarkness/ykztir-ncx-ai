//! Thin wrapper over `triage_engine::jev::JevClient::score` (Exception E1, `CONSTRAINTS.md:55`)
//! with mandatory offline fallback to `LocalJudgeEvaluator` (`judge_fallback = true`).

use triage_engine::{JevClient, RedactedEvalSummary, TriageError};

use crate::evaluator::{EvalVerdict, LocalJudgeEvaluator, TraceEvaluator};
use crate::sampler::TraceCandidate;

#[derive(Debug, Clone)]
pub struct JevScoreEvaluator {
    jev: Option<JevClient>,
    fallback: LocalJudgeEvaluator,
}

impl JevScoreEvaluator {
    pub fn new(jev: Option<JevClient>, fallback: LocalJudgeEvaluator) -> Self {
        Self { jev, fallback }
    }
}

#[async_trait::async_trait]
impl TraceEvaluator for JevScoreEvaluator {
    async fn evaluate(&self, candidate: &TraceCandidate) -> Result<EvalVerdict, TriageError> {
        if let Some(client) = &self.jev {
            if client.enabled() {
                let summary = RedactedEvalSummary {
                    schema_version: 1,
                    segment: candidate.segment,
                    message_count: u32::try_from(candidate.message_count).unwrap_or(u32::MAX),
                    had_error: candidate.had_error,
                    had_gap: candidate.had_gap,
                    had_refusal: candidate.had_refusal,
                    had_post_confirm_correction: candidate.had_post_confirm_correction,
                    citation_count: 0,
                    has_advisory_disclaimer: !candidate.had_refusal,
                };
                if let Ok(verdict) = client.score(&summary).await {
                    return Ok(EvalVerdict {
                        judge_provider: "jev_e1".to_string(),
                        judge_fallback: false,
                        faithfulness_score: Some(verdict.faithfulness_score),
                        discipline_ok: verdict.discipline_ok,
                        advisory_only_ok: verdict.advisory_only_ok,
                        failure_category: None,
                        reason: verdict.reason,
                        // H7: Jev E1 only ever receives `RedactedEvalSummary`; it must never
                        // claim attribution to the local scrubbed excerpt or judge_evidence.
                        included_evidence_count: 0,
                        excluded_evidence_count: 0,
                        excerpt_evaluated: false,
                        visible_evidence_sha256_prefix: None,
                    });
                }
                let mut fb = self.fallback.evaluate(candidate).await?;
                fb.judge_fallback = true;
                return Ok(fb);
            }
        }
        self.fallback.evaluate(candidate).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use serde_json::json;
    use sop_core::SopSegment;
    use triage_engine::{JevConfig, OutboundClientConfig};
    use uuid::Uuid;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use crate::evaluator::LocalJudgeConfig;

    #[tokio::test]
    async fn jev_evaluator_falls_back_to_local_judge_when_jev_fails() {
        let jev_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/systemone"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&jev_server)
            .await;

        let local_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "choices": [{
                    "message": {
                        "content": "{\"faithfulness_score\": 0.96, \"discipline_ok\": true, \"advisory_only_ok\": true, \"reason\": \"fallback ok\"}"
                    }
                }]
            })))
            .mount(&local_server)
            .await;

        let jev_client = JevClient::new(
            JevConfig::new(jev_server.uri(), "test-key", true),
            &OutboundClientConfig::default(),
        )
        .expect("jev client");
        let local = LocalJudgeEvaluator::new(LocalJudgeConfig {
            base_url: local_server.uri(),
            model: "local".to_string(),
            api_key: None,
            http: OutboundClientConfig::default(),
        })
        .expect("local");

        let eval = JevScoreEvaluator::new(Some(jev_client), local);
        let verdict = eval
            .evaluate(&TraceCandidate {
                session_id: Uuid::new_v4(),
                segment: SopSegment::Retail,
                had_error: false,
                had_gap: false,
                had_refusal: false,
                had_post_confirm_correction: false,
                message_count: 2,
                transcript_excerpt: "user: test".to_string(),
                judge_evidence: Vec::new(),
                created_at: Utc::now(),
            })
            .await
            .expect("fallback verdict");
        assert!(verdict.judge_fallback);
        assert_eq!(verdict.judge_provider, "local");
        assert_eq!(verdict.faithfulness_score, Some(0.96));
    }
}
