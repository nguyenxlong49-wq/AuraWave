"""Deterministic offline evaluation metrics for ARE (Phase 8)."""

from __future__ import annotations

import math
from typing import Any, Iterable, Mapping, Sequence


def _top_k(recommended: Sequence[str], k: int) -> list[str]:
    if k <= 0:
        return []
    return list(recommended)[:k]


def _dedup_top_k(recommended: Sequence[str], k: int) -> list[str]:
    """Top-k list with duplicate items removed (first occurrence wins)."""
    seen: set[str] = set()
    out: list[str] = []
    for item in _top_k(recommended, k):
        if item in seen:
            continue
        seen.add(item)
        out.append(item)
    return out


def recall_at_k(recommended: Sequence[str], relevant: Iterable[str], k: int) -> float:
    """|top-k ∩ relevant| / |relevant|. Returns 0.0 when there are no relevant items."""
    rel = set(relevant)
    if not rel:
        return 0.0
    hits = sum(1 for item in _dedup_top_k(recommended, k) if item in rel)
    return hits / len(rel)


def precision_at_k(recommended: Sequence[str], relevant: Iterable[str], k: int) -> float:
    """|top-k ∩ relevant| / k. Returns 0.0 when k <= 0."""
    if k <= 0:
        return 0.0
    rel = set(relevant)
    if not rel:
        return 0.0
    hits = sum(1 for item in _dedup_top_k(recommended, k) if item in rel)
    return hits / k


def ndcg_at_k(
    recommended: Sequence[str],
    relevant: Iterable[str] | Mapping[str, float],
    k: int,
    *,
    gains: Mapping[str, float] | None = None,
) -> float:
    """Normalized DCG@K.

    ``relevant`` may be a set of ids (binary gains = 1) or a mapping id -> gain. If
    ``gains`` is given it overrides the per-item gain values.
    """
    if k <= 0:
        return 0.0
    if isinstance(relevant, Mapping):
        gain_map: dict[str, float] = {str(key): float(val) for key, val in relevant.items()}
    else:
        gain_map = {str(item): 1.0 for item in relevant}
    if gains is not None:
        gain_map = {**gain_map, **{str(key): float(val) for key, val in gains.items()}}
    positive = {item: g for item, g in gain_map.items() if g > 0.0 and math.isfinite(g)}
    if not positive:
        return 0.0
    top = _top_k(recommended, k)
    dcg = 0.0
    seen: set[str] = set()
    for rank, item in enumerate(top):
        if item in seen:
            continue
        seen.add(item)
        g = positive.get(item, 0.0)
        if g > 0.0:
            dcg += g / math.log2(rank + 2)
    ideal_gains = sorted(positive.values(), reverse=True)[:k]
    idcg = sum(g / math.log2(rank + 2) for rank, g in enumerate(ideal_gains))
    if idcg <= 0.0:
        return 0.0
    return dcg / idcg


def map_at_k(recommended: Sequence[str], relevant: Iterable[str], k: int) -> float:
    """Average precision at K (AP@K) for one user."""
    rel = set(relevant)
    if not rel or k <= 0:
        return 0.0
    hits = 0
    precision_sum = 0.0
    seen: set[str] = set()
    for rank, item in enumerate(_top_k(recommended, k), start=1):
        if item in seen:
            continue
        seen.add(item)
        if item in rel:
            hits += 1
            precision_sum += hits / rank
    denom = min(len(rel), k)
    return precision_sum / denom if denom > 0 else 0.0


def coverage(recommendations: Sequence[Sequence[str]], catalog: Iterable[str]) -> float:
    """Fraction of catalog items that appear at least once across all recommendation lists."""
    catalog_set = {str(item) for item in catalog}
    if not catalog_set:
        return 0.0
    recommended: set[str] = set()
    for rec_list in recommendations:
        recommended.update(str(item) for item in rec_list)
    return len(recommended & catalog_set) / len(catalog_set)


def _cosine(a: Sequence[float], b: Sequence[float]) -> float | None:
    if not a or len(a) != len(b):
        return None
    dot = 0.0
    na = 0.0
    nb = 0.0
    for x, y in zip(a, b):
        fx, fy = float(x), float(y)
        if not (math.isfinite(fx) and math.isfinite(fy)):
            return None
        dot += fx * fy
        na += fx * fx
        nb += fy * fy
    if na <= 1e-18 or nb <= 1e-18:
        return None
    return max(-1.0, min(1.0, dot / math.sqrt(na * nb)))


def diversity(
    recommendations: Sequence[Sequence[str]],
    item_vectors: Mapping[str, Sequence[float]],
) -> float:
    """Mean intra-list diversity ``1 - average pairwise cosine similarity``.

    Lists with fewer than two items (or items lacking vectors) contribute ``0.0``.
    Higher is more diverse.
    """
    user_scores: list[float] = []
    for rec_list in recommendations:
        items = [str(item) for item in rec_list]
        sims: list[float] = []
        for i in range(len(items)):
            for j in range(i + 1, len(items)):
                va = item_vectors.get(items[i])
                vb = item_vectors.get(items[j])
                if va is None or vb is None:
                    continue
                c = _cosine(va, vb)
                if c is not None:
                    sims.append(c)
        if not sims:
            user_scores.append(0.0)
        else:
            user_scores.append(max(0.0, 1.0 - (sum(sims) / len(sims))))
    if not user_scores:
        return 0.0
    return sum(user_scores) / len(user_scores)


def novelty(
    recommendations: Sequence[Sequence[str]],
    item_popularity: Mapping[str, float],
    total_interactions: float,
) -> float:
    """Mean self-information ``-log2(popularity / total_interactions)`` per recommended item.

    Unplayed items use a popularity floor of 1 so they receive the maximum novelty score
    instead of exploding to infinity or being treated as negative feedback.
    """
    total = float(total_interactions)
    if total <= 0.0:
        return 0.0
    info: list[float] = []
    for rec_list in recommendations:
        for item in rec_list:
            pop = max(float(item_popularity.get(str(item), 0.0)), 1.0)
            p = min(pop / total, 1.0)
            info.append(-math.log2(p))
    if not info:
        return 0.0
    return sum(info) / len(info)


def calibration(
    recommendations: Sequence[Sequence[str]],
    user_genre_preferences: Mapping[str, Mapping[str, float]] | Sequence[Mapping[str, float]],
    item_genres: Mapping[str, Iterable[str]],
    *,
    user_ids: Sequence[str] | None = None,
    smoothing: float = 1e-6,
) -> float:
    """Mean symmetric-smoothed KL divergence ``D_KL(user_genre || rec_genre)``.

    ``user_genre_preferences`` may be a mapping keyed by user id (requires ``user_ids`` to
    align ``recommendations``) or a sequence aligned positionally with ``recommendations``.
    Lower values mean the recommended lists mirror users' genre taste. Users with empty
    preferences or empty recommendation lists are skipped.
    """
    prefs_per_user: list[Mapping[str, float]]
    if isinstance(user_genre_preferences, Mapping):
        if user_ids is None:
            raise ValueError("user_ids is required when user_genre_preferences is a mapping")
        prefs_per_user = [user_genre_preferences.get(uid, {}) for uid in user_ids]
    else:
        prefs_per_user = list(user_genre_preferences)
    if len(prefs_per_user) != len(recommendations):
        raise ValueError("user_genre_preferences must align with recommendations")

    divergences: list[float] = []
    for rec_list, prefs in zip(recommendations, prefs_per_user):
        items = [str(item) for item in rec_list]
        if not items or not prefs:
            continue
        pref_weights: dict[str, float] = {}
        for genre, w in prefs.items():
            fw = float(w)
            if math.isfinite(fw) and fw > 0.0:
                pref_weights[str(genre)] = pref_weights.get(str(genre), 0.0) + fw
        pref_total = sum(pref_weights.values())
        if pref_total <= 0.0:
            continue
        rec_counts: dict[str, float] = {}
        covered_items = 0
        for item in items:
            genres = [str(g) for g in item_genres.get(item, ()) if str(g)]
            if not genres:
                continue
            covered_items += 1
            share = 1.0 / len(genres)
            for g in genres:
                rec_counts[g] = rec_counts.get(g, 0.0) + share
        if covered_items == 0:
            continue
        rec_total = sum(rec_counts.values())
        universe = sorted(set(pref_weights) | set(rec_counts))
        if not universe:
            continue
        n = len(universe)
        kl = 0.0
        for genre in universe:
            p = pref_weights.get(genre, 0.0) / pref_total
            q = rec_counts.get(genre, 0.0) / rec_total
            p_s = (p + smoothing) / (1.0 + smoothing * n)
            q_s = (q + smoothing) / (1.0 + smoothing * n)
            if p_s > 0.0:
                kl += p_s * math.log2(p_s / q_s)
        divergences.append(max(0.0, kl))
    if not divergences:
        return 0.0
    return sum(divergences) / len(divergences)


def evaluate_recommendations(
    recommendations: Mapping[str, Sequence[str]],
    relevant: Mapping[str, Iterable[str]],
    *,
    k: int = 10,
    catalog: Iterable[str] | None = None,
    item_vectors: Mapping[str, Sequence[float]] | None = None,
    item_popularity: Mapping[str, float] | None = None,
    total_interactions: float | None = None,
    user_genre_preferences: Mapping[str, Mapping[str, float]] | None = None,
    item_genres: Mapping[str, Iterable[str]] | None = None,
) -> dict[str, Any]:
    """Computes all 8 metrics over an evaluation split.

    Ranking metrics (Recall@K, Precision@K, NDCG@K, MAP@K) are averaged over users that
    have at least one relevant item in the split; users without relevant items are skipped
    (never counted as failures nor treated as negative feedback). Metadata-dependent
    metrics (Coverage, Diversity, Novelty, Calibration) are ``None`` when their inputs are
    not supplied.
    """
    user_ids = sorted(recommendations.keys())
    recall_vals: list[float] = []
    precision_vals: list[float] = []
    ndcg_vals: list[float] = []
    map_vals: list[float] = []
    scored_users = 0
    for uid in user_ids:
        rel = set(relevant.get(uid, ()))
        if not rel:
            continue
        scored_users += 1
        rec = recommendations.get(uid, [])
        recall_vals.append(recall_at_k(rec, rel, k))
        precision_vals.append(precision_at_k(rec, rel, k))
        ndcg_vals.append(ndcg_at_k(rec, rel, k))
        map_vals.append(map_at_k(rec, rel, k))

    def _mean(vals: Sequence[float]) -> float:
        return sum(vals) / len(vals) if vals else 0.0

    rec_lists = [recommendations[uid] for uid in user_ids]
    out: dict[str, Any] = {
        "k": int(k),
        "evaluatedUsers": scored_users,
        "totalUsers": len(user_ids),
        "recallAtK": _mean(recall_vals),
        "precisionAtK": _mean(precision_vals),
        "ndcgAtK": _mean(ndcg_vals),
        "mapAtK": _mean(map_vals),
        "coverage": coverage(rec_lists, catalog) if catalog is not None else None,
        "diversity": diversity(rec_lists, item_vectors) if item_vectors is not None else None,
        "novelty": novelty(rec_lists, item_popularity or {}, total_interactions or 0.0)
        if item_popularity is not None and total_interactions is not None
        else None,
        "calibration": calibration(rec_lists, user_genre_preferences, item_genres or {}, user_ids=user_ids)
        if user_genre_preferences is not None and item_genres is not None
        else None,
    }
    return out
