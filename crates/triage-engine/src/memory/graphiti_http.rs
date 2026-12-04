//! Optional isolated Graphiti HTTP sidecar client (spec §4, CONSTRAINTS.md:16,62).
//!
//! Uses [`crate::http_client::build_pinned_local_client`] (loopback/RFC1918/ULA/Tailscale only,
//! `.no_proxy()`, `redirect::Policy::none()`, DNS pre-resolve + IP pinning) and caps response
//! bodies at 2 MiB. Outbound payloads are always scrubbed with [`sop_core::scrub_secrets`].

use std::fmt;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use serde::Serialize;
use sop_core::scrub_secrets;

use crate::error::{TriageError, TriageErrorCode};
use crate::http_client::{build_pinned_local_client, read_bounded_body, OutboundClientConfig};
use crate::memory::{truncate_chars, TemporalEpisode, MAX_SUMMARY_CHARS};

pub const MAX_GRAPHITI_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
pub const MIN_GRAPHITI_TIMEOUT_MS: u64 = 1_000;
pub const MAX_GRAPHITI_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_GRAPHITI_TIMEOUT_MS: u64 = 5_000;
pub const DEFAULT_GRAPHITI_GROUP_ID: &str = "ykztir-ncx-ai";

#[derive(Clone, PartialEq, Eq)]
pub struct GraphitiSidecarConfig {
    pub base_url: String,
    pub api_key: Option<String>,
    pub timeout_ms: u64,
    pub group_id: String,
}

impl fmt::Debug for GraphitiSidecarConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GraphitiSidecarConfig")
            .field("base_url", &"<REDACTED>")
            .field("api_key", &self.api_key.as_ref().map(|_| "<REDACTED>"))
            .field("timeout_ms", &self.timeout_ms)
            .field("group_id", &self.group_id)
            .finish()
    }
}

pub fn is_valid_group_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl GraphitiSidecarConfig {
    pub fn validate(&self) -> Result<(), TriageError> {
        let trimmed = self.base_url.trim();
        if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "TRIAGE_GRAPHITI_BASE_URL must start with http:// or https://",
            ));
        }
        if !(MIN_GRAPHITI_TIMEOUT_MS..=MAX_GRAPHITI_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!(
                    "TRIAGE_GRAPHITI_TIMEOUT_MS must be within {MIN_GRAPHITI_TIMEOUT_MS}..={MAX_GRAPHITI_TIMEOUT_MS}"
                ),
            ));
        }
        if !is_valid_group_id(&self.group_id) {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "TRIAGE_GRAPHITI_GROUP_ID must be 1..=64 ASCII alphanumeric, '-' or '_' characters",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
struct GraphitiEpisodePayload {
    group_id: String,
    name: String,
    episode_body: String,
    source_description: String,
    reference_time: String,
}

pub struct GraphitiSidecarClient {
    config: GraphitiSidecarConfig,
    client: reqwest::Client,
    episodes_url: String,
    health_url: String,
}

impl fmt::Debug for GraphitiSidecarClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GraphitiSidecarClient")
            .field("config", &self.config)
            .finish()
    }
}

impl GraphitiSidecarClient {
    pub fn new(config: GraphitiSidecarConfig) -> Result<Self, TriageError> {
        config.validate()?;
        let base = config.base_url.trim().trim_end_matches('/').to_string();
        let http_cfg = OutboundClientConfig {
            timeout_ms: config.timeout_ms,
            ..OutboundClientConfig::default()
        };
        let client = build_pinned_local_client(&base, &http_cfg)?;
        let episodes_url = format!("{base}/episodes");
        let health_url = format!("{base}/healthcheck");
        Ok(Self {
            config,
            client,
            episodes_url,
            health_url,
        })
    }

    /// Best-effort sync of a scrubbed bi-temporal episode to the optional Graphiti sidecar.
    pub async fn sync_episode(&self, episode: &TemporalEpisode) -> Result<(), TriageError> {
        let payload = GraphitiEpisodePayload {
            group_id: self.config.group_id.clone(),
            name: truncate_chars(&scrub_secrets(&episode.source_ref), 128),
            episode_body: truncate_chars(&scrub_secrets(&episode.summary), MAX_SUMMARY_CHARS),
            source_description: format!(
                "{}:{}",
                episode.episode_kind.as_str(),
                episode.role_acl.as_str()
            ),
            reference_time: episode.valid_at.to_rfc3339(),
        };

        let mut req = self
            .client
            .post(&self.episodes_url)
            .timeout(Duration::from_millis(self.config.timeout_ms))
            .header(CONTENT_TYPE, "application/json")
            .json(&payload);
        if let Some(ref key) = self.config.api_key {
            req = req.header(AUTHORIZATION, format!("Bearer {key}"));
        }

        let mut resp = req.send().await.map_err(|_| {
            TriageError::new(
                TriageErrorCode::DependencyUnavailable,
                "graphiti sidecar episode sync request failed",
            )
        })?;
        let status = resp.status();
        let _body = read_bounded_body(&mut resp, MAX_GRAPHITI_RESPONSE_BYTES).await?;
        if !status.is_success() {
            return Err(TriageError::new(
                TriageErrorCode::DependencyUnavailable,
                format!("graphiti sidecar returned HTTP {}", status.as_u16()),
            ));
        }
        Ok(())
    }

    pub async fn health_check(&self) -> bool {
        let mut req = self
            .client
            .get(&self.health_url)
            .timeout(Duration::from_millis(self.config.timeout_ms));
        if let Some(ref key) = self.config.api_key {
            req = req.header(AUTHORIZATION, format!("Bearer {key}"));
        }
        let Ok(mut resp) = req.send().await else {
            return false;
        };
        let status = resp.status();
        let _ = read_bounded_body(&mut resp, MAX_GRAPHITI_RESPONSE_BYTES).await;
        status.is_success()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::{EpisodeKind, MemoryRoleAcl};
    use chrono::Utc;
    use sop_core::SopSegment;
    use uuid::Uuid;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn sample_episode(summary: &str) -> TemporalEpisode {
        TemporalEpisode {
            episode_id: Uuid::new_v4(),
            episode_kind: EpisodeKind::SopRevision,
            segment: SopSegment::Ebis,
            role_acl: MemoryRoleAcl::AllOffice,
            source_ref: "doc:sop-1:v1".to_string(),
            summary: summary.to_string(),
            valid_at: Utc::now(),
            created_at: Utc::now(),
            sidecar_synced: false,
            content_sha256: "a".repeat(64),
        }
    }

    #[test]
    fn config_rejects_public_imds_and_redacts_debug() {
        let cfg = GraphitiSidecarConfig {
            base_url: "http://127.0.0.1:8085".to_string(),
            api_key: Some("super-secret-graphiti-key".to_string()),
            timeout_ms: 5_000,
            group_id: "ykztir-ncx-ai".to_string(),
        };
        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("super-secret-graphiti-key"));
        assert!(!dbg.contains("127.0.0.1:8085"));
        assert!(dbg.contains("<REDACTED>"));

        let bad_public = GraphitiSidecarConfig {
            base_url: "http://8.8.8.8:8085".to_string(),
            api_key: None,
            timeout_ms: 5_000,
            group_id: "ykztir-ncx-ai".to_string(),
        };
        assert!(GraphitiSidecarClient::new(bad_public).is_err());

        let bad_imds = GraphitiSidecarConfig {
            base_url: "http://169.254.169.254/latest".to_string(),
            api_key: None,
            timeout_ms: 5_000,
            group_id: "ykztir-ncx-ai".to_string(),
        };
        assert!(GraphitiSidecarClient::new(bad_imds).is_err());

        let bad_timeout = GraphitiSidecarConfig {
            base_url: "http://127.0.0.1:8085".to_string(),
            api_key: None,
            timeout_ms: 500,
            group_id: "ykztir-ncx-ai".to_string(),
        };
        assert!(bad_timeout.validate().is_err());
    }

    #[tokio::test]
    async fn sidecar_client_scrubs_outbound_payload_and_handles_500() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/episodes"))
            .respond_with(ResponseTemplate::new(202).set_body_string(r#"{"ok":true}"#))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/healthcheck"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;

        let client = GraphitiSidecarClient::new(GraphitiSidecarConfig {
            base_url: server.uri(),
            api_key: Some("secret-token-123".to_string()),
            timeout_ms: 5_000,
            group_id: "ykztir-ncx-ai".to_string(),
        })
        .expect("client");

        assert!(client.health_check().await);
        let ep = sample_episode("SOP with -storepass TopSecret99 and SBL-EXL-00151");
        client.sync_episode(&ep).await.expect("sync ok");

        let reqs = server.received_requests().await.expect("reqs");
        let post = reqs
            .iter()
            .find(|r| r.url.path() == "/episodes")
            .expect("post");
        let body = String::from_utf8_lossy(&post.body);
        assert!(!body.contains("TopSecret99"));
        assert!(body.contains("SBL-EXL-00151"));

        let err_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/episodes"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&err_server)
            .await;
        let err_client = GraphitiSidecarClient::new(GraphitiSidecarConfig {
            base_url: err_server.uri(),
            api_key: None,
            timeout_ms: 5_000,
            group_id: "ykztir-ncx-ai".to_string(),
        })
        .expect("err client");
        assert!(err_client.sync_episode(&ep).await.is_err());
        assert!(!err_client.health_check().await);
    }
}
