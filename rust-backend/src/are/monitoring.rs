//! Phase 8 — Monitoring & Observability over `recommendation_logs`.
//!
//! Provides:
//! - [`summarize_logs`]: deterministic in-memory aggregation of [`RecommendationLogRecord`]
//!   slices into a camelCase [`MonitoringSnapshot`] (totals, fallback rate, empty-result
//!   rate, nearest-rank p50/p95/p99 latency, per-surface and per-model breakdowns, alerts).
//! - [`summarize_logs_from_sqlite`]: reads `recommendation_logs` through an independent
//!   read-only `rusqlite` connection (same DB file pattern as `SqliteAreStorage`) since the
//!   storage struct keeps its connection private (Opus-owned file).
//! - [`MonitoringTelemetry`]: lock-free `AtomicU64` counters for the live serving path.
//!
//! Ownership: Qwen 4.0-Max (`feat/qwen40max-are-ml-ranking-ops`).

use crate::are::domain::{RecommendationLogRecord, RecommendationSurface};
use crate::are::domain::unix_now_sec;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// Default minimum sample count before rate/latency alerts are emitted.
pub const DEFAULT_MIN_SAMPLES_FOR_ALERTS: usize = 20;

/// Alert thresholds. All values are intentionally conservative for a local-first desktop
/// engine and configurable by operations.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitoringConfig {
    pub min_samples_for_alerts: usize,
    pub fallback_rate_warn: f64,
    pub fallback_rate_critical: f64,
    pub latency_p95_warn_ms: f64,
    pub latency_p95_critical_ms: f64,
    pub empty_result_rate_warn: f64,
    pub empty_result_rate_critical: f64,
}

impl Default for MonitoringConfig {
    fn default() -> Self {
        Self {
            min_samples_for_alerts: DEFAULT_MIN_SAMPLES_FOR_ALERTS,
            fallback_rate_warn: 0.20,
            fallback_rate_critical: 0.50,
            latency_p95_warn_ms: 150.0,
            latency_p95_critical_ms: 300.0,
            empty_result_rate_warn: 0.05,
            empty_result_rate_critical: 0.20,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AlertSeverity {
    Info,
    Warning,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitoringAlert {
    pub code: String,
    pub severity: AlertSeverity,
    pub message: String,
    pub value: f64,
    pub threshold: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LatencyStats {
    pub min_ms: i32,
    pub p50_ms: i32,
    pub p95_ms: i32,
    pub p99_ms: i32,
    pub max_ms: i32,
    pub mean_ms: f64,
}

impl LatencyStats {
    fn empty() -> Self {
        Self {
            min_ms: 0,
            p50_ms: 0,
            p95_ms: 0,
            p99_ms: 0,
            max_ms: 0,
            mean_ms: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceMonitoring {
    pub surface: RecommendationSurface,
    pub requests: usize,
    pub fallback_count: usize,
    pub fallback_rate: f64,
    pub empty_result_count: usize,
    pub p95_latency_ms: i32,
    pub avg_returned: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMonitoring {
    pub model_version_id: Option<String>,
    pub requests: usize,
    pub fallback_count: usize,
    pub fallback_rate: f64,
    pub p95_latency_ms: i32,
    pub avg_returned: f64,
}

/// Snapshot DTO exposed to `/api` dashboards and alerting jobs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitoringSnapshot {
    pub total_requests: usize,
    pub fallback_count: usize,
    pub fallback_rate: f64,
    pub empty_result_count: usize,
    pub empty_result_rate: f64,
    pub model_attributed_requests: usize,
    pub avg_returned: f64,
    pub avg_candidate_count: f64,
    pub latency: LatencyStats,
    pub by_surface: Vec<SurfaceMonitoring>,
    pub by_model: Vec<ModelMonitoring>,
    pub alerts: Vec<MonitoringAlert>,
    pub window_start: Option<i64>,
    pub window_end: Option<i64>,
    pub generated_at: i64,
}

/// Nearest-rank percentile over an ascending-sorted slice. Empty slice -> 0.
pub fn nearest_rank_percentile(sorted: &[i32], percentile: f64) -> i32 {
    if sorted.is_empty() {
        return 0;
    }
    let p = if percentile.is_finite() {
        percentile.clamp(0.0, 100.0)
    } else {
        0.0
    };
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    let idx = rank.saturating_sub(1).min(sorted.len() - 1);
    sorted[idx]
}

fn latency_stats(latencies: &[i32]) -> LatencyStats {
    if latencies.is_empty() {
        return LatencyStats::empty();
    }
    let mut sorted = latencies.to_vec();
    sorted.sort_unstable();
    let sum: i64 = sorted.iter().map(|v| *v as i64).sum();
    LatencyStats {
        min_ms: sorted[0],
        p50_ms: nearest_rank_percentile(&sorted, 50.0),
        p95_ms: nearest_rank_percentile(&sorted, 95.0),
        p99_ms: nearest_rank_percentile(&sorted, 99.0),
        max_ms: *sorted.last().unwrap(),
        mean_ms: sum as f64 / sorted.len() as f64,
    }
}

fn rate(count: usize, total: usize) -> f64 {
    if total == 0 {
        0.0
    } else {
        count as f64 / total as f64
    }
}

struct Bucket {
    requests: usize,
    fallback_count: usize,
    empty_count: usize,
    returned_total: usize,
    latencies: Vec<i32>,
}

impl Bucket {
    fn new() -> Self {
        Self {
            requests: 0,
            fallback_count: 0,
            empty_count: 0,
            returned_total: 0,
            latencies: Vec::new(),
        }
    }

    fn add(&mut self, log: &RecommendationLogRecord) {
        self.requests += 1;
        if log.fallback_used {
            self.fallback_count += 1;
        }
        if log.returned_song_ids.is_empty() {
            self.empty_count += 1;
        }
        self.returned_total += log.returned_song_ids.len();
        self.latencies.push(log.latency_ms);
    }

    fn p95(&self) -> i32 {
        let mut sorted = self.latencies.clone();
        sorted.sort_unstable();
        nearest_rank_percentile(&sorted, 95.0)
    }

    fn avg_returned(&self) -> f64 {
        if self.requests == 0 {
            0.0
        } else {
            self.returned_total as f64 / self.requests as f64
        }
    }
}

/// Aggregates recommendation logs into a monitoring snapshot with alert evaluation.
pub fn summarize_logs(
    logs: &[RecommendationLogRecord],
    config: &MonitoringConfig,
) -> MonitoringSnapshot {
    let total = logs.len();
    let mut fallback_count = 0usize;
    let mut empty_count = 0usize;
    let mut model_attributed = 0usize;
    let mut returned_total = 0usize;
    let mut candidate_total = 0i64;
    let mut latencies: Vec<i32> = Vec::with_capacity(total);
    let mut surfaces: BTreeMap<&'static str, (RecommendationSurface, Bucket)> = BTreeMap::new();
    let mut models: BTreeMap<String, (Option<String>, Bucket)> = BTreeMap::new();
    let mut window_start: Option<i64> = None;
    let mut window_end: Option<i64> = None;

    for log in logs {
        if log.fallback_used {
            fallback_count += 1;
        }
        if log.returned_song_ids.is_empty() {
            empty_count += 1;
        }
        if log.model_version_id.is_some() {
            model_attributed += 1;
        }
        returned_total += log.returned_song_ids.len();
        candidate_total += log.candidate_count.max(0) as i64;
        latencies.push(log.latency_ms);
        window_start = Some(match window_start {
            Some(cur) => cur.min(log.created_at),
            None => log.created_at,
        });
        window_end = Some(match window_end {
            Some(cur) => cur.max(log.created_at),
            None => log.created_at,
        });

        let surface_key = log.surface.as_str();
        surfaces
            .entry(surface_key)
            .or_insert_with(|| (log.surface, Bucket::new()))
            .1
            .add(log);
        let model_key = match &log.model_version_id {
            Some(v) => v.clone(),
            None => "\u{10FFFF}unattributed".to_string(),
        };
        models
            .entry(model_key)
            .or_insert_with(|| (log.model_version_id.clone(), Bucket::new()))
            .1
            .add(log);
    }

    let fallback_rate = rate(fallback_count, total);
    let empty_result_rate = rate(empty_count, total);
    let latency = latency_stats(&latencies);
    let by_surface: Vec<SurfaceMonitoring> = surfaces
        .into_values()
        .map(|(surface, b)| SurfaceMonitoring {
            surface,
            requests: b.requests,
            fallback_count: b.fallback_count,
            fallback_rate: rate(b.fallback_count, b.requests),
            empty_result_count: b.empty_count,
            p95_latency_ms: b.p95(),
            avg_returned: b.avg_returned(),
        })
        .collect();
    let by_model: Vec<ModelMonitoring> = models
        .into_values()
        .map(|(model_version_id, b)| ModelMonitoring {
            model_version_id,
            requests: b.requests,
            fallback_count: b.fallback_count,
            fallback_rate: rate(b.fallback_count, b.requests),
            p95_latency_ms: b.p95(),
            avg_returned: b.avg_returned(),
        })
        .collect();

    // ---- Alert evaluation ---------------------------------------------------------
    let mut alerts: Vec<MonitoringAlert> = Vec::new();
    if total == 0 {
        alerts.push(MonitoringAlert {
            code: "no_logs".into(),
            severity: AlertSeverity::Info,
            message: "no recommendation logs in the selected window".into(),
            value: 0.0,
            threshold: config.min_samples_for_alerts as f64,
        });
    } else if total < config.min_samples_for_alerts {
        alerts.push(MonitoringAlert {
            code: "insufficient_samples".into(),
            severity: AlertSeverity::Info,
            message: format!(
                "only {} recommendation logs; rate/latency alerts need at least {}",
                total, config.min_samples_for_alerts
            ),
            value: total as f64,
            threshold: config.min_samples_for_alerts as f64,
        });
    } else {
        if fallback_rate > config.fallback_rate_critical {
            alerts.push(MonitoringAlert {
                code: "fallback_rate_critical".into(),
                severity: AlertSeverity::Critical,
                message: format!(
                    "fallback rate {:.1}% exceeds critical threshold {:.1}%",
                    fallback_rate * 100.0,
                    config.fallback_rate_critical * 100.0
                ),
                value: fallback_rate,
                threshold: config.fallback_rate_critical,
            });
        } else if fallback_rate > config.fallback_rate_warn {
            alerts.push(MonitoringAlert {
                code: "fallback_rate_warning".into(),
                severity: AlertSeverity::Warning,
                message: format!(
                    "fallback rate {:.1}% exceeds warning threshold {:.1}%",
                    fallback_rate * 100.0,
                    config.fallback_rate_warn * 100.0
                ),
                value: fallback_rate,
                threshold: config.fallback_rate_warn,
            });
        }
        let p95 = latency.p95_ms as f64;
        if p95 > config.latency_p95_critical_ms {
            alerts.push(MonitoringAlert {
                code: "latency_p95_critical".into(),
                severity: AlertSeverity::Critical,
                message: format!(
                    "p95 latency {:.0}ms exceeds critical threshold {:.0}ms",
                    p95, config.latency_p95_critical_ms
                ),
                value: p95,
                threshold: config.latency_p95_critical_ms,
            });
        } else if p95 > config.latency_p95_warn_ms {
            alerts.push(MonitoringAlert {
                code: "latency_p95_warning".into(),
                severity: AlertSeverity::Warning,
                message: format!(
                    "p95 latency {:.0}ms exceeds warning threshold {:.0}ms",
                    p95, config.latency_p95_warn_ms
                ),
                value: p95,
                threshold: config.latency_p95_warn_ms,
            });
        }
        if empty_result_rate > config.empty_result_rate_critical {
            alerts.push(MonitoringAlert {
                code: "empty_results_critical".into(),
                severity: AlertSeverity::Critical,
                message: format!(
                    "empty-result rate {:.1}% exceeds critical threshold {:.1}%",
                    empty_result_rate * 100.0,
                    config.empty_result_rate_critical * 100.0
                ),
                value: empty_result_rate,
                threshold: config.empty_result_rate_critical,
            });
        } else if empty_result_rate > config.empty_result_rate_warn {
            alerts.push(MonitoringAlert {
                code: "empty_results_warning".into(),
                severity: AlertSeverity::Warning,
                message: format!(
                    "empty-result rate {:.1}% exceeds warning threshold {:.1}%",
                    empty_result_rate * 100.0,
                    config.empty_result_rate_warn * 100.0
                ),
                value: empty_result_rate,
                threshold: config.empty_result_rate_warn,
            });
        }
    }

    MonitoringSnapshot {
        total_requests: total,
        fallback_count,
        fallback_rate,
        empty_result_count: empty_count,
        empty_result_rate,
        model_attributed_requests: model_attributed,
        avg_returned: rate(returned_total, total),
        avg_candidate_count: if total == 0 {
            0.0
        } else {
            candidate_total as f64 / total as f64
        },
        latency,
        by_surface,
        by_model,
        alerts,
        window_start,
        window_end,
        generated_at: unix_now_sec(),
    }
}

fn parse_surface(raw: &str) -> Result<RecommendationSurface, String> {
    match raw {
        "for_you" => Ok(RecommendationSurface::ForYou),
        "similar" => Ok(RecommendationSurface::Similar),
        "daily_mix" => Ok(RecommendationSurface::DailyMix),
        "discover" => Ok(RecommendationSurface::Discover),
        "radio" => Ok(RecommendationSurface::Radio),
        other => Err(format!("unknown recommendation surface '{}'", other)),
    }
}

/// Reads `recommendation_logs` with `created_at >= since_ts` via an independent read-only
/// SQLite connection and returns the aggregated monitoring snapshot.
///
/// Use `since_ts = 0` (or a negative value) to include every stored log.
pub fn summarize_logs_from_sqlite(
    path: &Path,
    since_ts: i64,
    config: &MonitoringConfig,
) -> Result<MonitoringSnapshot, String> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("cannot open SQLite database '{}' read-only: {}", path.display(), e))?;
    let mut stmt = conn
        .prepare(
            "SELECT request_id, user_id, surface, seed_song_id, model_version_id,
                    candidate_count, returned_song_ids_json, latency_ms, fallback_used, created_at
             FROM recommendation_logs
             WHERE created_at >= ?1
             ORDER BY created_at ASC, request_id ASC",
        )
        .map_err(|e| format!("failed to prepare recommendation_logs query: {}", e))?;
    let rows = stmt
        .query_map([since_ts], |row| {
            let surface_raw: String = row.get(2)?;
            let songs_json: String = row.get(6)?;
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                surface_raw,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, i64>(5)?,
                songs_json,
                row.get::<_, i64>(7)?,
                row.get::<_, i64>(8)?,
                row.get::<_, i64>(9)?,
            ))
        })
        .map_err(|e| format!("failed to query recommendation_logs: {}", e))?;

    let mut logs: Vec<RecommendationLogRecord> = Vec::new();
    for row in rows {
        let (
            request_id,
            user_id,
            surface_raw,
            seed_song_id,
            model_version_id,
            candidate_count,
            songs_json,
            latency_ms,
            fallback_used,
            created_at,
        ) = row.map_err(|e| format!("failed to read recommendation_logs row: {}", e))?;
        let surface = parse_surface(&surface_raw)?;
        let returned_song_ids: Vec<String> = serde_json::from_str(&songs_json)
            .map_err(|e| format!("invalid returned_song_ids_json for '{}': {}", request_id, e))?;
        logs.push(RecommendationLogRecord {
            request_id,
            user_id,
            surface,
            seed_song_id,
            model_version_id,
            candidate_count: candidate_count.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            returned_song_ids,
            latency_ms: latency_ms.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            fallback_used: fallback_used != 0,
            created_at,
        });
    }
    Ok(summarize_logs(&logs, config))
}

/// Lock-free live counters suitable for recording inside the serving hot path.
#[derive(Debug, Default)]
pub struct MonitoringTelemetry {
    requests_total: AtomicU64,
    fallbacks_total: AtomicU64,
    empty_results_total: AtomicU64,
    model_attributed_total: AtomicU64,
    returned_items_total: AtomicU64,
    candidate_items_total: AtomicU64,
    latency_ms_total: AtomicU64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetrySnapshot {
    pub requests_total: u64,
    pub fallbacks_total: u64,
    pub fallback_rate: f64,
    pub empty_results_total: u64,
    pub empty_result_rate: f64,
    pub model_attributed_total: u64,
    pub avg_returned: f64,
    pub avg_candidate_count: f64,
    pub avg_latency_ms: f64,
}

impl MonitoringTelemetry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records one completed recommendation request. Never blocks, never allocates.
    pub fn record(&self, log: &RecommendationLogRecord) {
        self.requests_total.fetch_add(1, Ordering::Relaxed);
        if log.fallback_used {
            self.fallbacks_total.fetch_add(1, Ordering::Relaxed);
        }
        if log.returned_song_ids.is_empty() {
            self.empty_results_total.fetch_add(1, Ordering::Relaxed);
        }
        if log.model_version_id.is_some() {
            self.model_attributed_total.fetch_add(1, Ordering::Relaxed);
        }
        self.returned_items_total
            .fetch_add(log.returned_song_ids.len() as u64, Ordering::Relaxed);
        self.candidate_items_total
            .fetch_add(log.candidate_count.max(0) as u64, Ordering::Relaxed);
        self.latency_ms_total
            .fetch_add(log.latency_ms.max(0) as u64, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> TelemetrySnapshot {
        let n = self.requests_total.load(Ordering::Relaxed);
        let denom = if n == 0 { 1 } else { n };
        let fallbacks = self.fallbacks_total.load(Ordering::Relaxed);
        let empties = self.empty_results_total.load(Ordering::Relaxed);
        TelemetrySnapshot {
            requests_total: n,
            fallbacks_total: fallbacks,
            fallback_rate: if n == 0 {
                0.0
            } else {
                fallbacks as f64 / n as f64
            },
            empty_results_total: empties,
            empty_result_rate: if n == 0 {
                0.0
            } else {
                empties as f64 / n as f64
            },
            model_attributed_total: self.model_attributed_total.load(Ordering::Relaxed),
            avg_returned: self.returned_items_total.load(Ordering::Relaxed) as f64 / denom as f64,
            avg_candidate_count: self.candidate_items_total.load(Ordering::Relaxed) as f64
                / denom as f64,
            avg_latency_ms: self.latency_ms_total.load(Ordering::Relaxed) as f64 / denom as f64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::are::domain::{ModelVersionRecord, DEFAULT_LOCAL_USER_ID};
    use crate::are::storage::SqliteAreStorage;

    fn log(
        request_id: &str,
        surface: RecommendationSurface,
        model_version_id: Option<&str>,
        latency_ms: i32,
        fallback_used: bool,
        returned: usize,
        created_at: i64,
    ) -> RecommendationLogRecord {
        RecommendationLogRecord {
            request_id: request_id.into(),
            user_id: DEFAULT_LOCAL_USER_ID.into(),
            surface,
            seed_song_id: None,
            model_version_id: model_version_id.map(|s| s.to_string()),
            candidate_count: 40,
            returned_song_ids: (0..returned).map(|i| format!("s{}", i)).collect(),
            latency_ms,
            fallback_used,
            created_at,
        }
    }

    fn quiet_config() -> MonitoringConfig {
        MonitoringConfig {
            min_samples_for_alerts: 5,
            ..MonitoringConfig::default()
        }
    }

    #[test]
    fn nearest_rank_percentiles_match_definition() {
        let one_to_hundred: Vec<i32> = (1..=100).collect();
        assert_eq!(nearest_rank_percentile(&one_to_hundred, 50.0), 50);
        assert_eq!(nearest_rank_percentile(&one_to_hundred, 95.0), 95);
        assert_eq!(nearest_rank_percentile(&one_to_hundred, 99.0), 99);
        assert_eq!(nearest_rank_percentile(&one_to_hundred, 100.0), 100);
        assert_eq!(nearest_rank_percentile(&one_to_hundred, 0.0), 1);
        // 10 values: ceil(0.95*10)=10 -> 10th value.
        let ten = vec![5, 1, 9, 3, 7, 2, 8, 4, 10, 6];
        let mut sorted = ten.clone();
        sorted.sort_unstable();
        assert_eq!(nearest_rank_percentile(&sorted, 95.0), 10);
        assert_eq!(nearest_rank_percentile(&sorted, 50.0), 5);
        assert_eq!(nearest_rank_percentile(&sorted, 51.0), 6);
        // Unsorted/empty safety.
        assert_eq!(nearest_rank_percentile(&[], 95.0), 0);
        // Single sample: all percentiles equal that sample.
        assert_eq!(nearest_rank_percentile(&[42], 95.0), 42);
    }

    #[test]
    fn summarize_logs_computes_rates_percentiles_and_breakdowns() {
        let cfg = MonitoringConfig {
            min_samples_for_alerts: 100,
            ..MonitoringConfig::default()
        };
        let mut logs = Vec::new();
        // 10 requests: latencies 10,20,...,100
        for i in 0..10 {
            let surface = if i < 6 {
                RecommendationSurface::ForYou
            } else {
                RecommendationSurface::Discover
            };
            let model = if i % 2 == 0 {
                Some("mdl_two_tower_1_0_0")
            } else {
                None
            };
            logs.push(log(
                &format!("req_{}", i),
                surface,
                model,
                (i as i32 + 1) * 10,
                i == 2 || i == 7,
                if i == 4 { 0 } else { 5 },
                1_000 + i as i64,
            ));
        }
        let snap = summarize_logs(&logs, &cfg);
        assert_eq!(snap.total_requests, 10);
        assert_eq!(snap.fallback_count, 2);
        assert!((snap.fallback_rate - 0.2).abs() < 1e-12);
        assert_eq!(snap.empty_result_count, 1);
        assert!((snap.empty_result_rate - 0.1).abs() < 1e-12);
        assert_eq!(snap.model_attributed_requests, 5);
        assert!((snap.avg_returned - 4.5).abs() < 1e-12);
        assert!((snap.avg_candidate_count - 40.0).abs() < 1e-12);
        assert_eq!(snap.window_start, Some(1_000));
        assert_eq!(snap.window_end, Some(1_009));

        // Latencies sorted: 10..100; p50 = 50, p95 = ceil(9.5)=10th -> 100, p99 -> 100.
        assert_eq!(snap.latency.min_ms, 10);
        assert_eq!(snap.latency.p50_ms, 50);
        assert_eq!(snap.latency.p95_ms, 100);
        assert_eq!(snap.latency.p99_ms, 100);
        assert_eq!(snap.latency.max_ms, 100);
        assert!((snap.latency.mean_ms - 55.0).abs() < 1e-12);

        // Per-surface breakdown in deterministic snake_case lexical order:
        // "discover" < "for_you".
        assert_eq!(snap.by_surface.len(), 2);
        assert_eq!(snap.by_surface[0].surface, RecommendationSurface::Discover);
        assert_eq!(snap.by_surface[0].requests, 4);
        assert_eq!(snap.by_surface[0].fallback_count, 1);
        assert!((snap.by_surface[0].fallback_rate - 0.25).abs() < 1e-12);
        assert_eq!(snap.by_surface[0].p95_latency_ms, 100);
        assert!((snap.by_surface[0].avg_returned - 5.0).abs() < 1e-12);
        assert_eq!(snap.by_surface[1].surface, RecommendationSurface::ForYou);
        assert_eq!(snap.by_surface[1].requests, 6);
        assert_eq!(snap.by_surface[1].fallback_count, 1);
        assert_eq!(snap.by_surface[1].empty_result_count, 1);
        // 6 requests -> p95 rank ceil(5.7)=6 -> latency 60
        assert_eq!(snap.by_surface[1].p95_latency_ms, 60);
        assert!((snap.by_surface[1].avg_returned - 25.0 / 6.0).abs() < 1e-12);

        // Per-model: Some("mdl_two_tower_1_0_0") first, unattributed (None) last.
        assert_eq!(snap.by_model.len(), 2);
        assert_eq!(
            snap.by_model[0].model_version_id.as_deref(),
            Some("mdl_two_tower_1_0_0")
        );
        assert_eq!(snap.by_model[0].requests, 5);
        assert_eq!(snap.by_model[0].fallback_count, 1);
        assert_eq!(snap.by_model[1].model_version_id, None);
        assert_eq!(snap.by_model[1].requests, 5);
        assert_eq!(snap.by_model[1].fallback_count, 1);

        // 10 < 100 -> only info alert, no warning/critical.
        assert_eq!(snap.alerts.len(), 1);
        assert_eq!(snap.alerts[0].code, "insufficient_samples");
        assert_eq!(snap.alerts[0].severity, AlertSeverity::Info);
        assert!(snap.generated_at > 0);
    }

    #[test]
    fn alerts_trigger_warning_and_critical_levels() {
        let cfg = MonitoringConfig {
            min_samples_for_alerts: 10,
            ..MonitoringConfig::default()
        };
        // 20 requests, 6 fallbacks (30% -> warning), latencies 100..300 in steps => p95 300 (not > 300).
        let mut warn_logs = Vec::new();
        for i in 0..20 {
            warn_logs.push(log(
                &format!("w_{}", i),
                RecommendationSurface::ForYou,
                Some("mdl_a"),
                100 + i * 10,
                i < 6,
                3,
                10,
            ));
        }
        let warn = summarize_logs(&warn_logs, &cfg);
        let codes: Vec<&str> = warn.alerts.iter().map(|a| a.code.as_str()).collect();
        // p95 of 20 values = 19th value = 280 (<=300, >150 -> warning).
        assert_eq!(warn.latency.p95_ms, 280);
        assert_eq!(codes, vec!["fallback_rate_warning", "latency_p95_warning"]);
        assert!(warn.alerts.iter().all(|a| a.severity == AlertSeverity::Warning));

        // Critical: 60% fallback, p95 350ms, 30% empty results.
        let mut crit_logs = Vec::new();
        for i in 0..10 {
            let returned = if i < 3 { 0 } else { 2 };
            crit_logs.push(log(
                &format!("c_{}", i),
                RecommendationSurface::Radio,
                Some("mdl_a"),
                if i < 8 { 100 } else { 350 },
                i < 6,
                returned,
                20,
            ));
        }
        let crit = summarize_logs(&crit_logs, &cfg);
        let codes: Vec<&str> = crit.alerts.iter().map(|a| a.code.as_str()).collect();
        assert_eq!(
            codes,
            vec![
                "fallback_rate_critical",
                "latency_p95_critical",
                "empty_results_critical"
            ]
        );
        assert!(crit.alerts.iter().all(|a| a.severity == AlertSeverity::Critical));

        // Healthy traffic produces zero alerts.
        let healthy: Vec<RecommendationLogRecord> = (0..20)
            .map(|i| {
                log(
                    &format!("h_{}", i),
                    RecommendationSurface::Similar,
                    Some("mdl_a"),
                    10 + (i % 5),
                    false,
                    8,
                    30,
                )
            })
            .collect();
        let ok = summarize_logs(&healthy, &cfg);
        assert!(ok.alerts.is_empty());
    }

    #[test]
    fn empty_logs_are_safe() {
        let snap = summarize_logs(&[], &MonitoringConfig::default());
        assert_eq!(snap.total_requests, 0);
        assert_eq!(snap.fallback_count, 0);
        assert_eq!(snap.fallback_rate, 0.0);
        assert_eq!(snap.empty_result_rate, 0.0);
        assert_eq!(snap.avg_returned, 0.0);
        assert_eq!(snap.avg_candidate_count, 0.0);
        assert_eq!(snap.latency, LatencyStats::empty());
        assert!(snap.by_surface.is_empty());
        assert!(snap.by_model.is_empty());
        assert_eq!(snap.window_start, None);
        assert_eq!(snap.window_end, None);
        assert_eq!(snap.alerts.len(), 1);
        assert_eq!(snap.alerts[0].code, "no_logs");
        assert_eq!(snap.alerts[0].severity, AlertSeverity::Info);
    }

    #[test]
    fn telemetry_counts_requests_and_averages() {
        let telemetry = MonitoringTelemetry::new();
        let empty_snap = telemetry.snapshot();
        assert_eq!(empty_snap.requests_total, 0);
        assert_eq!(empty_snap.fallback_rate, 0.0);
        assert_eq!(empty_snap.avg_returned, 0.0);
        assert_eq!(empty_snap.avg_latency_ms, 0.0);

        telemetry.record(&log(
            "t1",
            RecommendationSurface::ForYou,
            Some("mdl_x"),
            10,
            false,
            5,
            1,
        ));
        telemetry.record(&log(
            "t2",
            RecommendationSurface::Similar,
            None,
            30,
            true,
            0,
            2,
        ));
        telemetry.record(&log(
            "t3",
            RecommendationSurface::Radio,
            Some("mdl_x"),
            20,
            false,
            4,
            3,
        ));
        let snap = telemetry.snapshot();
        assert_eq!(snap.requests_total, 3);
        assert_eq!(snap.fallbacks_total, 1);
        assert!((snap.fallback_rate - 1.0 / 3.0).abs() < 1e-12);
        assert_eq!(snap.empty_results_total, 1);
        assert_eq!(snap.model_attributed_total, 2);
        assert!((snap.avg_returned - 3.0).abs() < 1e-12);
        assert!((snap.avg_candidate_count - 40.0).abs() < 1e-12);
        assert!((snap.avg_latency_ms - 20.0).abs() < 1e-12);
    }

    #[test]
    fn summarize_logs_from_sqlite_reads_real_storage_rows() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "are_monitoring_test_{}_{}",
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("are_relational.sqlite");
        {
            let store = SqliteAreStorage::open_file(&db_path).unwrap();
            store.ensure_user(DEFAULT_LOCAL_USER_ID).unwrap();
            store
                .register_model_version(&ModelVersionRecord {
                    model_version_id: "mdl_two_tower_1_0_0".into(),
                    model_family: "two_tower".into(),
                    semver: "1.0.0".into(),
                    stage: "production".into(),
                    metrics_json: "{}".into(),
                    artifact_uri: "file:///models/two_tower_1_0_0.json".into(),
                    min_interactions_gate: 20,
                    trained_at: 100,
                    promoted_at: Some(150),
                })
                .unwrap();
            store
                .append_recommendation_log(&log(
                    "r1",
                    RecommendationSurface::ForYou,
                    Some("mdl_two_tower_1_0_0"),
                    12,
                    false,
                    6,
                    100,
                ))
                .unwrap();
            store
                .append_recommendation_log(&log(
                    "r2",
                    RecommendationSurface::Discover,
                    None,
                    40,
                    true,
                    0,
                    200,
                ))
                .unwrap();
            store
                .append_recommendation_log(&log(
                    "r3",
                    RecommendationSurface::ForYou,
                    Some("mdl_two_tower_1_0_0"),
                    20,
                    false,
                    8,
                    300,
                ))
                .unwrap();
        }
        let cfg = quiet_config();
        let all = summarize_logs_from_sqlite(&db_path, 0, &cfg).unwrap();
        assert_eq!(all.total_requests, 3);
        assert_eq!(all.fallback_count, 1);
        assert_eq!(all.empty_result_count, 1);
        assert_eq!(all.model_attributed_requests, 2);
        assert_eq!(all.window_start, Some(100));
        assert_eq!(all.window_end, Some(300));
        assert_eq!(all.latency.max_ms, 40);
        let for_you = all
            .by_surface
            .iter()
            .find(|s| s.surface == RecommendationSurface::ForYou)
            .unwrap();
        assert_eq!(for_you.requests, 2);
        assert_eq!(for_you.avg_returned, 7.0);
        assert_eq!(for_you.p95_latency_ms, 20);

        // since_ts filter keeps only r2 and r3.
        let recent = summarize_logs_from_sqlite(&db_path, 150, &cfg).unwrap();
        assert_eq!(recent.total_requests, 2);
        assert_eq!(recent.window_start, Some(200));
        assert_eq!(recent.fallback_count, 1);

        // Non-existent DB errors cleanly instead of panicking.
        let missing = dir.join("does_not_exist.sqlite");
        assert!(summarize_logs_from_sqlite(&missing, 0, &cfg).is_err());

        // Missing table errors cleanly.
        let empty_db = dir.join("empty.sqlite");
        Connection::open(&empty_db).unwrap();
        assert!(summarize_logs_from_sqlite(&empty_db, 0, &cfg).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
