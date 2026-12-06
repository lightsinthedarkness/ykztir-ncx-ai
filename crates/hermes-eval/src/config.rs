//! Validated configuration for the Loop 2 Hermes Evaluator Daemon (`F6-hermes-eval-loop`).

use std::fmt;
use std::path::PathBuf;

use triage_engine::{OutboundClientConfig, TriageError, TriageErrorCode};

pub const DEFAULT_EVALUATOR_VERSION: &str = "hermes-v1";
pub const MIN_PASS_SAMPLE_RATE_BPS: u32 = 1_000; // 10%
pub const MAX_PASS_SAMPLE_RATE_BPS: u32 = 2_000; // 20%
pub const DEFAULT_PASS_SAMPLE_RATE_BPS: u32 = 1_500; // 15%
pub const DEFAULT_MIN_CLUSTER_SIZE: usize = 3;
pub const DEFAULT_BATCH_LIMIT: usize = 100;
pub const MIN_INTERVAL_SECS: u64 = 60;
pub const DEFAULT_HERMES_OUTBOUND_TIMEOUT_MS: u64 = 60_000;
pub const MIN_HERMES_OUTBOUND_TIMEOUT_MS: u64 = 5_000;
pub const MAX_HERMES_OUTBOUND_TIMEOUT_MS: u64 = 180_000;

#[derive(Clone)]
pub struct HermesConfig {
    pub evaluator_version: String,
    pub sample_salt: String,
    pub pass_sample_rate_bps: u32,
    pub min_cluster_size: usize,
    pub batch_limit: usize,
    pub judge_base_url: String,
    pub judge_model: String,
    pub judge_api_key: Option<String>,
    pub langfuse_base_url: Option<String>,
    pub langfuse_public_key: Option<String>,
    pub langfuse_secret_key: Option<String>,
    pub repo_root: PathBuf,
    pub base_ref: String,
    pub e1_enabled: bool,
    pub http: OutboundClientConfig,
}

impl fmt::Debug for HermesConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HermesConfig")
            .field("evaluator_version", &self.evaluator_version)
            .field("pass_sample_rate_bps", &self.pass_sample_rate_bps)
            .field("min_cluster_size", &self.min_cluster_size)
            .field("batch_limit", &self.batch_limit)
            .field("judge_base_url", &self.judge_base_url)
            .field("judge_model", &self.judge_model)
            .field(
                "judge_api_key",
                &self.judge_api_key.as_ref().map(|_| "<REDACTED>"),
            )
            .field(
                "langfuse_base_url",
                &self.langfuse_base_url.as_ref().map(|_| "<REDACTED>"),
            )
            .field(
                "langfuse_public_key",
                &self.langfuse_public_key.as_ref().map(|_| "<REDACTED>"),
            )
            .field(
                "langfuse_secret_key",
                &self.langfuse_secret_key.as_ref().map(|_| "<REDACTED>"),
            )
            .field("repo_root", &self.repo_root)
            .field("base_ref", &self.base_ref)
            .field("e1_enabled", &self.e1_enabled)
            .finish()
    }
}

impl HermesConfig {
    pub fn from_env<F>(lookup: F) -> Result<Self, TriageError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let get = |k: &str| {
            lookup(k)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let pass_sample_rate_bps = match get("HERMES_PASS_SAMPLE_RATE_BPS") {
            None => DEFAULT_PASS_SAMPLE_RATE_BPS,
            Some(v) => v.parse::<u32>().map_err(|_| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "HERMES_PASS_SAMPLE_RATE_BPS must be an integer",
                )
            })?,
        };
        let min_cluster_size = match get("HERMES_MIN_CLUSTER_SIZE") {
            None => DEFAULT_MIN_CLUSTER_SIZE,
            Some(v) => v.parse::<usize>().map_err(|_| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "HERMES_MIN_CLUSTER_SIZE must be a positive integer",
                )
            })?,
        };
        let batch_limit = match get("HERMES_BATCH_LIMIT") {
            None => DEFAULT_BATCH_LIMIT,
            Some(v) => v.parse::<usize>().map_err(|_| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "HERMES_BATCH_LIMIT must be a positive integer",
                )
            })?,
        };
        let judge_base_url = get("HERMES_JUDGE_BASE_URL")
            .or_else(|| get("TRIAGE_JUDGE_BASE_URL"))
            .ok_or_else(|| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "HERMES_JUDGE_BASE_URL is required",
                )
            })?;
        let judge_model = get("HERMES_JUDGE_MODEL")
            .or_else(|| get("TRIAGE_JUDGE_MODEL"))
            .unwrap_or_else(|| "default".to_string());
        let repo_root = PathBuf::from(get("HERMES_REPO_ROOT").ok_or_else(|| {
            TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "HERMES_REPO_ROOT is required",
            )
        })?);
        let e1_enabled = match get("HERMES_E1_ENABLED") {
            None => false,
            Some(v) => match v.to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => true,
                "0" | "false" | "no" | "off" => false,
                _ => {
                    return Err(TriageError::new(
                        TriageErrorCode::ConfigInvalid,
                        "HERMES_E1_ENABLED must be one of 1/0/true/false/yes/no/on/off",
                    ));
                }
            },
        };
        let outbound_timeout_ms = match get("HERMES_OUTBOUND_TIMEOUT_MS") {
            None => DEFAULT_HERMES_OUTBOUND_TIMEOUT_MS,
            Some(v) => v.parse::<u64>().map_err(|_| {
                TriageError::new(
                    TriageErrorCode::ConfigInvalid,
                    "HERMES_OUTBOUND_TIMEOUT_MS must be an integer",
                )
            })?,
        };
        if !(MIN_HERMES_OUTBOUND_TIMEOUT_MS..=MAX_HERMES_OUTBOUND_TIMEOUT_MS)
            .contains(&outbound_timeout_ms)
        {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!(
                    "HERMES_OUTBOUND_TIMEOUT_MS must be within {MIN_HERMES_OUTBOUND_TIMEOUT_MS}..={MAX_HERMES_OUTBOUND_TIMEOUT_MS}"
                ),
            ));
        }

        let cfg = Self {
            evaluator_version: get("HERMES_EVALUATOR_VERSION")
                .unwrap_or_else(|| DEFAULT_EVALUATOR_VERSION.to_string()),
            sample_salt: get("HERMES_SAMPLE_SALT").unwrap_or_else(|| "hermes-salt-v1".to_string()),
            pass_sample_rate_bps,
            min_cluster_size,
            batch_limit,
            judge_base_url,
            judge_model,
            judge_api_key: get("HERMES_JUDGE_API_KEY").or_else(|| get("TRIAGE_MODEL_API_KEY")),
            langfuse_base_url: get("HERMES_LANGFUSE_BASE_URL"),
            langfuse_public_key: get("HERMES_LANGFUSE_PUBLIC_KEY"),
            langfuse_secret_key: get("HERMES_LANGFUSE_SECRET_KEY"),
            repo_root,
            base_ref: get("HERMES_BASE_REF").unwrap_or_else(|| "HEAD".to_string()),
            e1_enabled,
            http: OutboundClientConfig {
                timeout_ms: outbound_timeout_ms,
                ..OutboundClientConfig::default()
            },
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<(), TriageError> {
        if self.evaluator_version.is_empty() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "evaluator_version must not be empty",
            ));
        }
        if !(MIN_PASS_SAMPLE_RATE_BPS..=MAX_PASS_SAMPLE_RATE_BPS)
            .contains(&self.pass_sample_rate_bps)
        {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                format!(
                    "pass_sample_rate_bps must be within {MIN_PASS_SAMPLE_RATE_BPS}..={MAX_PASS_SAMPLE_RATE_BPS} (10%-20%)"
                ),
            ));
        }
        if self.min_cluster_size == 0 {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "min_cluster_size must be >= 1",
            ));
        }
        if self.batch_limit == 0 || self.batch_limit > 1_000 {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "batch_limit must be within 1..=1000",
            ));
        }
        if !self.repo_root.is_absolute() {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "repo_root must be an absolute path",
            ));
        }
        self.http.validate()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use tempfile::TempDir;

    fn base_env(root: &str) -> HashMap<&'static str, String> {
        HashMap::from([
            ("HERMES_JUDGE_BASE_URL", "http://127.0.0.1:8000".to_string()),
            ("HERMES_JUDGE_MODEL", "local-judge".to_string()),
            ("HERMES_REPO_ROOT", root.to_string()),
            ("HERMES_PASS_SAMPLE_RATE_BPS", "1500".to_string()),
            ("HERMES_MIN_CLUSTER_SIZE", "2".to_string()),
            ("HERMES_BATCH_LIMIT", "50".to_string()),
            (
                "HERMES_LANGFUSE_BASE_URL",
                "http://127.0.0.1:3000".to_string(),
            ),
            ("HERMES_LANGFUSE_PUBLIC_KEY", "pk-secret".to_string()),
            ("HERMES_LANGFUSE_SECRET_KEY", "sk-super-secret".to_string()),
            ("HERMES_E1_ENABLED", "false".to_string()),
        ])
    }

    #[test]
    fn config_from_env_parses_valid_and_redacts_debug() {
        let tmp = TempDir::new().expect("tmp");
        let mut env = base_env(&tmp.path().to_string_lossy());
        env.insert("HERMES_OUTBOUND_TIMEOUT_MS", "180000".to_string());
        let cfg = HermesConfig::from_env(|k| env.get(k).cloned()).expect("valid cfg at 180s");
        assert_eq!(cfg.http.timeout_ms, 180_000);
        assert_eq!(cfg.pass_sample_rate_bps, 1500);
        assert_eq!(cfg.min_cluster_size, 2);
        assert_eq!(cfg.batch_limit, 50);
        assert!(!cfg.e1_enabled);
        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("sk-super-secret"));
        assert!(!dbg.contains("pk-secret"));
    }

    #[test]
    fn config_rejects_out_of_range_values_and_relative_repo_root() {
        let tmp = TempDir::new().expect("tmp");
        let root = tmp.path().to_string_lossy().to_string();

        for (k, v) in [
            ("HERMES_PASS_SAMPLE_RATE_BPS", "500"),
            ("HERMES_PASS_SAMPLE_RATE_BPS", "2500"),
            ("HERMES_PASS_SAMPLE_RATE_BPS", "not-a-num"),
            ("HERMES_MIN_CLUSTER_SIZE", "0"),
            ("HERMES_MIN_CLUSTER_SIZE", "abc"),
            ("HERMES_BATCH_LIMIT", "0"),
            ("HERMES_BATCH_LIMIT", "5000"),
            ("HERMES_BATCH_LIMIT", "xyz"),
            ("HERMES_REPO_ROOT", "relative/path"),
        ] {
            let mut env = base_env(&root);
            env.insert(k, v.to_string());
            assert!(
                HermesConfig::from_env(|key| env.get(key).cloned()).is_err(),
                "must reject {k}={v}"
            );
        }

        let mut missing_judge = base_env(&root);
        missing_judge.remove("HERMES_JUDGE_BASE_URL");
        assert!(HermesConfig::from_env(|k| missing_judge.get(k).cloned()).is_err());

        let mut missing_root = base_env(&root);
        missing_root.remove("HERMES_REPO_ROOT");
        assert!(HermesConfig::from_env(|k| missing_root.get(k).cloned()).is_err());
    }
}
