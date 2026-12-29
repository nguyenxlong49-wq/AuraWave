//! Phase 6 — Deep Learning Retrieval: Native Rust Two-Tower Artifact Loader & Retriever.
//!
//! Loads the JSON artifact exported by `ml-pipeline/are_ml/deep/two_tower.py`:
//! - `userEncoder` / `songEncoder`: MLP encoders (`linear` / `relu` / `gelu` / `tanh` /
//!   `l2_normalize`) with exported weights, evaluated natively in Rust (no Python/torch at
//!   serving time).
//! - Precomputed L2-normalized `userEmbeddings` (128-d default) and `songEmbeddings`.
//!
//! `TwoTowerRetriever` supports:
//! - Online user encoding from raw user features (cold-start / fresh-taste users).
//! - Cosine similarity top-K retrieval with exclusions and deterministic tie-breaking.
//! - Similar-song retrieval for a seed song using item embeddings.
//! - Transparent `ModelReadinessState`: artifacts marked `pipeline_ready_awaiting_volume`
//!   never return retrieval hits.
//!
//! Ownership: Qwen 4.0-Max (`feat/qwen40max-are-ml-ranking-ops`).

use crate::are::contracts::ModelReadinessState;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;
use std::sync::Arc;

/// Maximum supported embedding dimension (safety guard against malformed artifacts).
pub const MAX_EMBEDDING_DIM: usize = 4096;
/// Tolerance band for precomputed L2-normalized embeddings.
const NORMALIZED_TOLERANCE: f64 = 0.05;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TwoTowerError {
    InvalidArtifact(String),
    Io(String),
    DimensionMismatch(String),
    NotReady(ModelReadinessState),
}

impl fmt::Display for TwoTowerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidArtifact(m) => write!(f, "Invalid Two-Tower artifact: {}", m),
            Self::Io(m) => write!(f, "Two-Tower artifact I/O error: {}", m),
            Self::DimensionMismatch(m) => write!(f, "Two-Tower dimension mismatch: {}", m),
            Self::NotReady(s) => write!(f, "Two-Tower retrieve/encode called while model state is {:?}", s),
        }
    }
}

impl std::error::Error for TwoTowerError {}

impl From<TwoTowerError> for String {
    fn from(value: TwoTowerError) -> Self {
        value.to_string()
    }
}

/// Supported activation functions in exported encoder layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activation {
    Relu,
    Gelu,
    Tanh,
    Linear,
    L2Normalize,
}

impl Activation {
    pub fn parse(name: &str) -> Result<Self, TwoTowerError> {
        match name.trim().to_ascii_lowercase().as_str() {
            "relu" => Ok(Self::Relu),
            "gelu" => Ok(Self::Gelu),
            "tanh" => Ok(Self::Tanh),
            "linear" | "identity" | "none" => Ok(Self::Linear),
            "l2_normalize" | "l2-normalize" | "l2normalize" => Ok(Self::L2Normalize),
            other => Err(TwoTowerError::InvalidArtifact(format!(
                "unsupported activation '{}'",
                other
            ))),
        }
    }

    fn apply(self, values: &mut [f64]) {
        match self {
            Self::Linear => {}
            Self::Relu => {
                for v in values.iter_mut() {
                    if *v < 0.0 {
                        *v = 0.0;
                    }
                }
            }
            Self::Tanh => {
                for v in values.iter_mut() {
                    *v = v.tanh();
                }
            }
            Self::Gelu => {
                // Exact GELU: 0.5 * x * (1 + erf(x / sqrt(2))).
                let inv_sqrt2 = std::f64::consts::FRAC_1_SQRT_2;
                for v in values.iter_mut() {
                    let x = *v;
                    *v = 0.5 * x * (1.0 + erf_approx(x * inv_sqrt2));
                }
            }
            Self::L2Normalize => {
                let norm = values.iter().map(|v| v * v).sum::<f64>().sqrt();
                if norm > 1e-12 {
                    for v in values.iter_mut() {
                        *v /= norm;
                    }
                }
            }
        }
    }
}

/// Abramowitz & Stegun 7.1.26 erf approximation (|error| < 1.5e-7).
fn erf_approx(x: f64) -> f64 {
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let a = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let poly = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t
        + 0.254829592)
        * t;
    sign * (1.0 - poly * (-a * a).exp())
}

/// One dense linear layer + activation inside an exported MLP encoder.
#[derive(Debug, Clone)]
pub struct LinearLayer {
    pub in_features: usize,
    pub out_features: usize,
    /// Row-major `out_features x in_features` weight matrix.
    pub weight: Vec<f64>,
    pub bias: Vec<f64>,
    pub activation: Activation,
}

impl LinearLayer {
    fn from_json(value: &Value, layer_idx: usize) -> Result<Self, TwoTowerError> {
        let obj = value.as_object().ok_or_else(|| {
            TwoTowerError::InvalidArtifact(format!("layer {} must be an object", layer_idx))
        })?;
        let in_features = obj
            .get("inFeatures")
            .or_else(|| obj.get("in_features"))
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                TwoTowerError::InvalidArtifact(format!("layer {} missing 'inFeatures'", layer_idx))
            })? as usize;
        let out_features = obj
            .get("outFeatures")
            .or_else(|| obj.get("out_features"))
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                TwoTowerError::InvalidArtifact(format!("layer {} missing 'outFeatures'", layer_idx))
            })? as usize;
        if in_features == 0 || out_features == 0 || out_features > MAX_EMBEDDING_DIM {
            return Err(TwoTowerError::InvalidArtifact(format!(
                "layer {} has invalid dimensions {} -> {}",
                layer_idx, in_features, out_features
            )));
        }
        let activation = Activation::parse(
            obj.get("activation")
                .and_then(Value::as_str)
                .unwrap_or("linear"),
        )
        .map_err(|e| TwoTowerError::InvalidArtifact(format!("layer {}: {}", layer_idx, e)))?;

        let weight_rows = obj
            .get("weight")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                TwoTowerError::InvalidArtifact(format!("layer {} missing 'weight'", layer_idx))
            })?;
        if weight_rows.len() != out_features {
            return Err(TwoTowerError::InvalidArtifact(format!(
                "layer {} weight rows {} != outFeatures {}",
                layer_idx,
                weight_rows.len(),
                out_features
            )));
        }
        let mut weight = Vec::with_capacity(out_features * in_features);
        for (r, row_val) in weight_rows.iter().enumerate() {
            let row = row_val.as_array().ok_or_else(|| {
                TwoTowerError::InvalidArtifact(format!("layer {} weight row {} not array", layer_idx, r))
            })?;
            if row.len() != in_features {
                return Err(TwoTowerError::InvalidArtifact(format!(
                    "layer {} weight row {} has {} values, expected {}",
                    layer_idx,
                    r,
                    row.len(),
                    in_features
                )));
            }
            for (c, v) in row.iter().enumerate() {
                let f = v.as_f64().ok_or_else(|| {
                    TwoTowerError::InvalidArtifact(format!(
                        "layer {} weight[{}][{}] not numeric",
                        layer_idx, r, c
                    ))
                })?;
                if !f.is_finite() {
                    return Err(TwoTowerError::InvalidArtifact(format!(
                        "layer {} weight[{}][{}] is non-finite",
                        layer_idx, r, c
                    )));
                }
                weight.push(f);
            }
        }
        let bias_vals = obj
            .get("bias")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                TwoTowerError::InvalidArtifact(format!("layer {} missing 'bias'", layer_idx))
            })?;
        if bias_vals.len() != out_features {
            return Err(TwoTowerError::InvalidArtifact(format!(
                "layer {} bias length {} != outFeatures {}",
                layer_idx,
                bias_vals.len(),
                out_features
            )));
        }
        let mut bias = Vec::with_capacity(out_features);
        for (i, v) in bias_vals.iter().enumerate() {
            let f = v.as_f64().ok_or_else(|| {
                TwoTowerError::InvalidArtifact(format!(
                    "layer {} bias[{}] not numeric",
                    layer_idx, i
                ))
            })?;
            if !f.is_finite() {
                return Err(TwoTowerError::InvalidArtifact(format!(
                    "layer {} bias[{}] is non-finite",
                    layer_idx, i
                )));
            }
            bias.push(f);
        }

        Ok(Self {
            in_features,
            out_features,
            weight,
            bias,
            activation,
        })
    }

    fn forward(&self, input: &[f64]) -> Vec<f64> {
        let mut out = vec![0.0_f64; self.out_features];
        for o in 0..self.out_features {
            let row = &self.weight[o * self.in_features..(o + 1) * self.in_features];
            let mut acc = self.bias[o];
            for (w, x) in row.iter().zip(input.iter()) {
                acc += *w * *x;
            }
            out[o] = acc;
        }
        self.activation.apply(&mut out);
        out
    }
}

/// Multi-layer perceptron encoder exported by `two_tower.py`.
#[derive(Debug, Clone)]
pub struct MlpEncoder {
    pub input_dim: usize,
    pub output_dim: usize,
    pub layers: Vec<LinearLayer>,
}

impl MlpEncoder {
    pub fn from_json(value: &Value) -> Result<Self, TwoTowerError> {
        let obj = value
            .as_object()
            .ok_or_else(|| TwoTowerError::InvalidArtifact("encoder must be an object".into()))?;
        let input_dim = obj
            .get("inputDim")
            .or_else(|| obj.get("input_dim"))
            .and_then(Value::as_u64)
            .ok_or_else(|| TwoTowerError::InvalidArtifact("encoder missing 'inputDim'".into()))?
            as usize;
        let output_dim = obj
            .get("outputDim")
            .or_else(|| obj.get("output_dim"))
            .and_then(Value::as_u64)
            .ok_or_else(|| TwoTowerError::InvalidArtifact("encoder missing 'outputDim'".into()))?
            as usize;
        if input_dim == 0 || input_dim > MAX_EMBEDDING_DIM {
            return Err(TwoTowerError::InvalidArtifact(format!(
                "encoder inputDim {} out of range",
                input_dim
            )));
        }
        if output_dim == 0 || output_dim > MAX_EMBEDDING_DIM {
            return Err(TwoTowerError::InvalidArtifact(format!(
                "encoder outputDim {} out of range",
                output_dim
            )));
        }
        let layer_vals = obj
            .get("layers")
            .and_then(Value::as_array)
            .ok_or_else(|| TwoTowerError::InvalidArtifact("encoder missing 'layers'".into()))?;
        if layer_vals.is_empty() {
            return Err(TwoTowerError::InvalidArtifact(
                "encoder must have at least one layer".into(),
            ));
        }
        if layer_vals.len() > 32 {
            return Err(TwoTowerError::InvalidArtifact(
                "encoder exceeds 32 layers safety limit".into(),
            ));
        }
        let mut layers = Vec::with_capacity(layer_vals.len());
        for (i, lv) in layer_vals.iter().enumerate() {
            layers.push(LinearLayer::from_json(lv, i)?);
        }
        if layers[0].in_features != input_dim {
            return Err(TwoTowerError::DimensionMismatch(format!(
                "first layer inFeatures {} != encoder inputDim {}",
                layers[0].in_features, input_dim
            )));
        }
        for i in 1..layers.len() {
            if layers[i].in_features != layers[i - 1].out_features {
                return Err(TwoTowerError::DimensionMismatch(format!(
                    "layer {} inFeatures {} != previous outFeatures {}",
                    i,
                    layers[i].in_features,
                    layers[i - 1].out_features
                )));
            }
        }
        if layers.last().unwrap().out_features != output_dim {
            return Err(TwoTowerError::DimensionMismatch(format!(
                "last layer outFeatures {} != encoder outputDim {}",
                layers.last().unwrap().out_features,
                output_dim
            )));
        }
        Ok(Self {
            input_dim,
            output_dim,
            layers,
        })
    }

    /// Encodes a feature vector in `f64` (pre-L2 conversion) — exact math used internally.
    pub fn encode_f64(&self, features: &[f64]) -> Result<Vec<f64>, TwoTowerError> {
        if features.len() != self.input_dim {
            return Err(TwoTowerError::DimensionMismatch(format!(
                "encoder expects {} features, got {}",
                self.input_dim,
                features.len()
            )));
        }
        if features.iter().any(|v| !v.is_finite()) {
            return Err(TwoTowerError::DimensionMismatch(
                "encoder input contains non-finite values".into(),
            ));
        }
        let mut current = features.to_vec();
        for layer in &self.layers {
            current = layer.forward(&current);
        }
        Ok(current)
    }

    /// Encodes a feature vector into the compact embedding representation (`f32`).
    pub fn encode(&self, features: &[f64]) -> Result<Vec<f32>, TwoTowerError> {
        Ok(self
            .encode_f64(features)?
            .into_iter()
            .map(|v| v as f32)
            .collect())
    }
}

/// Parsed Two-Tower model artifact (encoders + precomputed embeddings).
#[derive(Debug, Clone)]
pub struct TwoTowerArtifact {
    pub schema_version: u32,
    pub model_family: String,
    pub semver: String,
    pub dim: usize,
    pub readiness: ModelReadinessState,
    pub min_interactions_gate: u32,
    pub min_users_gate: u32,
    pub min_distinct_songs: u32,
    pub user_feature_dim: usize,
    pub song_feature_dim: usize,
    pub user_encoder: Option<MlpEncoder>,
    pub song_encoder: Option<MlpEncoder>,
    pub user_embeddings: HashMap<String, Vec<f32>>,
    pub song_embeddings: HashMap<String, Vec<f32>>,
    pub training_stats: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTwoTowerArtifact {
    #[serde(default = "default_schema_version")]
    schema_version: u32,
    model_family: String,
    #[serde(default)]
    semver: String,
    dim: usize,
    readiness: ModelReadinessState,
    #[serde(default)]
    min_interactions_gate: u32,
    #[serde(default)]
    min_users_gate: u32,
    #[serde(default)]
    min_distinct_songs: u32,
    user_feature_dim: usize,
    song_feature_dim: usize,
    #[serde(default)]
    user_encoder: Option<Value>,
    #[serde(default)]
    song_encoder: Option<Value>,
    #[serde(default)]
    user_embeddings: HashMap<String, Vec<f64>>,
    #[serde(default)]
    song_embeddings: HashMap<String, Vec<f64>>,
    #[serde(default)]
    training_stats: Value,
}

fn default_schema_version() -> u32 {
    1
}

fn validate_embedding_map(
    map: &HashMap<String, Vec<f64>>,
    dim: usize,
    label: &str,
    require_non_empty: bool,
) -> Result<HashMap<String, Vec<f32>>, TwoTowerError> {
    if require_non_empty && map.is_empty() {
        return Err(TwoTowerError::InvalidArtifact(format!(
            "{} must not be empty for a ready model",
            label
        )));
    }
    let mut out = HashMap::with_capacity(map.len());
    for (id, vec) in map {
        if id.trim().is_empty() {
            return Err(TwoTowerError::InvalidArtifact(format!(
                "{} contains an empty song/user id",
                label
            )));
        }
        if vec.len() != dim {
            return Err(TwoTowerError::DimensionMismatch(format!(
                "{}['{}'] has length {}, expected {}",
                label,
                id,
                vec.len(),
                dim
            )));
        }
        if vec.iter().any(|v| !v.is_finite()) {
            return Err(TwoTowerError::InvalidArtifact(format!(
                "{}['{}'] contains non-finite values",
                label, id
            )));
        }
        let norm = vec.iter().map(|v| v * v).sum::<f64>().sqrt();
        if norm <= 1e-9 || (norm - 1.0).abs() > NORMALIZED_TOLERANCE {
            return Err(TwoTowerError::InvalidArtifact(format!(
                "{}['{}'] is not L2-normalized (norm = {:.4})",
                label, id, norm
            )));
        }
        out.insert(
            id.clone(),
            vec.iter().map(|v| *v as f32).collect::<Vec<f32>>(),
        );
    }
    Ok(out)
}

impl TwoTowerArtifact {
    pub fn from_file(path: &Path) -> Result<Self, TwoTowerError> {
        let raw = std::fs::read_to_string(path).map_err(|e| {
            TwoTowerError::Io(format!("cannot read '{}': {}", path.display(), e))
        })?;
        Self::from_json_str(&raw)
    }

    pub fn from_json_str(raw: &str) -> Result<Self, TwoTowerError> {
        let parsed: RawTwoTowerArtifact = serde_json::from_str(raw).map_err(|e| {
            TwoTowerError::InvalidArtifact(format!("JSON parse failed: {}", e))
        })?;
        Self::from_raw(parsed)
    }

    fn from_raw(raw: RawTwoTowerArtifact) -> Result<Self, TwoTowerError> {
        if raw.schema_version != 1 {
            return Err(TwoTowerError::InvalidArtifact(format!(
                "unsupported schemaVersion {}",
                raw.schema_version
            )));
        }
        if raw.model_family != "two_tower" {
            return Err(TwoTowerError::InvalidArtifact(format!(
                "modelFamily '{}' is not 'two_tower'",
                raw.model_family
            )));
        }
        if raw.dim == 0 || raw.dim > MAX_EMBEDDING_DIM {
            return Err(TwoTowerError::InvalidArtifact(format!(
                "dim {} out of range 1..={}",
                raw.dim, MAX_EMBEDDING_DIM
            )));
        }
        if raw.user_feature_dim == 0 || raw.song_feature_dim == 0 {
            return Err(TwoTowerError::InvalidArtifact(
                "userFeatureDim and songFeatureDim must be > 0".into(),
            ));
        }

        let servable = matches!(
            raw.readiness,
            ModelReadinessState::ActiveProduction | ModelReadinessState::CanaryEvaluation
        );

        let user_encoder = match raw.user_encoder.as_ref() {
            Some(v) if !v.is_null() => Some(MlpEncoder::from_json(v)?),
            _ => None,
        };
        let song_encoder = match raw.song_encoder.as_ref() {
            Some(v) if !v.is_null() => Some(MlpEncoder::from_json(v)?),
            _ => None,
        };
        if let Some(enc) = &user_encoder {
            if enc.output_dim != raw.dim {
                return Err(TwoTowerError::DimensionMismatch(format!(
                    "userEncoder outputDim {} != artifact dim {}",
                    enc.output_dim, raw.dim
                )));
            }
            if enc.input_dim != raw.user_feature_dim {
                return Err(TwoTowerError::DimensionMismatch(format!(
                    "userEncoder inputDim {} != userFeatureDim {}",
                    enc.input_dim, raw.user_feature_dim
                )));
            }
        }
        if let Some(enc) = &song_encoder {
            if enc.output_dim != raw.dim {
                return Err(TwoTowerError::DimensionMismatch(format!(
                    "songEncoder outputDim {} != artifact dim {}",
                    enc.output_dim, raw.dim
                )));
            }
            if enc.input_dim != raw.song_feature_dim {
                return Err(TwoTowerError::DimensionMismatch(format!(
                    "songEncoder inputDim {} != songFeatureDim {}",
                    enc.input_dim, raw.song_feature_dim
                )));
            }
        }

        if servable {
            if user_encoder.is_none() || song_encoder.is_none() {
                return Err(TwoTowerError::InvalidArtifact(
                    "servable artifact requires both userEncoder and songEncoder".into(),
                ));
            }
        }
        let user_embeddings = validate_embedding_map(
            &raw.user_embeddings,
            raw.dim,
            "userEmbeddings",
            false,
        )?;
        let song_embeddings = validate_embedding_map(
            &raw.song_embeddings,
            raw.dim,
            "songEmbeddings",
            servable,
        )?;
        if !servable && (!user_embeddings.is_empty() || !song_embeddings.is_empty()) {
            return Err(TwoTowerError::InvalidArtifact(
                "non-servable (awaiting/degraded) artifact must not carry embeddings".into(),
            ));
        }

        Ok(Self {
            schema_version: raw.schema_version,
            model_family: raw.model_family,
            semver: raw.semver,
            dim: raw.dim,
            readiness: raw.readiness,
            min_interactions_gate: raw.min_interactions_gate,
            min_users_gate: raw.min_users_gate,
            min_distinct_songs: raw.min_distinct_songs,
            user_feature_dim: raw.user_feature_dim,
            song_feature_dim: raw.song_feature_dim,
            user_encoder,
            song_encoder,
            user_embeddings,
            song_embeddings,
            training_stats: raw.training_stats,
        })
    }

    /// `true` only for artifacts trained and marked production/canary-ready.
    pub fn is_servable(&self) -> bool {
        matches!(
            self.readiness,
            ModelReadinessState::ActiveProduction | ModelReadinessState::CanaryEvaluation
        ) && self.user_encoder.is_some()
            && self.song_encoder.is_some()
            && !self.song_embeddings.is_empty()
    }
}

/// Where a retrieval request's user embedding came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EmbeddingSource {
    Precomputed,
    Encoded,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwoTowerHit {
    pub song_id: String,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwoTowerRetrieval {
    pub user_id: String,
    pub model_readiness: ModelReadinessState,
    pub embedding_source: EmbeddingSource,
    pub candidates: Vec<TwoTowerHit>,
    pub model_version_id: Option<String>,
}

/// Cosine similarity in `f64`, clamped to `[-1, 1]`. Returns `None` on mismatch/zero norm.
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> Option<f64> {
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
    if na <= 1e-18 || nb <= 1e-18 {
        return None;
    }
    let c = dot / (na.sqrt() * nb.sqrt());
    if c.is_finite() {
        Some(c.clamp(-1.0, 1.0))
    } else {
        None
    }
}

/// Native Rust Two-Tower retrieval engine.
#[derive(Debug, Clone)]
pub struct TwoTowerRetriever {
    artifact: Arc<TwoTowerArtifact>,
    model_version_id: Option<String>,
}

impl TwoTowerRetriever {
    pub fn new(artifact: TwoTowerArtifact) -> Self {
        Self {
            artifact: Arc::new(artifact),
            model_version_id: None,
        }
    }

    pub fn with_model_version_id(mut self, model_version_id: impl Into<String>) -> Self {
        self.model_version_id = Some(model_version_id.into());
        self
    }

    pub fn artifact(&self) -> &TwoTowerArtifact {
        &self.artifact
    }

    pub fn model_version_id(&self) -> Option<&str> {
        self.model_version_id.as_deref()
    }

    pub fn is_ready(&self) -> bool {
        self.artifact.is_servable()
    }

    /// Readiness state exposed to API/telemetry consumers.
    pub fn readiness_state(&self) -> ModelReadinessState {
        if self.artifact.is_servable() {
            self.artifact.readiness
        } else {
            match self.artifact.readiness {
                ModelReadinessState::FallbackDegraded => ModelReadinessState::FallbackDegraded,
                _ => ModelReadinessState::PipelineReadyAwaitingVolume,
            }
        }
    }

    pub fn encode_user(&self, features: &[f64]) -> Result<Vec<f32>, TwoTowerError> {
        if !self.artifact.is_servable() {
            return Err(TwoTowerError::NotReady(self.readiness_state()));
        }
        self.artifact
            .user_encoder
            .as_ref()
            .ok_or(TwoTowerError::NotReady(self.readiness_state()))?
            .encode(features)
    }

    pub fn encode_song(&self, features: &[f64]) -> Result<Vec<f32>, TwoTowerError> {
        if !self.artifact.is_servable() {
            return Err(TwoTowerError::NotReady(self.readiness_state()));
        }
        self.artifact
            .song_encoder
            .as_ref()
            .ok_or(TwoTowerError::NotReady(self.readiness_state()))?
            .encode(features)
    }

    pub fn song_embedding(&self, song_id: &str) -> Option<&[f32]> {
        if !self.is_ready() {
            return None;
        }
        self.artifact.song_embeddings.get(song_id).map(|v| v.as_slice())
    }

    /// Resolves the user embedding: precomputed first, otherwise encodes raw features online.
    pub fn resolve_user_embedding(
        &self,
        user_id: &str,
        user_features: Option<&[f64]>,
    ) -> (Option<Vec<f32>>, EmbeddingSource) {
        if !self.is_ready() {
            return (None, EmbeddingSource::Missing);
        }
        if let Some(v) = self.artifact.user_embeddings.get(user_id) {
            return (Some(v.clone()), EmbeddingSource::Precomputed);
        }
        if let Some(features) = user_features {
            if let Ok(encoded) = self.encode_user(features) {
                return (Some(encoded), EmbeddingSource::Encoded);
            }
        }
        (None, EmbeddingSource::Missing)
    }

    fn rank_scores(
        &self,
        query: &[f32],
        exclude: &HashSet<String>,
        k: usize,
        also_exclude_song: Option<&str>,
    ) -> Vec<TwoTowerHit> {
        if !self.is_ready() || k == 0 || query.len() != self.artifact.dim {
            return Vec::new();
        }
        let mut hits: Vec<TwoTowerHit> = Vec::new();
        for (song_id, vec) in &self.artifact.song_embeddings {
            if exclude.contains(song_id) {
                continue;
            }
            if let Some(seed) = also_exclude_song {
                if song_id == seed {
                    continue;
                }
            }
            if let Some(score) = cosine_similarity(query, vec) {
                if score.is_finite() {
                    hits.push(TwoTowerHit {
                        song_id: song_id.clone(),
                        score,
                    });
                }
            }
        }
        hits.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.song_id.cmp(&b.song_id))
        });
        hits.truncate(k);
        hits
    }

    /// Top-K song retrieval for a user. Never returns hits while awaiting volume.
    pub fn retrieve(
        &self,
        user_id: &str,
        user_features: Option<&[f64]>,
        exclude: &HashSet<String>,
        k: usize,
    ) -> TwoTowerRetrieval {
        let readiness = self.readiness_state();
        if !self.is_ready() {
            return TwoTowerRetrieval {
                user_id: user_id.to_string(),
                model_readiness: readiness,
                embedding_source: EmbeddingSource::Missing,
                candidates: Vec::new(),
                model_version_id: self.model_version_id.clone(),
            };
        }
        let (embedding, source) = self.resolve_user_embedding(user_id, user_features);
        let candidates = match embedding.as_deref() {
            Some(vec) => self.rank_scores(vec, exclude, k, None),
            None => Vec::new(),
        };
        TwoTowerRetrieval {
            user_id: user_id.to_string(),
            model_readiness: readiness,
            embedding_source: source,
            candidates,
            model_version_id: self.model_version_id.clone(),
        }
    }

    /// Similar songs to a seed song using the song tower embedding space.
    pub fn similar_songs(&self, seed_song_id: &str, exclude: &HashSet<String>, k: usize) -> Vec<TwoTowerHit> {
        if !self.is_ready() {
            return Vec::new();
        }
        let Some(seed) = self.artifact.song_embeddings.get(seed_song_id) else {
            return Vec::new();
        };
        self.rank_scores(seed, exclude, k, Some(seed_song_id))
    }

    /// Scores a single song against a precomputed/encoded user embedding.
    pub fn score_song(&self, user_embedding: &[f32], song_id: &str) -> Option<f64> {
        if !self.is_ready() {
            return None;
        }
        let song = self.artifact.song_embeddings.get(song_id)?;
        cosine_similarity(user_embedding, song)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE_ARTIFACT: &str =
        include_str!("../../../ml-pipeline/tests/fixtures/two_tower_artifact.json");
    const FIXTURE_EXPECTED: &str =
        include_str!("../../../ml-pipeline/tests/fixtures/two_tower_expected.json");
    const FIXTURE_AWAITING: &str =
        include_str!("../../../ml-pipeline/tests/fixtures/two_tower_awaiting.json");

    fn float_vec(v: &Value) -> Vec<f64> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap())
            .collect()
    }

    #[test]
    fn loads_python_trained_artifact_and_matches_python_encodings() {
        let artifact = TwoTowerArtifact::from_json_str(FIXTURE_ARTIFACT).unwrap();
        assert_eq!(artifact.model_family, "two_tower");
        assert_eq!(artifact.dim, 16);
        assert_eq!(artifact.readiness, ModelReadinessState::ActiveProduction);
        assert!(artifact.is_servable());
        assert_eq!(artifact.song_embeddings.len(), 9);
        assert_eq!(artifact.user_embeddings.len(), 6);

        let retriever = TwoTowerRetriever::new(artifact).with_model_version_id("mdl_two_tower_1_0_0");
        let expected: Value = serde_json::from_str(FIXTURE_EXPECTED).unwrap();
        let probe = float_vec(&expected["probeUserFeatures"]);
        let user_features = &expected["bundle"]["userFeatures"];

        // Encoder parity with PyTorch-derived reference within tolerance for f32/f64 rounding.
        for (name, want_val) in expected["userEncoded"].as_object().unwrap() {
            let features = if name == "probe" {
                probe.clone()
            } else {
                float_vec(&user_features[name])
            };
            let got = retriever.encode_user(&features).unwrap();
            let want = float_vec(want_val);
            assert_eq!(got.len(), want.len());
            for (g, w) in got.iter().zip(want.iter()) {
                assert!(
                    (*g as f64 - w).abs() < 2e-4,
                    "user encoding '{}' mismatch: {} vs {}",
                    name,
                    g,
                    w
                );
            }
        }
        let song_features = &expected["bundle"]["songFeatures"];
        for (name, want_val) in expected["songEncoded"].as_object().unwrap() {
            let features = float_vec(&song_features[name]);
            let got = retriever.encode_song(&features).unwrap();
            let want = float_vec(want_val);
            for (g, w) in got.iter().zip(want.iter()) {
                assert!(
                    (*g as f64 - w).abs() < 2e-4,
                    "song encoding '{}' mismatch: {} vs {}",
                    name,
                    g,
                    w
                );
            }
        }
    }

    #[test]
    fn retrieval_matches_python_top_k_reference() {
        let artifact = TwoTowerArtifact::from_json_str(FIXTURE_ARTIFACT).unwrap();
        let retriever = TwoTowerRetriever::new(artifact);
        let expected: Value = serde_json::from_str(FIXTURE_EXPECTED).unwrap();
        let exclude = HashSet::new();
        for (uid, want_list) in expected["topKByUser"].as_object().unwrap() {
            let out = retriever.retrieve(uid, None, &exclude, 4);
            assert_eq!(out.model_readiness, ModelReadinessState::ActiveProduction);
            assert_eq!(out.embedding_source, EmbeddingSource::Precomputed);
            assert_eq!(out.candidates.len(), want_list.as_array().unwrap().len());
            for (got, want) in out.candidates.iter().zip(want_list.as_array().unwrap().iter()) {
                assert_eq!(got.song_id, want[0].as_str().unwrap(), "order must match Python");
                let want_score = want[1].as_f64().unwrap();
                assert!(
                    (got.score - want_score).abs() < 2e-4,
                    "score for {}: {} vs {}",
                    got.song_id,
                    got.score,
                    want_score
                );
            }
            for pair in out.candidates.windows(2) {
                assert!(pair[0].score >= pair[1].score);
            }
        }
    }

    #[test]
    fn cold_start_user_is_encoded_online_from_features() {
        let artifact = TwoTowerArtifact::from_json_str(FIXTURE_ARTIFACT).unwrap();
        let retriever = TwoTowerRetriever::new(artifact);
        let expected: Value = serde_json::from_str(FIXTURE_EXPECTED).unwrap();
        let probe = float_vec(&expected["probeUserFeatures"]);
        let out = retriever.retrieve("brand_new_user", Some(&probe), &HashSet::new(), 3);
        assert_eq!(out.embedding_source, EmbeddingSource::Encoded);
        assert_eq!(out.candidates.len(), 3);
        // Same probe vector as Python's encoded "probe" -> compare against manual cosine on
        // the Python-encoded probe embedding and Rust song embeddings.
        let query = retriever.encode_user(&probe).unwrap();
        let expected_probe = float_vec(&expected["userEncoded"]["probe"]);
        for (g, w) in query.iter().zip(expected_probe.iter()) {
            assert!((*g as f64 - w).abs() < 2e-4);
        }
        let top_score = out.candidates[0].score;
        let manual = retriever.score_song(&query, &out.candidates[0].song_id).unwrap();
        assert!((top_score - manual).abs() < 1e-6);

        // Unknown user with no features -> Missing, no candidates, still ActiveProduction.
        let missing = retriever.retrieve("ghost_user", None, &HashSet::new(), 3);
        assert_eq!(missing.embedding_source, EmbeddingSource::Missing);
        assert!(missing.candidates.is_empty());
        assert_eq!(missing.model_readiness, ModelReadinessState::ActiveProduction);
    }

    #[test]
    fn exclusions_similar_songs_and_k_edge_cases() {
        let artifact = TwoTowerArtifact::from_json_str(FIXTURE_ARTIFACT).unwrap();
        let retriever = TwoTowerRetriever::new(artifact);
        let expected: Value = serde_json::from_str(FIXTURE_EXPECTED).unwrap();
        let uid = "u0";
        let full = retriever.retrieve(uid, None, &HashSet::new(), 9);
        assert_eq!(full.candidates.len(), 9);
        let top_id = full.candidates[0].song_id.clone();
        let exclude: HashSet<String> = [top_id.clone()].into_iter().collect();
        let filtered = retriever.retrieve(uid, None, &exclude, 9);
        assert_eq!(filtered.candidates.len(), 8);
        assert!(filtered.candidates.iter().all(|h| h.song_id != top_id));
        assert_eq!(filtered.candidates[0].song_id, full.candidates[1].song_id);

        assert!(retriever.retrieve(uid, None, &HashSet::new(), 0).candidates.is_empty());
        assert!(retriever.similar_songs("unknown_seed", &HashSet::new(), 5).is_empty());
        let seed = "s0";
        let similar = retriever.similar_songs(seed, &HashSet::new(), 3);
        assert_eq!(similar.len(), 3);
        assert!(similar.iter().all(|h| h.song_id != seed));
        for pair in similar.windows(2) {
            assert!(pair[0].score >= pair[1].score);
        }
        let _ = expected;
    }

    #[test]
    fn awaiting_artifact_never_serves_hits_and_reports_awaiting_volume() {
        let artifact = TwoTowerArtifact::from_json_str(FIXTURE_AWAITING).unwrap();
        assert_eq!(artifact.readiness, ModelReadinessState::PipelineReadyAwaitingVolume);
        assert!(!artifact.is_servable());
        assert!(artifact.user_encoder.is_none());
        assert!(artifact.song_encoder.is_none());
        assert_eq!(artifact.dim, 128);
        assert!(artifact.song_embeddings.is_empty());

        let retriever = TwoTowerRetriever::new(artifact);
        assert_eq!(
            retriever.readiness_state(),
            ModelReadinessState::PipelineReadyAwaitingVolume
        );
        assert!(matches!(
            retriever.encode_user(&[0.1, 0.2, 0.3, 0.4]),
            Err(TwoTowerError::NotReady(ModelReadinessState::PipelineReadyAwaitingVolume))
        ));
        let out = retriever.retrieve("u0", Some(&[0.1, 0.2, 0.3, 0.4]), &HashSet::new(), 5);
        assert!(out.candidates.is_empty());
        assert_eq!(out.embedding_source, EmbeddingSource::Missing);
        assert!(out.model_version_id.is_none());
        assert!(retriever.similar_songs("s0", &HashSet::new(), 5).is_empty());
        assert_eq!(retriever.song_embedding("s0"), None);
    }

    #[test]
    fn validation_rejects_malformed_artifacts() {
        let valid: Value = serde_json::from_str(FIXTURE_ARTIFACT).unwrap();

        let mut wrong_family = valid.clone();
        wrong_family["modelFamily"] = Value::String("matrix_factorization".into());
        assert!(TwoTowerArtifact::from_json_str(&wrong_family.to_string()).is_err());

        let mut zero_dim = valid.clone();
        zero_dim["dim"] = Value::from(0);
        assert!(TwoTowerArtifact::from_json_str(&zero_dim.to_string()).is_err());

        let mut missing_encoder = valid.clone();
        missing_encoder["songEncoder"] = Value::Null;
        assert!(TwoTowerArtifact::from_json_str(&missing_encoder.to_string()).is_err());

        let mut wrong_dim = valid.clone();
        wrong_dim["dim"] = Value::from(32);
        assert!(TwoTowerArtifact::from_json_str(&wrong_dim.to_string()).is_err());

        let mut bad_activation = valid.clone();
        bad_activation["userEncoder"]["layers"][0]["activation"] = Value::String("softmax".into());
        assert!(TwoTowerArtifact::from_json_str(&bad_activation.to_string()).is_err());

        let mut non_finite = valid.clone();
        non_finite["songEncoder"]["layers"][0]["bias"][0] = Value::Null;
        assert!(TwoTowerArtifact::from_json_str(&non_finite.to_string()).is_err());

        let mut non_normalized = valid.clone();
        non_normalized["songEmbeddings"]["s0"] = serde_json::json!(vec![0.5_f64; 16]);
        assert!(TwoTowerArtifact::from_json_str(&non_normalized.to_string()).is_err());

        let mut bad_len = valid.clone();
        bad_len["songEmbeddings"]["s0"] = serde_json::json!(vec![0.25_f64; 8]);
        assert!(TwoTowerArtifact::from_json_str(&bad_len.to_string()).is_err());

        let mut awaiting_with_embeddings: Value = serde_json::from_str(FIXTURE_AWAITING).unwrap();
        awaiting_with_embeddings["songEmbeddings"] = valid["songEmbeddings"].clone();
        assert!(TwoTowerArtifact::from_json_str(&awaiting_with_embeddings.to_string()).is_err());

        assert!(TwoTowerArtifact::from_json_str("not json").is_err());
    }

    #[test]
    fn activations_match_expected_math() {
        let mut v = vec![-1.0, 0.0, 2.0];
        Activation::Relu.apply(&mut v);
        assert_eq!(v, vec![0.0, 0.0, 2.0]);

        let mut v = vec![-0.5, 0.5];
        Activation::Tanh.apply(&mut v);
        assert!((v[0] - (-0.5_f64).tanh()).abs() < 1e-12);
        assert!((v[1] - 0.5_f64.tanh()).abs() < 1e-12);

        // GELU vs closed-form values (approximation error < 1.5e-7).
        let mut v = vec![0.0, 1.0, -1.0, 3.0];
        Activation::Gelu.apply(&mut v);
        let expected = [
            0.0,
            0.5 * 1.0 * (1.0 + (std::f64::consts::FRAC_1_SQRT_2).erf_compat()),
            0.5 * -1.0 * (1.0 + (-std::f64::consts::FRAC_1_SQRT_2).erf_compat()),
            0.5 * 3.0 * (1.0 + (3.0 * std::f64::consts::FRAC_1_SQRT_2).erf_compat()),
        ];
        for (g, w) in v.iter().zip(expected.iter()) {
            assert!((g - w).abs() < 2e-6);
        }

        let mut v = vec![3.0, 4.0];
        Activation::L2Normalize.apply(&mut v);
        assert!((v[0] - 0.6).abs() < 1e-12);
        assert!((v[1] - 0.8).abs() < 1e-12);
        let mut zero = vec![0.0, 0.0];
        Activation::L2Normalize.apply(&mut zero);
        assert_eq!(zero, vec![0.0, 0.0]);
    }

    #[test]
    fn cosine_similarity_is_bounded_and_handles_degenerate_inputs() {
        assert_eq!(cosine_similarity(&[], &[]), None);
        assert_eq!(cosine_similarity(&[1.0], &[1.0, 2.0]), None);
        assert_eq!(cosine_similarity(&[0.0, 0.0], &[1.0, 0.0]), None);
        let s = cosine_similarity(&[1.0, 0.0], &[1.0, 0.0]).unwrap();
        assert!((s - 1.0).abs() < 1e-12);
        let s = cosine_similarity(&[1.0, 0.0], &[-1.0, 0.0]).unwrap();
        assert!((s + 1.0).abs() < 1e-12);
        let s = cosine_similarity(&[1.0, 0.0], &[0.0, 5.0]).unwrap();
        assert!(s.abs() < 1e-12);
    }
}

/// Small helper trait only used inside the activation unit test to avoid depending
/// on an external erf crate.
#[cfg(test)]
trait ErfCompat {
    fn erf_compat(self) -> f64;
}

#[cfg(test)]
impl ErfCompat for f64 {
    fn erf_compat(self) -> f64 {
        erf_approx(self)
    }
}
