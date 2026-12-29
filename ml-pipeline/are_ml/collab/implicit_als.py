"""Implicit-feedback ALS (Hu–Koren–Volinsky) trainer for ARE Collaborative Filtering.

Model: confidence ``c_ui = 1 + alpha * r_ui`` for positive implicit feedback ``r_ui``,
alternating least-squares updates on the weighted squared error objective. Exports factor
embeddings consumable directly by Rust ``collab.rs::FactorArtifact`` (via ``model_versions``).

The data-volume gate is enforced before any optimization: when interaction volume is below
the locked threshold, the artifact is returned with empty factor maps and
``readiness = "pipeline_ready_awaiting_volume"``.

Usage::

    py -m are_ml.collab.implicit_als --input interactions.json --output als_factors.json
"""

from __future__ import annotations

import argparse
from typing import Any, Mapping, Sequence

import numpy as np

from .common import (
    AWAITING_STATE,
    GateConfig,
    READY_STATE,
    build_factor_artifact,
    build_weight_matrix,
    evaluate_gate,
    load_interactions_json,
    write_json,
)


def fit_als(
    interactions: Sequence[Mapping[str, Any]],
    *,
    semver: str = "0.1.0",
    factors: int = 16,
    regularization: float = 0.1,
    alpha: float = 20.0,
    iterations: int = 15,
    seed: int = 42,
    gate_config: GateConfig | None = None,
) -> dict[str, Any]:
    """Trains confidence-weighted ALS and returns a JSON-serializable factor artifact."""
    if factors <= 0:
        raise ValueError("factors must be > 0")
    if regularization <= 0 or not np.isfinite(regularization):
        raise ValueError("regularization must be > 0")
    if alpha < 0 or not np.isfinite(alpha):
        raise ValueError("alpha must be >= 0")
    if iterations <= 0:
        raise ValueError("iterations must be > 0")

    gate = evaluate_gate(interactions, gate_config)
    empty_u = np.zeros((0, factors), dtype=np.float64)
    empty_i = np.zeros((0, factors), dtype=np.float64)
    hyper = {
        "factors": int(factors),
        "regularization": float(regularization),
        "alpha": float(alpha),
        "iterations": int(iterations),
        "seed": int(seed),
        "loss": "implicit_als_weighted_mse",
    }
    if not gate["ready"]:
        artifact = build_factor_artifact(
            model_family="implicit_als",
            semver=semver,
            user_ids=[],
            song_ids=[],
            user_factors=empty_u,
            item_factors=empty_i,
            gate=gate,
            hyperparameters=hyper,
        )
        artifact["trainingStats"]["skippedReason"] = "insufficient_interactions_gate"
        return artifact

    all_users, all_songs, weights = build_weight_matrix(interactions)
    r_full = np.maximum(weights, 0.0)

    # Only users / items with positive implicit feedback participate in factor training.
    active_user_mask = r_full.sum(axis=1) > 0.0
    active_song_mask = r_full.sum(axis=0) > 0.0
    users = [u for u, keep in zip(all_users, active_user_mask) if keep]
    songs = [s for s, keep in zip(all_songs, active_song_mask) if keep]
    r = r_full[np.ix_(active_user_mask, active_song_mask)]

    if r.shape[0] == 0 or r.shape[1] == 0:
        artifact = build_factor_artifact(
            model_family="implicit_als",
            semver=semver,
            user_ids=[],
            song_ids=[],
            user_factors=empty_u,
            item_factors=empty_i,
            gate={**gate, "ready": False, "state": AWAITING_STATE},
            hyperparameters=hyper,
        )
        artifact["trainingStats"]["skippedReason"] = "no_positive_interactions"
        return artifact

    n_users, n_items = r.shape
    rng = np.random.default_rng(seed)
    user_factors = rng.normal(0.0, 0.01, size=(n_users, factors))
    item_factors = rng.normal(0.0, 0.01, size=(n_items, factors))
    confidence = 1.0 + alpha * r  # c_ui = 1 + alpha * r_ui
    reg_eye = regularization * np.eye(factors, dtype=np.float64)

    for _ in range(iterations):
        yty = item_factors.T @ item_factors
        for u in range(n_users):
            idx = np.nonzero(r[u] > 0.0)[0]
            if idx.size == 0:
                continue
            yu = item_factors[idx]  # (m, d)
            cu = confidence[u, idx]
            a = yty + (yu * (cu - 1.0)[:, None]).T @ yu + reg_eye
            b = (yu * cu[:, None]).T @ r[u, idx]
            user_factors[u] = np.linalg.solve(a, b)

        xtx = user_factors.T @ user_factors
        for i in range(n_items):
            idx = np.nonzero(r[:, i] > 0.0)[0]
            if idx.size == 0:
                continue
            xi = user_factors[idx]
            ci = confidence[idx, i]
            a = xtx + (xi * (ci - 1.0)[:, None]).T @ xi + reg_eye
            b = (xi * ci[:, None]).T @ r[idx, i]
            item_factors[i] = np.linalg.solve(a, b)

    artifact = build_factor_artifact(
        model_family="implicit_als",
        semver=semver,
        user_ids=users,
        song_ids=songs,
        user_factors=user_factors,
        item_factors=item_factors,
        gate=gate,
        hyperparameters=hyper,
    )
    mask = r > 0.0
    reconstruction = user_factors @ item_factors.T
    train_rmse = float(np.sqrt(np.mean((r[mask] - reconstruction[mask]) ** 2)))
    artifact["trainingStats"]["convergence"] = {
        "iterations": int(iterations),
        "trainPositiveRmse": round(train_rmse, 6),
        "note": "training reconstruction only; not an offline test metric",
    }
    artifact["trainingStats"]["factorCount"] = {
        "users": len(users),
        "songs": len(songs),
        "dim": int(factors),
    }
    return artifact


def predict_als(
    artifact: Mapping[str, Any],
    user_id: str,
    *,
    exclude: set[str] | None = None,
    limit: int = 10,
) -> list[tuple[str, float]]:
    """Offline factor dot-product ranking for one user (excludes known/excluded songs)."""
    if artifact.get("readiness") != READY_STATE:
        return []
    user_factors = artifact.get("userFactors", {})
    item_factors = artifact.get("itemFactors", {})
    if user_id not in user_factors:
        return []
    u = np.asarray(user_factors[user_id], dtype=np.float64)
    skipped = set(exclude or ())
    scores: list[tuple[str, float]] = []
    for song_id, vec in item_factors.items():
        if song_id in skipped:
            continue
        score = float(np.dot(u, np.asarray(vec, dtype=np.float64)))
        if score > 0.0 and np.isfinite(score):
            scores.append((song_id, score))
    scores.sort(key=lambda kv: (-kv[1], kv[0]))
    return scores[: max(0, limit)]


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Train ARE Implicit ALS factor artifact")
    parser.add_argument("--input", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument("--semver", default="0.1.0")
    parser.add_argument("--factors", type=int, default=16)
    parser.add_argument("--regularization", type=float, default=0.1)
    parser.add_argument("--alpha", type=float, default=20.0)
    parser.add_argument("--iterations", type=int, default=15)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--min-interactions", type=int, default=20)
    parser.add_argument("--min-distinct-songs", type=int, default=8)
    args = parser.parse_args(argv)

    interactions = load_interactions_json(args.input)
    artifact = fit_als(
        interactions,
        semver=args.semver,
        factors=args.factors,
        regularization=args.regularization,
        alpha=args.alpha,
        iterations=args.iterations,
        seed=args.seed,
        gate_config=GateConfig(
            min_interactions_gate=args.min_interactions,
            min_distinct_songs=args.min_distinct_songs,
        ),
    )
    out = write_json(args.output, artifact)
    print(
        f"[implicit_als] readiness={artifact['readiness']} "
        f"dim={artifact['dim']} -> {out}"
    )
    return 0


if __name__ == "__main__":  # pragma: no cover
    raise SystemExit(main())
