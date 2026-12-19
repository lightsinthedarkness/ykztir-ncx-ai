//! Thin E1 provider wrapper: the client itself lives in crate::jev, as CONSTRAINTS.md §4
//! requires. The wrapper never forwards completion text — Jev may only ever see the
//! redacted slot-state probe.

use std::sync::Arc;

use crate::error::{TriageError, TriageErrorCode};
use crate::jev::JevClient;
use crate::state::TriageStage;

use super::{CompletionRequest, CompletionResponse, TriageModelClient, PROVIDER_JEV};

pub use crate::jev::{
    JevAnswer, JevConfig, JevPayload, QuestionType, SlotPresenceFlags, JEV_PAYLOAD_SCHEMA_VERSION,
    JEV_REDACTED_FIELDS,
};

pub struct JevProvider {
    client: Arc<JevClient>,
}

impl JevProvider {
    pub fn new(client: Arc<JevClient>) -> Self {
        Self { client }
    }

    pub fn client(&self) -> &Arc<JevClient> {
        &self.client
    }
}

#[async_trait::async_trait]
impl TriageModelClient for JevProvider {
    fn provider_id(&self) -> &'static str {
        PROVIDER_JEV
    }

    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<CompletionResponse, TriageError> {
        if !self.client.enabled() {
            return Err(TriageError::new(
                TriageErrorCode::ModelUnavailable,
                "Jev E1 is disabled",
            ));
        }
        let payload = JevPayload::probe(TriageStage::Interview);
        let answer = self.client.complete(&payload).await?;
        let estimated_tokens = {
            let chars = answer.content.chars().count();
            u32::try_from(chars / 4 + usize::from(chars % 4 != 0)).unwrap_or(u32::MAX)
        };
        Ok(CompletionResponse {
            provider_id: PROVIDER_JEV.to_string(),
            content: answer.content,
            estimated_tokens,
            usage: None,
            fallbacks: Vec::new(),
            timings: None,
        })
    }

    async fn health(&self) -> Result<(), TriageError> {
        if self.client.enabled() {
            Ok(())
        } else {
            Err(TriageError::new(
                TriageErrorCode::ModelUnavailable,
                "Jev E1 is disabled",
            ))
        }
    }
}
