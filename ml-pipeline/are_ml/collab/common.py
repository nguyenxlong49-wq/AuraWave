"""Shared implicit-feedback weighting, data gate, matrix building and artifact helpers.

The weighting constants and gate semantics are locked 1:1 with
``rust-backend/src/are/collab.rs`` so the Rust serving path and Python trainers agree on
which interactions carry signal and when a dataset is large enough to train on.
"""

from __future__ import annotations

import json
import math
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Mapping, Sequence

import numpy as np

SCHEMA_VERSION = 1

# Locked with collab.rs
CF_WEIGHT_LIKE = 4.0
CF_WEIGHT_ADD_TO_PLAYLIST = 3.5
CF_WEIGHT_REPLAY = 3.0
CF_WEIGHT_COMPLETE = 2.2
CF_WEIGHT_PROGRESS_50 = 0.5
CF_WEIGHT_EARLY_SKIP = -1.2
CF_WEIGHT_DISLIKE = -4.5

READY_STATE = "active_production"
AWAITING_STATE = "pipeline_ready_awaiting_volume"


@dataclass(frozen=True)
class GateConfig:
    """Transparent data-volume lock. Defaults match ``CollabConfig::default()`` in Rust."""

    min_interactions_gate: int = 20
    min_distinct_songs: int = 8


def _camel(key: str) -> str:
    parts = key.split("_")
    return parts[0] + "".join(p[:1].upper() + p[1:] for p in parts[1:])


def field(record: Mapping[str, Any], key: str, default: Any = None) -> Any:
    """Read a field from either snake_case or camelCase interaction records."""
    if key in record:
        return record[key]
    camel = _camel(key)
    if camel in record:
        return record[camel]
    return default


def implicit_feedback_weight(record: Mapping[str, Any]) -> float:
    """Signed implicit feedback weight for one aggregated interaction row.

    Mirrors ``collab::implicit_feedback_weight`` in Rust. Unplayed songs are never
    represented in interaction rows and therefore can never become negative feedback.
    """
    liked = bool(field(record, "liked", False))
    disliked = bool(field(record, "disliked", False))
    playlist_adds = max(0, int(field(record, "playlist_add_count", 0) or 0))
    replays = max(0, int(field(record, "replay_count", 0) or 0))
    completes = max(0, int(field(record, "complete_count", 0) or 0))
    skips = max(0, int(field(record, "skip_count", 0) or 0))
    plays = max(0, int(field(record, "play_count", 0) or 0))
    ratio = float(field(record, "max_completion_ratio", 0.0) or 0.0)
    stored_score = float(field(record, "implicit_score", 0.0) or 0.0)

    has_detail = (
        liked
        or disliked
        or playlist_adds > 0
        or replays > 0
        or completes > 0
        or skips > 0
        or plays > 0
    )
    if not has_detail and abs(stored_score) > 1e-9:
        return stored_score

    w = 0.0
    if liked:
        w += CF_WEIGHT_LIKE
    if disliked:
        w += CF_WEIGHT_DISLIKE
    w += playlist_adds * CF_WEIGHT_ADD_TO_PLAYLIST
    w += replays * CF_WEIGHT_REPLAY
    w += completes * CF_WEIGHT_COMPLETE
    if ratio >= 0.5:
        w += CF_WEIGHT_PROGRESS_50
    w += skips * CF_WEIGHT_EARLY_SKIP
    return w


def evaluate_gate(
    interactions: Sequence[Mapping[str, Any]],
    config: GateConfig | None = None,
) -> dict[str, Any]:
    """Evaluates the transparent data-volume gate over interaction rows.

    Returns a snapshot (camelCase keys, compatible with Rust ``DataGateSnapshot``).
    """
    cfg = config or GateConfig()
    valid = [(r, implicit_feedback_weight(r)) for r in interactions]
    valid = [(r, w) for r, w in valid if math.isfinite(w)]
    interaction_count = len(valid)
    positive = sum(1 for _, w in valid if w > 0.0)
    songs = {str(field(r, "song_id", "")) for r, _ in valid if field(r, "song_id")}
    users = {str(field(r, "user_id", "")) for r, _ in valid if field(r, "user_id")}
    ready = (
        interaction_count >= cfg.min_interactions_gate
        and len(songs) >= cfg.min_distinct_songs
    )
    return {
        "ready": bool(ready),
        "state": READY_STATE if ready else AWAITING_STATE,
        "interactionCount": interaction_count,
        "positiveInteractions": positive,
        "distinctSongs": len(songs),
        "distinctUsers": len(users),
        "minInteractionsGate": cfg.min_interactions_gate,
        "minDistinctSongs": cfg.min_distinct_songs,
    }


def build_weight_matrix(
    interactions: Sequence[Mapping[str, Any]],
) -> tuple[list[str], list[str], np.ndarray]:
    """Builds a dense ``(users x songs)`` signed implicit-weight matrix.

    Rows and columns are sorted lexicographically for deterministic training and
    reproducible artifacts. Only finite, non-zero weights are written.
    """
    user_set: set[str] = set()
    song_set: set[str] = set()
    for r in interactions:
        uid = str(field(r, "user_id", "") or "")
        sid = str(field(r, "song_id", "") or "")
        if not uid or not sid:
            continue
        w = implicit_feedback_weight(r)
        if not math.isfinite(w):
            continue
        user_set.add(uid)
        song_set.add(sid)

    users = sorted(user_set)
    songs = sorted(song_set)
    user_idx = {u: i for i, u in enumerate(users)}
    song_idx = {s: j for j, s in enumerate(songs)}
    matrix = np.zeros((len(users), len(songs)), dtype=np.float64)

    for r in interactions:
        uid = str(field(r, "user_id", "") or "")
        sid = str(field(r, "song_id", "") or "")
        if uid not in user_idx or sid not in song_idx:
            continue
        w = implicit_feedback_weight(r)
        if not math.isfinite(w) or w == 0.0:
            continue
        matrix[user_idx[uid], song_idx[sid]] += w
    return users, songs, matrix


def _round_vector(vec: np.ndarray, digits: int = 6) -> list[float]:
    return [round(float(x), digits) for x in vec]


def build_factor_artifact(
    *,
    model_family: str,
    semver: str,
    user_ids: Sequence[str],
    song_ids: Sequence[str],
    user_factors: np.ndarray,
    item_factors: np.ndarray,
    gate: Mapping[str, Any],
    hyperparameters: Mapping[str, Any] | None = None,
) -> dict[str, Any]:
    """Builds the JSON factor artifact consumed by ``collab.rs`` (``FactorArtifact``).

    If the data gate is closed the model is *not* trained: factors are exported empty and
    ``readiness`` is ``pipeline_ready_awaiting_volume``. This guarantees we never serve a
    model fit on insufficient data or fabricate an artifact.
    """
    if model_family not in ("implicit_als", "bpr_mf"):
        raise ValueError(f"unsupported factor model_family: {model_family}")

    ready = bool(gate.get("ready", False))
    # ``dim`` is always the requested latent dimension (validated > 0 even when the
    # awaiting-volume artifact carries empty factor maps).
    dim = int(user_factors.shape[1]) if user_factors.ndim == 2 else (
        int(item_factors.shape[1]) if item_factors.ndim == 2 else 0
    )
    if dim <= 0:
        raise ValueError("factor dimension must be > 0")
    uf: dict[str, list[float]] = {}
    itf: dict[str, list[float]] = {}
    if ready:
        if user_factors.shape != (len(user_ids), dim) or item_factors.shape != (len(song_ids), dim):
            raise ValueError("factor matrices do not match id counts / dimension")
        if not (np.isfinite(user_factors).all() and np.isfinite(item_factors).all()):
            raise ValueError("factor matrices contain non-finite values")
        uf = {uid: _round_vector(user_factors[i]) for i, uid in enumerate(user_ids)}
        itf = {sid: _round_vector(item_factors[i]) for i, sid in enumerate(song_ids)}

    return {
        "schemaVersion": SCHEMA_VERSION,
        "modelFamily": model_family,
        "semver": semver,
        "dim": dim,
        "readiness": READY_STATE if ready else AWAITING_STATE,
        "minInteractionsGate": int(gate.get("minInteractionsGate", 0)),
        "userFactors": uf,
        "itemFactors": itf,
        "trainingStats": {
            "gate": dict(gate),
            "hyperparameters": dict(hyperparameters or {}),
            "factorCount": {"users": len(uf), "songs": len(itf), "dim": dim},
        },
    }


def write_json(path: str | Path, payload: Mapping[str, Any], *, compact: bool = False) -> Path:
    """Atomically writes a JSON artifact (UTF-8) and returns its path."""
    target = Path(path)
    target.parent.mkdir(parents=True, exist_ok=True)
    tmp = target.with_suffix(target.suffix + ".tmp")
    with tmp.open("w", encoding="utf-8", newline="\n") as fh:
        if compact:
            json.dump(payload, fh, ensure_ascii=False, separators=(",", ":"))
        else:
            json.dump(payload, fh, ensure_ascii=False, indent=2)
        fh.write("\n")
    tmp.replace(target)
    return target


def load_interactions_json(path: str | Path) -> list[dict[str, Any]]:
    """Loads interactions from a JSON file: either a list or ``{"interactions": [...]}``."""
    with Path(path).open("r", encoding="utf-8") as fh:
        payload = json.load(fh)
    if isinstance(payload, dict):
        payload = payload.get("interactions", [])
    if not isinstance(payload, list):
        raise ValueError("interactions JSON must be a list or {'interactions': [...]}")
    return payload
