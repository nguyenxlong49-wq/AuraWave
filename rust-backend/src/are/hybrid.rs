//! Phase 5 — Module I: Hybrid Ranking Engine (Weighted Baseline + LightGBM LTR + Circuit Breaker).
//!
//! Pipeline inside this module:
//! 1. **Surface-specific Weighted Baseline** over clamped `CandidateSignals` (deterministic,
//!    always available, zero external dependency).
//! 2. **LightGBM Tree Scorer** (`LightGbmTreeScorer`, native Rust) batch-scores all candidates.
//!    Raw tree margins are min-max normalized across the request batch and blended with the
//!    baseline so ranking stays well-calibrated even when a tree ensemble outputs shifted values.
//! 3. **Circuit Breaker Fallback:** if no artifact is configured, a batch exceeds the `< 5ms`
//!    latency budget, or scores are non-finite, the engine falls back to the Weighted Baseline
//!    for the whole request and opens the breaker after repeated overruns.
//!
//! Ownership: Qwen 4.0-Max (`feat/qwen40max-are-ml-ranking-ops`).

use crate::are::contracts::{
    CandidateSignals, ModelReadinessState, RankingRequestContext, RetrievalCandidate,
};
use crate::are::domain::RecommendationSurface;
use crate::are::lgbm_scorer::{LightGbmTreeScorer, NUM_FEATURES};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// Default latency budget for the native LightGBM batch scorer (milliseconds).
pub const DEFAULT_MAX_LGBM_LATENCY_MS: f64 = 5.0;
/// Consecutive latency overruns required to open the circuit breaker.
pub const DEFAULT_OVERRUN_TRIP_THRESHOLD: u32 = 2;

/// Per-surface baseline weights (each set sums to exactly 1.0 — asserted in tests).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceWeights {
    pub content_similarity: f64,
    pub collaborative_score: f64,
    pub deep_two_tower_score: f64,
    pub context_score: f64,
    pub trending_popularity: f64,
    pub verified_authority: f64,
    pub freshness_bonus: f64,
    pub novelty_bonus: f64,
}

impl SurfaceWeights {
    pub fn for_surface(surface: RecommendationSurface) -> Self {
        match surface {
            RecommendationSurface::ForYou => Self {
                content_similarity: 0.26,
                collaborative_score: 0.24,
                deep_two_tower_score: 0.14,
                context_score: 0.14,
                trending_popularity: 0.08,
                verified_authority: 0.06,
                freshness_bonus: 0.04,
                novelty_bonus: 0.04,
            },
            RecommendationSurface::Similar => Self {
                content_similarity: 0.42,
                collaborative_score: 0.18,
                deep_two_tower_score: 0.12,
                context_score: 0.08,
                trending_popularity: 0.06,
                verified_authority: 0.06,
                freshness_bonus: 0.04,
                novelty_bonus: 0.04,
            },
            RecommendationSurface::DailyMix => Self {
                content_similarity: 0.22,
                collaborative_score: 0.22,
                deep_two_tower_score: 0.12,
                context_score: 0.18,
                trending_popularity: 0.06,
                verified_authority: 0.08,
                freshness_bonus: 0.06,
                novelty_bonus: 0.06,
            },
            RecommendationSurface::Discover => Self {
                content_similarity: 0.14,
                collaborative_score: 0.16,
                deep_two_tower_score: 0.14,
                context_score: 0.10,
                trending_popularity: 0.06,
                verified_authority: 0.08,
                freshness_bonus: 0.14,
                novelty_bonus: 0.18,
            },
            RecommendationSurface::Radio => Self {
                content_similarity: 0.30,
                collaborative_score: 0.22,
                deep_two_tower_score: 0.12,
                context_score: 0.12,
                trending_popularity: 0.08,
                verified_authority: 0.06,
                freshness_bonus: 0.05,
                novelty_bonus: 0.05,
            },
        }
    }

    pub fn sum(&self) -> f64 {
        self.content_similarity
            + self.collaborative_score
            + self.deep_two_tower_score
            + self.context_score
            + self.trending_popularity
            + self.verified_authority
            + self.freshness_bonus
            + self.novelty_bonus
    }

    /// Weighted baseline in `[0, 1]`. Signals are clamped to `[0, 1]`; NaN counts as 0.
    pub fn weighted_score(&self, signals: &CandidateSignals) -> f64 {
        let terms = [
            (self.content_similarity, signals.content_similarity),
            (self.collaborative_score, signals.collaborative_score),
            (self.deep_two_tower_score, signals.deep_two_tower_score),
            (self.context_score, signals.context_score),
            (self.trending_popularity, signals.trending_popularity),
            (self.verified_authority, signals.verified_authority),
            (self.freshness_bonus, signals.freshness_bonus),
            (self.novelty_bonus, signals.novelty_bonus),
        ];
        let mut score = 0.0_f64;
        for (weight, value) in terms {
            let v = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
            score += weight * v;
        }
        score.clamp(0.0, 1.0)
    }
}

/// Convenience helper: weighted baseline score for a surface.
pub fn baseline_score(surface: RecommendationSurface, signals: &CandidateSignals) -> f64 {
    SurfaceWeights::for_surface(surface).weighted_score(signals)
}

/// Lifecycle stage of an attached LightGBM ranker (gates the readiness state exposed to callers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LgbmStage {
    Production,
    Canary,
}

impl LgbmStage {
    pub fn readiness_state(self) -> ModelReadinessState {
        match self {
            Self::Production => ModelReadinessState::ActiveProduction,
            Self::Canary => ModelReadinessState::CanaryEvaluation,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HybridConfig {
    /// Blend weight of normalized LightGBM scores when the model is active (>= 0).
    pub lgbm_weight: f64,
    /// Blend weight of the weighted baseline (>= 0).
    pub baseline_weight: f64,
    /// Latency budget for one LightGBM batch; overruns trigger baseline fallback.
    pub max_lgbm_latency_ms: f64,
    /// Consecutive overruns required to open the circuit breaker.
    pub overrun_trip_threshold: u32,
}

impl Default for HybridConfig {
    fn default() -> Self {
        Self {
            lgbm_weight: 0.75,
            baseline_weight: 0.25,
            max_lgbm_latency_ms: DEFAULT_MAX_LGBM_LATENCY_MS,
            overrun_trip_threshold: DEFAULT_OVERRUN_TRIP_THRESHOLD,
        }
    }
}

impl HybridConfig {
    fn validate(&self) -> Result<(), String> {
        if !self.lgbm_weight.is_finite()
            || self.lgbm_weight < 0.0
            || !self.baseline_weight.is_finite()
            || self.baseline_weight < 0.0
            || self.lgbm_weight + self.baseline_weight <= 0.0
        {
            return Err("HybridConfig blend weights must be finite, non-negative and not both zero".into());
        }
        if !self.max_lgbm_latency_ms.is_finite() || self.max_lgbm_latency_ms < 0.0 {
            return Err("HybridConfig max_lgbm_latency_ms must be finite and >= 0".into());
        }
        if self.overrun_trip_threshold == 0 {
            return Err("HybridConfig overrun_trip_threshold must be >= 1".into());
        }
        Ok(())
    }

    fn normalized_weights(&self) -> (f64, f64) {
        let total = self.lgbm_weight + self.baseline_weight;
        (self.lgbm_weight / total, self.baseline_weight / total)
    }
}

/// One ranked candidate with full internal score breakdown (never serialized to end-user UI).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RankedCandidate {
    pub candidate: RetrievalCandidate,
    /// Final hybrid score in `[0, 1]`, used for ordering.
    pub final_score: f64,
    /// Surface-weighted baseline score in `[0, 1]`.
    pub baseline_score: f64,
    /// Raw LightGBM additive margin (present only when the tree model scored this batch).
    pub lgbm_raw_score: Option<f64>,
    /// Min-max normalized LightGBM score across the request batch in `[0, 1]`.
    pub lgbm_normalized_score: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct HybridRankingOutput {
    pub request_id: String,
    pub surface: RecommendationSurface,
    pub ranked: Vec<RankedCandidate>,
    pub model_readiness: ModelReadinessState,
    pub model_version_id: Option<String>,
    /// `true` whenever the deterministic weighted baseline produced the final scores.
    pub fallback_used: bool,
    pub lgbm_used: bool,
    pub lgbm_weight: f64,
    pub baseline_weight: f64,
    pub latency_ms: f64,
    pub fallback_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BreakerStats {
    pub breaker_open: bool,
    pub consecutive_overruns: u32,
    pub total_lgbm_attempts: u64,
    pub total_lgbm_scored: u64,
    pub total_fallbacks: u64,
}

/// Hybrid LTR ranker. Cheap to clone across requests: wrap in `Arc` for shared breaker state.
#[derive(Clone)]
pub struct HybridRanker {
    config: HybridConfig,
    lgbm: Option<Arc<LightGbmTreeScorer>>,
    lgbm_stage: Option<LgbmStage>,
    lgbm_model_version_id: Option<String>,
    breaker_open: Arc<AtomicBool>,
    consecutive_overruns: Arc<AtomicU32>,
    total_lgbm_attempts: Arc<AtomicU64>,
    total_lgbm_scored: Arc<AtomicU64>,
    total_fallbacks: Arc<AtomicU64>,
}

impl HybridRanker {
    /// Weighted-baseline-only ranker (no LightGBM artifact configured yet).
    pub fn weighted_baseline() -> Self {
        Self::new(HybridConfig::default())
    }

    pub fn new(config: HybridConfig) -> Self {
        let mut ranker = Self {
            config,
            lgbm: None,
            lgbm_stage: None,
            lgbm_model_version_id: None,
            breaker_open: Arc::new(AtomicBool::new(false)),
            consecutive_overruns: Arc::new(AtomicU32::new(0)),
            total_lgbm_attempts: Arc::new(AtomicU64::new(0)),
            total_lgbm_scored: Arc::new(AtomicU64::new(0)),
            total_fallbacks: Arc::new(AtomicU64::new(0)),
        };
        // Fall back to safe defaults on an invalid custom config instead of panicking at runtime.
        if ranker.config.validate().is_err() {
            ranker.config = HybridConfig::default();
        }
        ranker
    }

    /// Attaches a LightGBM tree scorer with its lifecycle stage and registry version id.
    pub fn with_lgbm_model(
        mut self,
        scorer: LightGbmTreeScorer,
        stage: LgbmStage,
        model_version_id: impl Into<String>,
    ) -> Self {
        self.lgbm = Some(Arc::new(scorer));
        self.lgbm_stage = Some(stage);
        self.lgbm_model_version_id = Some(model_version_id.into());
        self.breaker_open.store(false, Ordering::SeqCst);
        self.consecutive_overruns.store(0, Ordering::SeqCst);
        self
    }

    pub fn config(&self) -> &HybridConfig {
        &self.config
    }

    pub fn has_lgbm_model(&self) -> bool {
        self.lgbm.is_some()
    }

    pub fn model_version_id(&self) -> Option<&str> {
        self.lgbm_model_version_id.as_deref()
    }

    pub fn lgbm_stage(&self) -> Option<LgbmStage> {
        self.lgbm_stage
    }

    pub fn breaker_stats(&self) -> BreakerStats {
        BreakerStats {
            breaker_open: self.breaker_open.load(Ordering::SeqCst),
            consecutive_overruns: self.consecutive_overruns.load(Ordering::SeqCst),
            total_lgbm_attempts: self.total_lgbm_attempts.load(Ordering::SeqCst),
            total_lgbm_scored: self.total_lgbm_scored.load(Ordering::SeqCst),
            total_fallbacks: self.total_fallbacks.load(Ordering::SeqCst),
        }
    }

    /// Manually closes the circuit breaker (e.g., after deploying a fresh artifact).
    pub fn reset_circuit_breaker(&self) {
        self.breaker_open.store(false, Ordering::SeqCst);
        self.consecutive_overruns.store(0, Ordering::SeqCst);
    }

    /// Ranks retrieval candidates for `ctx.surface` without mutating the inputs.
    /// Returns all candidates sorted best-first (pagination is applied by `reranker.rs`).
    pub fn rank(
        &self,
        candidates: &[RetrievalCandidate],
        ctx: &RankingRequestContext,
    ) -> HybridRankingOutput {
        let started = Instant::now();
        let weights = SurfaceWeights::for_surface(ctx.surface);
        let baseline: Vec<f64> = candidates
            .iter()
            .map(|c| weights.weighted_score(&c.signals))
            .collect();
        let (lgbm_w, base_w) = self.config.normalized_weights();

        let mut fallback_used = true;
        let mut lgbm_used = false;
        let mut fallback_reason: Option<String> = None;
        let model_readiness: ModelReadinessState;
        let mut lgbm_raw: Option<Vec<f64>> = None;
        let mut lgbm_norm: Option<Vec<f64>> = None;

        let active_stage = self.lgbm_stage;
        let has_model = self.lgbm.is_some();
        let breaker_is_open = self.breaker_open.load(Ordering::SeqCst);

        if let (Some(scorer), Some(stage)) = (self.lgbm.as_ref(), active_stage) {
            if breaker_is_open {
                fallback_reason = Some("circuit_breaker_open".into());
                model_readiness = ModelReadinessState::FallbackDegraded;
            } else if candidates.is_empty() {
                // Nothing to score: report the stage state without touching the breaker.
                fallback_used = false;
                lgbm_used = true;
                model_readiness = stage.readiness_state();
            } else {
                self.total_lgbm_attempts.fetch_add(1, Ordering::SeqCst);
                let batch_start = Instant::now();
                let raw = scorer.score_batch(
                    &candidates
                        .iter()
                        .map(|c| c.signals.clone())
                        .collect::<Vec<CandidateSignals>>(),
                );
                let elapsed_ms = batch_start.elapsed().as_secs_f64() * 1000.0;
                let all_finite = raw.iter().all(|v| v.is_finite());
                if elapsed_ms > self.config.max_lgbm_latency_ms || !all_finite {
                    // Overrun / corrupt output -> serve deterministic baseline for this request.
                    let overruns = self.consecutive_overruns.fetch_add(1, Ordering::SeqCst) + 1;
                    if overruns >= self.config.overrun_trip_threshold {
                        self.breaker_open.store(true, Ordering::SeqCst);
                    }
                    fallback_used = true;
                    model_readiness = ModelReadinessState::FallbackDegraded;
                    fallback_reason = Some(if !all_finite {
                        "lgbm_non_finite_score".into()
                    } else {
                        format!(
                            "lgbm_latency_budget_exceeded:{:.3}ms>{:.3}ms",
                            elapsed_ms, self.config.max_lgbm_latency_ms
                        )
                    });
                } else {
                    self.consecutive_overruns.store(0, Ordering::SeqCst);
                    self.total_lgbm_scored.fetch_add(1, Ordering::SeqCst);
                    let (min, max) = raw.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |acc, v| {
                        (acc.0.min(*v), acc.1.max(*v))
                    });
                    let span = max - min;
                    let normalized: Vec<f64> = raw
                        .iter()
                        .map(|v| {
                            if span > 1e-12 {
                                ((v - min) / span).clamp(0.0, 1.0)
                            } else {
                                0.5
                            }
                        })
                        .collect();
                    lgbm_raw = Some(raw);
                    lgbm_norm = Some(normalized);
                    lgbm_used = true;
                    fallback_used = false;
                    model_readiness = stage.readiness_state();
                }
            }
        } else {
            fallback_reason = Some("no_lgbm_artifact_configured".into());
            model_readiness = ModelReadinessState::PipelineReadyAwaitingVolume;
        }
        let _ = has_model;
        if fallback_used {
            self.total_fallbacks.fetch_add(1, Ordering::SeqCst);
        }

        let mut ranked: Vec<RankedCandidate> = Vec::with_capacity(candidates.len());
        for (i, candidate) in candidates.iter().enumerate() {
            let base = baseline[i].clamp(0.0, 1.0);
            let (final_score, raw_score, norm_score) = match (&lgbm_raw, &lgbm_norm) {
                (Some(raw), Some(norm)) if lgbm_used => (
                    (lgbm_w * norm[i] + base_w * base).clamp(0.0, 1.0),
                    Some(raw[i]),
                    Some(norm[i]),
                ),
                _ => (base, None, None),
            };
            ranked.push(RankedCandidate {
                candidate: candidate.clone(),
                final_score,
                baseline_score: base,
                lgbm_raw_score: raw_score,
                lgbm_normalized_score: norm_score,
            });
        }
        ranked.sort_by(|a, b| {
            b.final_score
                .partial_cmp(&a.final_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    b.baseline_score
                        .partial_cmp(&a.baseline_score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| a.candidate.song.song_id.cmp(&b.candidate.song.song_id))
        });

        HybridRankingOutput {
            request_id: ctx.request_id.clone(),
            surface: ctx.surface,
            ranked,
            model_readiness,
            model_version_id: self.lgbm_model_version_id.clone(),
            fallback_used,
            lgbm_used,
            lgbm_weight: lgbm_w,
            baseline_weight: base_w,
            latency_ms: started.elapsed().as_secs_f64() * 1000.0,
            fallback_reason,
        }
    }
}

/// Extracts the canonical feature vector from signals (re-exported for convenience).
pub fn feature_vector(signals: &CandidateSignals) -> [f64; NUM_FEATURES] {
    crate::are::lgbm_scorer::signals_to_vector(signals)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::are::domain::{
        CanonicalSong, EligibilityStatus, UserPreferencesRecord, UserProfileRecord,
    };

    const LGBM_FIXTURE: &str =
        include_str!("../../../ml-pipeline/tests/fixtures/lightgbm_ltr_example.json");

    fn make_song(song_id: &str) -> CanonicalSong {
        CanonicalSong {
            song_id: song_id.into(),
            canonical_title: format!("Song {}", song_id),
            normalized_title: format!("song {}", song_id),
            primary_artist_id: format!("art_{}", song_id),
            album_title: "Single".into(),
            duration_sec: 210,
            language_code: "vi".into(),
            release_year: Some(2024),
            tempo_bpm: None,
            energy: 0.5,
            valence_mood: "balanced".into(),
            cover_url: String::new(),
            eligibility_status: EligibilityStatus::Eligible,
            eligibility_reason: None,
            popularity_score: 0.5,
            embedding: Vec::new(),
        }
    }

    fn make_candidate(song_id: &str, signals: CandidateSignals) -> RetrievalCandidate {
        RetrievalCandidate {
            song: make_song(song_id),
            primary_artist_name: format!("Artist {}", song_id),
            primary_artist_verified: true,
            provider: "ytmusic".into(),
            provider_track_id: format!("vid_{}", song_id),
            genre_slugs: vec!["pop".into()],
            signals,
            primary_reason_code: crate::are::contracts::ReasonCode::SimilarVibeAndGenre,
            seed_title: None,
        }
    }

    fn make_ctx(surface: RecommendationSurface) -> RankingRequestContext {
        RankingRequestContext {
            request_id: "req_hybrid_test".into(),
            surface,
            profile: UserProfileRecord::default(),
            preferences: UserPreferencesRecord::default(),
            local_hour: 20,
            limit: 10,
            offset: 0,
        }
    }

    fn fast_config() -> HybridConfig {
        HybridConfig {
            max_lgbm_latency_ms: 1_000.0,
            ..HybridConfig::default()
        }
    }

    #[test]
    fn every_surface_weight_set_sums_to_one() {
        for surface in [
            RecommendationSurface::ForYou,
            RecommendationSurface::Similar,
            RecommendationSurface::DailyMix,
            RecommendationSurface::Discover,
            RecommendationSurface::Radio,
        ] {
            let w = SurfaceWeights::for_surface(surface);
            assert!(
                (w.sum() - 1.0).abs() < 1e-12,
                "weights for {:?} sum to {}",
                surface,
                w.sum()
            );
            assert!((w.weighted_score(&CandidateSignals::default()) - 0.0).abs() < 1e-12);
        }
        // Surface specialization sanity: Similar favors content, Discover favors novelty.
        let similar = SurfaceWeights::for_surface(RecommendationSurface::Similar);
        let discover = SurfaceWeights::for_surface(RecommendationSurface::Discover);
        assert!(similar.content_similarity > discover.content_similarity);
        assert!(discover.novelty_bonus > similar.novelty_bonus);
        assert!(discover.freshness_bonus > similar.freshness_bonus);
    }

    #[test]
    fn weighted_baseline_clamps_out_of_range_and_nan_signals() {
        let weights = SurfaceWeights::for_surface(RecommendationSurface::ForYou);
        let huge = CandidateSignals {
            content_similarity: 99.0,
            collaborative_score: f64::NAN,
            ..CandidateSignals::default()
        };
        let score = weights.weighted_score(&huge);
        assert!((score - weights.content_similarity).abs() < 1e-12);
        assert!(score.is_finite() && (0.0..=1.0).contains(&score));

        let negative = CandidateSignals {
            content_similarity: -3.0,
            ..CandidateSignals::default()
        };
        assert_eq!(weights.weighted_score(&negative), 0.0);
    }

    #[test]
    fn without_lgbm_ranker_serves_baseline_and_reports_awaiting_volume() {
        let ranker = HybridRanker::weighted_baseline();
        let cands = vec![
            make_candidate(
                "s_low",
                CandidateSignals {
                    content_similarity: 0.1,
                    ..CandidateSignals::default()
                },
            ),
            make_candidate(
                "s_high",
                CandidateSignals {
                    content_similarity: 0.9,
                    collaborative_score: 0.5,
                    ..CandidateSignals::default()
                },
            ),
        ];
        let ctx = make_ctx(RecommendationSurface::Similar);
        let out = ranker.rank(&cands, &ctx);
        assert!(out.fallback_used);
        assert!(!out.lgbm_used);
        assert_eq!(out.model_readiness, ModelReadinessState::PipelineReadyAwaitingVolume);
        assert_eq!(out.model_version_id, None);
        assert_eq!(
            out.fallback_reason.as_deref(),
            Some("no_lgbm_artifact_configured")
        );
        assert_eq!(out.ranked.len(), 2);
        assert_eq!(out.ranked[0].candidate.song.song_id, "s_high");
        assert!(out.ranked[0].final_score > out.ranked[1].final_score);
        assert!(out.ranked[0].lgbm_raw_score.is_none());
        assert_eq!(out.lgbm_weight + out.baseline_weight, 1.0);
        for r in &out.ranked {
            assert!((0.0..=1.0).contains(&r.final_score));
            assert!((r.final_score - r.baseline_score).abs() < 1e-12);
        }
        assert_eq!(ranker.breaker_stats().total_fallbacks, 1);
    }

    #[test]
    fn production_lgbm_blends_normalized_margin_with_baseline() {
        let scorer = LightGbmTreeScorer::from_json_str(LGBM_FIXTURE).unwrap();
        let rows: [[f64; 8]; 4] = [
            [0.9, 0.8, 0.1, 0.7, 0.2, 0.9, 0.1, 0.8],
            [0.1, 0.2, 0.9, 0.1, 0.8, 0.1, 0.9, 0.0],
            [0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5],
            [0.2, 0.9, 0.9, 0.4, 0.7, 0.0, 0.6, 0.9],
        ];
        // Independent expected computation: raw margins -> min-max -> 0.75/0.25 blend.
        let raw: Vec<f64> = rows
            .iter()
            .map(|r| {
                scorer.score(&CandidateSignals {
                    content_similarity: r[0],
                    collaborative_score: r[1],
                    deep_two_tower_score: r[2],
                    context_score: r[3],
                    trending_popularity: r[4],
                    verified_authority: r[5],
                    freshness_bonus: r[6],
                    novelty_bonus: r[7],
                })
            })
            .collect();
        let ranker = HybridRanker::new(HybridConfig {
            lgbm_weight: 0.75,
            baseline_weight: 0.25,
            ..fast_config()
        })
        .with_lgbm_model(scorer, LgbmStage::Production, "mdl_lightgbm_ltr_1_0_0");

        let cands: Vec<RetrievalCandidate> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                make_candidate(
                    &format!("s{}", i),
                    CandidateSignals {
                        content_similarity: r[0],
                        collaborative_score: r[1],
                        deep_two_tower_score: r[2],
                        context_score: r[3],
                        trending_popularity: r[4],
                        verified_authority: r[5],
                        freshness_bonus: r[6],
                        novelty_bonus: r[7],
                    },
                )
            })
            .collect();
        let ctx = make_ctx(RecommendationSurface::ForYou);
        let out = ranker.rank(&cands, &ctx);

        assert!(out.lgbm_used);
        assert!(!out.fallback_used);
        assert_eq!(out.model_readiness, ModelReadinessState::ActiveProduction);
        assert_eq!(
            out.model_version_id.as_deref(),
            Some("mdl_lightgbm_ltr_1_0_0")
        );
        assert_eq!(out.ranked.len(), 4);
        assert_eq!(ranker.breaker_stats().total_lgbm_scored, 1);
        assert_eq!(ranker.breaker_stats().total_fallbacks, 0);

        let min = raw.iter().cloned().fold(f64::INFINITY, f64::min);
        let max = raw.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let weights = SurfaceWeights::for_surface(RecommendationSurface::ForYou);
        for ranked in &out.ranked {
            let idx: usize = ranked.candidate.song.song_id[1..].parse().unwrap();
            let r = rows[idx];
            let base = weights.weighted_score(&CandidateSignals {
                content_similarity: r[0],
                collaborative_score: r[1],
                deep_two_tower_score: r[2],
                context_score: r[3],
                trending_popularity: r[4],
                verified_authority: r[5],
                freshness_bonus: r[6],
                novelty_bonus: r[7],
            });
            let expected = 0.75 * ((raw[idx] - min) / (max - min)) + 0.25 * base;
            assert!((ranked.final_score - expected).abs() < 1e-9);
            assert!((ranked.baseline_score - base).abs() < 1e-12);
            assert!((ranked.lgbm_raw_score.unwrap() - raw[idx]).abs() < 1e-9);
        }
        // Sorted descending.
        for pair in out.ranked.windows(2) {
            assert!(pair[0].final_score >= pair[1].final_score);
        }
    }

    #[test]
    fn canary_stage_reports_canary_evaluation() {
        let scorer = LightGbmTreeScorer::from_json_str(LGBM_FIXTURE).unwrap();
        let ranker = HybridRanker::new(fast_config())
            .with_lgbm_model(scorer, LgbmStage::Canary, "mdl_lightgbm_ltr_canary");
        let cands = vec![make_candidate(
            "s1",
            CandidateSignals {
                content_similarity: 0.4,
                ..CandidateSignals::default()
            },
        )];
        let out = ranker.rank(&cands, &make_ctx(RecommendationSurface::DailyMix));
        assert!(out.lgbm_used);
        assert_eq!(out.model_readiness, ModelReadinessState::CanaryEvaluation);
        assert_eq!(out.fallback_reason, None);
        // Single candidate normalizes to 0.5
        assert!((out.ranked[0].lgbm_normalized_score.unwrap() - 0.5).abs() < 1e-12);
        assert!((out.ranked[0].final_score - (0.75 * 0.5 + 0.25 * out.ranked[0].baseline_score)).abs() < 1e-12);
    }

    #[test]
    fn latency_overrun_falls_back_then_circuit_breaker_opens() {
        let scorer = LightGbmTreeScorer::from_json_str(LGBM_FIXTURE).unwrap();
        // Zero budget guarantees every attempt overruns deterministically (no timing flakiness).
        let ranker = HybridRanker::new(HybridConfig {
            max_lgbm_latency_ms: 0.0,
            overrun_trip_threshold: 2,
            ..HybridConfig::default()
        })
        .with_lgbm_model(scorer, LgbmStage::Production, "mdl_lightgbm_ltr_bad");

        let cands = vec![make_candidate(
            "s1",
            CandidateSignals {
                content_similarity: 0.8,
                ..CandidateSignals::default()
            },
        )];
        let ctx = make_ctx(RecommendationSurface::ForYou);

        let first = ranker.rank(&cands, &ctx);
        assert!(first.fallback_used);
        assert!(!first.lgbm_used);
        assert_eq!(first.model_readiness, ModelReadinessState::FallbackDegraded);
        assert!(first
            .fallback_reason
            .as_deref()
            .unwrap_or("")
            .starts_with("lgbm_latency_budget_exceeded"));
        assert!(first.ranked[0].lgbm_raw_score.is_none());
        // Baseline score still served deterministically.
        assert!((first.ranked[0].final_score - first.ranked[0].baseline_score).abs() < 1e-12);
        assert!(!ranker.breaker_stats().breaker_open);

        let second = ranker.rank(&cands, &ctx);
        assert!(second.fallback_used);
        assert_eq!(second.model_readiness, ModelReadinessState::FallbackDegraded);
        assert!(ranker.breaker_stats().breaker_open);
        assert_eq!(ranker.breaker_stats().consecutive_overruns, 2);

        // While open, LightGBM is not even attempted.
        let attempts_before = ranker.breaker_stats().total_lgbm_attempts;
        let third = ranker.rank(&cands, &ctx);
        assert_eq!(third.fallback_reason.as_deref(), Some("circuit_breaker_open"));
        assert_eq!(third.model_readiness, ModelReadinessState::FallbackDegraded);
        assert_eq!(ranker.breaker_stats().total_lgbm_attempts, attempts_before);
        assert_eq!(ranker.breaker_stats().total_fallbacks, 3);

        // Manual reset closes the breaker and allows another attempt.
        ranker.reset_circuit_breaker();
        assert!(!ranker.breaker_stats().breaker_open);
        let fourth = ranker.rank(&cands, &ctx);
        assert!(fourth.fallback_used);
        assert_eq!(ranker.breaker_stats().total_lgbm_attempts, attempts_before + 1);
    }

    #[test]
    fn tie_breaking_is_deterministic_by_song_id() {
        let ranker = HybridRanker::weighted_baseline();
        let signals = CandidateSignals {
            content_similarity: 0.5,
            ..CandidateSignals::default()
        };
        let cands = vec![
            make_candidate("s_b", signals.clone()),
            make_candidate("s_a", signals.clone()),
            make_candidate("s_c", signals),
        ];
        let out = ranker.rank(&cands, &make_ctx(RecommendationSurface::Similar));
        let ids: Vec<&str> = out
            .ranked
            .iter()
            .map(|r| r.candidate.song.song_id.as_str())
            .collect();
        assert_eq!(ids, vec!["s_a", "s_b", "s_c"]);
    }

    #[test]
    fn empty_candidate_set_is_handled_for_both_modes() {
        let base = HybridRanker::weighted_baseline();
        let out = base.rank(&[], &make_ctx(RecommendationSurface::Radio));
        assert!(out.ranked.is_empty());
        assert!(out.fallback_used);
        assert_eq!(out.model_readiness, ModelReadinessState::PipelineReadyAwaitingVolume);

        let scorer = LightGbmTreeScorer::from_json_str(LGBM_FIXTURE).unwrap();
        let with_lgbm = HybridRanker::new(fast_config())
            .with_lgbm_model(scorer, LgbmStage::Production, "mdl_lightgbm_ltr_1_0_0");
        let out = with_lgbm.rank(&[], &make_ctx(RecommendationSurface::Radio));
        assert!(out.ranked.is_empty());
        assert!(!out.fallback_used);
        assert_eq!(out.model_readiness, ModelReadinessState::ActiveProduction);
        assert_eq!(with_lgbm.breaker_stats().total_lgbm_attempts, 0);
    }

    #[test]
    fn invalid_config_falls_back_to_safe_defaults() {
        let ranker = HybridRanker::new(HybridConfig {
            lgbm_weight: -1.0,
            baseline_weight: 0.0,
            max_lgbm_latency_ms: f64::NAN,
            overrun_trip_threshold: 0,
        });
        let cfg = ranker.config();
        assert_eq!(cfg.lgbm_weight, 0.75);
        assert_eq!(cfg.baseline_weight, 0.25);
        assert_eq!(cfg.max_lgbm_latency_ms, DEFAULT_MAX_LGBM_LATENCY_MS);
        assert_eq!(cfg.overrun_trip_threshold, DEFAULT_OVERRUN_TRIP_THRESHOLD);
    }
}
