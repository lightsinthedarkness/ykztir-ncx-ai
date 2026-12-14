//! Optional `HttpGitPrSink` for opening Draft PRs on self-hosted Gitea/GitLab/GitHub
//! (spec §4.4, §2 H3/H5, Gate G1 v2 minor note #3):
//! - Uses `build_pinned_https_client` (HTTPS-only non-loopback, IMDS/link-local block, DNS pinning).
//! - Uses `read_bounded_body(256 KiB)`.
//! - Opens Draft PRs ONLY (`draft: true`); exposes NO merge capability.

use std::fmt;

use serde::Deserialize;
use serde_json::json;
use triage_engine::{
    build_pinned_https_client, read_bounded_body, OutboundClientConfig, TriageError,
    TriageErrorCode,
};

use crate::proposal::engine::{
    regression_proposal_path_for_branch, validate_branch_name, validate_proposed_skill_content,
    validate_regression_case_yaml,
};
use crate::proposal::{GitPrSink, PrSubmission, ProposalSubmission};

pub const MAX_GIT_PR_RESPONSE_BYTES: usize = 256 * 1024;

#[derive(Clone)]
pub struct HttpGitPrConfig {
    pub api_base_url: String,
    pub owner: String,
    pub repo: String,
    pub base_branch: String,
    pub bearer_token: String,
    pub http: OutboundClientConfig,
}

impl fmt::Debug for HttpGitPrConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpGitPrConfig")
            .field("api_base_url", &self.api_base_url)
            .field("owner", &self.owner)
            .field("repo", &self.repo)
            .field("base_branch", &self.base_branch)
            .field("bearer_token", &"<REDACTED>")
            .finish()
    }
}

pub struct HttpGitPrSink {
    client: reqwest::Client,
    cfg: HttpGitPrConfig,
}

impl fmt::Debug for HttpGitPrSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpGitPrSink")
            .field("cfg", &self.cfg)
            .finish()
    }
}

impl HttpGitPrSink {
    pub fn new(cfg: HttpGitPrConfig) -> Result<Self, TriageError> {
        if cfg.bearer_token.trim().is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "HttpGitPrSink bearer_token must not be empty",
            ));
        }
        let client = build_pinned_https_client(&cfg.api_base_url, &cfg.http)?;
        Ok(Self { client, cfg })
    }
}

#[derive(Debug, Deserialize)]
struct DraftPrResponse {
    html_url: Option<String>,
}

#[async_trait::async_trait]
impl GitPrSink for HttpGitPrSink {
    async fn submit_proposal(
        &self,
        proposal: &ProposalSubmission<'_>,
    ) -> Result<PrSubmission, TriageError> {
        validate_branch_name(proposal.branch_name)?;
        let _ = validate_proposed_skill_content(
            proposal.target_path,
            proposal.segment,
            proposal.proposed_content,
        )?;
        let regression_case_path = match proposal
            .regression_case_yaml
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw_yaml) => {
                let _ = validate_regression_case_yaml(raw_yaml)?;
                Some(regression_proposal_path_for_branch(proposal.branch_name)?)
            }
            None => None,
        };

        let url = format!(
            "{}/repos/{}/{}/pulls",
            self.cfg.api_base_url.trim_end_matches('/'),
            self.cfg.owner,
            self.cfg.repo
        );
        let reg_line = regression_case_path
            .as_deref()
            .map(|p| format!("\nRegression case: `{p}`"))
            .unwrap_or_default();
        let payload = json!({
            "title": proposal.title,
            "head": proposal.branch_name,
            "base": self.cfg.base_branch,
            "body": format!(
                "{}\n\nTarget: `{}`{reg_line}\nAuto-merge: DISABLED (requires Golden Benchmark + Admin Approval).",
                proposal.diff_summary,
                proposal.target_path
            ),
            "draft": true
        });
        let mut resp = self
            .client
            .post(&url)
            .bearer_auth(&self.cfg.bearer_token)
            .json(&payload)
            .send()
            .await
            .map_err(|_| {
                TriageError::new(
                    TriageErrorCode::DependencyUnavailable,
                    "failed to open draft PR via Git API",
                )
            })?;
        if !resp.status().is_success() {
            return Err(TriageError::new(
                TriageErrorCode::DependencyUnavailable,
                format!("Git PR API returned HTTP {}", resp.status().as_u16()),
            ));
        }
        let bytes = read_bounded_body(&mut resp, MAX_GIT_PR_RESPONSE_BYTES).await?;
        let parsed: DraftPrResponse = serde_json::from_slice(&bytes).map_err(|_| {
            TriageError::new(
                TriageErrorCode::DependencyUnavailable,
                "Git PR API returned malformed JSON",
            )
        })?;
        Ok(PrSubmission {
            branch_name: proposal.branch_name.to_string(),
            pr_url: parsed.html_url,
            commit_sha: None,
            regression_case_path,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sop_core::SopSegment;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn http_git_pr_sink_opens_draft_pr_and_redacts_token() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/repos/org/ncx/pulls"))
            .respond_with(
                ResponseTemplate::new(201)
                    .set_body_json(json!({"html_url": "https://git.internal/org/ncx/pulls/42"})),
            )
            .mount(&server)
            .await;

        let cfg = HttpGitPrConfig {
            api_base_url: server.uri(),
            owner: "org".to_string(),
            repo: "ncx".to_string(),
            base_branch: "main".to_string(),
            bearer_token: "ghp_secret_token".to_string(),
            http: OutboundClientConfig::default(),
        };
        assert!(!format!("{cfg:?}").contains("ghp_secret_token"));
        let sink = HttpGitPrSink::new(cfg).expect("sink");
        let content = "---\nsegment: EBIS\nversion: 2\nupdated_at: 2026-12-04\n---\n# EBIS\nOK.\n";
        let sub = sink
            .submit_proposal(&ProposalSubmission {
                segment: SopSegment::Ebis,
                target_path: "skills/ebis.md",
                branch_name: "hermes/skill-ebis-20261204-deadbeef",
                title: "chore(skills): update",
                diff_summary: "summary",
                proposed_content: content,
                regression_case_yaml: Some("- id: \"NCX-HERMES-EBIS-20261204-deadbeef\"\n"),
            })
            .await
            .expect("submit");
        assert_eq!(
            sub.pr_url.as_deref(),
            Some("https://git.internal/org/ncx/pulls/42")
        );
        assert_eq!(
            sub.regression_case_path.as_deref(),
            Some("evals/golden_dataset/proposals/skill-ebis-20261204-deadbeef.yaml")
        );
        let reqs = server.received_requests().await.expect("reqs");
        let body = String::from_utf8_lossy(&reqs[0].body);
        assert!(body.contains("\"draft\":true"));
        assert!(body.contains("evals/golden_dataset/proposals/skill-ebis-20261204-deadbeef.yaml"));
    }
}
