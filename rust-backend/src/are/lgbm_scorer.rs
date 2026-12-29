//! Phase 5 — Native Rust LightGBM JSON Decision-Tree Scorer (`LightGbmTreeScorer`).
//!
//! Parses the JSON model exported by LightGBM (`Booster.dump_model()` / `save_model("*.json")`)
//! and evaluates every tree directly in Rust with zero FFI / Python runtime dependency.
//!
//! Supported LightGBM JSON specifics:
//! - `tree_info[*].tree_structure` recursive trees (including single-leaf trees).
//! - Numerical splits (`decision_type: "<="`) and categorical splits (`decision_type: "=="`).
//! - `missing_type`: `"None"`, `"Zero"`, `"NaN"` and `default_left`.
//! - `average_output` models.
//! - Feature routing by `feature_names` (canonical snake_case names, camelCase aliases, or
//!   positional `Column_0..Column_7`), rejecting models with unknown/extra features so the
//!   hybrid ranker can fall back cleanly instead of silently mis-scoring.
//!
//! Ownership: Qwen 4.0-Max (`feat/qwen40max-are-ml-ranking-ops`).

use crate::are::contracts::CandidateSignals;
use serde_json::Value;
use std::fmt;
use std::path::Path;

/// Number of model features consumed from [`CandidateSignals`].
pub const NUM_FEATURES: usize = 8;

/// Canonical snake_case feature names in the exact order used by `signals_to_vector`.
pub const FEATURE_NAMES: [&str; NUM_FEATURES] = [
    "content_similarity",
    "collaborative_score",
    "deep_two_tower_score",
    "context_score",
    "trending_popularity",
    "verified_authority",
    "freshness_bonus",
    "novelty_bonus",
];

/// camelCase aliases matching `#[serde(rename_all = "camelCase")]` on [`CandidateSignals`].
pub const FEATURE_NAMES_CAMEL: [&str; NUM_FEATURES] = [
    "contentSimilarity",
    "collaborativeScore",
    "deepTwoTowerScore",
    "contextScore",
    "trendingPopularity",
    "verifiedAuthority",
    "freshnessBonus",
    "noveltyBonus",
];

const MAX_TREE_DEPTH: usize = 64;
const MAX_TREES: usize = 4096;

/// Extracts the canonical 8-feature vector from [`CandidateSignals`].
pub fn signals_to_vector(signals: &CandidateSignals) -> [f64; NUM_FEATURES] {
    [
        signals.content_similarity,
        signals.collaborative_score,
        signals.deep_two_tower_score,
        signals.context_score,
        signals.trending_popularity,
        signals.verified_authority,
        signals.freshness_bonus,
        signals.novelty_bonus,
    ]
}

/// Resolves a LightGBM feature name to its canonical index `0..NUM_FEATURES`.
pub fn canonical_feature_index(name: &str) -> Option<usize> {
    let trimmed = name.trim();
    if let Some(idx) = FEATURE_NAMES.iter().position(|n| *n == trimmed) {
        return Some(idx);
    }
    if let Some(idx) = FEATURE_NAMES_CAMEL.iter().position(|n| *n == trimmed) {
        return Some(idx);
    }
    if let Some(rest) = trimmed.strip_prefix("Column_") {
        if let Ok(idx) = rest.parse::<usize>() {
            if idx < NUM_FEATURES {
                return Some(idx);
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
pub enum LightGbmError {
    InvalidModel(String),
    Io(String),
}

impl fmt::Display for LightGbmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidModel(m) => write!(f, "Invalid LightGBM JSON model: {}", m),
            Self::Io(m) => write!(f, "LightGBM model I/O error: {}", m),
        }
    }
}

impl std::error::Error for LightGbmError {}

impl From<LightGbmError> for String {
    fn from(value: LightGbmError) -> Self {
        value.to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SplitDecision {
    /// `decision_type == "<="`
    NumericLe,
    /// `decision_type == "=="`
    CategoricalEq,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MissingType {
    None,
    Zero,
    NaN,
}

#[derive(Debug, Clone)]
enum TreeNode {
    Leaf {
        value: f64,
    },
    Split {
        /// Already translated to the canonical `CandidateSignals` feature index.
        feature: usize,
        threshold: f64,
        decision: SplitDecision,
        default_left: bool,
        missing_type: MissingType,
        left: Box<TreeNode>,
        right: Box<TreeNode>,
    },
}

/// Pre-parsed, thread-safe (immutable) LightGBM tree ensemble.
#[derive(Debug, Clone)]
pub struct LightGbmTreeScorer {
    trees: Vec<TreeNode>,
    average_output: bool,
    num_iterations: usize,
    objective: String,
    feature_names: Vec<String>,
}

impl LightGbmTreeScorer {
    pub fn from_file(path: &Path) -> Result<Self, LightGbmError> {
        let raw = std::fs::read_to_string(path).map_err(|e| {
            LightGbmError::Io(format!("cannot read '{}': {}", path.display(), e))
        })?;
        Self::from_json_str(&raw)
    }

    pub fn from_json_str(raw: &str) -> Result<Self, LightGbmError> {
        let root: Value = serde_json::from_str(raw)
            .map_err(|e| LightGbmError::InvalidModel(format!("JSON parse failed: {}", e)))?;
        Self::from_value(&root)
    }

    pub fn from_value(root: &Value) -> Result<Self, LightGbmError> {
        let obj = root
            .as_object()
            .ok_or_else(|| LightGbmError::InvalidModel("top-level JSON must be an object".into()))?;

        // Single-output models only (ranking / regression). Multi-class output is unsupported.
        if let Some(num_class) = obj.get("num_class").and_then(Value::as_u64) {
            if num_class != 1 {
                return Err(LightGbmError::InvalidModel(format!(
                    "num_class {} is unsupported (only single-output models)",
                    num_class
                )));
            }
        }
        if let Some(num_tree_per_iter) = obj.get("num_tree_per_iteration").and_then(Value::as_u64) {
            if num_tree_per_iter != 1 {
                return Err(LightGbmError::InvalidModel(format!(
                    "num_tree_per_iteration {} is unsupported",
                    num_tree_per_iter
                )));
            }
        }

        let feature_names: Vec<String> = obj
            .get("feature_names")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|v| v.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default();

        let mut feature_map: Vec<usize> = Vec::with_capacity(NUM_FEATURES);
        if feature_names.is_empty() {
            // Positional model: split_feature i refers directly to canonical feature i.
            let max_idx = obj
                .get("max_feature_idx")
                .and_then(Value::as_u64)
                .unwrap_or((NUM_FEATURES - 1) as u64);
            if max_idx as usize >= NUM_FEATURES {
                return Err(LightGbmError::InvalidModel(format!(
                    "max_feature_idx {} exceeds supported {} features",
                    max_idx, NUM_FEATURES
                )));
            }
            for i in 0..=max_idx as usize {
                feature_map.push(i);
            }
        } else {
            if feature_names.len() > NUM_FEATURES {
                return Err(LightGbmError::InvalidModel(format!(
                    "model has {} features, scorer supports {} signals",
                    feature_names.len(),
                    NUM_FEATURES
                )));
            }
            for (idx, name) in feature_names.iter().enumerate() {
                let canonical = canonical_feature_index(name).ok_or_else(|| {
                    LightGbmError::InvalidModel(format!(
                        "unknown feature '{}' at position {} (expected one of {:?})",
                        name, idx, FEATURE_NAMES
                    ))
                })?;
                feature_map.push(canonical);
            }
            if let Some(max_idx) = obj.get("max_feature_idx").and_then(Value::as_u64) {
                if max_idx as usize >= feature_map.len() {
                    return Err(LightGbmError::InvalidModel(format!(
                        "max_feature_idx {} out of range for {} feature names",
                        max_idx,
                        feature_map.len()
                    )));
                }
            }
        }

        let average_output = obj
            .get("average_output")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let objective = obj
            .get("objective")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();

        let tree_info = obj
            .get("tree_info")
            .and_then(Value::as_array)
            .ok_or_else(|| LightGbmError::InvalidModel("missing 'tree_info' array".into()))?;
        if tree_info.is_empty() {
            return Err(LightGbmError::InvalidModel("'tree_info' is empty".into()));
        }
        if tree_info.len() > MAX_TREES {
            return Err(LightGbmError::InvalidModel(format!(
                "{} trees exceeds safety limit {}",
                tree_info.len(),
                MAX_TREES
            )));
        }

        let mut trees = Vec::with_capacity(tree_info.len());
        for (tree_idx, info) in tree_info.iter().enumerate() {
            let structure = info.get("tree_structure").ok_or_else(|| {
                LightGbmError::InvalidModel(format!(
                    "tree {} missing 'tree_structure'",
                    tree_idx
                ))
            })?;
            let tree = parse_node(structure, &feature_map, 0).map_err(|e| match e {
                LightGbmError::InvalidModel(msg) => {
                    LightGbmError::InvalidModel(format!("tree {}: {}", tree_idx, msg))
                }
                other => other,
            })?;
            trees.push(tree);
        }

        Ok(Self {
            trees,
            average_output,
            num_iterations: tree_info.len(),
            objective,
            feature_names,
        })
    }

    pub fn num_trees(&self) -> usize {
        self.trees.len()
    }

    pub fn num_iterations(&self) -> usize {
        self.num_iterations
    }

    pub fn objective(&self) -> &str {
        &self.objective
    }

    pub fn uses_average_output(&self) -> bool {
        self.average_output
    }

    pub fn feature_names(&self) -> &[String] {
        &self.feature_names
    }

    /// Evaluates the ensemble on one candidate signal vector (raw additive margin).
    pub fn score(&self, signals: &CandidateSignals) -> f64 {
        let x = signals_to_vector(signals);
        self.score_vector(&x)
    }

    /// Evaluates the ensemble on a pre-extracted canonical 8-feature vector.
    pub fn score_vector(&self, x: &[f64; NUM_FEATURES]) -> f64 {
        let mut sum = 0.0_f64;
        for tree in &self.trees {
            sum += eval_tree(tree, x);
        }
        if self.average_output && !self.trees.is_empty() {
            sum / self.trees.len() as f64
        } else {
            sum
        }
    }

    /// Batch evaluation used by the hybrid ranker. Single pass, zero allocations.
    pub fn score_batch(&self, batch: &[CandidateSignals]) -> Vec<f64> {
        let mut out = Vec::with_capacity(batch.len());
        for signals in batch {
            out.push(self.score(signals));
        }
        out
    }
}

fn parse_node(
    node: &Value,
    feature_map: &[usize],
    depth: usize,
) -> Result<TreeNode, LightGbmError> {
    if depth > MAX_TREE_DEPTH {
        return Err(LightGbmError::InvalidModel(format!(
            "tree depth exceeds safety limit {}",
            MAX_TREE_DEPTH
        )));
    }
    let obj = node
        .as_object()
        .ok_or_else(|| LightGbmError::InvalidModel("tree node must be an object".into()))?;

    // Leaf node detection: LightGBM leaves carry `leaf_value` and no `split_feature`.
    if let Some(leaf_value) = obj.get("leaf_value") {
        let value = leaf_value
            .as_f64()
            .ok_or_else(|| LightGbmError::InvalidModel("leaf_value must be numeric".into()))?;
        if !value.is_finite() {
            return Err(LightGbmError::InvalidModel(
                "leaf_value must be finite".into(),
            ));
        }
        return Ok(TreeNode::Leaf { value });
    }

    let split_feature = obj
        .get("split_feature")
        .and_then(Value::as_u64)
        .ok_or_else(|| LightGbmError::InvalidModel("split node missing 'split_feature'".into()))?
        as usize;
    if split_feature >= feature_map.len() {
        return Err(LightGbmError::InvalidModel(format!(
            "split_feature index {} out of range for {} model features",
            split_feature,
            feature_map.len()
        )));
    }
    let canonical_feature = feature_map[split_feature];

    let threshold = obj
        .get("threshold")
        .and_then(Value::as_f64)
        .ok_or_else(|| LightGbmError::InvalidModel("split node missing numeric 'threshold'".into()))?;
    if !threshold.is_finite() {
        return Err(LightGbmError::InvalidModel(
            "threshold must be finite".into(),
        ));
    }

    let decision = match obj
        .get("decision_type")
        .and_then(Value::as_str)
        .unwrap_or("<=")
        .trim()
    {
        "<=" => SplitDecision::NumericLe,
        "==" => SplitDecision::CategoricalEq,
        other => {
            return Err(LightGbmError::InvalidModel(format!(
                "unsupported decision_type '{}'",
                other
            )))
        }
    };

    let default_left = obj
        .get("default_left")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let missing_type = match obj
        .get("missing_type")
        .and_then(Value::as_str)
        .unwrap_or("None")
    {
        "None" => MissingType::None,
        "Zero" => MissingType::Zero,
        "NaN" => MissingType::NaN,
        other => {
            return Err(LightGbmError::InvalidModel(format!(
                "unsupported missing_type '{}'",
                other
            )))
        }
    };

    let left = parse_node(
        obj.get("left_child")
            .ok_or_else(|| LightGbmError::InvalidModel("split node missing 'left_child'".into()))?,
        feature_map,
        depth + 1,
    )?;
    let right = parse_node(
        obj.get("right_child")
            .ok_or_else(|| LightGbmError::InvalidModel("split node missing 'right_child'".into()))?,
        feature_map,
        depth + 1,
    )?;

    Ok(TreeNode::Split {
        feature: canonical_feature,
        threshold,
        decision,
        default_left,
        missing_type,
        left: Box::new(left),
        right: Box::new(right),
    })
}

#[inline]
fn eval_tree(tree: &TreeNode, x: &[f64; NUM_FEATURES]) -> f64 {
    let mut current = tree;
    loop {
        match current {
            TreeNode::Leaf { value } => return *value,
            TreeNode::Split {
                feature,
                threshold,
                decision,
                default_left,
                missing_type,
                left,
                right,
            } => {
                let v = x[*feature];
                let go_left = decide(
                    v,
                    *threshold,
                    *decision,
                    *default_left,
                    *missing_type,
                );
                current = if go_left { left.as_ref() } else { right.as_ref() };
            }
        }
    }
}

#[inline]
fn decide(
    value: f64,
    threshold: f64,
    decision: SplitDecision,
    default_left: bool,
    missing_type: MissingType,
) -> bool {
    if value.is_nan() {
        return default_left;
    }
    match decision {
        SplitDecision::NumericLe => {
            if matches!(missing_type, MissingType::Zero) && value == 0.0 {
                return default_left;
            }
            value <= threshold
        }
        SplitDecision::CategoricalEq => {
            // LightGBM categorical splits compare the integer-converted value against the
            // integer category threshold; negative/out-of-range values are missing.
            if value < 0.0 || value > i32::MAX as f64 {
                return default_left;
            }
            (value as i64) == (threshold as i64)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const FIXTURE_JSON: &str =
        include_str!("../../../ml-pipeline/tests/fixtures/lightgbm_ltr_example.json");
    const EXPECTED_JSON: &str =
        include_str!("../../../ml-pipeline/tests/fixtures/lightgbm_ltr_expected.json");

    fn signals_from_row(row: &[f64]) -> CandidateSignals {
        CandidateSignals {
            content_similarity: row[0],
            collaborative_score: row[1],
            deep_two_tower_score: row[2],
            context_score: row[3],
            trending_popularity: row[4],
            verified_authority: row[5],
            freshness_bonus: row[6],
            novelty_bonus: row[7],
        }
    }

    fn single_split_model(decision: &str, default_left: bool, missing_type: &str) -> String {
        format!(
            r#"{{
              "name":"tree","version":"v4","num_class":1,"objective":"regression",
              "average_output":false,"feature_names":["Column_0","Column_1","Column_2","Column_3","Column_4","Column_5","Column_6","Column_7"],
              "max_feature_idx":7,
              "tree_info":[{{"tree_index":0,"num_leaves":2,"tree_structure":{{
                "split_index":0,"split_feature":0,"threshold":0.5,"decision_type":"{}",
                "default_left":{},"missing_type":"{}",
                "left_child":{{"leaf_index":0,"leaf_value":1.0}},
                "right_child":{{"leaf_index":1,"leaf_value":2.0}}
              }}}}]
            }}"#,
            decision,
            if default_left { "true" } else { "false" },
            missing_type
        )
    }

    #[test]
    fn scores_real_lightgbm_export_identically_to_python() {
        let scorer = LightGbmTreeScorer::from_json_str(FIXTURE_JSON).unwrap();
        assert_eq!(scorer.num_trees(), 4);
        assert_eq!(scorer.objective(), "regression");
        assert_eq!(scorer.feature_names().len(), 8);
        assert_eq!(scorer.feature_names()[0], "content_similarity");
        assert!(!scorer.uses_average_output());

        let expected: Value = serde_json::from_str(EXPECTED_JSON).unwrap();
        let queries = expected["queries"].as_array().unwrap();
        let predictions = expected["predictions"].as_array().unwrap();
        assert_eq!(queries.len(), 3);
        for (q, p) in queries.iter().zip(predictions.iter()) {
            let row: Vec<f64> = q
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            let want = p.as_f64().unwrap();
            let got = scorer.score(&signals_from_row(&row));
            assert!(
                (got - want).abs() < 1e-9,
                "Rust scorer {} != LightGBM Python prediction {}",
                got,
                want
            );
        }
    }

    #[test]
    fn missing_value_semantics_follow_lightgbm() {
        // missing_type=None: 0.0 is a real value -> 0.0 <= 0.5 -> left (1.0)
        let none = LightGbmTreeScorer::from_json_str(&single_split_model("<=", false, "None")).unwrap();
        let mut s = CandidateSignals::default();
        s.content_similarity = 0.0;
        assert_eq!(none.score(&s), 1.0);
        s.content_similarity = 0.75;
        assert_eq!(none.score(&s), 2.0);
        s.content_similarity = f64::NAN;
        assert_eq!(none.score(&s), 2.0, "NaN goes to default_left=false");

        // missing_type=Zero: 0.0 is missing -> default_left=false -> right (2.0)
        let zero = LightGbmTreeScorer::from_json_str(&single_split_model("<=", false, "Zero")).unwrap();
        s.content_similarity = 0.0;
        assert_eq!(zero.score(&s), 2.0, "Zero treated as missing -> default branch");
        s.content_similarity = 0.25;
        assert_eq!(zero.score(&s), 1.0);
        s.content_similarity = f64::NAN;
        assert_eq!(zero.score(&s), 2.0);

        // default_left=true sends NaN to the left child.
        let left_default = LightGbmTreeScorer::from_json_str(&single_split_model("<=", true, "NaN")).unwrap();
        s.content_similarity = f64::NAN;
        assert_eq!(left_default.score(&s), 1.0);
        s.content_similarity = 0.0;
        assert_eq!(left_default.score(&s), 1.0, "0.0 is real when missing_type=NaN");
    }

    #[test]
    fn categorical_splits_and_feature_name_routing_work() {
        // Model column 0 is `verified_authority` (canonical index 5).
        let json = r#"{
          "num_class":1,"objective":"lambdarank","average_output":false,
          "feature_names":["verified_authority"],
          "tree_info":[{"tree_index":0,"num_leaves":2,"tree_structure":{
            "split_index":0,"split_feature":0,"threshold":2.0,"decision_type":"==",
            "default_left":false,"missing_type":"None",
            "left_child":{"leaf_index":0,"leaf_value":10.0},
            "right_child":{"leaf_index":1,"leaf_value":-5.0}
          }}]
        }"#;
        let scorer = LightGbmTreeScorer::from_json_str(json).unwrap();
        let mut s = CandidateSignals::default();
        s.verified_authority = 2.9; // int(2.9) == int(2.0) -> left
        assert_eq!(scorer.score(&s), 10.0);
        s.verified_authority = 3.0;
        assert_eq!(scorer.score(&s), -5.0);
        s.verified_authority = -1.0; // negative categorical value -> default branch (right)
        assert_eq!(scorer.score(&s), -5.0);
    }

    #[test]
    fn rejects_incompatible_or_malformed_models_for_safe_fallback() {
        // Unknown feature name
        let unknown = r#"{"feature_names":["mystery_feature"],"tree_info":[{"tree_structure":{"leaf_value":1.0}}]}"#;
        assert!(LightGbmTreeScorer::from_json_str(unknown).is_err());

        // More than 8 features
        let too_many = r#"{"feature_names":["content_similarity","collaborative_score","deep_two_tower_score","context_score","trending_popularity","verified_authority","freshness_bonus","novelty_bonus","extra"],"tree_info":[{"tree_structure":{"leaf_value":1.0}}]}"#;
        assert!(LightGbmTreeScorer::from_json_str(too_many).is_err());

        // Multi-class model
        let multi = r#"{"num_class":3,"tree_info":[{"tree_structure":{"leaf_value":1.0}}]}"#;
        assert!(LightGbmTreeScorer::from_json_str(multi).is_err());

        // Empty trees
        let empty = r#"{"tree_info":[]}"#;
        assert!(LightGbmTreeScorer::from_json_str(empty).is_err());

        // split_feature out of range
        let out_of_range = r#"{"feature_names":["Column_0"],"tree_info":[{"tree_structure":{"split_feature":1,"threshold":0.5,"default_left":true,"left_child":{"leaf_value":1.0},"right_child":{"leaf_value":2.0}}}]}"#;
        assert!(LightGbmTreeScorer::from_json_str(out_of_range).is_err());

        // Not JSON at all
        assert!(LightGbmTreeScorer::from_json_str("not json").is_err());
    }

    #[test]
    fn average_output_models_divide_by_tree_count() {
        let json = r#"{"average_output":true,"feature_names":["Column_0"],
          "tree_info":[
            {"tree_structure":{"leaf_value":2.0}},
            {"tree_structure":{"leaf_value":4.0}}
          ]}"#;
        let scorer = LightGbmTreeScorer::from_json_str(json).unwrap();
        assert_eq!(scorer.num_trees(), 2);
        assert!((scorer.score(&CandidateSignals::default()) - 3.0).abs() < 1e-12);
    }

    fn synthetic_model_json(num_trees: usize) -> String {
        // Full binary tree of depth 5 (63 nodes) per tree, splitting circularly across features.
        fn build(depth: usize, max_depth: usize, feature: usize) -> String {
            if depth == max_depth {
                return format!("{{\"leaf_value\":{}}}", (feature as f64) * 0.01 - 0.03);
            }
            let left = build(depth + 1, max_depth, (feature + 1) % NUM_FEATURES);
            let right = build(depth + 1, max_depth, (feature + 3) % NUM_FEATURES);
            format!(
                "{{\"split_feature\":{},\"threshold\":{},\"decision_type\":\"<=\",\"default_left\":true,\"missing_type\":\"None\",\"left_child\":{},\"right_child\":{}}}",
                feature,
                0.35 + 0.04 * (depth as f64),
                left,
                right
            )
        }
        let trees: Vec<String> = (0..num_trees)
            .map(|t| {
                format!(
                    "{{\"tree_index\":{},\"tree_structure\":{}}}",
                    t,
                    build(0, 5, t % NUM_FEATURES)
                )
            })
            .collect();
        format!(
            "{{\"num_class\":1,\"objective\":\"lambdarank\",\"average_output\":false,\"feature_names\":{:?},\"tree_info\":[{}]}}",
            FEATURE_NAMES,
            trees.join(",")
        )
    }

    #[test]
    fn batch_scoring_200_candidates_stays_within_latency_budget() {
        let scorer = LightGbmTreeScorer::from_json_str(&synthetic_model_json(40)).unwrap();
        assert_eq!(scorer.num_trees(), 40);
        let batch: Vec<CandidateSignals> = (0..200)
            .map(|i| {
                let f = (i % 97) as f64 / 97.0;
                CandidateSignals {
                    content_similarity: f,
                    collaborative_score: (f * 1.7) % 1.0,
                    deep_two_tower_score: (f * 2.3) % 1.0,
                    context_score: (f * 3.1) % 1.0,
                    trending_popularity: (f * 0.9) % 1.0,
                    verified_authority: if i % 2 == 0 { 1.0 } else { 0.0 },
                    freshness_bonus: (f * 1.3) % 1.0,
                    novelty_bonus: (f * 1.1) % 1.0,
                }
            })
            .collect();

        // Warm-up
        let warm = scorer.score_batch(&batch);
        assert_eq!(warm.len(), 200);

        let start = Instant::now();
        let scored = scorer.score_batch(&batch);
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(scored.len(), 200);
        assert!(scored.iter().all(|v| v.is_finite()));

        // Production requirement is < 5ms on optimized builds. Debug builds carry ~10x
        // interpreter-like overhead, so we keep a separate, still-meaningful debug budget.
        let budget_ms = if cfg!(debug_assertions) { 60.0 } else { 5.0 };
        assert!(
            elapsed_ms < budget_ms,
            "LightGBM batch scoring took {:.3} ms (budget {:.1} ms)",
            elapsed_ms,
            budget_ms
        );
    }
}
