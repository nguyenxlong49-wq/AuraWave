"""Item-based KNN trainer over weighted implicit feedback.

Computes shrunk cosine item-item similarities from the signed implicit feedback matrix,
exports a JSON artifact with top-K neighbors per item, and exposes an offline predictor
used by the MLOps evaluation pipeline. The Rust serving path computes the same cosine
similarity online from ``user_song_interactions`` (see ``collab.rs``).

Usage::

    py -m are_ml.collab.item_knn --input interactions.json --output item_knn.json
"""

from __future__ import annotations

import argparse
from pathlib import Path
from typing import Any, Mapping, Sequence

import numpy as np

from .common import (
    AWAITING_STATE,
    GateConfig,
    SCHEMA_VERSION,
    READY_STATE,
    build_weight_matrix,
    evaluate_gate,
    load_interactions_json,
    write_json,
)

MIN_SIMILARITY = 1e-4


def fit_item_knn(
    interactions: Sequence[Mapping[str, Any]],
    *,
    semver: str = "0.1.0",
    gate_config: GateConfig | None = None,
    top_k: int = 50,
    shrinkage: float = 5.0,
    min_similarity: float = MIN_SIMILARITY,
) -> dict[str, Any]:
    """Fits item-item shrunk cosine similarities and returns a JSON-serializable artifact.

    Data-volume gate: when the interaction count or catalog diversity is below the locked
    thresholds, no similarity table is produced and ``readiness`` is reported as
    ``pipeline_ready_awaiting_volume``.
    """
    if top_k <= 0:
        raise ValueError("top_k must be > 0")
    if shrinkage < 0 or not np.isfinite(shrinkage):
        raise ValueError("shrinkage must be finite and >= 0")

    gate = evaluate_gate(interactions, gate_config)
    base: dict[str, Any] = {
        "schemaVersion": SCHEMA_VERSION,
        "modelFamily": "item_knn",
        "semver": semver,
        "dim": 0,
        "readiness": AWAITING_STATE,
        "minInteractionsGate": gate["minInteractionsGate"],
        "itemNeighbors": {},
        "trainingStats": {
            "gate": gate,
            "hyperparameters": {
                "topK": int(top_k),
                "shrinkage": float(shrinkage),
                "minSimilarity": float(min_similarity),
            },
            "itemCount": 0,
            "userCount": 0,
        },
    }
    if not gate["ready"]:
        return base

    users, songs, weights = build_weight_matrix(interactions)
    if not songs:
        return base

    # Gram matrix over items: G[i, j] = sum_u w[u, i] * w[u, j]
    gram = weights.T @ weights
    norms = np.sqrt(np.sum(weights * weights, axis=0))
    denom = np.outer(norms, norms) + float(shrinkage)
    sim = np.divide(gram, denom, out=np.zeros_like(gram), where=denom > 0.0)
    np.fill_diagonal(sim, 0.0)
    sim[sim < min_similarity] = 0.0
    sim[~np.isfinite(sim)] = 0.0

    neighbors: dict[str, list[list[Any]]] = {}
    for i, song_id in enumerate(songs):
        row = sim[i]
        candidate_idx = np.nonzero(row > 0.0)[0]
        if candidate_idx.size == 0:
            neighbors[song_id] = []
            continue
        # Sort by similarity desc, then song id asc for deterministic artifacts.
        ranked = sorted(
            candidate_idx.tolist(),
            key=lambda j: (-float(row[j]), songs[j]),
        )[:top_k]
        neighbors[song_id] = [[songs[j], round(float(row[j]), 6)] for j in ranked]

    base.update(
        {
            "readiness": READY_STATE,
            "itemNeighbors": neighbors,
            "trainingStats": {
                "gate": gate,
                "hyperparameters": {
                    "topK": int(top_k),
                    "shrinkage": float(shrinkage),
                    "minSimilarity": float(min_similarity),
                },
                "itemCount": len(songs),
                "userCount": len(users),
                "nonzeroSimilarityPairs": int(np.count_nonzero(sim)),
            },
        }
    )
    return base


def predict_item_knn(
    artifact: Mapping[str, Any],
    user_weights: Mapping[str, float],
    *,
    exclude: set[str] | None = None,
    limit: int = 10,
) -> list[tuple[str, float]]:
    """Offline Item-KNN prediction: weighted sum of neighbor similarities.

    ``user_weights`` maps song_id -> signed implicit weight for one user. Known / excluded
    items never appear in the output. Returns items sorted by score desc then song_id asc.
    """
    if artifact.get("readiness") != READY_STATE:
        return []
    if limit <= 0:
        return []
    neighbors: Mapping[str, Sequence[Sequence[Any]]] = artifact.get("itemNeighbors", {})
    skipped = set(user_weights.keys()) | set(exclude or ())
    scores: dict[str, float] = {}
    for seed_song, seed_weight in sorted(user_weights.items()):
        if seed_weight <= 0.0:
            continue
        for entry in neighbors.get(seed_song, ()):  # type: ignore[arg-type]
            candidate, similarity = str(entry[0]), float(entry[1])
            if candidate in skipped or similarity <= 0.0:
                continue
            scores[candidate] = scores.get(candidate, 0.0) + similarity * float(seed_weight)
    ranked = sorted(scores.items(), key=lambda kv: (-kv[1], kv[0]))
    return ranked[:limit]


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Train ARE Item-KNN CF artifact")
    parser.add_argument("--input", required=True, help="Interactions JSON (list or {interactions})")
    parser.add_argument("--output", required=True, help="Output artifact JSON path")
    parser.add_argument("--semver", default="0.1.0")
    parser.add_argument("--top-k", type=int, default=50)
    parser.add_argument("--shrinkage", type=float, default=5.0)
    parser.add_argument("--min-interactions", type=int, default=20)
    parser.add_argument("--min-distinct-songs", type=int, default=8)
    args = parser.parse_args(argv)

    interactions = load_interactions_json(args.input)
    artifact = fit_item_knn(
        interactions,
        semver=args.semver,
        gate_config=GateConfig(
            min_interactions_gate=args.min_interactions,
            min_distinct_songs=args.min_distinct_songs,
        ),
        top_k=args.top_k,
        shrinkage=args.shrinkage,
    )
    out = write_json(args.output, artifact)
    stats = artifact["trainingStats"]
    print(
        f"[item_knn] readiness={artifact['readiness']} "
        f"items={stats.get('itemCount', 0)} users={stats.get('userCount', 0)} -> {out}"
    )
    return 0


if __name__ == "__main__":  # pragma: no cover
    raise SystemExit(main())
