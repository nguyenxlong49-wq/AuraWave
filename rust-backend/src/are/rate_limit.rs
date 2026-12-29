//! Per-Principal Token-Bucket Rate Limiter for ARE `/v1/*` Endpoints (Sections 7 & 13).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

struct Bucket {
    tokens: f64,
    last_refill: Instant,
}

#[derive(Debug, Clone, Copy)]
pub struct RateLimitDecision {
    pub allowed: bool,
    pub remaining: u32,
    pub retry_after_sec: u32,
}

pub struct TokenBucketRateLimiter {
    buckets: Mutex<HashMap<String, Bucket>>,
    max_tracked_keys: usize,
}

impl Default for TokenBucketRateLimiter {
    fn default() -> Self {
        Self::new(4096)
    }
}

impl TokenBucketRateLimiter {
    pub fn new(max_tracked_keys: usize) -> Self {
        Self {
            buckets: Mutex::new(HashMap::new()),
            max_tracked_keys: max_tracked_keys.max(128),
        }
    }

    /// Checks and consumes 1.0 token from `(key, capacity, refill_per_sec)`.
    pub fn check(&self, key: &str, capacity: f64, refill_per_sec: f64) -> RateLimitDecision {
        let now = Instant::now();
        let Ok(mut map) = self.buckets.lock() else {
            return RateLimitDecision {
                allowed: true,
                remaining: capacity as u32,
                retry_after_sec: 0,
            };
        };

        if map.len() >= self.max_tracked_keys && !map.contains_key(key) {
            map.retain(|_, b| now.duration_since(b.last_refill).as_secs() < 300);
        }

        let bucket = map.entry(key.to_string()).or_insert(Bucket {
            tokens: capacity,
            last_refill: now,
        });

        let elapsed = now.duration_since(bucket.last_refill).as_secs_f64();
        if elapsed > 0.0 {
            bucket.tokens = (bucket.tokens + elapsed * refill_per_sec).min(capacity);
            bucket.last_refill = now;
        }

        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            RateLimitDecision {
                allowed: true,
                remaining: bucket.tokens.floor() as u32,
                retry_after_sec: 0,
            }
        } else {
            let needed = (1.0 - bucket.tokens).max(0.0);
            let wait = (needed / refill_per_sec.max(0.01)).ceil() as u32;
            RateLimitDecision {
                allowed: false,
                remaining: 0,
                retry_after_sec: wait.max(1),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_burst_capacity_and_reports_retry_after() {
        let limiter = TokenBucketRateLimiter::new(128);
        for _ in 0..5 {
            let d = limiter.check("usr_1:recs", 5.0, 1.0);
            assert!(d.allowed);
        }
        let blocked = limiter.check("usr_1:recs", 5.0, 1.0);
        assert!(!blocked.allowed);
        assert_eq!(blocked.remaining, 0);
        assert!(blocked.retry_after_sec >= 1);
    }
}
