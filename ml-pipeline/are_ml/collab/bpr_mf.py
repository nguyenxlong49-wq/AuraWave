"""Bayesian Personalized Ranking Matrix Factorization (BPR-MF) trainer for ARE.

Learns user/item latent factors by optimizing the pairwise BPR objective with SGD over
(user, positive item, sampled negative item) triples. Only observed positive implicit
feedback forms positives; unplayed songs are sampled as negatives, never treated as
observed dislikes (Mandatory Rule: unplayed songs are never negative feedback).

Exports factor embeddings consumable by Rust ``collab.rs::FactorArtifact``.

Usage::

    py -m are_ml.collab.bpr_mf --input interactions.json --output bpr_factors.json
"""

from __future__ import annotations

import argparse
import math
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


def _sigmoid(x: float) -> float:
    if x >= 0.0:
        z = math.exp(-x)
        return 1.0 / (1.0 + z)
    z = math.exp(x)
    return z / (1.0 + z)


def fit_bpr(
    interactions: Sequence[Mapping[str, Any]],
    *,
    semver: str = "0.1.0",
    factors: int = 16,
    learning_rate: float = 0.05,
    regularization: float = 0.01,
    epochs: int = 20,
    seed: int = 42,
    gate_config: GateConfig | None = None,
) -> dict[str, Any]:
    """Trains BPR-MF and returns a JSON-serializable factor artifact."""
    if factors <= 0:
        raise ValueError("factors must be > 0")
    if learning_rate <= 0 or not np.isfinite(learning_rate):
        raise ValueError("learning_rate must be > 0 and finite")
    if regularization < 0 or not np.isfinite(regularization):
        raise ValueError("regularization must be >= 0 and finite")
    if epochs <= 0:
        raise ValueError("epochs must be > 0")

    gate = evaluate_gate(interactions, gate_config)
    empty_u = np.zeros((0, factors), dtype=np.float64)
    empty_i = np.zeros((0, factors), dtype=np.float64)
    hyper = {
        "factors": int(factors),
        "learningRate": float(learning_rate),
        "regularization": float(regularization),
        "epochs": int(epochs),
        "seed": int(seed),
        "objective": "bpr_pairwise_sgd",
    }
    if not gate["ready"]:
        artifact = build_factor_artifact(
            model_family="bpr_mf",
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
    active_user_mask = (weights > 0.0).any(axis=1)
    active_song_mask = (weights > 0.0).any(axis=0)
    users = [u for u, keep in zip(all_users, active_user_mask) if keep]
    songs = [s for s, keep in zip(all_songs, active_song_mask) if keep]
    w = weights[np.ix_(active_user_mask, active_song_mask)]

    if w.shape[0] == 0 or w.shape[1] < 2:
        # BPR needs at least one positive and one candidate negative per user.
        artifact = build_factor_artifact(
            model_family="bpr_mf",
            semver=semver,
            user_ids=[],
            song_ids=[],
            user_factors=empty_u,
            item_factors=empty_i,
            gate={**gate, "ready": False, "state": AWAITING_STATE},
            hyperparameters=hyper,
        )
        artifact["trainingStats"]["skippedReason"] = "no_trainable_positive_pairs"
        return artifact

    n_users, n_items = w.shape
    positives: list[np.ndarray] = []
    negatives: list[np.ndarray] = []
    for u in range(n_users):
        pos = np.nonzero(w[u] > 0.0)[0]
        neg = np.nonzero(w[u] == 0.0)[0]
        positives.append(pos)
        negatives.append(neg)

    rng = np.random.default_rng(seed)
    user_factors = rng.normal(0.0, 0.05, size=(n_users, factors))
    item_factors = rng.normal(0.0, 0.05, size=(n_items, factors))
    lr = float(learning_rate)
    reg = float(regularization)

    trainable_users = [u for u in range(n_users) if positives[u].size > 0 and negatives[u].size > 0]
    for _epoch in range(epochs):
        order = rng.permutation(len(trainable_users))
        for pos_idx in order:
            u = trainable_users[int(pos_idx)]
            for i in positives[u]:
                j = int(negatives[u][int(rng.integers(0, negatives[u].size))])
                xu = user_factors[u]
                yi = item_factors[i]
                yj = item_factors[j]
                x = float(np.dot(xu, yi - yj))
                coeff = 1.0 - _sigmoid(x)
                # Item updates use the pre-update user vector (standard BPR-MF SGD).
                item_factors[i] = yi + lr * (coeff * xu - reg * yi)
                item_factors[j] = yj + lr * (-coeff * xu - reg * yj)
                user_factors[u] = xu + lr * (coeff * (yi - yj) - reg * xu)

    # Deterministic diagnostic: mean pairwise BPR loss over one sampled negative per positive.
    diag_rng = np.random.default_rng(seed + 1)
    losses: list[float] = []
    for u in trainable_users:
        for i in positives[u]:
            j = int(negatives[u][int(diag_rng.integers(0, negatives[u].size))])
            x = float(np.dot(user_factors[u], item_factors[i] - item_factors[j]))
            losses.append(-math.log(max(_sigmoid(x), 1e-12)))
    mean_pair_loss = float(np.mean(losses)) if losses else float("nan")

    artifact = build_factor_artifact(
        model_family="bpr_mf",
        semver=semver,
        user_ids=users,
        song_ids=songs,
        user_factors=user_factors,
        item_factors=item_factors,
        gate=gate,
        hyperparameters=hyper,
    )
    artifact["trainingStats"]["convergence"] = {
        "epochs": int(epochs),
        "trainPairwiseBprLoss": round(mean_pair_loss, 6),
        "note": "training diagnostic only; not an offline test metric",
    }
    artifact["trainingStats"]["factorCount"] = {
        "users": len(users),
        "songs": len(songs),
        "dim": int(factors),
    }
    return artifact


def predict_bpr(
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
    parser = argparse.ArgumentParser(description="Train ARE BPR-MF factor artifact")
    parser.add_argument("--input", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument("--semver", default="0.1.0")
    parser.add_argument("--factors", type=int, default=16)
    parser.add_argument("--learning-rate", type=float, default=0.05)
    parser.add_argument("--regularization", type=float, default=0.01)
    parser.add_argument("--epochs", type=int, default=20)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--min-interactions", type=int, default=20)
    parser.add_argument("--min-distinct-songs", type=int, default=8)
    args = parser.parse_args(argv)

    interactions = load_interactions_json(args.input)
    artifact = fit_bpr(
        interactions,
        semver=args.semver,
        factors=args.factors,
        learning_rate=args.learning_rate,
        regularization=args.regularization,
        epochs=args.epochs,
        seed=args.seed,
        gate_config=GateConfig(
            min_interactions_gate=args.min_interactions,
            min_distinct_songs=args.min_distinct_songs,
        ),
    )
    out = write_json(args.output, artifact)
    print(
        f"[bpr_mf] readiness={artifact['readiness']} "
        f"dim={artifact['dim']} -> {out}"
    )
    return 0


if __name__ == "__main__":  # pragma: no cover
    raise SystemExit(main())
