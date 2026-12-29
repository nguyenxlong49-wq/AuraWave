"""LightGBM LambdaRank trainer & JSON exporter for ARE Hybrid Ranking (Phase 5).

The 8 model features are locked 1:1 with Rust ``lgbm_scorer::FEATURE_NAMES`` (the
``CandidateSignals`` camelCase fields). The trained booster is exported in LightGBM's
native ``dump_model()`` JSON format so ``rust-backend/src/are/lgbm_scorer.rs`` can parse
and evaluate every tree natively in Rust without any Python/FFI dependency at serving time.

Data-volume gate: when fewer than ``min_rows`` candidate rows or ``min_queries`` query
groups are available, no booster is fit and the artifact is emitted with
``readiness = "pipeline_ready_awaiting_volume"`` and ``lightgbmModel = null``. We never
fabricate a model or offline metric.

Usage::

    py -m are_ml.ranking.lightgbm_ltr --input queries.json --output ltr_ranker.json
"""

from __future__ import annotations

import argparse
import json
import math
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Mapping, Sequence

from ..collab.common import write_json

SCHEMA_VERSION = 1
READY_STATE = "active_production"
AWAITING_STATE = "pipeline_ready_awaiting_volume"

# Locked with rust-backend/src/are/lgbm_scorer.rs
FEATURE_NAMES: tuple[str, ...] = (
    "content_similarity",
    "collaborative_score",
    "deep_two_tower_score",
    "context_score",
    "trending_popularity",
    "verified_authority",
    "freshness_bonus",
    "novelty_bonus",
)
FEATURE_NAMES_CAMEL: tuple[str, ...] = (
    "contentSimilarity",
    "collaborativeScore",
    "deepTwoTowerScore",
    "contextScore",
    "trendingPopularity",
    "verifiedAuthority",
    "freshnessBonus",
    "noveltyBonus",
)
NUM_FEATURES = len(FEATURE_NAMES)


@dataclass(frozen=True)
class LtrGateConfig:
    """Minimum data volume required before training a LambdaRank model."""

    min_rows: int = 20
    min_queries: int = 2
    min_positive_groups: int = 2


def canonical_feature_index(name: str) -> int | None:
    """Resolves snake_case / camelCase / ``Column_i`` names to canonical indices."""
    trimmed = str(name).strip()
    if trimmed in FEATURE_NAMES:
        return FEATURE_NAMES.index(trimmed)
    if trimmed in FEATURE_NAMES_CAMEL:
        return FEATURE_NAMES_CAMEL.index(trimmed)
    if trimmed.startswith("Column_"):
        try:
            idx = int(trimmed[len("Column_"):])
        except ValueError:
            return None
        if 0 <= idx < NUM_FEATURES:
            return idx
    return None


def _coerce_row(row: Any) -> list[float]:
    if isinstance(row, Mapping):
        out: list[float] = []
        for snake, camel in zip(FEATURE_NAMES, FEATURE_NAMES_CAMEL):
            if snake in row:
                out.append(float(row[snake]))
            elif camel in row:
                out.append(float(row[camel]))
            else:
                raise ValueError(f"feature row is missing '{snake}' / '{camel}'")
        return out
    values = [float(v) for v in row]
    if len(values) != NUM_FEATURES:
        raise ValueError(f"expected {NUM_FEATURES} features, got {len(values)}")
    return values


def canonicalize_features(
    rows: Sequence[Sequence[float] | Mapping[str, float]],
    feature_names: Sequence[str] | None = None,
) -> list[list[float]]:
    """Returns rows in the canonical 8-feature order.

    If ``feature_names`` is provided, incoming rows are interpreted in that order and
    permuted to canonical order. Non-finite values are replaced with 0.0 (mirrors the
    weighted-baseline NaN handling in Rust).
    """
    if feature_names is not None:
        if len(feature_names) != NUM_FEATURES:
            raise ValueError(f"expected {NUM_FEATURES} feature names, got {len(feature_names)}")
        perm: list[int] = []
        for name in feature_names:
            idx = canonical_feature_index(name)
            if idx is None:
                raise ValueError(f"unknown feature name '{name}'")
            perm.append(idx)
        if len(set(perm)) != NUM_FEATURES:
            raise ValueError("feature names contain duplicates")
        raw_rows = [[float(v) for v in r] for r in rows]
        for r in raw_rows:
            if len(r) != NUM_FEATURES:
                raise ValueError(f"expected {NUM_FEATURES} features, got {len(r)}")
        out: list[list[float]] = []
        for r in raw_rows:
            canonical = [0.0] * NUM_FEATURES
            for incoming_idx, canonical_idx in enumerate(perm):
                canonical[canonical_idx] = r[incoming_idx]
            out.append(canonical)
    else:
        out = [_coerce_row(r) for r in rows]
    return [[v if math.isfinite(v) else 0.0 for v in r] for r in out]


def load_queries_json(path: str | Path) -> list[dict[str, Any]]:
    """Loads training queries from JSON.

    Accepted shapes:
    - ``[{"queryId": "q1", "features": [[...8] | {...}], "labels": [0, 1, 2]}, ...]``
    - ``{"featureNames": [...], "queries": [...]}`` (features in ``featureNames`` order)
    - ``{"rows": [{"queryId": ..., "features": ..., "label": ...}, ...]}``
    """
    payload = json.loads(Path(path).read_text(encoding="utf-8"))
    feature_names: Sequence[str] | None = None
    queries: list[Any]
    if isinstance(payload, list):
        queries = payload
    elif isinstance(payload, dict):
        feature_names = payload.get("featureNames")
        if "queries" in payload:
            queries = payload["queries"]
        elif "rows" in payload:
            grouped: dict[str, dict[str, list[Any]]] = {}
            order: list[str] = []
            for i, row in enumerate(payload["rows"]):
                qid = str(row.get("queryId", row.get("query_id", i)))
                if qid not in grouped:
                    grouped[qid] = {"features": [], "labels": []}
                    order.append(qid)
                grouped[qid]["features"].append(row["features"])
                grouped[qid]["labels"].append(int(row.get("label", row.get("relevance", 0))))
            queries = [{"queryId": qid, **grouped[qid]} for qid in order]
        else:
            raise ValueError("queries JSON object must contain 'queries' or 'rows'")
    else:
        raise ValueError("queries JSON must be a list or object")

    normalized: list[dict[str, Any]] = []
    for idx, q in enumerate(queries):
        if not isinstance(q, Mapping):
            raise ValueError("each query must be an object")
        features = canonicalize_features(q.get("features", []), feature_names)
        labels = [int(v) for v in q.get("labels", [])]
        if len(features) != len(labels):
            raise ValueError(f"query {idx}: features/labels length mismatch")
        if any(v < 0 for v in labels):
            raise ValueError(f"query {idx}: lambdarank labels must be >= 0")
        normalized.append(
            {
                "queryId": str(q.get("queryId", q.get("query_id", idx))),
                "features": features,
                "labels": labels,
            }
        )
    return normalized


def _evaluate_gate(queries: Sequence[Mapping[str, Any]], cfg: LtrGateConfig) -> dict[str, Any]:
    total_rows = 0
    non_empty = 0
    positive_groups = 0
    for q in queries:
        labels = q.get("labels", q.get("relevance", []))
        feats = q.get("features", [])
        n = min(len(labels), len(feats))
        if n <= 0:
            continue
        non_empty += 1
        total_rows += n
        if any(int(v) > 0 for v in labels):
            positive_groups += 1
    ready = (
        total_rows >= cfg.min_rows
        and non_empty >= cfg.min_queries
        and positive_groups >= cfg.min_positive_groups
    )
    return {
        "ready": bool(ready),
        "state": READY_STATE if ready else AWAITING_STATE,
        "totalRows": total_rows,
        "queryCount": non_empty,
        "positiveQueryGroups": positive_groups,
        "minRows": cfg.min_rows,
        "minQueries": cfg.min_queries,
        "minPositiveGroups": cfg.min_positive_groups,
    }


def _import_lightgbm() -> Any:
    try:
        import lightgbm as lgb  # type: ignore
    except Exception as exc:  # pragma: no cover - exercised on machines without lightgbm
        raise RuntimeError(
            "lightgbm is required to train the LTR ranker (pip install 'aurawave-are-ml[ranking]')"
        ) from exc
    return lgb


def fit_lightgbm_ltr(
    queries: Sequence[Mapping[str, Any]],
    *,
    semver: str = "0.1.0",
    n_estimators: int = 40,
    learning_rate: float = 0.1,
    num_leaves: int = 8,
    max_depth: int = 4,
    min_child_samples: int = 5,
    lambdarank_truncation_level: int = 10,
    seed: int = 42,
    gate_config: LtrGateConfig | None = None,
) -> dict[str, Any]:
    """Trains LightGBM LambdaRank and returns a JSON-serializable ranker artifact."""
    cfg = gate_config or LtrGateConfig()
    if n_estimators <= 0:
        raise ValueError("n_estimators must be > 0")
    if not (0.0 < learning_rate <= 1.0):
        raise ValueError("learning_rate must be in (0, 1]")
    if num_leaves < 2:
        raise ValueError("num_leaves must be >= 2")
    if max_depth < 1:
        raise ValueError("max_depth must be >= 1")

    normalized: list[dict[str, Any]] = []
    for idx, q in enumerate(queries):
        features = canonicalize_features(q.get("features", []))
        labels_raw = q.get("labels", q.get("relevance", []))
        labels = [int(v) for v in labels_raw]
        if len(features) != len(labels):
            raise ValueError(f"query {idx}: features/labels length mismatch")
        if any(v < 0 for v in labels):
            raise ValueError(f"query {idx}: lambdarank labels must be >= 0")
        normalized.append(
            {
                "queryId": str(q.get("queryId", q.get("query_id", idx))),
                "features": features,
                "labels": labels,
            }
        )

    gate = _evaluate_gate(normalized, cfg)
    hyper = {
        "objective": "lambdarank",
        "nEstimators": int(n_estimators),
        "learningRate": float(learning_rate),
        "numLeaves": int(num_leaves),
        "maxDepth": int(max_depth),
        "minChildSamples": int(min_child_samples),
        "lambdarankTruncationLevel": int(lambdarank_truncation_level),
        "seed": int(seed),
        "featureNames": list(FEATURE_NAMES),
    }
    base_artifact: dict[str, Any] = {
        "schemaVersion": SCHEMA_VERSION,
        "modelFamily": "lightgbm_ltr",
        "semver": semver,
        "readiness": READY_STATE if gate["ready"] else AWAITING_STATE,
        "featureNames": list(FEATURE_NAMES),
        "objective": "lambdarank",
        "numTrees": 0,
        "lightgbmModel": None,
        "trainingStats": {
            "gate": gate,
            "hyperparameters": hyper,
        },
    }
    if not gate["ready"]:
        base_artifact["trainingStats"]["skippedReason"] = "insufficient_ltr_data_gate"
        return base_artifact

    x_rows: list[list[float]] = []
    y_rows: list[int] = []
    group_sizes: list[int] = []
    for q in normalized:
        if not q["features"]:
            continue
        x_rows.extend(q["features"])
        y_rows.extend(q["labels"])
        group_sizes.append(len(q["features"]))

    booster = _train_booster(
        x_rows,
        y_rows,
        group_sizes,
        n_estimators=n_estimators,
        learning_rate=learning_rate,
        num_leaves=num_leaves,
        max_depth=max_depth,
        min_child_samples=min_child_samples,
        lambdarank_truncation_level=lambdarank_truncation_level,
        seed=seed,
    )
    dumped = booster.dump_model()
    if not isinstance(dumped, dict) or not dumped.get("tree_info"):
        raise RuntimeError("LightGBM dump_model() returned an empty model")
    if list(dumped.get("feature_names", [])) != list(FEATURE_NAMES):
        raise RuntimeError(
            f"unexpected exported feature_names: {dumped.get('feature_names')}"
        )

    # Training-set ranking diagnostics ONLY (never reported as held-out metrics).
    import numpy as np

    x = np.asarray(x_rows, dtype=np.float64)
    train_pred = np.asarray(booster.predict(x), dtype=np.float64)
    train_ndcg = _mean_query_ndcg(group_sizes, y_rows, train_pred, k=10)

    base_artifact["numTrees"] = len(dumped["tree_info"])
    base_artifact["objective"] = str(dumped.get("objective", "lambdarank"))
    base_artifact["lightgbmModel"] = dumped
    base_artifact["trainingStats"]["trainDiagnostics"] = {
        "note": "in-sample diagnostics only; use evaluation/metrics.py on a temporal test split for real metrics",
        "trainRows": int(len(y_rows)),
        "trainQueries": int(len(group_sizes)),
        "trainMeanNdcgAt10": round(float(train_ndcg), 6),
    }
    return base_artifact


def _train_booster(
    x_rows: Sequence[Sequence[float]],
    y_rows: Sequence[int],
    group_sizes: Sequence[int],
    *,
    n_estimators: int,
    learning_rate: float,
    num_leaves: int,
    max_depth: int,
    min_child_samples: int,
    lambdarank_truncation_level: int,
    seed: int,
) -> Any:
    """Fits a deterministic single-threaded LightGBM LambdaRank booster."""
    lgb = _import_lightgbm()
    import numpy as np

    x = np.asarray(x_rows, dtype=np.float64)
    y = np.asarray(y_rows, dtype=np.int32)
    ranker = lgb.LGBMRanker(
        objective="lambdarank",
        n_estimators=int(n_estimators),
        learning_rate=float(learning_rate),
        num_leaves=int(num_leaves),
        max_depth=int(max_depth),
        min_child_samples=int(min_child_samples),
        label_gain=[0, 1, 3, 7],
        lambdarank_truncation_level=int(lambdarank_truncation_level),
        feature_fraction=1.0,
        bagging_fraction=1.0,
        deterministic=True,
        force_col_wise=True,
        n_jobs=1,
        random_state=int(seed),
        verbose=-1,
    )
    ranker.fit(x, y, group=list(group_sizes), feature_name=list(FEATURE_NAMES))
    return ranker.booster_


def _mean_query_ndcg(group_sizes: Sequence[int], labels: Sequence[int], scores: Sequence[float], k: int = 10) -> float:
    """Simple graded NDCG@K for training diagnostics."""
    values: list[float] = []
    offset = 0
    gains = [0.0, 1.0, 3.0, 7.0]
    for size in group_sizes:
        q_labels = labels[offset : offset + size]
        q_scores = scores[offset : offset + size]
        offset += size
        order = sorted(range(size), key=lambda i: (-q_scores[i], i))[:k]
        ideal = sorted(range(size), key=lambda i: (-q_labels[i], i))[:k]
        rel = lambda lab: gains[lab] if 0 <= lab < len(gains) else float(2**lab - 1)
        dcg = sum(rel(q_labels[i]) / math.log2(rank + 2) for rank, i in enumerate(order))
        idcg = sum(rel(q_labels[i]) / math.log2(rank + 2) for rank, i in enumerate(ideal))
        values.append(dcg / idcg if idcg > 0 else 0.0)
    return sum(values) / len(values) if values else 0.0


def extract_booster_model(artifact: Mapping[str, Any]) -> dict[str, Any] | None:
    """Returns the native LightGBM ``dump_model()`` JSON from a ranker artifact, if ready."""
    if artifact.get("readiness") != READY_STATE:
        return None
    model = artifact.get("lightgbmModel")
    if not isinstance(model, Mapping) or not model.get("tree_info"):
        return None
    return dict(model)


def _walk_tree(node: Mapping[str, Any], x: Sequence[float]) -> float:
    """Pure-Python mirror of ``lgbm_scorer::eval_tree`` for offline evaluation."""
    if "leaf_value" in node:
        return float(node["leaf_value"])
    idx = int(node["split_feature"])
    threshold = float(node["threshold"])
    decision = str(node.get("decision_type", "<=")).strip()
    default_left = bool(node.get("default_left", True))
    missing_type = str(node.get("missing_type", "None"))
    value = float(x[idx]) if idx < len(x) else math.nan
    if math.isnan(value):
        go_left = default_left
    elif decision == "<=":
        if missing_type == "Zero" and value == 0.0:
            go_left = default_left
        else:
            go_left = value <= threshold
    elif decision == "==":
        if value < 0.0 or value > 2147483647:
            go_left = default_left
        else:
            go_left = int(value) == int(threshold)
    else:
        raise ValueError(f"unsupported decision_type '{decision}'")
    child = node["left_child"] if go_left else node["right_child"]
    return _walk_tree(child, x)


def evaluate_dumped_model(
    model: Mapping[str, Any],
    rows: Sequence[Sequence[float]],
    feature_names: Sequence[str] | None = None,
) -> list[float]:
    """Evaluates a LightGBM ``dump_model()`` dict in pure Python (no lightgbm needed).

    ``rows`` are in canonical 8-feature order unless ``feature_names`` describes their
    incoming order. Mirrors ``LightGbmTreeScorer::score`` in Rust.
    """
    canonical = canonicalize_features(rows, feature_names)
    names = list(model.get("feature_names") or FEATURE_NAMES)
    if len(names) > NUM_FEATURES:
        raise ValueError(f"model has {len(names)} features; scorer supports {NUM_FEATURES}")
    feature_map: list[int] = []
    for name in names:
        idx = canonical_feature_index(str(name))
        if idx is None:
            raise ValueError(f"unknown model feature '{name}'")
        feature_map.append(idx)
    trees = model.get("tree_info")
    if not isinstance(trees, list) or not trees:
        raise ValueError("model has no trees")
    average_output = bool(model.get("average_output", False))
    out: list[float] = []
    for row in canonical:
        mapped = [row[i] for i in feature_map]
        total = 0.0
        for t in trees:
            total += _walk_tree(t["tree_structure"], mapped)
        if average_output:
            total /= len(trees)
        out.append(total)
    return out


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Train ARE LightGBM LambdaRank artifact")
    parser.add_argument("--input", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument("--semver", default="0.1.0")
    parser.add_argument("--n-estimators", type=int, default=40)
    parser.add_argument("--learning-rate", type=float, default=0.1)
    parser.add_argument("--num-leaves", type=int, default=8)
    parser.add_argument("--max-depth", type=int, default=4)
    parser.add_argument("--min-child-samples", type=int, default=5)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--min-rows", type=int, default=20)
    parser.add_argument("--min-queries", type=int, default=2)
    parser.add_argument("--min-positive-groups", type=int, default=2)
    args = parser.parse_args(argv)

    queries = load_queries_json(args.input)
    artifact = fit_lightgbm_ltr(
        queries,
        semver=args.semver,
        n_estimators=args.n_estimators,
        learning_rate=args.learning_rate,
        num_leaves=args.num_leaves,
        max_depth=args.max_depth,
        min_child_samples=args.min_child_samples,
        seed=args.seed,
        gate_config=LtrGateConfig(
            min_rows=args.min_rows,
            min_queries=args.min_queries,
            min_positive_groups=args.min_positive_groups,
        ),
    )
    out = write_json(args.output, artifact)
    print(
        f"[lightgbm_ltr] readiness={artifact['readiness']} "
        f"trees={artifact['numTrees']} -> {out}"
    )
    return 0


if __name__ == "__main__":  # pragma: no cover
    raise SystemExit(main())
