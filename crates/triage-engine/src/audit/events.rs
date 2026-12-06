//! Adapter from the in-process [`AuditEvent`] to the hash-chained store (spec §4.3).

use std::sync::Arc;

use async_trait::async_trait;

use crate::audit::chain::{AuditAppend, AuditChain, AuditStore};
use crate::audit::{AuditEvent, AuditSink};
use crate::error::TriageError;

pub const FALLBACK_REQUEST_ID: &str = "engine";

/// Maps every auth / RBAC event into the append-only chain. The event detail is already
/// credential-free, and the chain adds `prev_hash`/`record_hash`.
pub struct ChainedAuditSink<S: AuditStore> {
    chain: AuditChain<S>,
    fallback_request_id: String,
}

impl<S: AuditStore> ChainedAuditSink<S> {
    pub fn new(store: Arc<S>) -> Self {
        Self {
            chain: AuditChain::new(store),
            fallback_request_id: FALLBACK_REQUEST_ID.to_string(),
        }
    }

    pub fn with_fallback_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.fallback_request_id = request_id.into();
        self
    }

    pub fn chain(&self) -> &AuditChain<S> {
        &self.chain
    }
}

#[async_trait]
impl<S: AuditStore> AuditSink for ChainedAuditSink<S> {
    async fn append(&self, event: AuditEvent) -> Result<(), TriageError> {
        let request_id = event
            .request_id
            .clone()
            .unwrap_or_else(|| self.fallback_request_id.clone());
        let session_id = event
            .detail
            .get("session_id")
            .and_then(|v| v.as_str())
            .and_then(|s| uuid::Uuid::parse_str(s).ok());
        let append = AuditAppend::new(event.kind.as_str(), request_id)
            .with_actor(event.actor_user_id)
            .with_session(session_id)
            .with_payload(event.detail);
        self.chain.append(append).await.map(|_| ())
    }
}
