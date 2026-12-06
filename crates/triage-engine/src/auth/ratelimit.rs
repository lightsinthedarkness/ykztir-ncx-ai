//! Sliding-window rate limiting for the API and the login endpoint (spec §3.3, §7).
//!
//! Buckets are keyed by account (never by raw user input beyond a normalised username), and
//! the map is bounded: expired or empty buckets are pruned, and a hard cap evicts the
//! oldest buckets so a username-spraying client cannot grow memory without limit.
//! Eviction can only *loosen* a budget for a bucket nobody used recently; it never grants
//! access to another account's bucket.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::error::{TriageError, TriageErrorCode};

pub const WINDOW: Duration = Duration::from_secs(60);
/// Upper bound on tracked buckets (per process).
pub const MAX_TRACKED_BUCKETS: usize = 4_096;
/// Above this size every `check` performs a full prune pass.
const PRUNE_THRESHOLD: usize = 1_024;

#[derive(Debug, Default)]
pub struct RateLimiter {
    buckets: Mutex<HashMap<String, VecDeque<Instant>>>,
}

fn prune_window(entry: &mut VecDeque<Instant>, now: Instant) {
    while let Some(front) = entry.front() {
        if now.duration_since(*front) >= WINDOW {
            entry.pop_front();
        } else {
            break;
        }
    }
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
        if buckets.len() > PRUNE_THRESHOLD {
            Self::prune(&mut buckets, now);
        }
        if buckets.len() >= MAX_TRACKED_BUCKETS && !buckets.contains_key(bucket) {
            Self::evict_oldest(&mut buckets, now);
        }

        let entry = buckets.entry(bucket.to_string()).or_default();
        prune_window(entry, now);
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

    /// Number of tracked buckets (tests assert the map stays bounded).
    pub async fn tracked_buckets(&self) -> usize {
        self.buckets.lock().await.len()
    }

    pub async fn reset(&self, bucket: &str) {
        self.buckets.lock().await.remove(bucket);
    }

    fn prune(buckets: &mut HashMap<String, VecDeque<Instant>>, now: Instant) {
        buckets.retain(|_, entry| {
            prune_window(entry, now);
            !entry.is_empty()
        });
    }

    fn is_protected_bucket(key: &str) -> bool {
        key.starts_with("user:") || key.starts_with("audit:")
    }

    fn evict_oldest(buckets: &mut HashMap<String, VecDeque<Instant>>, now: Instant) {
        Self::prune(buckets, now);
        while buckets.len() >= MAX_TRACKED_BUCKETS {
            // Prefer evicting unauthenticated public buckets (login:/refresh:) with fewest hits
            // and oldest timestamp so username spraying cannot clear `user:` or `audit:` quotas.
            let oldest_public = buckets
                .iter()
                .filter(|(key, _)| !Self::is_protected_bucket(key))
                .filter_map(|(key, entry)| {
                    entry
                        .front()
                        .map(|front| (key.clone(), entry.len(), *front))
                })
                .min_by_key(|(_, len, instant)| (*len, *instant))
                .map(|(key, _, _)| key);
            let victim = oldest_public.or_else(|| {
                buckets
                    .iter()
                    .filter_map(|(key, entry)| entry.front().map(|front| (key.clone(), *front)))
                    .min_by_key(|(_, instant)| *instant)
                    .map(|(key, _)| key)
            });
            match victim {
                Some(key) => {
                    buckets.remove(&key);
                }
                None => break,
            }
        }
    }
}
