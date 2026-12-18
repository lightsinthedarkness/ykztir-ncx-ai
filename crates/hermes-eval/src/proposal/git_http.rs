//! Optional `HttpGitPrSink` for opening Draft PRs on self-hosted Gitea/GitLab/GitHub
//! (spec §4.4, §2 H3/H5, Gate G1 v2 minor note #3):
//! - Uses `build_pinned_https_client` (HTTPS-only non-loopback, IMDS/link-local block, DNS pinning).
//! - Uses `read_bounded_body(256 KiB)`.
//! - Opens Draft PRs ONLY (`draft: true`); exposes NO merge capability.

use std::fmt;

use serde::Deserialize;
use serde_json::{json, Value};
use triage_engine::{
    build_pinned_https_client, read_bounded_body, OutboundClientConfig, TriageError,
    TriageErrorCode,
};
use triage_engine::{
    db::repositories::hermes::{valid_pr_url, ProposalClaim, SubmissionOutcome as Outcome},
    SqlxHermesRepository,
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
    head: Option<Value>,
}

fn transient(status: u16) -> bool {
    matches!(status, 408 | 429 | 500..=599)
}
impl HttpGitPrSink {
    fn endpoint(&self) -> String {
        format!(
            "{}/repos/{}/{}/pulls",
            self.cfg.api_base_url.trim_end_matches('/'),
            self.cfg.owner,
            self.cfg.repo
        )
    }
    async fn inspect_existing(
        &self,
        proposal: &ProposalSubmission<'_>,
        claim: &ProposalClaim,
        origin: &'static str,
    ) -> Option<Outcome> {
        let lookup_failure = || Some(claim.lookup_error(origin));
        let head = format!("{}:{}", self.cfg.owner, proposal.branch_name);
        let Ok(mut resp) = self
            .client
            .get(self.endpoint())
            .bearer_auth(&self.cfg.bearer_token)
            .query(&[("head", head.as_str()), ("state", "all")])
            .send()
            .await
        else {
            return lookup_failure();
        };
        if !resp.status().is_success() {
            return if transient(resp.status().as_u16()) {
                lookup_failure()
            } else {
                Some(Outcome::Failed("INSPECT_LOOKUP_PERMANENT_ERROR"))
            };
        }
        let Ok(bytes) = read_bounded_body(&mut resp, MAX_GIT_PR_RESPONSE_BYTES).await else {
            return lookup_failure();
        };
        let Ok(items) = serde_json::from_slice::<Vec<Value>>(&bytes) else {
            return lookup_failure();
        };
        let full_name = format!("{}/{}", self.cfg.owner, self.cfg.repo);
        let markers = proposal.markers();
        let mut matches = items.iter().filter(|pr| {
            let body = pr["body"].as_str().unwrap_or_default();
            pr["base"]["repo"]["full_name"] == full_name
                && pr["head"]["repo"]["full_name"] == full_name
                && pr["head"]["ref"] == proposal.branch_name
                && pr["base"]["ref"] == self.cfg.base_branch
                && markers
                    .lines()
                    .all(|m| body.lines().filter(|line| *line == m).count() == 1)
        });
        let Some(pr) = matches.next() else {
            return match origin {
                "HTTP_422" => Some(Outcome::Failed("UNMATCHED_422_NO_PR")),
                "HTTP_TIMEOUT" => Some(claim.retry("HTTP_RETRY")),
                _ if !items.is_empty() => Some(Outcome::Failed("FOREIGN_OR_AMBIGUOUS_GIT_REF")),
                _ => None,
            };
        };
        if matches.next().is_some() {
            return Some(Outcome::Failed("AMBIGUOUS_PR_MATCH"));
        }
        if pr["state"] == "closed" || !pr["merged_at"].is_null() || pr["merged"] == true {
            return Some(Outcome::Failed("EXTERNAL_PR_ALREADY_CLOSED"));
        }
        if pr["state"] != "open" {
            return Some(Outcome::Failed("AMBIGUOUS_PR_MATCH"));
        }
        match (pr["html_url"].as_str(), pr["head"]["sha"].as_str()) {
            (Some(url), Some(sha))
                if valid_pr_url(url)
                    && (7..=64).contains(&sha.len())
                    && sha.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                Some(Outcome::Submitted(Some(url.into()), Some(sha.into())))
            }
            _ => Some(Outcome::Failed("AMBIGUOUS_PR_MATCH")),
        }
    }

    async fn deliver_http(&self, c: &ProposalClaim) -> Result<Outcome, TriageError> {
        if c.artifact.is_none() {
            return Ok(Outcome::Failed("LEGACY_UNVERIFIABLE_NEEDS_REVIEW"));
        }
        let sub = ProposalSubmission::from_claim(c)?;
        let origin = match c.last_error.as_deref() {
            Some("HTTP_422") => "HTTP_422",
            Some("HTTP_TIMEOUT") => "HTTP_TIMEOUT",
            _ => "HTTP_PRECHECK",
        };
        if let Some(outcome) = self.inspect_existing(&sub, c, origin).await {
            return Ok(outcome);
        }
        if c.attempt > triage_engine::DEFAULT_JOB_MAX_ATTEMPTS {
            return Ok(Outcome::Failed("SUBMISSION_ATTEMPTS_EXHAUSTED"));
        }
        let reason = match self.submit_proposal(&sub).await {
            Ok(pr) if pr.pr_url.is_some() && pr.commit_sha.is_some() => {
                return Ok(Outcome::Submitted(pr.pr_url, pr.commit_sha))
            }
            Ok(_) => "HTTP_TIMEOUT",
            Err(err) => match err.details.as_ref().and_then(|d| d["status"].as_u64()) {
                Some(422) => "HTTP_422",
                Some(status) if !transient(status as u16) => {
                    return Ok(Outcome::Failed("SUBMISSION_PERMANENT_ERROR"))
                }
                _ if err.code != TriageErrorCode::DependencyUnavailable => {
                    return Ok(Outcome::Failed("INVALID_SUBMISSION_ARTIFACT"))
                }
                _ => "HTTP_TIMEOUT",
            },
        };
        Ok(self
            .inspect_existing(&sub, c, reason)
            .await
            .unwrap_or_else(|| c.lookup_error(reason)))
    }
}
#[async_trait::async_trait]
impl GitPrSink for HttpGitPrSink {
    async fn reservation_base(&self) -> Result<Option<String>, TriageError> {
        let url = format!(
            "{}/repos/{}/{}/commits/{}",
            self.cfg.api_base_url.trim_end_matches('/'),
            self.cfg.owner,
            self.cfg.repo,
            self.cfg.base_branch
        );
        let fail = || {
            TriageError::new(
                TriageErrorCode::DependencyUnavailable,
                "cannot resolve PR base",
            )
        };
        let mut resp = self
            .client
            .get(url)
            .bearer_auth(&self.cfg.bearer_token)
            .send()
            .await
            .map_err(|_| fail())?
            .error_for_status()
            .map_err(|_| fail())?;
        let value: Value =
            serde_json::from_slice(&read_bounded_body(&mut resp, MAX_GIT_PR_RESPONSE_BYTES).await?)
                .map_err(|_| fail())?;
        value["sha"]
            .as_str()
            .filter(|sha| {
                matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit())
            })
            .map(|s| Some(s.to_string()))
            .ok_or_else(fail)
    }
    async fn deliver(
        &self,
        _repo: &SqlxHermesRepository,
        c: &ProposalClaim,
    ) -> Result<Outcome, TriageError> {
        self.deliver_http(c).await
    }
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
                "{}\n\nTarget: `{}`{reg_line}\nAuto-merge: DISABLED (requires Golden Benchmark + Admin Approval).\n\n{}",
                proposal.diff_summary,
                proposal.target_path,proposal.markers()
            ),
            "draft": true
        });
        let mut resp = self
            .client
            .post(&url)
            .header(
                "Idempotency-Key",
                format!("hermes:{}", proposal.branch_name),
            )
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
            )
            .with_details(json!({"status":resp.status().as_u16()})));
        }
        let bytes = read_bounded_body(&mut resp, MAX_GIT_PR_RESPONSE_BYTES).await?;
        let parsed: DraftPrResponse = serde_json::from_slice(&bytes).map_err(|_| {
            TriageError::new(
                TriageErrorCode::DependencyUnavailable,
                "Git PR API returned malformed JSON",
            )
        })?;
        if parsed
            .html_url
            .as_deref()
            .is_some_and(|url| !valid_pr_url(url))
        {
            return Err(TriageError::new(
                TriageErrorCode::InvalidArgument,
                "invalid Git PR URL",
            ));
        }
        Ok(PrSubmission {
            branch_name: proposal.branch_name.to_string(),
            pr_url: parsed.html_url,
            commit_sha: parsed.head.and_then(|v| {
                v["sha"]
                    .as_str()
                    .filter(|sha| {
                        (7..=64).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                    .map(String::from)
            }),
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
                proposal_id: uuid::Uuid::nil(),
                artifact_sha256: &"a".repeat(64),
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
        assert_eq!(
            reqs[0].headers["Idempotency-Key"],
            "hermes:hermes/skill-ebis-20261204-deadbeef"
        );
        let captured: Value = serde_json::from_slice(&reqs[0].body).unwrap();
        let markers = captured["body"].as_str().unwrap();
        assert!(markers.contains(&format!("Hermes-Proposal-Id: {}", uuid::Uuid::nil())));
        assert!(markers.contains(&format!("Hermes-Artifact-Sha256: {}", "a".repeat(64))));
        assert!(body.contains("\"draft\":true"));
        assert!(body.contains("evals/golden_dataset/proposals/skill-ebis-20261204-deadbeef.yaml"));
    }

    fn sink(server: &MockServer) -> HttpGitPrSink {
        HttpGitPrSink::new(HttpGitPrConfig {
            api_base_url: server.uri(),
            owner: "org".into(),
            repo: "ncx".into(),
            base_branch: "main".into(),
            bearer_token: uuid::Uuid::new_v4().to_string(),
            http: OutboundClientConfig {
                timeout_ms: 1000,
                ..Default::default()
            },
        })
        .unwrap()
    }

    #[tokio::test]
    async fn verified_lookup_never_reposts_after_ambiguous_results() {
        let server = MockServer::start().await;
        let client = sink(&server);
        let mut c = crate::proposal::fixture_claim("a".repeat(40));
        let sub = ProposalSubmission::from_claim(&c).unwrap();
        let open = json!({"head":{"ref":sub.branch_name,"repo":{"full_name":"org/ncx"},"sha":"c".repeat(40)},
           "base":{"ref":"main","repo":{"full_name":"org/ncx"}},"body":sub.markers(),"state":"open","html_url":"https://git.invalid/pulls/42"});
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .up_to_n_times(1)
            .with_priority(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(201).set_delay(std::time::Duration::from_secs(2)))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([open])))
            .with_priority(2)
            .mount(&server)
            .await;
        assert_eq!(
            client.deliver_http(&c).await.unwrap(),
            Outcome::Submitted(
                Some("https://git.invalid/pulls/42".into()),
                Some("c".repeat(40))
            )
        );
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 3);
        assert_eq!(
            requests[1].headers["Idempotency-Key"],
            format!("hermes:{}", sub.branch_name)
        );
        assert!(requests[0]
            .url
            .query_pairs()
            .any(|(k, v)| k == "head" && v == format!("org:{}", sub.branch_name)));
        assert!(requests[2]
            .url
            .query_pairs()
            .any(|(k, v)| k == "state" && v == "all"));
        let payload: Value = serde_json::from_slice(&requests[1].body).unwrap();
        assert!(payload["body"].as_str().unwrap().contains(&sub.markers()));
        let mut closed = open.clone();
        closed["state"] = json!("closed");
        let mut merged = open.clone();
        merged["merged_at"] = json!("2026-12-04");
        let mut foreign = open.clone();
        foreign["head"]["repo"]["full_name"] = json!("other/ncx");
        let mut insecure = open.clone();
        insecure["html_url"] = json!("javascript:invalid");
        let mut oversized = open.clone();
        oversized["html_url"] = json!(format!("https://git.invalid/{}", "x".repeat(2048)));
        for (items, reason) in [
            (json!([insecure]), "AMBIGUOUS_PR_MATCH"),
            (json!([oversized]), "AMBIGUOUS_PR_MATCH"),
            (json!([closed]), "EXTERNAL_PR_ALREADY_CLOSED"),
            (json!([merged]), "EXTERNAL_PR_ALREADY_CLOSED"),
            (json!([open, open]), "AMBIGUOUS_PR_MATCH"),
            (json!([foreign]), "FOREIGN_OR_AMBIGUOUS_GIT_REF"),
        ] {
            server.reset().await;
            Mock::given(method("GET"))
                .respond_with(ResponseTemplate::new(200).set_body_json(items))
                .mount(&server)
                .await;
            assert_eq!(
                client.deliver_http(&c).await.unwrap(),
                Outcome::Failed(reason)
            );
            assert_eq!(server.received_requests().await.unwrap().len(), 1);
        }
        server.reset().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                "html_url":"http://git.invalid/pr/1", "head":{"sha":"a".repeat(40)}
            })))
            .mount(&server)
            .await;
        assert_eq!(
            client.deliver_http(&c).await.unwrap(),
            Outcome::Failed("INVALID_SUBMISSION_ARTIFACT")
        );
        for status in [400, 401, 403, 404, 408, 429, 503] {
            server.reset().await;
            Mock::given(method("GET"))
                .respond_with(ResponseTemplate::new(status))
                .mount(&server)
                .await;
            c.attempt = 1;
            assert_eq!(
                client.deliver_http(&c).await.unwrap(),
                if transient(status) {
                    Outcome::Inspect("HTTP_PRECHECK")
                } else {
                    Outcome::Failed("INSPECT_LOOKUP_PERMANENT_ERROR")
                }
            );
            c.attempt = triage_engine::DEFAULT_JOB_MAX_ATTEMPTS;
            assert_eq!(
                client.deliver_http(&c).await.unwrap(),
                Outcome::Failed(if transient(status) {
                    "INSPECT_LOOKUP_EXHAUSTED"
                } else {
                    "INSPECT_LOOKUP_PERMANENT_ERROR"
                })
            );
            assert!(server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .all(|r| r.method == "GET"));
        }
        for status in [400, 401, 403, 404, 422, 503] {
            server.reset().await;
            Mock::given(method("GET"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
                .mount(&server)
                .await;
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(status))
                .mount(&server)
                .await;
            c.attempt = 1;
            assert_eq!(
                client.deliver_http(&c).await.unwrap(),
                match status {
                    422 => Outcome::Failed("UNMATCHED_422_NO_PR"),
                    503 => Outcome::Retry("HTTP_RETRY"),
                    _ => Outcome::Failed("SUBMISSION_PERMANENT_ERROR"),
                }
            );
            let calls = server.received_requests().await.unwrap();
            assert_eq!(calls.iter().filter(|r| r.method == "POST").count(), 1);
            assert_eq!(
                calls.len(),
                if status == 422 || status == 503 { 3 } else { 2 }
            );
        }
    }
}
