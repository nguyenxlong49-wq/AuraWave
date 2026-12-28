//! Dual-Mode Cache Layer for ARE (Redis 7 RESP2 Async Client + In-Memory Sharded TTL Fallback).
//!
//! - When `REDIS_URL` (e.g. `redis://127.0.0.1:6379`) is set, executes async RESP2 commands
//!   (`GET`, `SET key val EX ttl [NX]`, `DEL`, `PING`) with bounded 400ms I/O timeouts.
//! - Automatically degrades gracefully to the in-process TTL cache if `REDIS_URL` is unset
//!   or the Redis node becomes temporarily unreachable (Fault Tolerance, Section 3 & 9).

use std::collections::HashMap;
use std::sync::RwLock;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

struct LocalEntry {
    value: String,
    expires_at: Instant,
}

pub struct DualModeCache {
    redis_addr: Option<String>,
    local: RwLock<HashMap<String, LocalEntry>>,
    max_local_entries: usize,
}

impl Default for DualModeCache {
    fn default() -> Self {
        Self::from_env()
    }
}

impl DualModeCache {
    pub fn from_env() -> Self {
        let redis_addr = std::env::var("REDIS_URL")
            .ok()
            .and_then(|u| parse_redis_host_port(&u));
        Self {
            redis_addr,
            local: RwLock::new(HashMap::new()),
            max_local_entries: 8_192,
        }
    }

    pub fn new_in_memory(max_local_entries: usize) -> Self {
        Self {
            redis_addr: None,
            local: RwLock::new(HashMap::new()),
            max_local_entries: max_local_entries.max(64),
        }
    }

    pub fn mode_description(&self) -> &'static str {
        if self.redis_addr.is_some() {
            "Redis 7 Async RESP2 + In-Memory L1 Fallback"
        } else {
            "In-Memory High-Concurrency TTL Cache (Standalone Mode)"
        }
    }

    pub async fn get(&self, key: &str) -> Option<String> {
        if let Some(hit) = self.local_get(key) {
            return Some(hit);
        }
        if let Some(ref addr) = self.redis_addr {
            if let Some(val) = redis_get(addr, key).await {
                self.local_set(key, &val, Duration::from_secs(30));
                return Some(val);
            }
        }
        None
    }

    pub async fn set(&self, key: &str, value: &str, ttl: Duration) {
        self.local_set(key, value, ttl);
        if let Some(ref addr) = self.redis_addr {
            let _ = redis_set(addr, key, value, ttl.as_secs().max(1), false).await;
        }
    }

    /// Atomic Set-If-Not-Exists (`SETNX` with TTL) for fast Layer-1 `event_id` deduplication.
    /// Returns `true` if key was newly claimed, `false` if already present.
    pub async fn set_nx(&self, key: &str, value: &str, ttl: Duration) -> bool {
        if !self.local_set_nx(key, value, ttl) {
            return false;
        }
        if let Some(ref addr) = self.redis_addr {
            if let Some(claimed) = redis_set(addr, key, value, ttl.as_secs().max(1), true).await {
                if !claimed {
                    return false;
                }
            }
        }
        true
    }

    pub async fn invalidate(&self, key: &str) {
        if let Ok(mut guard) = self.local.write() {
            guard.remove(key);
        }
        if let Some(ref addr) = self.redis_addr {
            let _ = redis_del(addr, key).await;
        }
    }

    pub async fn invalidate_prefix(&self, prefix: &str) {
        if let Ok(mut guard) = self.local.write() {
            guard.retain(|k, _| !k.starts_with(prefix));
        }
    }

    fn local_get(&self, key: &str) -> Option<String> {
        let now = Instant::now();
        let guard = self.local.read().ok()?;
        let entry = guard.get(key)?;
        if entry.expires_at > now {
            Some(entry.value.clone())
        } else {
            None
        }
    }

    fn local_set(&self, key: &str, value: &str, ttl: Duration) {
        let now = Instant::now();
        if let Ok(mut guard) = self.local.write() {
            if guard.len() >= self.max_local_entries {
                guard.retain(|_, v| v.expires_at > now);
                if guard.len() >= self.max_local_entries {
                    if let Some(victim) = guard.keys().next().cloned() {
                        guard.remove(&victim);
                    }
                }
            }
            guard.insert(
                key.to_string(),
                LocalEntry {
                    value: value.to_string(),
                    expires_at: now + ttl,
                },
            );
        }
    }

    fn local_set_nx(&self, key: &str, value: &str, ttl: Duration) -> bool {
        let now = Instant::now();
        if let Ok(mut guard) = self.local.write() {
            if let Some(existing) = guard.get(key) {
                if existing.expires_at > now {
                    return false;
                }
            }
            if guard.len() >= self.max_local_entries {
                guard.retain(|_, v| v.expires_at > now);
            }
            guard.insert(
                key.to_string(),
                LocalEntry {
                    value: value.to_string(),
                    expires_at: now + ttl,
                },
            );
            true
        } else {
            true
        }
    }
}

fn parse_redis_host_port(raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim();
    let rest = trimmed
        .strip_prefix("redis://")
        .or_else(|| trimmed.strip_prefix("rediss://"))?;
    let after_auth = rest.rsplit('@').next().unwrap_or(rest);
    let host_port = after_auth.split('/').next().unwrap_or(after_auth).trim();
    if host_port.is_empty() {
        return None;
    }
    if host_port.contains(':') {
        Some(host_port.to_string())
    } else {
        Some(format!("{}:6379", host_port))
    }
}

fn encode_resp_array(args: &[&str]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(128);
    buf.extend_from_slice(format!("*{}\r\n", args.len()).as_bytes());
    for a in args {
        let b = a.as_bytes();
        buf.extend_from_slice(format!("${}\r\n", b.len()).as_bytes());
        buf.extend_from_slice(b);
        buf.extend_from_slice(b"\r\n");
    }
    buf
}

async fn send_resp_cmd(addr: &str, args: &[&str]) -> Option<Vec<u8>> {
    let payload = encode_resp_array(args);
    let io_fut = async {
        let mut stream = TcpStream::connect(addr).await.ok()?;
        stream.write_all(&payload).await.ok()?;
        let mut buf = vec![0u8; 16 * 1024];
        let n = stream.read(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.truncate(n);
        Some(buf)
    };
    tokio::time::timeout(Duration::from_millis(400), io_fut)
        .await
        .ok()
        .flatten()
}

async fn redis_get(addr: &str, key: &str) -> Option<String> {
    let raw = send_resp_cmd(addr, &["GET", key]).await?;
    let text = std::str::from_utf8(&raw).ok()?;
    if text.starts_with("$-1") || !text.starts_with('$') {
        return None;
    }
    let header_end = text.find("\r\n")?;
    let len: usize = text[1..header_end].parse().ok()?;
    let start = header_end + 2;
    if raw.len() < start + len {
        return None;
    }
    String::from_utf8(raw[start..start + len].to_vec()).ok()
}

async fn redis_set(addr: &str, key: &str, value: &str, ttl_sec: u64, nx: bool) -> Option<bool> {
    let ttl_s = ttl_sec.to_string();
    let raw = if nx {
        send_resp_cmd(addr, &["SET", key, value, "EX", &ttl_s, "NX"]).await?
    } else {
        send_resp_cmd(addr, &["SET", key, value, "EX", &ttl_s]).await?
    };
    let text = std::str::from_utf8(&raw).ok()?;
    Some(text.starts_with("+OK"))
}

async fn redis_del(addr: &str, key: &str) -> Option<bool> {
    let raw = send_resp_cmd(addr, &["DEL", key]).await?;
    let text = std::str::from_utf8(&raw).ok()?;
    Some(text.starts_with(':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cache_supports_ttl_set_nx_and_prefix_invalidation() {
        let cache = DualModeCache::new_in_memory(128);
        assert!(cache.set_nx("dedup:evt_1", "1", Duration::from_secs(60)).await);
        assert!(!cache.set_nx("dedup:evt_1", "1", Duration::from_secs(60)).await);

        cache
            .set("profile:usr_1", "{\"ok\":true}", Duration::from_secs(60))
            .await;
        cache
            .set("recs:usr_1:for_you", "[1,2]", Duration::from_secs(60))
            .await;
        assert_eq!(cache.get("profile:usr_1").await.as_deref(), Some("{\"ok\":true}"));

        cache.invalidate_prefix("recs:usr_1:").await;
        assert!(cache.get("recs:usr_1:for_you").await.is_none());
        assert!(cache.get("profile:usr_1").await.is_some());
    }

    #[test]
    fn parses_redis_urls_cleanly() {
        assert_eq!(
            parse_redis_host_port("redis://127.0.0.1:6379/0").as_deref(),
            Some("127.0.0.1:6379")
        );
        assert_eq!(
            parse_redis_host_port("redis://:secret@cache.internal/1").as_deref(),
            Some("cache.internal:6379")
        );
    }
}
