//! Phase 5 — Module I: MMR Diversity Re-Ranker.
//!
//! Operates on the ranked candidates produced by `hybrid.rs` and enforces:
//! - Hard user exclusions: `excluded_song_ids`, `excluded_artist_ids`.
//! - Source availability gate (empty provider locator or caller-supplied unavailable IDs).
//! - `ContentEligibilityService::is_allowed(...)` per target surface & preferences
//!   (hides AI/medley content, gates covers/remixes behind user opt-in).
//! - `UserPreferencesRecord.max_same_artist_in_batch` cap (default `<= 2`) + no back-to-back
//!   same artist while alternatives remain.
//! - Maximal Marginal Relevance (MMR) balancing relevance with genre / embedding diversity.
//! - `discovery_ratio`-driven novelty & freshness boost (higher discovery → lower MMR lambda,
//!   more weight on fresh/novel candidates).
//! - Pagination (`ctx.offset`, `ctx.limit`) using a prefix-consistent greedy selection.
//!
//! Ownership: Qwen 4.0-Max (`feat/qwen40max-are-ml-ranking-ops`).

use crate::are::contracts::RankingRequestContext;
use crate::are::eligibility::ContentEligibilityService;
use crate::are::hybrid::RankedCandidate;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Default maximum number of items MMR will select (offset + limit is clamped to this).
pub const DEFAULT_MAX_RESULTS: usize = 200;
/// Base MMR relevance weight when `discovery_ratio = 0`.
pub const DEFAULT_MMR_BASE_LAMBDA: f64 = 0.95;
/// Reduction of lambda per unit of `discovery_ratio`.
pub const DEFAULT_MMR_DISCOVERY_SLOPE: f64 = 0.50;
/// Lower bound of MMR lambda when `discovery_ratio = 1`.
pub const DEFAULT_MMR_MIN_LAMBDA: f64 = 0.45;
/// Maximum share of a candidate's relevance replaced by its novelty/freshness signal.
pub const DEFAULT_DISCOVERY_BOOST: f64 = 0.25;

#[derive(Debug, Clone)]
pub struct RerankerConfig {
    pub max_results: usize,
    pub mmr_base_lambda: f64,
    pub mmr_discovery_slope: f64,
    pub mmr_min_lambda: f64,
    pub discovery_boost: f64,
}

impl Default for RerankerConfig {
    fn default() -> Self {
        Self {
            max_results: DEFAULT_MAX_RESULTS,
            mmr_base_lambda: DEFAULT_MMR_BASE_LAMBDA,
            mmr_discovery_slope: DEFAULT_MMR_DISCOVERY_SLOPE,
            mmr_min_lambda: DEFAULT_MMR_MIN_LAMBDA,
            discovery_boost: DEFAULT_DISCOVERY_BOOST,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RerankStats {
    pub input_count: usize,
    pub eligible_after_hard_filters: usize,
    pub dropped_excluded_song: usize,
    pub dropped_excluded_artist: usize,
    pub dropped_eligibility: usize,
    pub dropped_unavailable_source: usize,
    pub dropped_artist_cap: usize,
    pub selected_count: usize,
    pub target_count: usize,
    pub mmr_lambda: f64,
    pub max_same_artist_in_batch: usize,
}

#[derive(Debug, Clone)]
pub struct RerankOutput {
    pub items: Vec<RankedCandidate>,
    pub stats: RerankStats,
}

#[derive(Clone)]
pub struct Reranker {
    config: RerankerConfig,
}

struct PoolItem<'a> {
    ranked: &'a RankedCandidate,
    artist_id: String,
    genres: HashSet<String>,
    embedding: Option<&'a [f32]>,
    relevance: f64,
}

fn clamp01(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn cosine(a: &[f32], b: &[f32]) -> Option<f64> {
    if a.is_empty() || a.len() != b.len() {
        return None;
    }
    let mut dot = 0.0_f64;
    let mut na = 0.0_f64;
    let mut nb = 0.0_f64;
    for (x, y) in a.iter().zip(b.iter()) {
        let x = *x as f64;
        let y = *y as f64;
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na <= 1e-12 || nb <= 1e-12 {
        return None;
    }
    let c = dot / (na.sqrt() * nb.sqrt());
    if c.is_finite() {
        Some(c)
    } else {
        None
    }
}

fn genre_jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count() as f64;
    let union = a.union(b).count() as f64;
    if union <= 0.0 {
        0.0
    } else {
        inter / union
    }
}

/// Pairwise diversity similarity in `[0, 1]` used by MMR.
/// Same primary artist → `1.0`. Otherwise a blend of genre Jaccard similarity and
/// non-negative embedding cosine similarity (when both embeddings exist).
pub fn pairwise_similarity(a: &RankedCandidate, b: &RankedCandidate) -> f64 {
    if a.candidate.song.primary_artist_id == b.candidate.song.primary_artist_id {
        return 1.0;
    }
    let ga: HashSet<String> = a
        .candidate
        .genre_slugs
        .iter()
        .map(|g| g.trim().to_ascii_lowercase())
        .filter(|g| !g.is_empty())
        .collect();
    let gb: HashSet<String> = b
        .candidate
        .genre_slugs
        .iter()
        .map(|g| g.trim().to_ascii_lowercase())
        .filter(|g| !g.is_empty())
        .collect();
    let genre_sim = genre_jaccard(&ga, &gb);
    let emb_sim = cosine(
        &a.candidate.song.embedding,
        &b.candidate.song.embedding,
    )
    .map(|c| c.max(0.0))
    .unwrap_or(0.0);
    let has_embedding = !a.candidate.song.embedding.is_empty()
        && a.candidate.song.embedding.len() == b.candidate.song.embedding.len();
    let sim = if has_embedding {
        0.6 * genre_sim + 0.4 * emb_sim
    } else {
        genre_sim
    };
    clamp01(sim)
}

impl Default for Reranker {
    fn default() -> Self {
        Self::new()
    }
}

impl Reranker {
    pub fn new() -> Self {
        Self {
            config: RerankerConfig::default(),
        }
    }

    pub fn with_config(config: RerankerConfig) -> Self {
        let mut cfg = config;
        if cfg.max_results == 0 {
            cfg.max_results = DEFAULT_MAX_RESULTS;
        }
        if !cfg.mmr_base_lambda.is_finite() {
            cfg.mmr_base_lambda = DEFAULT_MMR_BASE_LAMBDA;
        }
        if !cfg.mmr_discovery_slope.is_finite() || cfg.mmr_discovery_slope < 0.0 {
            cfg.mmr_discovery_slope = DEFAULT_MMR_DISCOVERY_SLOPE;
        }
        if !cfg.mmr_min_lambda.is_finite() {
            cfg.mmr_min_lambda = DEFAULT_MMR_MIN_LAMBDA;
        }
        if !cfg.discovery_boost.is_finite() {
            cfg.discovery_boost = DEFAULT_DISCOVERY_BOOST;
        }
        cfg.mmr_base_lambda = cfg.mmr_base_lambda.clamp(0.0, 1.0);
        cfg.mmr_min_lambda = cfg.mmr_min_lambda.clamp(0.0, cfg.mmr_base_lambda);
        cfg.discovery_boost = cfg.discovery_boost.clamp(0.0, 1.0);
        Self { config: cfg }
    }

    pub fn config(&self) -> &RerankerConfig {
        &self.config
    }

    /// Re-ranks `ranked` for `ctx`. See [`Reranker::rerank_with_unavailable`] for source filtering.
    pub fn rerank(&self, ranked: &[RankedCandidate], ctx: &RankingRequestContext) -> RerankOutput {
        self.rerank_with_unavailable(ranked, ctx, &HashSet::new())
    }

    /// Same as [`Reranker::rerank`], with an extra set of song IDs whose upstream
    /// `song_sources.is_available = false` and therefore must not be served.
    pub fn rerank_with_unavailable(
        &self,
        ranked: &[RankedCandidate],
        ctx: &RankingRequestContext,
        unavailable_song_ids: &HashSet<String>,
    ) -> RerankOutput {
        let prefs = &ctx.preferences;
        let discovery_ratio = clamp01(prefs.discovery_ratio);
        let max_same_artist = prefs.max_same_artist_in_batch.clamp(1, 10) as usize;
        let lambda = (self.config.mmr_base_lambda - self.config.mmr_discovery_slope * discovery_ratio)
            .clamp(self.config.mmr_min_lambda, self.config.mmr_base_lambda);
        let novelty_alpha = self.config.discovery_boost * discovery_ratio;

        let excluded_songs: HashSet<&str> = prefs
            .excluded_song_ids
            .iter()
            .map(|s| s.as_str())
            .collect();
        let excluded_artists: HashSet<&str> = prefs
            .excluded_artist_ids
            .iter()
            .map(|s| s.as_str())
            .collect();

        let mut stats = RerankStats {
            input_count: ranked.len(),
            eligible_after_hard_filters: 0,
            dropped_excluded_song: 0,
            dropped_excluded_artist: 0,
            dropped_eligibility: 0,
            dropped_unavailable_source: 0,
            dropped_artist_cap: 0,
            selected_count: 0,
            target_count: 0,
            mmr_lambda: lambda,
            max_same_artist_in_batch: max_same_artist,
        };

        let target_total = ctx.offset.saturating_add(ctx.limit).min(self.config.max_results);
        stats.target_count = ctx.limit.min(self.config.max_results);
        if ctx.limit == 0 || target_total == 0 {
            return RerankOutput {
                items: Vec::new(),
                stats,
            };
        }

        // ---- Hard filters -------------------------------------------------------------
        let mut pool: Vec<PoolItem<'_>> = Vec::with_capacity(ranked.len());
        for rc in ranked {
            let song = &rc.candidate.song;
            if excluded_songs.contains(song.song_id.as_str()) {
                stats.dropped_excluded_song += 1;
                continue;
            }
            if excluded_artists.contains(song.primary_artist_id.as_str()) {
                stats.dropped_excluded_artist += 1;
                continue;
            }
            if rc.candidate.provider.trim().is_empty()
                || rc.candidate.provider_track_id.trim().is_empty()
                || unavailable_song_ids.contains(&song.song_id)
            {
                stats.dropped_unavailable_source += 1;
                continue;
            }
            if !ContentEligibilityService::is_allowed(
                song.eligibility_status,
                song.eligibility_reason.as_deref(),
                ctx.surface,
                prefs,
            ) {
                stats.dropped_eligibility += 1;
                continue;
            }

            let base = clamp01(rc.final_score);
            let novelty_component =
                0.5 * clamp01(rc.candidate.signals.freshness_bonus)
                    + 0.5 * clamp01(rc.candidate.signals.novelty_bonus);
            let relevance =
                ((1.0 - novelty_alpha) * base + novelty_alpha * novelty_component).clamp(0.0, 1.0);
            let genres: HashSet<String> = rc
                .candidate
                .genre_slugs
                .iter()
                .map(|g| g.trim().to_ascii_lowercase())
                .filter(|g| !g.is_empty())
                .collect();
            let embedding = if rc.candidate.song.embedding.is_empty() {
                None
            } else {
                Some(rc.candidate.song.embedding.as_slice())
            };
            pool.push(PoolItem {
                ranked: rc,
                artist_id: song.primary_artist_id.clone(),
                genres,
                embedding,
                relevance,
            });
        }
        stats.eligible_after_hard_filters = pool.len();
        if pool.is_empty() {
            return RerankOutput {
                items: Vec::new(),
                stats,
            };
        }

        // Precompute pairwise diversity similarity over the eligible pool.
        let n = pool.len();
        let mut sim = vec![0.0_f64; n * n];
        for i in 0..n {
            for j in (i + 1)..n {
                let s = if pool[i].artist_id == pool[j].artist_id {
                    1.0
                } else {
                    let genre_sim = genre_jaccard(&pool[i].genres, &pool[j].genres);
                    let emb_sim = match (pool[i].embedding, pool[j].embedding) {
                        (Some(a), Some(b)) => cosine(a, b).map(|c| c.max(0.0)).unwrap_or(0.0),
                        _ => 0.0,
                    };
                    let has_emb = pool[i].embedding.is_some() && pool[j].embedding.is_some();
                    let s = if has_emb {
                        0.6 * genre_sim + 0.4 * emb_sim
                    } else {
                        genre_sim
                    };
                    clamp01(s)
                };
                sim[i * n + j] = s;
                sim[j * n + i] = s;
            }
        }

        // ---- Greedy MMR selection with artist cap + no back-to-back artist ------------
        let mut selected: Vec<usize> = Vec::with_capacity(target_total.min(n));
        let mut is_selected = vec![false; n];
        let mut artist_counts: HashMap<&str, usize> = HashMap::new();
        let mut last_artist: Option<&str> = None;

        while selected.len() < target_total && selected.len() < n {
            // Candidates under the artist cap.
            let mut under_cap: Vec<usize> = Vec::new();
            for i in 0..n {
                if is_selected[i] {
                    continue;
                }
                let count = artist_counts
                    .get(pool[i].artist_id.as_str())
                    .copied()
                    .unwrap_or(0);
                if count < max_same_artist {
                    under_cap.push(i);
                }
            }
            if under_cap.is_empty() {
                break;
            }
            // Prefer a different artist from the immediately previous pick when available.
            let mut candidates: Vec<usize> = match last_artist {
                Some(last) => {
                    let diff: Vec<usize> = under_cap
                        .iter()
                        .copied()
                        .filter(|&i| pool[i].artist_id.as_str() != last)
                        .collect();
                    if diff.is_empty() {
                        under_cap
                    } else {
                        diff
                    }
                }
                None => under_cap,
            };
            // Deterministic base order so tie-breaking is reproducible.
            candidates.sort_by(|&a, &b| {
                pool[b]
                    .relevance
                    .partial_cmp(&pool[a].relevance)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| {
                        pool[b]
                            .ranked
                            .final_score
                            .partial_cmp(&pool[a].ranked.final_score)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .then_with(|| {
                        pool[a]
                            .ranked
                            .candidate
                            .song
                            .song_id
                            .cmp(&pool[b].ranked.candidate.song.song_id)
                    })
            });

            let mut best: Option<(usize, f64)> = None;
            for &i in &candidates {
                let mut max_sim = 0.0_f64;
                for &s in &selected {
                    let v = sim[i * n + s];
                    if v > max_sim {
                        max_sim = v;
                    }
                }
                let mmr = lambda * pool[i].relevance - (1.0 - lambda) * max_sim;
                let replace = match best {
                    None => true,
                    Some((best_i, best_score)) => {
                        if (mmr - best_score).abs() <= 1e-12 {
                            // Tie-break deterministically using the base ordering.
                            let pos_i = candidates.iter().position(|&c| c == i).unwrap_or(usize::MAX);
                            let pos_b = candidates.iter().position(|&c| c == best_i).unwrap_or(usize::MAX);
                            pos_i < pos_b
                        } else {
                            mmr > best_score
                        }
                    }
                };
                if replace {
                    best = Some((i, mmr));
                }
            }
            let Some((chosen, _)) = best else { break };
            is_selected[chosen] = true;
            *artist_counts.entry(pool[chosen].artist_id.as_str()).or_insert(0) += 1;
            last_artist = Some(pool[chosen].artist_id.as_str());
            selected.push(chosen);
        }

        // Account for items left behind purely due to the artist cap.
        for i in 0..n {
            if is_selected[i] {
                continue;
            }
            let count = artist_counts
                .get(pool[i].artist_id.as_str())
                .copied()
                .unwrap_or(0);
            if count >= max_same_artist {
                stats.dropped_artist_cap += 1;
            }
        }

        let items: Vec<RankedCandidate> = selected
            .iter()
            .skip(ctx.offset)
            .take(ctx.limit.min(self.config.max_results))
            .map(|&i| pool[i].ranked.clone())
            .collect();
        stats.selected_count = items.len();

        RerankOutput { items, stats }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::are::contracts::{CandidateSignals, RankingRequestContext, ReasonCode, RetrievalCandidate};
    use crate::are::domain::{
        CanonicalSong, EligibilityStatus, RecommendationSurface, UserPreferencesRecord,
        UserProfileRecord,
    };

    fn song(song_id: &str, artist_id: &str, status: EligibilityStatus, reason: Option<&str>) -> CanonicalSong {
        CanonicalSong {
            song_id: song_id.into(),
            canonical_title: format!("Title {}", song_id),
            normalized_title: format!("title {}", song_id),
            primary_artist_id: artist_id.into(),
            album_title: "Album".into(),
            duration_sec: 200,
            language_code: "vi".into(),
            release_year: Some(2024),
            tempo_bpm: None,
            energy: 0.5,
            valence_mood: "balanced".into(),
            cover_url: String::new(),
            eligibility_status: status,
            eligibility_reason: reason.map(|s| s.to_string()),
            popularity_score: 0.5,
            embedding: Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn ranked(
        song_id: &str,
        artist_id: &str,
        score: f64,
        genres: &[&str],
        status: EligibilityStatus,
        reason: Option<&str>,
        signals: CandidateSignals,
        provider: &str,
    ) -> RankedCandidate {
        let mut s = song(song_id, artist_id, status, reason);
        s.popularity_score = 0.5;
        RankedCandidate {
            candidate: RetrievalCandidate {
                song: s,
                primary_artist_name: format!("Artist {}", artist_id),
                primary_artist_verified: status == EligibilityStatus::Eligible,
                provider: provider.into(),
                provider_track_id: format!("vid_{}", song_id),
                genre_slugs: genres.iter().map(|g| g.to_string()).collect(),
                signals,
                primary_reason_code: ReasonCode::SimilarVibeAndGenre,
                seed_title: None,
            },
            final_score: score,
            baseline_score: score,
            lgbm_raw_score: None,
            lgbm_normalized_score: None,
        }
    }

    fn ctx(surface: RecommendationSurface, limit: usize, offset: usize) -> RankingRequestContext {
        RankingRequestContext {
            request_id: "req_rerank".into(),
            surface,
            profile: UserProfileRecord::default(),
            preferences: UserPreferencesRecord {
                discovery_ratio: 0.0,
                ..UserPreferencesRecord::default()
            },
            local_hour: 21,
            limit,
            offset,
        }
    }

    fn simple(song_id: &str, artist_id: &str, score: f64, genre: &str) -> RankedCandidate {
        ranked(
            song_id,
            artist_id,
            score,
            &[genre],
            EligibilityStatus::Eligible,
            None,
            CandidateSignals::default(),
            "ytmusic",
        )
    }

    #[test]
    fn hard_filters_exclusions_eligibility_and_unavailable_sources() {
        let mut c = ctx(RecommendationSurface::ForYou, 10, 0);
        c.preferences.excluded_song_ids = vec!["s_excl_song".into()];
        c.preferences.excluded_artist_ids = vec!["art_excl".into()];
        let input = vec![
            simple("s_excl_song", "art_ok", 0.99, "pop"),
            simple("s_excl_artist", "art_excl", 0.98, "pop"),
            ranked(
                "s_ai",
                "art_ai",
                0.97,
                &["pop"],
                EligibilityStatus::Hidden,
                Some("AI-generated music"),
                CandidateSignals::default(),
                "ytmusic",
            ),
            ranked(
                "s_remix",
                "art_ok2",
                0.96,
                &["pop"],
                EligibilityStatus::Restricted,
                Some("Remix / DJ variant"),
                CandidateSignals::default(),
                "ytmusic",
            ),
            ranked(
                "s_no_provider",
                "art_ok3",
                0.95,
                &["pop"],
                EligibilityStatus::Eligible,
                None,
                CandidateSignals::default(),
                "",
            ),
            simple("s_ok", "art_ok4", 0.5, "pop"),
        ];
        let unavailable: HashSet<String> = ["s_unavail".to_string()].into_iter().collect();
        let mut input2 = input.clone();
        input2.push(simple("s_unavail", "art_ok5", 0.94, "pop"));

        let out = Reranker::new().rerank_with_unavailable(&input2, &c, &unavailable);
        let ids: Vec<&str> = out
            .items
            .iter()
            .map(|r| r.candidate.song.song_id.as_str())
            .collect();
        assert_eq!(ids, vec!["s_ok"]);
        assert_eq!(out.stats.input_count, 7);
        assert_eq!(out.stats.eligible_after_hard_filters, 1);
        assert_eq!(out.stats.dropped_excluded_song, 1);
        assert_eq!(out.stats.dropped_excluded_artist, 1);
        assert_eq!(out.stats.dropped_eligibility, 2);
        assert_eq!(out.stats.dropped_unavailable_source, 2);

        // Opting into remixes/covers lets Restricted content through.
        c.preferences.allow_remixes = true;
        let out = Reranker::new().rerank(&input, &c);
        let ids: Vec<&str> = out
            .items
            .iter()
            .map(|r| r.candidate.song.song_id.as_str())
            .collect();
        assert!(ids.contains(&"s_remix"));
        assert!(!ids.contains(&"s_ai"), "hidden AI content is never re-allowed");
    }

    #[test]
    fn artist_cap_and_no_back_to_back_artist_are_enforced() {
        let input = vec![
            simple("a1", "art_a", 0.95, "pop"),
            simple("a2", "art_a", 0.93, "pop"),
            simple("a3", "art_a", 0.91, "pop"),
            simple("a4", "art_a", 0.89, "pop"),
            simple("b1", "art_b", 0.60, "rock"),
            simple("b2", "art_b", 0.58, "rock"),
            simple("b3", "art_b", 0.56, "rock"),
            simple("c1", "art_c", 0.55, "jazz"),
        ];
        let mut c = ctx(RecommendationSurface::ForYou, 6, 0);
        c.preferences.max_same_artist_in_batch = 2;
        let out = Reranker::new().rerank(&input, &c);
        let artists: Vec<&str> = out
            .items
            .iter()
            .map(|r| r.candidate.song.primary_artist_id.as_str())
            .collect();
        let count_a = artists.iter().filter(|a| **a == "art_a").count();
        let count_b = artists.iter().filter(|a| **a == "art_b").count();
        assert_eq!(artists.len(), 5, "2 from A + 2 from B + 1 from C");
        assert_eq!(count_a, 2);
        assert_eq!(count_b, 2);
        assert!(artists.contains(&"art_c"));
        for pair in artists.windows(2) {
            assert_ne!(pair[0], pair[1], "no back-to-back same artist: {:?}", artists);
        }
        assert!(out.stats.dropped_artist_cap >= 2);
    }

    #[test]
    fn artist_cap_one_still_selects_one_per_artist() {
        let input = vec![
            simple("a1", "art_a", 0.9, "pop"),
            simple("a2", "art_a", 0.85, "pop"),
            simple("b1", "art_b", 0.7, "rock"),
        ];
        let mut c = ctx(RecommendationSurface::Similar, 5, 0);
        c.preferences.max_same_artist_in_batch = 1;
        let out = Reranker::new().rerank(&input, &c);
        let artists: Vec<&str> = out
            .items
            .iter()
            .map(|r| r.candidate.song.primary_artist_id.as_str())
            .collect();
        assert_eq!(artists, vec!["art_a", "art_b"]);
    }

    #[test]
    fn mmr_improves_genre_diversity_when_discovery_ratio_is_high() {
        let mut input = Vec::new();
        // Four same-genre pop tracks dominate raw relevance.
        for (i, score) in [0.90, 0.88, 0.86, 0.84].iter().enumerate() {
            input.push(simple(&format!("pop{}", i), &format!("art_pop{}", i), *score, "pop"));
        }
        // Lower-scored but diverse genres.
        let others = [("rock", 0.60), ("jazz", 0.58), ("electronic", 0.56), ("hiphop", 0.54)];
        for (i, (genre, score)) in others.iter().enumerate() {
            input.push(simple(
                &format!("div{}", i),
                &format!("art_div{}", i),
                *score,
                genre,
            ));
        }
        // discovery_ratio = 1.0 -> lambda = 0.45 (strong diversity pressure).
        let mut c = ctx(RecommendationSurface::Discover, 4, 0);
        c.preferences.discovery_ratio = 1.0;
        let out = Reranker::new().rerank(&input, &c);
        let genres: HashSet<&str> = out
            .items
            .iter()
            .flat_map(|r| r.candidate.genre_slugs.iter().map(|s| s.as_str()))
            .collect();
        assert!(
            genres.len() >= 3,
            "MMR should diversify across genres, got {:?}",
            genres
        );
        assert!(out.stats.mmr_lambda < 0.5);

        // With discovery_ratio = 0 (lambda = 0.95), pop dominates all four slots.
        let mut c0 = ctx(RecommendationSurface::Discover, 4, 0);
        c0.preferences.discovery_ratio = 0.0;
        let plain = Reranker::new().rerank(&input, &c0);
        assert!(plain
            .items
            .iter()
            .all(|r| r.candidate.genre_slugs == vec!["pop".to_string()]));
    }

    #[test]
    fn discovery_ratio_boosts_fresh_and_novel_candidates() {
        let familiar = ranked(
            "s_familiar",
            "art_1",
            0.80,
            &["pop"],
            EligibilityStatus::Eligible,
            None,
            CandidateSignals {
                freshness_bonus: 0.0,
                novelty_bonus: 0.0,
                ..CandidateSignals::default()
            },
            "ytmusic",
        );
        let novel = ranked(
            "s_novel",
            "art_2",
            0.78,
            &["jazz"],
            EligibilityStatus::Eligible,
            None,
            CandidateSignals {
                freshness_bonus: 1.0,
                novelty_bonus: 1.0,
                ..CandidateSignals::default()
            },
            "ytmusic",
        );
        let input = vec![familiar, novel];

        let mut c0 = ctx(RecommendationSurface::ForYou, 1, 0);
        c0.preferences.discovery_ratio = 0.0;
        let out0 = Reranker::new().rerank(&input, &c0);
        assert_eq!(out0.items[0].candidate.song.song_id, "s_familiar");

        let mut c1 = ctx(RecommendationSurface::ForYou, 1, 0);
        c1.preferences.discovery_ratio = 1.0;
        let out1 = Reranker::new().rerank(&input, &c1);
        assert_eq!(out1.items[0].candidate.song.song_id, "s_novel");
        assert!(out1.stats.mmr_lambda < out0.stats.mmr_lambda);
    }

    #[test]
    fn pagination_is_prefix_consistent_and_limit_zero_is_empty() {
        let input: Vec<RankedCandidate> = (0..8)
            .map(|i| {
                simple(
                    &format!("s{}", i),
                    &format!("art{}", i),
                    0.9 - 0.05 * i as f64,
                    if i % 2 == 0 { "pop" } else { "rock" },
                )
            })
            .collect();
        let reranker = Reranker::new();
        let mut c = ctx(RecommendationSurface::ForYou, 6, 0);
        c.preferences.discovery_ratio = 0.4;
        let full = reranker.rerank(&input, &c);
        assert_eq!(full.items.len(), 6);
        let full_ids: Vec<&str> = full
            .items
            .iter()
            .map(|r| r.candidate.song.song_id.as_str())
            .collect();

        let mut page_ctx = c.clone();
        page_ctx.limit = 2;
        page_ctx.offset = 1;
        let page = reranker.rerank(&input, &page_ctx);
        let page_ids: Vec<&str> = page
            .items
            .iter()
            .map(|r| r.candidate.song.song_id.as_str())
            .collect();
        assert_eq!(page_ids, full_ids[1..3].to_vec());
        assert_eq!(page.stats.selected_count, 2);
        assert_eq!(page.stats.target_count, 2);

        let mut zero_ctx = c.clone();
        zero_ctx.limit = 0;
        let zero = reranker.rerank(&input, &zero_ctx);
        assert!(zero.items.is_empty());
        assert_eq!(zero.stats.selected_count, 0);
    }

    #[test]
    fn empty_and_all_filtered_inputs_are_safe() {
        let c = ctx(RecommendationSurface::ForYou, 5, 0);
        let out = Reranker::new().rerank(&[], &c);
        assert!(out.items.is_empty());
        assert_eq!(out.stats.input_count, 0);

        let only_hidden = vec![ranked(
            "s_hidden",
            "art_hidden",
            0.9,
            &["pop"],
            EligibilityStatus::Hidden,
            Some("AI cover"),
            CandidateSignals::default(),
            "ytmusic",
        )];
        let out = Reranker::new().rerank(&only_hidden, &c);
        assert!(out.items.is_empty());
        assert_eq!(out.stats.dropped_eligibility, 1);
        assert_eq!(out.stats.eligible_after_hard_filters, 0);
    }

    #[test]
    fn embedding_similarity_contributes_when_present_and_pairwise_similarity_is_bounded() {
        let mut a = simple("a", "art_a", 0.5, "pop");
        let mut b = simple("b", "art_b", 0.5, "pop");
        a.candidate.song.embedding = vec![1.0, 0.0, 0.0];
        b.candidate.song.embedding = vec![1.0, 0.0, 0.0];
        // Same genre (1.0) + identical embedding (1.0) -> 1.0
        assert!((pairwise_similarity(&a, &b) - 1.0).abs() < 1e-9);
        b.candidate.genre_slugs = vec!["rock".into()];
        // Genre similarity 0, embedding 1 -> 0.4
        assert!((pairwise_similarity(&a, &b) - 0.4).abs() < 1e-9);
        // Same artist always 1.0
        b.candidate.song.primary_artist_id = "art_a".into();
        assert_eq!(pairwise_similarity(&a, &b), 1.0);

        // Disjoint genres without embeddings -> 0.0
        let mut c = simple("c", "art_c", 0.5, "jazz");
        let mut d = simple("d", "art_d", 0.5, "rock");
        assert_eq!(pairwise_similarity(&c, &d), 0.0);
        // Shared genre -> Jaccard 1/3
        c.candidate.genre_slugs = vec!["pop".into(), "jazz".into()];
        d.candidate.genre_slugs = vec!["pop".into(), "rock".into()];
        assert!((pairwise_similarity(&c, &d) - (1.0 / 3.0)).abs() < 1e-9);
    }
}
