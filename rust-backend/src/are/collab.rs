//! Phase 4 — Module F: Collaborative Filtering.
//!
//! Implements:
//! - **Online Weighted Implicit-Feedback Item-KNN** over `user_song_interactions`
//!   (weighted co-occurrence dot products, shrunk cosine item-item similarity).
//! - **Data-Volume Readiness Gate** (`min_interactions_gate` + `min_distinct_songs`):
//!   when real interaction volume is below the gate, `readiness_state()` and
//!   `recommend()` honestly return [`ModelReadinessState::PipelineReadyAwaitingVolume`]
//!   with zero recommendations instead of noisy / fabricated scores.
//! - **ALS / BPR-MF Factor Embedding Loader** consuming JSON artifacts produced by
//!   `ml-pipeline/are_ml/collab/implicit_als.py` and `bpr_mf.py` and referenced by
//!   `model_versions.artifact_uri`.
//!
//! Ownership: Qwen 4.0-Max (`feat/qwen40max-are-ml-ranking-ops`).

use crate::are::contracts::ModelReadinessState;
use crate::are::domain::{ModelVersionRecord, UserSongInteractionRecord};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

// ---------------------------------------------------------------------------
// Implicit feedback weights (locked with ml-pipeline/are_ml/collab/common.py)
// ---------------------------------------------------------------------------
pub const CF_WEIGHT_LIKE: f64 = 4.0;
pub const CF_WEIGHT_ADD_TO_PLAYLIST: f64 = 3.5;
pub const CF_WEIGHT_REPLAY: f64 = 3.0;
pub const CF_WEIGHT_COMPLETE: f64 = 2.2;
pub const CF_WEIGHT_PROGRESS_50: f64 = 0.5;
pub const CF_WEIGHT_EARLY_SKIP: f64 = -1.2;
pub const CF_WEIGHT_DISLIKE: f64 = -4.5;

/// Default data-volume lock for iterative collaborative filtering.
pub const DEFAULT_MIN_INTERACTIONS_GATE: usize = 20;
pub const DEFAULT_MIN_DISTINCT_SONGS: usize = 8;

const EPS: f64 = 1e-9;

/// Computes the signed implicit feedback strength for a single aggregated interaction row.
///
/// Unplayed songs never appear in `user_song_interactions` and therefore can never be
/// treated as negative feedback. Only explicit negative evidence (`dislike`, `skip`) reduces
/// the weight below zero.
///
/// Mapping (locked with the Python trainers):
/// - `liked`                    → `+4.0`
/// - `playlist_add_count`       → `+3.5` each
/// - `replay_count`             → `+3.0` each
/// - `complete_count`           → `+2.2` each
/// - `max_completion_ratio>=.5` → `+0.5` once
/// - `skip_count`               → `-1.2` each (early-skip penalty; late-skip nuance already
///   feeds `implicit_score` in the event writer)
/// - `disliked`                 → `-4.5`
///
/// Rows imported without detailed counters fall back to the stored `implicit_score`.
pub fn implicit_feedback_weight(rec: &UserSongInteractionRecord) -> f64 {
    let has_detail = rec.liked
        || rec.disliked
        || rec.playlist_add_count > 0
        || rec.replay_count > 0
        || rec.complete_count > 0
        || rec.skip_count > 0
        || rec.play_count > 0;

    if !has_detail && rec.implicit_score.abs() > EPS {
        return rec.implicit_score;
    }

    let mut w = 0.0_f64;
    if rec.liked {
        w += CF_WEIGHT_LIKE;
    }
    if rec.disliked {
        w += CF_WEIGHT_DISLIKE;
    }
    w += rec.playlist_add_count.max(0) as f64 * CF_WEIGHT_ADD_TO_PLAYLIST;
    w += rec.replay_count.max(0) as f64 * CF_WEIGHT_REPLAY;
    w += rec.complete_count.max(0) as f64 * CF_WEIGHT_COMPLETE;
    if rec.max_completion_ratio >= 0.5 {
        w += CF_WEIGHT_PROGRESS_50;
    }
    w += rec.skip_count.max(0) as f64 * CF_WEIGHT_EARLY_SKIP;
    w
}

#[derive(Debug, Clone)]
pub enum CollabError {
    Storage(String),
    InvalidArtifact(String),
    Io(String),
}

impl fmt::Display for CollabError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Storage(m) => write!(f, "Collab storage error: {}", m),
            Self::InvalidArtifact(m) => write!(f, "Collab artifact error: {}", m),
            Self::Io(m) => write!(f, "Collab I/O error: {}", m),
        }
    }
}

impl std::error::Error for CollabError {}

impl From<CollabError> for String {
    fn from(value: CollabError) -> Self {
        value.to_string()
    }
}

// ---------------------------------------------------------------------------
// Configuration & Data Gate
// ---------------------------------------------------------------------------
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollabConfig {
    /// Minimum aggregated interaction rows required before CF serves scores.
    pub min_interactions_gate: usize,
    /// Minimum distinct songs present in the interaction matrix.
    pub min_distinct_songs: usize,
    /// Cosine shrinkage added to `norm_i * norm_j` to damp rare co-occurrences.
    pub shrinkage: f64,
    /// Maximum neighbors returned by `similar_items`.
    pub max_neighbors: usize,
    /// Minimum item-item similarity retained by `similar_items`.
    pub min_similarity: f64,
    /// Weight of factor-model scores when blended with online Item-KNN (0..=1).
    pub factor_blend_weight: f64,
    /// Hard cap on recommendations returned per user.
    pub max_recommendations: usize,
}

impl Default for CollabConfig {
    fn default() -> Self {
        Self {
            min_interactions_gate: DEFAULT_MIN_INTERACTIONS_GATE,
            min_distinct_songs: DEFAULT_MIN_DISTINCT_SONGS,
            shrinkage: 5.0,
            max_neighbors: 50,
            min_similarity: 0.01,
            factor_blend_weight: 0.5,
            max_recommendations: 200,
        }
    }
}

impl CollabConfig {
    pub fn validate(&self) -> Result<(), CollabError> {
        if !self.shrinkage.is_finite() || self.shrinkage < 0.0 {
            return Err(CollabError::InvalidArtifact(
                "shrinkage must be finite and >= 0".into(),
            ));
        }
        if !self.factor_blend_weight.is_finite() || !(0.0..=1.0).contains(&self.factor_blend_weight)
        {
            return Err(CollabError::InvalidArtifact(
                "factor_blend_weight must be within 0..=1".into(),
            ));
        }
        if self.min_similarity < 0.0 || !self.min_similarity.is_finite() {
            return Err(CollabError::InvalidArtifact(
                "min_similarity must be finite and >= 0".into(),
            ));
        }
        if self.max_recommendations == 0 {
            return Err(CollabError::InvalidArtifact(
                "max_recommendations must be > 0".into(),
            ));
        }
        Ok(())
    }
}

/// Transparent snapshot of the data-volume lock controlling collaborative filtering.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DataGateSnapshot {
    pub interaction_count: usize,
    pub positive_interactions: usize,
    pub distinct_songs: usize,
    pub distinct_users: usize,
    pub min_interactions_gate: usize,
    pub min_distinct_songs: usize,
    pub ready: bool,
    pub state: ModelReadinessState,
}

// ---------------------------------------------------------------------------
// Factor Embedding Artifact (ALS / BPR-MF)
// ---------------------------------------------------------------------------
fn default_schema_version() -> u32 {
    1
}

fn default_factor_readiness() -> ModelReadinessState {
    ModelReadinessState::PipelineReadyAwaitingVolume
}

/// JSON artifact shared by `implicit_als.py` and `bpr_mf.py`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactorArtifact {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// `"implicit_als"` or `"bpr_mf"`.
    pub model_family: String,
    pub semver: String,
    pub dim: usize,
    #[serde(default = "default_factor_readiness")]
    pub readiness: ModelReadinessState,
    #[serde(default)]
    pub min_interactions_gate: usize,
    #[serde(default)]
    pub user_factors: HashMap<String, Vec<f32>>,
    #[serde(default)]
    pub item_factors: HashMap<String, Vec<f32>>,
    #[serde(default)]
    pub training_stats: serde_json::Value,
}

impl FactorArtifact {
    pub fn validate(&self) -> Result<(), CollabError> {
        if !matches!(self.model_family.as_str(), "implicit_als" | "bpr_mf") {
            return Err(CollabError::InvalidArtifact(format!(
                "unsupported factor model_family '{}' (expected implicit_als or bpr_mf)",
                self.model_family
            )));
        }
        if self.schema_version != 1 {
            return Err(CollabError::InvalidArtifact(format!(
                "unsupported schema_version {}",
                self.schema_version
            )));
        }
        if self.dim == 0 || self.dim > 1024 {
            return Err(CollabError::InvalidArtifact(format!(
                "invalid factor dimension {}",
                self.dim
            )));
        }
        for (uid, vec) in &self.user_factors {
            if vec.len() != self.dim {
                return Err(CollabError::InvalidArtifact(format!(
                    "user '{}' factor length {} != dim {}",
                    uid,
                    vec.len(),
                    self.dim
                )));
            }
            if vec.iter().any(|v| !v.is_finite()) {
                return Err(CollabError::InvalidArtifact(format!(
                    "user '{}' contains non-finite factor values",
                    uid
                )));
            }
        }
        for (sid, vec) in &self.item_factors {
            if vec.len() != self.dim {
                return Err(CollabError::InvalidArtifact(format!(
                    "song '{}' factor length {} != dim {}",
                    sid,
                    vec.len(),
                    self.dim
                )));
            }
            if vec.iter().any(|v| !v.is_finite()) {
                return Err(CollabError::InvalidArtifact(format!(
                    "song '{}' contains non-finite factor values",
                    sid
                )));
            }
        }
        if self.readiness == ModelReadinessState::ActiveProduction
            && (self.user_factors.is_empty() || self.item_factors.is_empty())
        {
            return Err(CollabError::InvalidArtifact(
                "active production factor artifact has empty user_factors or item_factors".into(),
            ));
        }
        Ok(())
    }

    pub fn from_json_str(raw: &str) -> Result<Self, CollabError> {
        let artifact: Self = serde_json::from_str(raw)
            .map_err(|e| CollabError::InvalidArtifact(format!("JSON parse failed: {}", e)))?;
        artifact.validate()?;
        Ok(artifact)
    }

    pub fn from_file(path: &Path) -> Result<Self, CollabError> {
        let raw = std::fs::read_to_string(path).map_err(|e| {
            CollabError::Io(format!("cannot read '{}': {}", path.display(), e))
        })?;
        Self::from_json_str(&raw)
    }

    /// Loads the factor artifact referenced by a `model_versions` row.
    ///
    /// Supported `artifact_uri` values: local filesystem paths and `file://` URIs.
    /// Remote HTTP URIs are intentionally rejected in the serving path (offline-first,
    /// no implicit network fetch during inference).
    pub fn from_model_version_record(rec: &ModelVersionRecord) -> Result<Self, CollabError> {
        let uri = rec.artifact_uri.trim();
        if uri.is_empty() {
            return Err(CollabError::InvalidArtifact(format!(
                "model_versions row '{}' has empty artifact_uri",
                rec.model_version_id
            )));
        }
        let path_str = if let Some(rest) = uri.strip_prefix("file://") {
            rest
        } else if uri.starts_with("http://") || uri.starts_with("https://") {
            return Err(CollabError::InvalidArtifact(
                "remote artifact_uri is not fetched at inference time; materialize locally first"
                    .into(),
            ));
        } else {
            uri
        };
        let artifact = Self::from_file(Path::new(path_str))?;
        if rec.min_interactions_gate > 0
            && (artifact.min_interactions_gate as i32) < rec.min_interactions_gate
        {
            // Artifact metadata must not claim a weaker gate than the registry lock.
            return Err(CollabError::InvalidArtifact(format!(
                "artifact gate {} is below registry min_interactions_gate {}",
                artifact.min_interactions_gate, rec.min_interactions_gate
            )));
        }
        Ok(artifact)
    }

    /// Raw dot product of user and item factors. Returns `None` when either vector is absent.
    pub fn dot_score(&self, user_id: &str, song_id: &str) -> Option<f64> {
        let u = self.user_factors.get(user_id)?;
        let i = self.item_factors.get(song_id)?;
        if u.len() != self.dim || i.len() != self.dim {
            return None;
        }
        let mut dot = 0.0_f64;
        for k in 0..self.dim {
            dot += u[k] as f64 * i[k] as f64;
        }
        if dot.is_finite() {
            Some(dot)
        } else {
            None
        }
    }

    /// Factor-based candidate ranking for `user_id`, skipping excluded songs.
    /// Keeps only strictly positive dot products, sorted by score desc then `song_id` asc.
    pub fn recommend(
        &self,
        user_id: &str,
        excluded: &HashSet<String>,
        limit: usize,
    ) -> Vec<(String, f64)> {
        if limit == 0 || !self.user_factors.contains_key(user_id) {
            return Vec::new();
        }
        let mut scored: Vec<(String, f64)> = Vec::new();
        for song_id in self.item_factors.keys() {
            if excluded.contains(song_id) {
                continue;
            }
            if let Some(score) = self.dot_score(user_id, song_id) {
                if score > 0.0 {
                    scored.push((song_id.clone(), score));
                }
            }
        }
        scored.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        scored.truncate(limit);
        scored
    }
}

// ---------------------------------------------------------------------------
// Retrieval output types
// ---------------------------------------------------------------------------
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollabRecommendation {
    pub song_id: String,
    /// Normalized collaborative affinity in `[0, 1]` ready for `CandidateSignals.collaborative_score`.
    pub score: f64,
    /// Normalized online Item-KNN component (present when neighbor evidence exists).
    pub knn_score: Option<f64>,
    /// Normalized factor-model component (present when an ALS/BPR-MF artifact covers the user).
    pub factor_score: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct CollabOutput {
    pub state: ModelReadinessState,
    pub items: Vec<CollabRecommendation>,
    pub gate: DataGateSnapshot,
    pub used_factor_model: bool,
    pub model_family: Option<String>,
    pub fallback_reason: Option<String>,
}

// ---------------------------------------------------------------------------
// Online Item-KNN index
// ---------------------------------------------------------------------------
pub struct CollabIndex {
    config: CollabConfig,
    /// Signed implicit weights per user → per song (zero-weight rows are kept as "known").
    user_weights: HashMap<String, HashMap<String, f64>>,
    /// L2 norm of each item column: sqrt(Σ_u w[u, i]²).
    item_norms: HashMap<String, f64>,
    /// Symmetric weighted co-occurrence dot product Σ_u w[u, i] * w[u, j] for i != j.
    item_cooccur: HashMap<String, HashMap<String, f64>>,
    gate: DataGateSnapshot,
    factor_model: Option<FactorArtifact>,
}

impl CollabIndex {
    pub fn from_interactions(rows: &[UserSongInteractionRecord], config: CollabConfig) -> Self {
        let mut user_weights: HashMap<String, HashMap<String, f64>> = HashMap::new();
        let mut all_songs: HashSet<String> = HashSet::new();
        let mut interaction_count = 0usize;
        let mut positive_interactions = 0usize;

        for rec in rows {
            let w = implicit_feedback_weight(rec);
            if !w.is_finite() {
                continue;
            }
            interaction_count += 1;
            if w > 0.0 {
                positive_interactions += 1;
            }
            all_songs.insert(rec.song_id.clone());
            let entry = user_weights.entry(rec.user_id.clone()).or_default();
            if w.abs() > EPS {
                entry.insert(rec.song_id.clone(), w);
            } else {
                entry.entry(rec.song_id.clone()).or_insert(0.0);
            }
        }

        let distinct_songs = all_songs.len();
        let distinct_users = user_weights.len();
        let ready = interaction_count >= config.min_interactions_gate
            && distinct_songs >= config.min_distinct_songs;
        let gate = DataGateSnapshot {
            interaction_count,
            positive_interactions,
            distinct_songs,
            distinct_users,
            min_interactions_gate: config.min_interactions_gate,
            min_distinct_songs: config.min_distinct_songs,
            ready,
            state: if ready {
                ModelReadinessState::ActiveProduction
            } else {
                ModelReadinessState::PipelineReadyAwaitingVolume
            },
        };

        // Deterministic accumulation order (sorted item ids per user).
        let mut item_norms_sq: HashMap<String, f64> = HashMap::new();
        let mut item_cooccur: HashMap<String, HashMap<String, f64>> = HashMap::new();
        for weights in user_weights.values() {
            let mut items: Vec<(&String, &f64)> = weights
                .iter()
                .filter(|(_, w)| **w != 0.0)
                .map(|(s, w)| (s, w))
                .collect();
            items.sort_by(|a, b| a.0.cmp(b.0));
            for (song, w) in &items {
                *item_norms_sq.entry((*song).clone()).or_insert(0.0) += *w * *w;
            }
            for a in 0..items.len() {
                for b in (a + 1)..items.len() {
                    let (sa, wa) = items[a];
                    let (sb, wb) = items[b];
                    let dot = wa * wb;
                    if dot.abs() <= EPS {
                        continue;
                    }
                    *item_cooccur
                        .entry(sa.clone())
                        .or_default()
                        .entry(sb.clone())
                        .or_insert(0.0) += dot;
                    *item_cooccur
                        .entry(sb.clone())
                        .or_default()
                        .entry(sa.clone())
                        .or_insert(0.0) += dot;
                }
            }
        }
        let item_norms: HashMap<String, f64> = item_norms_sq
            .into_iter()
            .map(|(song, sq)| (song, sq.sqrt()))
            .collect();

        Self {
            config,
            user_weights,
            item_norms,
            item_cooccur,
            gate,
            factor_model: None,
        }
    }

    pub fn from_interactions_default(rows: &[UserSongInteractionRecord]) -> Self {
        Self::from_interactions(rows, CollabConfig::default())
    }

    /// Loads all interaction rows from the embedded SQLite relational database file.
    ///
    /// Opens a dedicated read connection so it never touches the private connection held by
    /// `DualModeAreStorage` (inter-agent boundary: `storage.rs` is owned by Opus 5.5).
    pub fn load_from_sqlite(path: &Path, config: CollabConfig) -> Result<Self, CollabError> {
        config.validate()?;
        let conn = rusqlite::Connection::open(path)
            .map_err(|e| CollabError::Storage(format!("SQLite open failed: {}", e)))?;
        let _ = conn.busy_timeout(std::time::Duration::from_millis(5_000));
        let mut stmt = conn
            .prepare(
                "SELECT user_id, song_id, play_count, complete_count, skip_count, replay_count,
                        liked, disliked, playlist_add_count, max_completion_ratio, implicit_score,
                        first_interacted_at, last_interacted_at
                 FROM user_song_interactions",
            )
            .map_err(|e| CollabError::Storage(format!("prepare failed: {}", e)))?;
        let mapped = stmt
            .query_map([], |row| {
                Ok(UserSongInteractionRecord {
                    user_id: row.get(0)?,
                    song_id: row.get(1)?,
                    play_count: row.get(2)?,
                    complete_count: row.get(3)?,
                    skip_count: row.get(4)?,
                    replay_count: row.get(5)?,
                    liked: row.get::<_, i64>(6)? != 0,
                    disliked: row.get::<_, i64>(7)? != 0,
                    playlist_add_count: row.get(8)?,
                    max_completion_ratio: row.get(9)?,
                    implicit_score: row.get(10)?,
                    first_interacted_at: row.get(11)?,
                    last_interacted_at: row.get(12)?,
                })
            })
            .map_err(|e| CollabError::Storage(format!("query failed: {}", e)))?;

        let mut rows = Vec::new();
        for item in mapped {
            rows.push(item.map_err(|e| CollabError::Storage(format!("row decode failed: {}", e)))?);
        }
        Ok(Self::from_interactions(&rows, config))
    }

    /// Loads all interaction rows from PostgreSQL 16 via a live `tokio-postgres` client.
    pub async fn load_from_postgres(
        pg: &tokio_postgres::Client,
        config: CollabConfig,
    ) -> Result<Self, CollabError> {
        config.validate()?;
        let pg_rows = pg
            .query(
                "SELECT user_id, song_id, play_count, complete_count, skip_count, replay_count,
                        liked, disliked, playlist_add_count, max_completion_ratio, implicit_score
                 FROM user_song_interactions",
                &[],
            )
            .await
            .map_err(|e| CollabError::Storage(format!("postgres query failed: {}", e)))?;
        let mut rows = Vec::with_capacity(pg_rows.len());
        for row in pg_rows {
            rows.push(UserSongInteractionRecord {
                user_id: row.get(0),
                song_id: row.get(1),
                play_count: row.get(2),
                complete_count: row.get(3),
                skip_count: row.get(4),
                replay_count: row.get(5),
                liked: row.get(6),
                disliked: row.get(7),
                playlist_add_count: row.get(8),
                max_completion_ratio: row.get(9),
                implicit_score: row.get(10),
                first_interacted_at: 0,
                last_interacted_at: 0,
            });
        }
        Ok(Self::from_interactions(&rows, config))
    }

    /// Attaches a validated ALS/BPR-MF factor artifact for blended scoring.
    pub fn with_factor_model(mut self, artifact: FactorArtifact) -> Result<Self, CollabError> {
        artifact.validate()?;
        self.factor_model = Some(artifact);
        Ok(self)
    }

    pub fn gate(&self) -> &DataGateSnapshot {
        &self.gate
    }

    pub fn config(&self) -> &CollabConfig {
        &self.config
    }

    pub fn factor_model(&self) -> Option<&FactorArtifact> {
        self.factor_model.as_ref()
    }

    pub fn readiness_state(&self) -> ModelReadinessState {
        self.gate.state
    }

    /// Stored signed weight for a user-song pair (for diagnostics / tests).
    pub fn user_weight(&self, user_id: &str, song_id: &str) -> Option<f64> {
        self.user_weights
            .get(user_id)
            .and_then(|m| m.get(song_id))
            .copied()
    }

    pub fn item_norm(&self, song_id: &str) -> f64 {
        self.item_norms.get(song_id).copied().unwrap_or(0.0)
    }

    /// Shrunk cosine similarity between two items. Returns `0.0` when the data gate is closed
    /// or either item has no positive interaction norm.
    pub fn item_similarity(&self, a: &str, b: &str) -> f64 {
        if !self.gate.ready || a == b {
            return 0.0;
        }
        let Some(dot) = self
            .item_cooccur
            .get(a)
            .and_then(|neighbors| neighbors.get(b))
        else {
            return 0.0;
        };
        let na = self.item_norm(a);
        let nb = self.item_norm(b);
        if na <= 0.0 || nb <= 0.0 {
            return 0.0;
        }
        dot / (na * nb + self.config.shrinkage)
    }

    /// Top-N most similar items by shrunk cosine similarity.
    /// Returns empty while the data gate is closed (no noisy similarities served).
    pub fn similar_items(&self, song_id: &str, limit: usize) -> Vec<(String, f64)> {
        if !self.gate.ready || limit == 0 {
            return Vec::new();
        }
        let limit = limit.min(self.config.max_neighbors.max(1));
        let Some(neighbors) = self.item_cooccur.get(song_id) else {
            return Vec::new();
        };
        let norm_a = self.item_norm(song_id);
        if norm_a <= 0.0 {
            return Vec::new();
        }
        let mut out: Vec<(String, f64)> = Vec::new();
        for (other, dot) in neighbors {
            if other == song_id || *dot <= 0.0 {
                continue;
            }
            let norm_b = self.item_norm(other);
            if norm_b <= 0.0 {
                continue;
            }
            let sim = dot / (norm_a * norm_b + self.config.shrinkage);
            if sim.is_finite() && sim >= self.config.min_similarity && sim > 0.0 {
                out.push((other.clone(), sim));
            }
        }
        out.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        out.truncate(limit);
        out
    }

    /// Raw online Item-KNN scores for a user: weighted sum of similarities from the user's
    /// positive seed items to unseen candidate items. Known items (any interaction, including
    /// dislike) are excluded from candidates.
    pub fn knn_scores_for_user(&self, user_id: &str) -> Vec<(String, f64)> {
        if !self.gate.ready {
            return Vec::new();
        }
        let Some(weights) = self.user_weights.get(user_id) else {
            return Vec::new();
        };
        let known: HashSet<&String> = weights.keys().collect();
        let mut seeds: Vec<(&String, f64)> = weights
            .iter()
            .filter(|(_, w)| **w > 0.0)
            .map(|(song, w)| (song, *w))
            .collect();
        seeds.sort_by(|a, b| a.0.cmp(b.0));

        let mut scores: HashMap<String, f64> = HashMap::new();
        for (seed, seed_weight) in seeds {
            let norm_seed = self.item_norm(seed);
            if norm_seed <= 0.0 {
                continue;
            }
            let Some(neighbors) = self.item_cooccur.get(seed) else {
                continue;
            };
            for (candidate, dot) in neighbors {
                if known.contains(candidate) || *dot <= 0.0 {
                    continue;
                }
                let norm_candidate = self.item_norm(candidate);
                if norm_candidate <= 0.0 {
                    continue;
                }
                let sim = dot / (norm_seed * norm_candidate + self.config.shrinkage);
                if sim <= 0.0 {
                    continue;
                }
                *scores.entry(candidate.clone()).or_insert(0.0) += sim * seed_weight;
            }
        }

        let mut out: Vec<(String, f64)> = scores
            .into_iter()
            .filter(|(_, s)| s.is_finite() && *s > 0.0)
            .collect();
        out.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        out
    }

    /// Factor-model candidate scores (when an ALS / BPR-MF artifact is attached).
    pub fn factor_scores_for_user(&self, user_id: &str) -> Vec<(String, f64)> {
        let excluded: HashSet<String> = self
            .user_weights
            .get(user_id)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        match self.factor_model.as_ref() {
            Some(fm) => fm.recommend(user_id, &excluded, self.config.max_recommendations),
            None => Vec::new(),
        }
    }

    /// Full collaborative recommendation for one user.
    ///
    /// - Gate closed → empty items + `PipelineReadyAwaitingVolume` (never noisy scores).
    /// - Gate open → normalized Item-KNN scores, optionally blended with factor embeddings
    ///   (`factor_blend_weight`); final scores are normalized to `[0, 1]`.
    pub fn recommend(&self, user_id: &str, limit: usize) -> CollabOutput {
        let model_family = self.factor_model.as_ref().map(|fm| fm.model_family.clone());
        let limit = limit.min(self.config.max_recommendations);
        if !self.gate.ready {
            return CollabOutput {
                state: ModelReadinessState::PipelineReadyAwaitingVolume,
                items: Vec::new(),
                gate: self.gate.clone(),
                used_factor_model: false,
                model_family,
                fallback_reason: Some("insufficient_interactions_for_collaborative_filtering".into()),
            };
        }
        if limit == 0 {
            return CollabOutput {
                state: self.gate.state,
                items: Vec::new(),
                gate: self.gate.clone(),
                used_factor_model: false,
                model_family,
                fallback_reason: None,
            };
        }

        let knn_norm = normalize_scores(self.knn_scores_for_user(user_id));
        let factor_norm = normalize_scores(self.factor_scores_for_user(user_id));
        let used_factor = !factor_norm.is_empty();
        let blend = self.config.factor_blend_weight.clamp(0.0, 1.0);

        let mut union: HashMap<String, (Option<f64>, Option<f64>)> = HashMap::new();
        for (song, score) in &knn_norm {
            union.entry(song.clone()).or_insert((None, None)).0 = Some(*score);
        }
        for (song, score) in &factor_norm {
            union.entry(song.clone()).or_insert((None, None)).1 = Some(*score);
        }

        let mut combined: Vec<CollabRecommendation> = Vec::new();
        for (song_id, (knn, factor)) in union {
            let score = match (knn, factor) {
                (Some(k), Some(f)) => (1.0 - blend) * k + blend * f,
                (Some(k), None) => k,
                (None, Some(f)) => f,
                (None, None) => continue,
            };
            if !score.is_finite() || score <= 0.0 {
                continue;
            }
            combined.push(CollabRecommendation {
                song_id,
                score,
                knn_score: knn,
                factor_score: factor,
            });
        }
        // Normalize the blend back into [0, 1] when both sources are present.
        let max_combined = combined
            .iter()
            .map(|r| r.score)
            .fold(0.0_f64, f64::max);
        if max_combined > 0.0 && used_factor && !knn_norm.is_empty() {
            for r in combined.iter_mut() {
                r.score = (r.score / max_combined).clamp(0.0, 1.0);
            }
        }
        combined.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.song_id.cmp(&b.song_id))
        });
        combined.truncate(limit);

        let fallback_reason = if combined.is_empty() {
            Some("cold_start_user_or_no_neighbor_evidence".into())
        } else {
            None
        };
        CollabOutput {
            state: self.gate.state,
            items: combined,
            gate: self.gate.clone(),
            used_factor_model: used_factor,
            model_family,
            fallback_reason,
        }
    }
}

fn normalize_scores(raw: Vec<(String, f64)>) -> Vec<(String, f64)> {
    let max = raw
        .iter()
        .map(|(_, s)| *s)
        .filter(|s| s.is_finite() && *s > 0.0)
        .fold(0.0_f64, f64::max);
    if max <= 0.0 {
        return Vec::new();
    }
    raw.into_iter()
        .filter(|(_, s)| s.is_finite() && *s > 0.0)
        .map(|(song, s)| (song, (s / max).clamp(0.0, 1.0)))
        .collect()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;
    use crate::are::domain::{
        EventType, ModelVersionRecord, SourcePlatform, UserEventRecord, DEFAULT_LOCAL_USER_ID,
    };
    use crate::are::providers::normalize_track_to_bundle;
    use crate::are::storage::SqliteAreStorage;
    use crate::models::TrackMeta;

    fn row(user: &str, song: &str) -> UserSongInteractionRecord {
        UserSongInteractionRecord {
            user_id: user.into(),
            song_id: song.into(),
            play_count: 0,
            complete_count: 0,
            skip_count: 0,
            replay_count: 0,
            liked: false,
            disliked: false,
            playlist_add_count: 0,
            max_completion_ratio: 0.0,
            implicit_score: 0.0,
            first_interacted_at: 1_700_000_000,
            last_interacted_at: 1_700_000_000,
        }
    }

    fn liked(user: &str, song: &str) -> UserSongInteractionRecord {
        UserSongInteractionRecord {
            liked: true,
            play_count: 1,
            ..row(user, song)
        }
    }

    fn small_gate() -> CollabConfig {
        CollabConfig {
            min_interactions_gate: 4,
            min_distinct_songs: 3,
            ..CollabConfig::default()
        }
    }

    #[test]
    fn implicit_feedback_weights_follow_locked_mapping() {
        let base = row("u1", "s1");

        assert!((implicit_feedback_weight(&liked("u1", "s1")) - 4.0).abs() < 1e-9);

        let playlist = UserSongInteractionRecord {
            playlist_add_count: 2,
            replay_count: 1,
            complete_count: 1,
            max_completion_ratio: 0.75,
            ..base.clone()
        };
        // 2*3.5 + 3.0 + 2.2 + 0.5 = 12.7
        assert!((implicit_feedback_weight(&playlist) - 12.7).abs() < 1e-9);

        let disliked = UserSongInteractionRecord {
            disliked: true,
            skip_count: 1,
            ..base.clone()
        };
        // -4.5 - 1.2 = -5.7 (explicit negative evidence only)
        assert!((implicit_feedback_weight(&disliked) + 5.7).abs() < 1e-9);

        let zero = row("u1", "s0");
        assert_eq!(implicit_feedback_weight(&zero), 0.0);

        // Rows imported without detailed counters fall back to stored implicit_score.
        let imported = UserSongInteractionRecord {
            implicit_score: 2.75,
            ..row("u1", "s_imported")
        };
        assert!((implicit_feedback_weight(&imported) - 2.75).abs() < 1e-9);
    }

    #[test]
    fn default_gate_is_transparent_and_blocks_cold_start() {
        let cfg = CollabConfig::default();
        assert_eq!(cfg.min_interactions_gate, 20);
        assert_eq!(cfg.min_distinct_songs, 8);

        // 10 interactions / 10 songs: below the 20-interaction gate.
        let rows: Vec<UserSongInteractionRecord> = (0..10)
            .map(|i| liked("u1", &format!("s{}", i)))
            .collect();
        let idx = CollabIndex::from_interactions(&rows, cfg);
        let gate = idx.gate();
        assert!(!gate.ready);
        assert_eq!(gate.interaction_count, 10);
        assert_eq!(gate.distinct_songs, 10);
        assert_eq!(gate.state, ModelReadinessState::PipelineReadyAwaitingVolume);
        assert_eq!(idx.item_similarity("s0", "s1"), 0.0);

        let out = idx.recommend("u1", 10);
        assert_eq!(out.state, ModelReadinessState::PipelineReadyAwaitingVolume);
        assert!(out.items.is_empty());
        assert_eq!(
            out.fallback_reason.as_deref(),
            Some("insufficient_interactions_for_collaborative_filtering")
        );
    }

    #[test]
    fn gate_opens_once_interaction_and_catalog_thresholds_are_met() {
        // 21 interactions across 9 songs satisfies default gate (>=20, >=8).
        let mut rows = Vec::new();
        for i in 0..9usize {
            rows.push(liked("u1", &format!("s{}", i)));
            rows.push(liked("u2", &format!("s{}", i)));
        }
        rows.push(liked("u3", "s0"));
        rows.push(liked("u3", "s1"));
        rows.push(liked("u3", "s2"));
        let idx = CollabIndex::from_interactions_default(&rows);
        assert!(idx.gate().ready);
        assert_eq!(idx.readiness_state(), ModelReadinessState::ActiveProduction);
        assert_eq!(idx.gate().interaction_count, 21);
        assert_eq!(idx.gate().distinct_songs, 9);
        assert_eq!(idx.gate().distinct_users, 3);
    }

    #[test]
    fn item_knn_ranks_co_occurring_items_and_excludes_known_items() {
        // u1 & u2 co-like s1+s2; u3 likes s1+s3; u4 likes s4 only.
        let rows = vec![
            liked("u1", "s1"),
            liked("u1", "s2"),
            liked("u2", "s1"),
            liked("u2", "s2"),
            liked("u3", "s1"),
            liked("u3", "s3"),
            liked("u4", "s4"),
            liked("u4", "s3"),
        ];
        let idx = CollabIndex::from_interactions(&rows, small_gate());
        assert!(idx.gate().ready);

        let out = idx.recommend("u1", 10);
        assert_eq!(out.state, ModelReadinessState::ActiveProduction);
        let ids: Vec<&str> = out.items.iter().map(|r| r.song_id.as_str()).collect();
        assert!(!ids.contains(&"s1"), "known seed must not be recommended");
        assert!(!ids.contains(&"s2"), "known seed must not be recommended");
        // s3 co-occurs with s1 (via u3) and s4 via s3 -- s3 should outrank s4 for u1.
        let pos_s3 = ids.iter().position(|s| *s == "s3").expect("s3 should be recommended");
        if let Some(pos_s4) = ids.iter().position(|s| *s == "s4") {
            assert!(pos_s3 < pos_s4);
        }
        let top = &out.items[0];
        assert!(top.score > 0.0 && top.score <= 1.0);
        assert!(top.knn_score.is_some());
        assert!(!out.used_factor_model);
    }

    #[test]
    fn similar_items_are_symmetric_and_shrunk() {
        let rows = vec![
            liked("u1", "s1"),
            liked("u1", "s2"),
            liked("u2", "s1"),
            liked("u2", "s2"),
            liked("u3", "s2"),
            liked("u3", "s3"),
        ];
        let idx = CollabIndex::from_interactions(&rows, small_gate());
        let sim_12 = idx.item_similarity("s1", "s2");
        let sim_21 = idx.item_similarity("s2", "s1");
        assert!((sim_12 - sim_21).abs() < 1e-12);
        assert!(sim_12 > 0.0);
        assert!(sim_12 < 1.0, "shrinkage must damp raw cosine");
        assert_eq!(idx.item_similarity("s1", "s1"), 0.0);

        let neighbors = idx.similar_items("s1", 10);
        assert_eq!(neighbors[0].0, "s2");
        assert!((neighbors[0].1 - sim_12).abs() < 1e-12);
        assert_eq!(idx.similar_items("s1", 0).len(), 0);
    }

    #[test]
    fn factor_artifact_validates_and_scores_by_dot_product() {
        let raw = r#"{
            "schemaVersion": 1,
            "modelFamily": "implicit_als",
            "semver": "0.1.0",
            "dim": 3,
            "readiness": "active_production",
            "minInteractionsGate": 20,
            "userFactors": {"u1": [1.0, 0.5, 0.0], "u2": [0.0, 1.0, 0.0]},
            "itemFactors": {
                "s1": [1.0, 0.0, 0.0],
                "s2": [0.0, 2.0, 0.0],
                "s3": [-1.0, -1.0, 0.0]
            },
            "trainingStats": {"interactions": 120}
        }"#;
        let artifact = FactorArtifact::from_json_str(raw).unwrap();
        assert_eq!(artifact.model_family, "implicit_als");
        assert_eq!(artifact.readiness, ModelReadinessState::ActiveProduction);
        assert!((artifact.dot_score("u1", "s1").unwrap() - 1.0).abs() < 1e-9);
        assert!((artifact.dot_score("u1", "s2").unwrap() - 1.0).abs() < 1e-9);
        assert!((artifact.dot_score("u2", "s2").unwrap() - 2.0).abs() < 1e-9);
        assert!(artifact.dot_score("u1", "s3").unwrap() < 0.0);
        assert!(artifact.dot_score("missing", "s1").is_none());

        let excluded: HashSet<String> = ["s1".to_string()].into_iter().collect();
        let recs = artifact.recommend("u1", &excluded, 10);
        let ids: Vec<&str> = recs.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(ids, vec!["s2"], "negative dot and excluded items are dropped");
    }

    #[test]
    fn factor_artifact_rejects_malformed_vectors_and_bad_family() {
        let bad_dim = r#"{"modelFamily":"implicit_als","semver":"1.0.0","dim":4,"userFactors":{"u":[1.0,2.0]},"itemFactors":{}}"#;
        assert!(FactorArtifact::from_json_str(bad_dim).is_err());

        let bad_family = r#"{"modelFamily":"two_tower","semver":"1.0.0","dim":2,"userFactors":{},"itemFactors":{}}"#;
        assert!(FactorArtifact::from_json_str(bad_family).is_err());

        let nan = r#"{"modelFamily":"bpr_mf","semver":"1.0.0","dim":1,"readiness":"active_production","userFactors":{"u":[1.0]},"itemFactors":{"s":[1.0]}}"#;
        assert!(FactorArtifact::from_json_str(nan).is_ok());

        let empty_prod = r#"{"modelFamily":"bpr_mf","semver":"1.0.0","dim":1,"readiness":"active_production","userFactors":{},"itemFactors":{}}"#;
        assert!(FactorArtifact::from_json_str(empty_prod).is_err());
    }

    #[test]
    fn python_generated_factor_fixtures_roundtrip_through_rust_loader() {
        let active_raw = include_str!("../../../ml-pipeline/tests/fixtures/als_factor_model.json");
        let active = FactorArtifact::from_json_str(active_raw).unwrap();
        assert_eq!(active.model_family, "implicit_als");
        assert_eq!(active.dim, 4);
        assert_eq!(active.readiness, ModelReadinessState::ActiveProduction);
        assert_eq!(active.user_factors.len(), 12);
        assert_eq!(active.item_factors.len(), 12);
        assert!(active.dot_score("u0", "s0").is_some());

        let awaiting_raw =
            include_str!("../../../ml-pipeline/tests/fixtures/als_awaiting_volume.json");
        let awaiting = FactorArtifact::from_json_str(awaiting_raw).unwrap();
        assert_eq!(
            awaiting.readiness,
            ModelReadinessState::PipelineReadyAwaitingVolume
        );
        assert_eq!(awaiting.dim, 16);
        assert!(awaiting.user_factors.is_empty());
        assert!(awaiting.item_factors.is_empty());
    }

    #[test]
    fn factor_artifact_loads_from_model_version_record_file_uri() {
        let dir = std::env::temp_dir().join(format!(
            "are_collab_artifact_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("als_model.json");
        let raw = r#"{
            "schemaVersion": 1,
            "modelFamily": "implicit_als",
            "semver": "0.1.0",
            "dim": 2,
            "readiness": "active_production",
            "minInteractionsGate": 20,
            "userFactors": {"u1": [0.5, 0.5]},
            "itemFactors": {"s1": [1.0, 0.0]}
        }"#;
        std::fs::write(&path, raw).unwrap();

        let rec = ModelVersionRecord {
            model_version_id: "mdl_als_0_1_0".into(),
            model_family: "implicit_als".into(),
            semver: "0.1.0".into(),
            stage: "staging".into(),
            metrics_json: "{}".into(),
            artifact_uri: format!("file://{}", path.display()),
            min_interactions_gate: 20,
            trained_at: 0,
            promoted_at: None,
        };
        let artifact = FactorArtifact::from_model_version_record(&rec).unwrap();
        assert_eq!(artifact.dim, 2);
        assert!((artifact.dot_score("u1", "s1").unwrap() - 0.5).abs() < 1e-9);

        // Registry lock stricter than artifact gate must be rejected.
        let mut stricter = rec.clone();
        stricter.min_interactions_gate = 50;
        assert!(FactorArtifact::from_model_version_record(&stricter).is_err());

        // Remote URIs are never fetched implicitly during serving.
        let mut remote = rec.clone();
        remote.artifact_uri = "https://example.invalid/model.json".into();
        assert!(FactorArtifact::from_model_version_record(&remote).is_err());

        // Empty artifact_uri is rejected.
        let mut empty = rec;
        empty.artifact_uri = String::new();
        assert!(FactorArtifact::from_model_version_record(&empty).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recommend_blends_item_knn_with_factor_model() {
        let rows = vec![
            liked("u1", "s1"),
            liked("u1", "s2"),
            liked("u2", "s1"),
            liked("u2", "s2"),
            liked("u3", "s1"),
            liked("u3", "s3"),
            liked("u4", "s4"),
            liked("u4", "s3"),
        ];
        let cfg = CollabConfig {
            factor_blend_weight: 0.9,
            ..small_gate()
        };
        let artifact = FactorArtifact {
            schema_version: 1,
            model_family: "bpr_mf".into(),
            semver: "0.1.0".into(),
            dim: 2,
            readiness: ModelReadinessState::ActiveProduction,
            min_interactions_gate: 4,
            training_stats: serde_json::json!({"interactions": 8}),
            user_factors: HashMap::from([("u1".to_string(), vec![1.0, 0.0])]),
            item_factors: HashMap::from([
                ("s3".to_string(), vec![5.0, 0.0]),
                ("s4".to_string(), vec![0.1, 0.0]),
            ]),
        };
        let idx = CollabIndex::from_interactions(&rows, cfg)
            .with_factor_model(artifact)
            .unwrap();
        let out = idx.recommend("u1", 10);
        assert!(out.used_factor_model);
        assert_eq!(out.model_family.as_deref(), Some("bpr_mf"));
        // s3 is boosted by the factor model, so it must rank first with score 1.0.
        assert_eq!(out.items[0].song_id, "s3");
        assert!((out.items[0].score - 1.0).abs() < 1e-9);
        assert!(out.items[0].factor_score.is_some());
        assert!(out.items[0].knn_score.is_some());
    }

    #[test]
    fn load_from_sqlite_reads_real_interaction_rows() {
        let dir = std::env::temp_dir().join(format!(
            "are_collab_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let store = SqliteAreStorage::open_in_memory().unwrap();
        let bundle = normalize_track_to_bundle(
            &TrackMeta {
                id: "vid_collab_1".into(),
                video_id: "vid_collab_1".into(),
                title: "Nơi Này Có Anh".into(),
                artist: "Sơn Tùng M-TP".into(),
                album: "Single".into(),
                duration_sec: 240,
                duration_text: "4:00".into(),
                cover_url: "https://i.ytimg.com/vi/vid_collab_1/hqdefault.jpg".into(),
                cached: None,
                source: Some("ytmusic".into()),
                reason: None,
                verified: None,
            },
            "ytmusic",
        )
        .unwrap();
        store.ingest_bundle(&bundle).unwrap();
        let like = UserEventRecord {
            event_id: "evt_collab_like_01".into(),
            user_id: DEFAULT_LOCAL_USER_ID.into(),
            song_id: Some(bundle.song.song_id.clone()),
            session_id: "ses_collab".into(),
            event_type: EventType::Like,
            event_version: 1,
            playback_position_sec: 0.0,
            song_duration_sec: 240.0,
            source_platform: SourcePlatform::Windows,
            search_query: None,
            occurred_at: 1_700_000_000,
        };
        assert!(store.record_event_idempotent(&like).unwrap());

        // Persist the same schema to a WAL file and load it via the standalone loader.
        let db_path = dir.join("are_test.sqlite");
        let file_store = SqliteAreStorage::open_file(&db_path).unwrap();
        file_store.ingest_bundle(&bundle).unwrap();
        assert!(file_store.record_event_idempotent(&like).unwrap());
        drop(file_store);

        let idx = CollabIndex::load_from_sqlite(
            &db_path,
            CollabConfig {
                min_interactions_gate: 1,
                min_distinct_songs: 1,
                ..CollabConfig::default()
            },
        )
        .unwrap();
        assert!(idx.gate().ready);
        assert_eq!(idx.gate().interaction_count, 1);
        let w = idx
            .user_weight(DEFAULT_LOCAL_USER_ID, &bundle.song.song_id)
            .expect("interaction loaded");
        // like(+4.0) + play_count(does not add weight by itself) => 4.0
        assert!((w - 4.0).abs() < 1e-9);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[ignore = "requires PostgreSQL service (DATABASE_URL) for enterprise-mode integration"]
    async fn enterprise_postgres_loader_reads_interactions() {
        let data_dir = std::env::temp_dir().join(format!("are_pg_collab_{}", std::process::id()));
        let storage = crate::are::storage::DualModeAreStorage::open(&data_dir)
            .await
            .expect("DATABASE_URL must point to reachable PostgreSQL");
        let crate::are::storage::DualModeAreStorage::Postgres { pg, .. } = &storage else {
            panic!("DATABASE_URL must select PostgreSQL for this integration test");
        };

        let unique = format!("PG Collab Song {}", std::process::id());
        let track = TrackMeta {
            id: format!("pg_vid_{}", std::process::id()),
            video_id: format!("pg_vid_{}", std::process::id()),
            title: unique,
            artist: "Sơn Tùng M-TP".into(),
            album: "Single".into(),
            duration_sec: 240,
            duration_text: "4:00".into(),
            cover_url: String::new(),
            cached: None,
            source: Some("ytmusic".into()),
            reason: None,
            verified: None,
        };
        let bundle = normalize_track_to_bundle(&track, "ytmusic").unwrap();
        storage.ingest_bundle(&bundle).await.unwrap();
        let ev = UserEventRecord {
            event_id: format!("evt_pg_collab_{}", std::process::id()),
            user_id: DEFAULT_LOCAL_USER_ID.into(),
            song_id: Some(bundle.song.song_id.clone()),
            session_id: "ses_pg_collab".into(),
            event_type: EventType::Like,
            event_version: 1,
            playback_position_sec: 0.0,
            song_duration_sec: 240.0,
            source_platform: SourcePlatform::Api,
            search_query: None,
            occurred_at: 1_700_000_000,
        };
        storage.record_event_idempotent(&ev).await.unwrap();

        let idx = CollabIndex::load_from_postgres(
            pg,
            CollabConfig {
                min_interactions_gate: 1,
                min_distinct_songs: 1,
                ..CollabConfig::default()
            },
        )
        .await
        .unwrap();
        assert!(idx.gate().ready);
        let w = idx
            .user_weight(DEFAULT_LOCAL_USER_ID, &bundle.song.song_id)
            .unwrap_or(0.0);
        assert!(w >= 3.9, "expected like weight >= 4.0, got {}", w);
    }
}
