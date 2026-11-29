//! Sliding-window rate limiting for the API and the login endpoint (spec §3.3, §7).

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::error::{TriageError, TriageErrorCode};

pub const WINDOW: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
pub struct RateLimiter {
    buckets: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records one hit for `bucket`; returns `RATE_LIMITED` when the window is full.
    pub async fn check(
        &self,
        bucket: &str,
        limit_per_minute: u32,
        now: Instant,
    ) -> Result<(), TriageError> {
        if limit_per_minute == 0 {
            return Err(TriageError::new(
                TriageErrorCode::ConfigInvalid,
                "rate limit must be greater than zero",
            ));
        }
        let mut buckets = self.buckets.lock().await;
        let entry = buckets.entry(bucket.to_string()).or_default();
        while let Some(front) = entry.front() {
            if now.duration_since(*front) >= WINDOW {
                entry.pop_front();
            } else {
                break;
            }
        }
        if entry.len() >= limit_per_minute as usize {
            let retry_after_secs = match entry.front() {
                Some(front) => WINDOW
                    .saturating_sub(now.duration_since(*front))
                    .as_secs()
                    .max(1),
                None => 1,
            };
            return Err(
                TriageError::new(TriageErrorCode::RateLimited, "rate limit exceeded")
                    .with_details(serde_json::json!({ "retry_after_secs": retry_after_secs })),
            );
        }
        entry.push_back(now);
        Ok(())
    }

    /// Number of hits currently inside the window (diagnostics and tests).
    pub async fn in_window(&self, bucket: &str, now: Instant) -> usize {
        let buckets = self.buckets.lock().await;
        match buckets.get(bucket) {
            Some(entry) => entry
                .iter()
                .filter(|instant| now.duration_since(**instant) < WINDOW)
                .count(),
            None => 0,
        }
    }

    pub async fn reset(&self, bucket: &str) {
        self.buckets.lock().await.remove(bucket);
    }
}
