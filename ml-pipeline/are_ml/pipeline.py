"""End-to-end ARE MLOps offline pipeline (Phase 8).

Stages
------
1. **Validate & Clean** raw interaction bundle (schema checks, catalog/user existence,
   finite timestamps, zero-weight removal, duplicate removal).
2. **Temporal Train / Validation / Test Split** grouped by whole timestamp so that
   ``max(train.occurredAt) < min(val.occurredAt) < min(test.occurredAt)`` holds strictly
   (100% leak-free boundary; ties never straddle splits).
3. **Fit Baseline Scorer** on the training split only: deterministic hybrid baseline
   (content cosine / genre affinity + item co-occurrence CF + popularity + freshness).
4. **Offline Evaluation** on the held-out test split with all 8 metrics
   (Recall@10, Precision@10, NDCG@10, MAP@10, Recall@20, Coverage, Diversity, Novelty,
   Calibration) computed by ``evaluation/metrics.py``.
5. **Registry & Gated Promotion** through ``LocalModelRegistry`` (Staging -> Canary ->
   Production with the locked quality gate: strictly better NDCG@10 & Recall@20, diversity
   drop <= 10%). Optional MLflow sync reports honestly when MLflow is unavailable.

Usage::

    py -m are_ml.pipeline --input bundle.json --output report.json \\
        [--registry registry.json] [--promote-to canary] [--baseline-metrics baseline.json] [--mlflow]
"""

from __future__ import annotations

import argparse
import json
import math
import time
from pathlib import Path
from typing import Any, Mapping, Sequence

from .collab.common import implicit_feedback_weight, write_json
from .evaluation import metrics as M
from .registry.mlflow_registry import (
    LocalModelRegistry,
    MlflowRegistryAdapter,
    evaluate_promotion,
)

SCHEMA_VERSION = 1
PIPELINE_FAMILY = "hybrid_weighted"
DEFAULT_MIN_INTERACTIONS_GATE = 20


# ---------------------------------------------------------------------------
# 1. Validate & Clean
# ---------------------------------------------------------------------------


def _field(record: Mapping[str, Any], *names: str, default: Any = None) -> Any:
    for name in names:
        if name in record:
            return record[name]
    return default


def validate_and_clean(bundle: Mapping[str, Any]) -> dict[str, Any]:
    """Validates the raw bundle and returns cleaned, normalized, sorted interactions."""
    if not isinstance(bundle, Mapping):
        raise ValueError("bundle must be a JSON object")
    songs_raw = bundle.get("songs")
    if songs_raw is None and isinstance(bundle.get("catalog"), Mapping):
        songs_raw = bundle["catalog"].get("songs")
    if not isinstance(songs_raw, Mapping) or not songs_raw:
        raise ValueError("bundle must include a non-empty 'songs' map (or catalog.songs)")
    users_raw = bundle.get("users", {})
    if users_raw is None:
        users_raw = {}
    if not isinstance(users_raw, Mapping):
        raise ValueError("'users' must be an object when provided")
    interactions_raw = bundle.get("interactions", [])
    if not isinstance(interactions_raw, list):
        raise ValueError("'interactions' must be a list")

    songs: dict[str, dict[str, Any]] = {}
    for sid, info in songs_raw.items():
        sid_s = str(sid)
        if not sid_s:
            raise ValueError("song ids must be non-empty")
        info = info if isinstance(info, Mapping) else {}
        genres = [str(g) for g in (info.get("genres") or []) if str(g)]
        embedding_raw = info.get("embedding") or []
        embedding: list[float] = []
        for v in embedding_raw:
            fv = float(v)
            if not math.isfinite(fv):
                raise ValueError(f"song '{sid_s}' embedding contains non-finite values")
            embedding.append(fv)
        release_year = info.get("releaseYear", info.get("release_year"))
        try:
            release_year_int = int(release_year) if release_year is not None else None
        except (TypeError, ValueError):
            release_year_int = None
        songs[sid_s] = {
            "artistId": str(info.get("artistId", info.get("artist_id", "")) or ""),
            "genres": genres,
            "embedding": embedding,
            "releaseYear": release_year_int,
        }
    if not any(s["embedding"] for s in songs.values()):
        # Embeddings optional; if any exists ensure consistent dimension.
        pass
    dims = {len(s["embedding"]) for s in songs.values() if s["embedding"]}
    if len(dims) > 1:
        raise ValueError(f"song embeddings have inconsistent dimensions: {sorted(dims)}")
    embedding_dim = next(iter(dims)) if dims else 0

    users: dict[str, dict[str, Any]] = {}
    for uid, info in users_raw.items():
        uid_s = str(uid)
        info = info if isinstance(info, Mapping) else {}
        prefs_raw = info.get("genrePreferences", info.get("genre_preferences", {})) or {}
        prefs: dict[str, float] = {}
        if isinstance(prefs_raw, Mapping):
            for g, w in prefs_raw.items():
                fw = float(w)
                if math.isfinite(fw) and fw > 0:
                    prefs[str(g)] = prefs.get(str(g), 0.0) + fw
        users[uid_s] = {"genrePreferences": prefs}
    check_users = bool(users)

    stats = {
        "rawInteractions": len(interactions_raw),
        "droppedMissingIds": 0,
        "droppedUnknownSong": 0,
        "droppedUnknownUser": 0,
        "droppedInvalidTimestamp": 0,
        "droppedZeroWeight": 0,
        "duplicatesDropped": 0,
        "keptInteractions": 0,
    }
    seen: set[tuple[str, str, int]] = set()
    cleaned: list[dict[str, Any]] = []
    for row in interactions_raw:
        if not isinstance(row, Mapping):
            stats["droppedMissingIds"] += 1
            continue
        uid = str(_field(row, "userId", "user_id", default="") or "")
        sid = str(_field(row, "songId", "song_id", default="") or "")
        if not uid or not sid:
            stats["droppedMissingIds"] += 1
            continue
        if sid not in songs:
            stats["droppedUnknownSong"] += 1
            continue
        if check_users and uid not in users:
            stats["droppedUnknownUser"] += 1
            continue
        ts_raw = _field(row, "occurredAt", "occurred_at", "timestamp", "lastInteractedAt", "last_interacted_at")
        try:
            ts_f = float(ts_raw)
        except (TypeError, ValueError):
            stats["droppedInvalidTimestamp"] += 1
            continue
        if not math.isfinite(ts_f) or ts_f <= 0:
            stats["droppedInvalidTimestamp"] += 1
            continue
        weight = implicit_feedback_weight(row)
        if not math.isfinite(weight) or abs(weight) <= 1e-12:
            stats["droppedZeroWeight"] += 1
            continue
        key = (uid, sid, int(ts_f))
        if key in seen:
            stats["duplicatesDropped"] += 1
            continue
        seen.add(key)
        cleaned.append(
            {
                "userId": uid,
                "songId": sid,
                "occurredAt": int(ts_f),
                "weight": float(weight),
            }
        )
    cleaned.sort(key=lambda r: (r["occurredAt"], r["userId"], r["songId"]))
    stats["keptInteractions"] = len(cleaned)
    return {
        "songs": songs,
        "users": users,
        "embeddingDim": embedding_dim,
        "interactions": cleaned,
        "stats": stats,
    }


# ---------------------------------------------------------------------------
# 2. Temporal split (strict, tie-safe)
# ---------------------------------------------------------------------------


def temporal_split(
    rows: Sequence[Mapping[str, Any]],
    *,
    train_ratio: float = 0.70,
    val_ratio: float = 0.15,
    test_ratio: float = 0.15,
) -> dict[str, Any]:
    """Splits rows by timestamp groups with strict boundary ordering."""
    if train_ratio <= 0 or val_ratio <= 0 or test_ratio <= 0:
        raise ValueError("all split ratios must be > 0")
    if abs((train_ratio + val_ratio + test_ratio) - 1.0) > 1e-9:
        raise ValueError("train_ratio + val_ratio + test_ratio must equal 1.0")
    if not rows:
        raise ValueError("cannot split an empty interaction list")

    groups: dict[int, list[Mapping[str, Any]]] = {}
    for row in rows:
        ts = int(row["occurredAt"])
        groups.setdefault(ts, []).append(row)
    timestamps = sorted(groups.keys())
    if len(timestamps) < 3:
        raise ValueError(
            f"temporal split requires at least 3 distinct timestamps, got {len(timestamps)}"
        )

    total_rows = sum(len(groups[t]) for t in timestamps)
    target_train = total_rows * train_ratio
    target_train_val = total_rows * (train_ratio + val_ratio)

    train: list[Mapping[str, Any]] = []
    val: list[Mapping[str, Any]] = []
    test: list[Mapping[str, Any]] = []
    train_rows = 0
    val_rows = 0
    m = len(timestamps)
    phase = 0  # 0 = train, 1 = val, 2 = test
    for idx, ts in enumerate(timestamps):
        group = groups[ts]
        remaining_after = m - 1 - idx
        if phase == 0:
            # Keep at least one timestamp group for val and one for test.
            if remaining_after >= 2 and (train_rows < target_train or not train):
                train.extend(group)
                train_rows += len(group)
                continue
            phase = 1
        if phase == 1:
            if remaining_after >= 1 and (val_rows < (target_train_val - target_train) or not val):
                val.extend(group)
                val_rows += len(group)
                continue
            phase = 2
        test.extend(group)

    if not train or not val or not test:
        raise ValueError(
            f"temporal split produced an empty partition (train={len(train)}, "
            f"val={len(val)}, test={len(test)})"
        )
    for name, part in (("train", train), ("val", val), ("test", test)):
        part.sort(key=lambda r: (int(r["occurredAt"]), str(r["userId"]), str(r["songId"])))

    train_max = max(int(r["occurredAt"]) for r in train)
    val_min = min(int(r["occurredAt"]) for r in val)
    val_max = max(int(r["occurredAt"]) for r in val)
    test_min = min(int(r["occurredAt"]) for r in test)
    if not (train_max < val_min and val_max < test_min):
        raise ValueError(
            "temporal leakage guard triggered: max(train) < min(val) < max(val) < min(test) violated"
        )
    return {
        "train": list(train),
        "val": list(val),
        "test": list(test),
        "stats": {
            "totalRows": total_rows,
            "trainCount": len(train),
            "valCount": len(val),
            "testCount": len(test),
            "distinctTimestamps": m,
            "trainMinTs": int(train[0]["occurredAt"]),
            "trainMaxTs": train_max,
            "valMinTs": val_min,
            "valMaxTs": val_max,
            "testMinTs": test_min,
            "testMaxTs": int(test[-1]["occurredAt"]),
            "strictlyOrdered": True,
        },
    }


# ---------------------------------------------------------------------------
# 3. Baseline scorer fit on train split
# ---------------------------------------------------------------------------


def _normalize_map(raw: Mapping[str, float]) -> dict[str, float]:
    total = sum(v for v in raw.values() if v > 0)
    if total <= 0:
        return {}
    return {k: v / total for k, v in raw.items() if v > 0}


def _cosine(a: Sequence[float], b: Sequence[float]) -> float:
    if not a or len(a) != len(b):
        return 0.0
    dot = sum(float(x) * float(y) for x, y in zip(a, b))
    na = math.sqrt(sum(float(x) * float(x) for x in a))
    nb = math.sqrt(sum(float(y) * float(y) for y in b))
    if na <= 1e-12 or nb <= 1e-12:
        return 0.0
    return dot / (na * nb)


class HybridBaselineScorer:
    """Deterministic content + item-co-occurrence + popularity + freshness baseline."""

    WEIGHTS = {"content": 0.40, "collaborative": 0.30, "popularity": 0.15, "freshness": 0.15}

    def __init__(self, songs: Mapping[str, Mapping[str, Any]], users: Mapping[str, Mapping[str, Any]]):
        self.songs = songs
        self.explicit_user_prefs = {
            uid: dict(info.get("genrePreferences", {})) for uid, info in users.items()
        }
        self.user_song_weights: dict[str, dict[str, float]] = {}
        self.item_popularity: dict[str, float] = {}
        self.user_taste_vectors: dict[str, list[float]] = {}
        self.user_genre_prefs: dict[str, dict[str, float]] = {}
        self.item_similarity: dict[tuple[str, str], float] = {}
        self.popularity_norm: dict[str, float] = {}

    def fit(self, train_rows: Sequence[Mapping[str, Any]]) -> "HybridBaselineScorer":
        for row in train_rows:
            w = float(row["weight"])
            if w <= 0.0:
                continue
            uid, sid = str(row["userId"]), str(row["songId"])
            self.user_song_weights.setdefault(uid, {})
            self.user_song_weights[uid][sid] = self.user_song_weights[uid].get(sid, 0.0) + w
            self.item_popularity[sid] = self.item_popularity.get(sid, 0.0) + w

        max_pop = max(self.item_popularity.values()) if self.item_popularity else 1.0
        self.popularity_norm = {
            sid: (self.item_popularity.get(sid, 0.0) / max_pop if max_pop > 0 else 0.0)
            for sid in self.songs
        }

        # Item-item cosine over the (user x song) positive implicit matrix.
        song_ids = sorted(self.songs.keys())
        user_ids = sorted(self.user_song_weights.keys())
        for i, a in enumerate(song_ids):
            for b in song_ids[i + 1 :]:
                dot = 0.0
                na = 0.0
                nb = 0.0
                for uid in user_ids:
                    wa = self.user_song_weights[uid].get(a, 0.0)
                    wb = self.user_song_weights[uid].get(b, 0.0)
                    dot += wa * wb
                    na += wa * wa
                    nb += wb * wb
                sim = (dot / math.sqrt(na * nb)) if na > 0 and nb > 0 else 0.0
                if sim > 0:
                    self.item_similarity[(a, b)] = sim
                    self.item_similarity[(b, a)] = sim

        # Taste vectors + genre profiles (explicit preferences override derived profile).
        for uid, song_weights in self.user_song_weights.items():
            has_all_embeddings = all(self.songs[sid]["embedding"] for sid in song_weights)
            if has_all_embeddings and song_weights:
                dim = len(next(iter(song_weights)))
                vec = [0.0] * dim
                for sid, w in song_weights.items():
                    emb = self.songs[sid]["embedding"]
                    for d in range(dim):
                        vec[d] += w * emb[d]
                self.user_taste_vectors[uid] = vec
            genre_weights: dict[str, float] = {}
            for sid, w in song_weights.items():
                for g in self.songs[sid]["genres"]:
                    genre_weights[g] = genre_weights.get(g, 0.0) + w
            derived = _normalize_map(genre_weights)
            explicit = _normalize_map(self.explicit_user_prefs.get(uid, {}))
            self.user_genre_prefs[uid] = explicit if explicit else derived
        for uid in self.explicit_user_prefs:
            if uid not in self.user_genre_prefs:
                self.user_genre_prefs[uid] = _normalize_map(self.explicit_user_prefs[uid])
        return self

    def user_genre_distribution(self, user_id: str) -> dict[str, float]:
        return dict(self.user_genre_prefs.get(user_id, {}))

    def score(self, user_id: str, song_id: str) -> float:
        song = self.songs[song_id]
        history = self.user_song_weights.get(user_id, {})
        total_w = sum(history.values())

        content = 0.0
        if history:
            if song["embedding"] and user_id in self.user_taste_vectors:
                cos = _cosine(self.user_taste_vectors[user_id], song["embedding"])
                content = max(0.0, min(1.0, (cos + 1.0) / 2.0))
            else:
                prefs = self.user_genre_prefs.get(user_id, {})
                content = sum(prefs.get(g, 0.0) for g in set(song["genres"]))

        collab = 0.0
        if total_w > 0.0:
            acc = 0.0
            for seen_sid, w in history.items():
                acc += w * self.item_similarity.get((seen_sid, song_id), 0.0)
            collab = max(0.0, min(1.0, acc / total_w))

        pop = self.popularity_norm.get(song_id, 0.0)
        release_year = song.get("releaseYear")
        freshness = 0.0
        if release_year is not None:
            freshness = max(0.0, min(1.0, (float(release_year) - 2000.0) / 25.0))

        raw = (
            self.WEIGHTS["content"] * content
            + self.WEIGHTS["collaborative"] * collab
            + self.WEIGHTS["popularity"] * pop
            + self.WEIGHTS["freshness"] * freshness
        )
        return max(0.0, min(1.0, raw))

    def rank(
        self, user_id: str, *, limit: int = 20, exclude: set[str] | None = None
    ) -> list[tuple[str, float]]:
        excluded = exclude or set()
        scored = [
            (sid, self.score(user_id, sid))
            for sid in self.songs
            if sid not in excluded
        ]
        scored.sort(key=lambda kv: (-kv[1], kv[0]))
        return scored[: max(0, limit)]


# ---------------------------------------------------------------------------
# 4. Evaluation helpers
# ---------------------------------------------------------------------------


def _genre_vectors(songs: Mapping[str, Mapping[str, Any]]) -> dict[str, list[float]]:
    genres = sorted({g for s in songs.values() for g in s.get("genres", [])})
    if not genres:
        return {}
    index = {g: i for i, g in enumerate(genres)}
    return {
        sid: [1.0 if g in s.get("genres", []) else 0.0 for g in genres]
        for sid, s in songs.items()
    }


def _preferred_item_vectors(songs: Mapping[str, Mapping[str, Any]]) -> dict[str, list[float]]:
    if any(s["embedding"] for s in songs.values()):
        vecs = {sid: list(s["embedding"]) for sid, s in songs.items() if s["embedding"]}
        # Any item missing an embedding gets a zero vector (never random noise).
        for sid in songs:
            vecs.setdefault(sid, [0.0] * len(next(iter(vecs.values()))))
        return vecs
    return _genre_vectors(songs)


def _mean(values: Sequence[float]) -> float:
    return sum(values) / len(values) if values else 0.0


def evaluate_split(
    scorer: HybridBaselineScorer,
    test_rows: Sequence[Mapping[str, Any]],
    *,
    catalog_song_ids: Sequence[str],
    embedding_dim: int = 0,
) -> dict[str, Any]:
    """Scores every test user and computes all 8 offline metrics on the held-out split."""
    catalog = [str(s) for s in catalog_song_ids]
    relevant_by_user: dict[str, set[str]] = {}
    for row in test_rows:
        if float(row["weight"]) > 0.0:
            relevant_by_user.setdefault(str(row["userId"]), set()).add(str(row["songId"]))
    all_test_users = sorted({str(r["userId"]) for r in test_rows})

    recs10: dict[str, list[str]] = {}
    recs20: dict[str, list[str]] = {}
    for uid in all_test_users:
        # Do not recommend songs the user already positively engaged with in training.
        seen_train = {sid for sid, w in scorer.user_song_weights.get(uid, {}).items() if w > 0.0}
        ranked = scorer.rank(uid, limit=20, exclude=seen_train or None)
        ids = [sid for sid, _ in ranked]
        recs10[uid] = ids[:10]
        recs20[uid] = ids[:20]

    eval_users = sorted(relevant_by_user.keys())
    if eval_users:
        recall10 = _mean([M.recall_at_k(recs10[u], relevant_by_user[u], 10) for u in eval_users])
        precision10 = _mean([M.precision_at_k(recs10[u], relevant_by_user[u], 10) for u in eval_users])
        ndcg10 = _mean([M.ndcg_at_k(recs10[u], relevant_by_user[u], 10) for u in eval_users])
        map10 = _mean([M.map_at_k(recs10[u], relevant_by_user[u], 10) for u in eval_users])
        recall20 = _mean([M.recall_at_k(recs20[u], relevant_by_user[u], 20) for u in eval_users])
    else:
        recall10 = precision10 = ndcg10 = map10 = recall20 = 0.0

    rec_lists10 = [recs10[u] for u in all_test_users]
    item_vectors = _preferred_item_vectors(scorer.songs)
    item_genres = {sid: s["genres"] for sid, s in scorer.songs.items()}
    user_genre_prefs = {u: scorer.user_genre_distribution(u) for u in all_test_users}
    total_train_pop = sum(scorer.item_popularity.values())

    coverage_val = M.coverage(rec_lists10, catalog)
    diversity_val = M.diversity(rec_lists10, item_vectors)
    novelty_val = M.novelty(rec_lists10, scorer.item_popularity, total_train_pop)
    calibration_val = M.calibration(
        rec_lists10,
        {u: user_genre_prefs.get(u, {}) for u in all_test_users},
        item_genres,
        user_ids=all_test_users,
    )

    return {
        "metrics": {
            "recallAt10": round(recall10, 6),
            "precisionAt10": round(precision10, 6),
            "ndcgAt10": round(ndcg10, 6),
            "mapAt10": round(map10, 6),
            "recallAt20": round(recall20, 6),
            "coverage": round(coverage_val, 6),
            "diversity": round(diversity_val, 6),
            "novelty": round(novelty_val, 6),
            "calibration": round(calibration_val, 6),
            "evaluatedUsers": len(eval_users),
            "totalTestUsers": len(all_test_users),
            "catalogSize": len(catalog),
            "testInteractions": sum(len(v) for v in relevant_by_user.values()),
        },
        "recommendationsTop10": {u: recs10[u] for u in sorted(recs10)},
        "embeddingDim": embedding_dim,
    }


# ---------------------------------------------------------------------------
# 5. Orchestration
# ---------------------------------------------------------------------------


def run_pipeline(
    bundle: Mapping[str, Any],
    *,
    semver: str = "0.1.0",
    registry_path: str | Path | None = None,
    baseline_metrics: Mapping[str, Any] | None = None,
    promote_to: str | None = "canary",
    use_mlflow: bool = False,
    now: int | None = None,
    artifact_uri: str = "",
    min_interactions_gate: int = DEFAULT_MIN_INTERACTIONS_GATE,
    train_ratio: float = 0.70,
    val_ratio: float = 0.15,
    test_ratio: float = 0.15,
) -> dict[str, Any]:
    """Runs the full validate -> split -> fit -> evaluate -> register/promote pipeline."""
    ts_now = int(time.time()) if now is None else int(now)
    cleaned = validate_and_clean(bundle)
    split = temporal_split(
        cleaned["interactions"],
        train_ratio=train_ratio,
        val_ratio=val_ratio,
        test_ratio=test_ratio,
    )
    scorer = HybridBaselineScorer(cleaned["songs"], cleaned["users"]).fit(split["train"])
    evaluation = evaluate_split(
        scorer,
        split["test"],
        catalog_song_ids=sorted(cleaned["songs"].keys()),
        embedding_dim=cleaned["embeddingDim"],
    )
    metrics = evaluation["metrics"]
    evaluated_users = int(metrics["evaluatedUsers"])
    gate_preview = evaluate_promotion(metrics, baseline_metrics)

    report: dict[str, Any] = {
        "schemaVersion": SCHEMA_VERSION,
        "status": "completed",
        "pipelineRunId": f"run_{PIPELINE_FAMILY}_{semver}_{ts_now}",
        "modelFamily": PIPELINE_FAMILY,
        "semver": semver,
        "trainedAt": ts_now,
        "cleaning": cleaned["stats"],
        "splits": split["stats"],
        "metrics": metrics,
        "recommendationsTop10": evaluation["recommendationsTop10"],
        "gatePreview": gate_preview,
        "scorer": {
            "name": "hybrid_baseline_v1",
            "weights": dict(scorer.WEIGHTS),
            "trainedOnSplit": "train",
            "evaluatedOnSplit": "test",
        },
        "registry": None,
        "mlflowSync": {"synced": False, "reason": "disabled"},
    }

    record: dict[str, Any] | None = None
    if registry_path is not None:
        registry = LocalModelRegistry(registry_path)
        if evaluated_users <= 0:
            report["registry"] = {
                "registered": False,
                "reason": "no_evaluated_users_in_test_split",
                "modelVersionId": None,
            }
        else:
            record = registry.register(
                PIPELINE_FAMILY,
                semver,
                metrics=metrics,
                artifact_uri=artifact_uri,
                min_interactions_gate=min_interactions_gate,
                trained_at=ts_now,
                run_id=report["pipelineRunId"],
                notes="offline temporal-split evaluation (test split)",
                metadata={
                    "splits": split["stats"],
                    "scorer": report["scorer"],
                    "evaluatedSplit": "test",
                },
            )
            registry_info: dict[str, Any] = {
                "registered": True,
                "modelVersionId": record["modelVersionId"],
                "stage": record["stage"],
                "registryPath": str(registry_path),
            }
            if promote_to in ("canary", "production"):
                steps = ["canary"] if promote_to == "canary" else ["canary", "production"]
                transitions: list[dict[str, Any]] = []
                all_ok = True
                for target in steps:
                    result = registry.try_transition(
                        PIPELINE_FAMILY,
                        semver,
                        target,
                        reason=f"offline pipeline promotion gate ({target})",
                        baseline_metrics=baseline_metrics,
                        now=ts_now,
                    )
                    transitions.append(
                        {
                            "targetStage": target,
                            "promoted": bool(result.get("promoted")),
                            "evaluation": result.get("evaluation"),
                            "error": result.get("error"),
                        }
                    )
                    if not result.get("promoted"):
                        all_ok = False
                        break
                registry_info["promotion"] = {
                    "requested": promote_to,
                    "allSucceeded": all_ok,
                    "transitions": transitions,
                }
                current = registry.get(PIPELINE_FAMILY, semver)
                registry_info["finalStage"] = current["stage"] if current else None
            else:
                registry_info["promotion"] = {"requested": None, "allSucceeded": False, "transitions": []}
                current = registry.get(PIPELINE_FAMILY, semver)
                registry_info["finalStage"] = current["stage"] if current else None
            report["registry"] = registry_info

    if use_mlflow:
        adapter = MlflowRegistryAdapter()
        if record is not None:
            report["mlflowSync"] = adapter.sync_record(
                record,
                params={"evaluatedOnSplit": "test", "pipelineRunId": report["pipelineRunId"]},
                tags={"are.pipeline": "offline_evaluation"},
            )
        else:
            report["mlflowSync"] = {
                "synced": False,
                "reason": "nothing_to_sync_no_registered_record",
            }
    return report


def load_bundle_json(path: str | Path) -> dict[str, Any]:
    payload = json.loads(Path(path).read_text(encoding="utf-8"))
    if not isinstance(payload, dict):
        raise ValueError("pipeline bundle must be a JSON object")
    return payload


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="ARE offline MLOps pipeline")
    parser.add_argument("--input", required=True, help="bundle JSON with songs/users/interactions")
    parser.add_argument("--output", required=True, help="pipeline report JSON output path")
    parser.add_argument("--registry", default=None, help="local model registry JSON path")
    parser.add_argument("--baseline-metrics", default=None, help="baseline metrics JSON for gate comparison")
    parser.add_argument("--promote-to", default="canary", choices=["none", "canary", "production"])
    parser.add_argument("--semver", default="0.1.0")
    parser.add_argument("--artifact-uri", default="")
    parser.add_argument("--min-interactions-gate", type=int, default=DEFAULT_MIN_INTERACTIONS_GATE)
    parser.add_argument("--mlflow", action="store_true", help="attempt optional MLflow sync")
    args = parser.parse_args(argv)

    baseline_metrics = None
    if args.baseline_metrics:
        baseline_metrics = json.loads(Path(args.baseline_metrics).read_text(encoding="utf-8"))
        if isinstance(baseline_metrics, dict) and "metrics" in baseline_metrics and isinstance(
            baseline_metrics["metrics"], dict
        ):
            baseline_metrics = baseline_metrics["metrics"]

    report = run_pipeline(
        load_bundle_json(args.input),
        semver=args.semver,
        registry_path=args.registry,
        baseline_metrics=baseline_metrics,
        promote_to=None if args.promote_to == "none" else args.promote_to,
        use_mlflow=bool(args.mlflow),
        artifact_uri=args.artifact_uri,
        min_interactions_gate=args.min_interactions_gate,
    )
    out = write_json(args.output, report)
    m = report["metrics"]
    print(
        f"[pipeline] users={m['evaluatedUsers']} ndcgAt10={m['ndcgAt10']} recallAt20={m['recallAt20']} "
        f"diversity={m['diversity']} gate={'pass' if report['gatePreview']['passed'] else 'reject'} -> {out}"
    )
    return 0


if __name__ == "__main__":  # pragma: no cover
    raise SystemExit(main())
