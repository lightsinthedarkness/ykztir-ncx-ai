//! Optional self-hosted Langfuse trace source (spec §4.2, §2 H5):
//! Uses `build_pinned_local_client` (private/loopback IP pinning, `.no_proxy()`, no redirects),
//! `read_bounded_body(2 MiB)`, and redacted Basic Auth `Debug`.

use std::fmt;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use sop_core::{scrub_secrets, SopSegment};
use triage_engine::{
    build_pinned_local_client, read_bounded_body, OutboundClientConfig, TriageError,
    TriageErrorCode,
};
use uuid::Uuid;

use crate::sampler::TraceCandidate;
use crate::source::TraceSource;

pub const MAX_LANGFUSE_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone)]
pub struct LangfuseSourceConfig {
    pub base_url: String,
    pub public_key: String,
    pub secret_key: String,
    pub http: OutboundClientConfig,
}

impl fmt::Debug for LangfuseSourceConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LangfuseSourceConfig")
            .field("base_url", &self.base_url)
            .field("public_key", &"<REDACTED>")
            .field("secret_key", &"<REDACTED>")
            .finish()
    }
}

pub struct LangfuseTraceSource {
    client: reqwest::Client,
    base_url: String,
    auth_header: String,
}

impl fmt::Debug for LangfuseTraceSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LangfuseTraceSource")
            .field("base_url", &self.base_url)
            .field("auth_header", &"<REDACTED>")
            .finish()
    }
}

impl LangfuseTraceSource {
    pub fn new(cfg: LangfuseSourceConfig) -> Result<Self, TriageError> {
        let client = build_pinned_local_client(&cfg.base_url, &cfg.http)?;
        let creds = format!("{}:{}", cfg.public_key, cfg.secret_key);
        let auth_header = format!("Basic {}", STANDARD.encode(creds.as_bytes()));
        Ok(Self {
            client,
            base_url: cfg.base_url.trim_end_matches('/').to_string(),
            auth_header,
        })
    }
}

#[derive(Debug, Deserialize)]
struct LangfuseListResponse {
    #[serde(default)]
    data: Vec<LangfuseTraceItem>,
}

#[derive(Debug, Deserialize)]
struct LangfuseTraceItem {
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    timestamp: Option<DateTime<Utc>>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    metadata: serde_json::Value,
    #[serde(default)]
    output: serde_json::Value,
}

#[async_trait::async_trait]
impl TraceSource for LangfuseTraceSource {
    fn kind(&self) -> &'static str {
        "langfuse"
    }

    async fn fetch_candidates(
        &self,
        since: DateTime<Utc>,
        until: DateTime<Utc>,
        limit: usize,
    ) -> Result<Vec<TraceCandidate>, TriageError> {
        let clamped = limit.clamp(1, 100);
        let url = format!(
            "{}/api/public/traces?limit={clamped}&fromTimestamp={}&toTimestamp={}",
            self.base_url,
            since.to_rfc3339(),
            until.to_rfc3339()
        );
        self.fetch_traces(&url, until).await
    }

    async fn fetch_candidates_by_ids(
        &self,
        ids: &[Uuid],
    ) -> Result<Vec<TraceCandidate>, TriageError> {
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let url = format!("{}/api/public/traces?sessionId={id}&limit=1", self.base_url);
            if let Some(trace) = self
                .fetch_traces(&url, Utc::now())
                .await?
                .into_iter()
                .find(|c| c.session_id == *id)
            {
                out.push(trace);
            }
        }
        Ok(out)
    }
}

impl LangfuseTraceSource {
    async fn fetch_traces(
        &self,
        url: &str,
        until: DateTime<Utc>,
    ) -> Result<Vec<TraceCandidate>, TriageError> {
        let mut resp = self
            .client
            .get(url)
            .header(reqwest::header::AUTHORIZATION, &self.auth_header)
            .send()
            .await
            .map_err(|_| {
                TriageError::new(
                    TriageErrorCode::DependencyUnavailable,
                    "langfuse trace fetch failed",
                )
            })?;
        if !resp.status().is_success() {
            return Err(TriageError::new(
                TriageErrorCode::DependencyUnavailable,
                format!("langfuse returned HTTP {}", resp.status().as_u16()),
            ));
        }
        let body = read_bounded_body(&mut resp, MAX_LANGFUSE_RESPONSE_BYTES).await?;
        let parsed: LangfuseListResponse = serde_json::from_slice(&body).map_err(|_| {
            TriageError::new(
                TriageErrorCode::DependencyUnavailable,
                "langfuse returned malformed JSON",
            )
        })?;

        let mut out = Vec::new();
        for item in parsed.data {
            let Some(sid_str) = item.session_id.as_deref() else {
                continue;
            };
            let Ok(session_id) = Uuid::parse_str(sid_str) else {
                continue;
            };
            let segment = match item
                .metadata
                .get("segment")
                .and_then(|v| v.as_str())
                .unwrap_or("GENERAL")
            {
                "EBIS" => SopSegment::Ebis,
                "RETAIL" => SopSegment::Retail,
                "WIBS" => SopSegment::Wibs,
                _ => SopSegment::General,
            };
            let has_tag = |t: &str| item.tags.iter().any(|x| x.eq_ignore_ascii_case(t));
            let excerpt = scrub_secrets(&item.output.to_string());
            out.push(TraceCandidate {
                session_id,
                segment,
                had_error: has_tag("error"),
                had_gap: has_tag("no_sop_match") || has_tag("sop_gap"),
                had_refusal: has_tag("zero_db_refusal") || has_tag("injection_refused"),
                had_post_confirm_correction: has_tag("post_confirm_correction"),
                message_count: 1,
                transcript_excerpt: excerpt.chars().take(1_200).collect(),
                judge_evidence: Vec::new(),
                created_at: item.timestamp.unwrap_or(until),
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn langfuse_source_fetches_and_scrubs_and_redacts_debug() {
        let server = MockServer::start().await;
        let sid = Uuid::new_v4();
        let payload = serde_json::json!({
            "data": [{
                "sessionId": sid.to_string(),
                "timestamp": "2026-12-04T10:00:00Z",
                "tags": ["sop_gap"],
                "metadata": { "segment": "EBIS" },
                "output": "keytool -storepass secret999"
            }]
        });
        Mock::given(method("GET"))
            .and(path("/api/public/traces"))
            .respond_with(ResponseTemplate::new(200).set_body_json(payload))
            .mount(&server)
            .await;

        let cfg = LangfuseSourceConfig {
            base_url: server.uri(),
            public_key: "pk-test".to_string(),
            secret_key: "sk-very-secret".to_string(),
            http: OutboundClientConfig::default(),
        };
        assert!(!format!("{cfg:?}").contains("sk-very-secret"));
        let source = LangfuseTraceSource::new(cfg).expect("source");
        assert!(!format!("{source:?}").contains("sk-very-secret"));

        let items = source
            .fetch_candidates(Utc::now(), Utc::now(), 10)
            .await
            .expect("fetch");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].session_id, sid);
        assert_eq!(items[0].segment, SopSegment::Ebis);
        assert!(items[0].had_gap);
        assert!(!items[0].transcript_excerpt.contains("secret999"));
    }

    #[test]
    fn langfuse_source_rejects_public_ip() {
        let cfg = LangfuseSourceConfig {
            base_url: "http://8.8.8.8:3000".to_string(),
            public_key: "pk".to_string(),
            secret_key: "sk".to_string(),
            http: OutboundClientConfig::default(),
        };
        assert!(LangfuseTraceSource::new(cfg).is_err());
    }
}
