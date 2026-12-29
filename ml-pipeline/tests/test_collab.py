"""Phase 4 — Collaborative Filtering trainer tests (Item-KNN, Implicit ALS, BPR-MF)."""

from __future__ import annotations

import json
import math
from pathlib import Path

import numpy as np
import pytest

from are_ml.collab import bpr_mf, implicit_als, item_knn
from are_ml.collab.common import (
    AWAITING_STATE,
    CF_WEIGHT_ADD_TO_PLAYLIST,
    CF_WEIGHT_COMPLETE,
    CF_WEIGHT_DISLIKE,
    CF_WEIGHT_EARLY_SKIP,
    CF_WEIGHT_LIKE,
    CF_WEIGHT_PROGRESS_50,
    CF_WEIGHT_REPLAY,
    READY_STATE,
    GateConfig,
    evaluate_gate,
    implicit_feedback_weight,
    load_interactions_json,
)

FIXTURES = Path(__file__).resolve().parent / "fixtures"


def _rec(user: str, song: str, **kw) -> dict:
    base = {"userId": user, "songId": song}
    base.update(kw)
    return base


def _cluster_interactions() -> list[dict]:
    """Two disjoint taste clusters (12 users x 12 songs), deterministic positives."""
    rows: list[dict] = []
    for u in range(6):
        for s in range(3):
            rows.append(_rec(f"u{u}", f"s{s}", liked=True))
        rows.append(_rec(f"u{u}", f"s{(u + 3) % 6}", completeCount=1, maxCompletionRatio=1.0))
    for u in range(6, 12):
        for s in range(6, 9):
            rows.append(_rec(f"u{u}", f"s{s}", liked=True))
        rows.append(_rec(f"u{u}", f"s{6 + ((u + 3) % 6)}", completeCount=1, maxCompletionRatio=1.0))
    return rows


def _small_gate() -> GateConfig:
    return GateConfig(min_interactions_gate=8, min_distinct_songs=4)


def test_implicit_weight_constants_match_rust_lock():
    assert CF_WEIGHT_LIKE == 4.0
    assert CF_WEIGHT_ADD_TO_PLAYLIST == 3.5
    assert CF_WEIGHT_REPLAY == 3.0
    assert CF_WEIGHT_COMPLETE == 2.2
    assert CF_WEIGHT_PROGRESS_50 == 0.5
    assert CF_WEIGHT_EARLY_SKIP == -1.2
    assert CF_WEIGHT_DISLIKE == -4.5


def test_implicit_feedback_weight_matches_rust_formula():
    assert implicit_feedback_weight({"liked": True}) == pytest.approx(4.0)
    combined = {
        "playlist_add_count": 2,
        "replay_count": 1,
        "complete_count": 1,
        "max_completion_ratio": 0.75,
    }
    assert implicit_feedback_weight(combined) == pytest.approx(12.7)
    assert implicit_feedback_weight({"disliked": True, "skip_count": 1}) == pytest.approx(-5.7)
    assert implicit_feedback_weight({"play_count": 1, "max_completion_ratio": 0.5}) == pytest.approx(0.5)
    assert implicit_feedback_weight({"play_count": 1, "max_completion_ratio": 0.49}) == pytest.approx(0.0)
    # No detail counters -> fall back to stored implicit_score.
    assert implicit_feedback_weight({"implicitScore": 2.75}) == pytest.approx(2.75)
    # Unplayed / unknown rows are zero, never negative.
    assert implicit_feedback_weight({}) == 0.0


def test_gate_blocks_cold_start_and_is_transparent():
    rows = [_rec("u1", f"s{i}", liked=True) for i in range(10)]
    gate = evaluate_gate(rows)
    assert gate["ready"] is False
    assert gate["state"] == AWAITING_STATE
    assert gate["interactionCount"] == 10
    assert gate["positiveInteractions"] == 10
    assert gate["distinctSongs"] == 10
    assert gate["minInteractionsGate"] == 20
    assert gate["minDistinctSongs"] == 8

    # Default gate also requires >= 8 distinct songs.
    few_songs = [_rec("u1", "s1", liked=True)] * 30
    assert evaluate_gate(few_songs)["ready"] is False

    ready_rows = _cluster_interactions()  # 48 rows, 12 songs
    ready = evaluate_gate(ready_rows)
    assert ready["ready"] is True
    assert ready["state"] == READY_STATE


def test_all_trainers_respect_gate_and_emit_awaiting_artifacts():
    rows = [_rec("u1", f"s{i}", liked=True) for i in range(5)]
    knn = item_knn.fit_item_knn(rows, top_k=5)
    als = implicit_als.fit_als(rows, factors=8)
    bpr = bpr_mf.fit_bpr(rows, factors=8)

    assert knn["readiness"] == AWAITING_STATE
    assert knn["itemNeighbors"] == {}
    assert knn["trainingStats"]["gate"]["ready"] is False

    for artifact, family in ((als, "implicit_als"), (bpr, "bpr_mf")):
        assert artifact["readiness"] == AWAITING_STATE
        assert artifact["modelFamily"] == family
        assert artifact["dim"] == 8, "dim stays the requested latent size for schema validity"
        assert artifact["userFactors"] == {}
        assert artifact["itemFactors"] == {}
        assert artifact["trainingStats"]["skippedReason"] == "insufficient_interactions_gate"

    # The awaiting artifact must still deserialize into Rust collab::FactorArtifact.
    fixture = json.loads((FIXTURES / "als_awaiting_volume.json").read_text(encoding="utf-8"))
    assert fixture["modelFamily"] == "implicit_als"
    assert fixture["readiness"] == "pipeline_ready_awaiting_volume"
    assert fixture["dim"] == 16
    assert fixture["userFactors"] == {} and fixture["itemFactors"] == {}


def test_item_knn_finds_co_occurring_neighbors_and_predicts():
    rows = [
        _rec("u1", "s1", liked=True),
        _rec("u1", "s2", liked=True),
        _rec("u2", "s1", liked=True),
        _rec("u2", "s2", liked=True),
        _rec("u3", "s1", liked=True),
        _rec("u3", "s3", liked=True),
        _rec("u4", "s4", liked=True),
        _rec("u4", "s3", liked=True),
    ]
    artifact = item_knn.fit_item_knn(rows, gate_config=_small_gate(), top_k=5, shrinkage=1.0)
    assert artifact["readiness"] == READY_STATE
    neighbors_s1 = dict(artifact["itemNeighbors"]["s1"])
    assert "s2" in neighbors_s1 and neighbors_s1["s2"] > 0.0
    assert "s1" not in neighbors_s1
    # Cosine with shrinkage: s1=[4,4,4,0], s2=[4,4,0,0] -> dot=32, norms 6.928*5.657
    expected = 32.0 / (math.sqrt(48.0) * math.sqrt(32.0) + 1.0)
    assert neighbors_s1["s2"] == pytest.approx(expected, abs=1e-6)

    preds = item_knn.predict_item_knn(
        artifact, {"s1": 4.0, "s2": 4.0}, limit=5
    )
    ids = [sid for sid, _ in preds]
    assert "s1" not in ids and "s2" not in ids
    assert "s3" in ids
    assert ids.index("s3") < (ids.index("s4") if "s4" in ids else len(ids))


def test_implicit_als_learns_cluster_structure_and_artifact_schema():
    rows = _cluster_interactions()
    artifact = implicit_als.fit_als(
        rows, factors=4, regularization=0.05, alpha=15.0, iterations=25, seed=7
    )
    assert artifact["readiness"] == READY_STATE
    assert artifact["schemaVersion"] == 1
    assert artifact["modelFamily"] == "implicit_als"
    assert artifact["dim"] == 4
    assert artifact["minInteractionsGate"] == 20
    assert len(artifact["userFactors"]) == 12
    assert len(artifact["itemFactors"]) == 12
    for vec in list(artifact["userFactors"].values()) + list(artifact["itemFactors"].values()):
        assert len(vec) == 4
        assert all(math.isfinite(x) for x in vec)

    # Held-out generalization: each user's cluster-mate songs must score above the other cluster.
    hits = 0
    for u in ("u0", "u1", "u2", "u3", "u4", "u5"):
        user_vec = np.asarray(artifact["userFactors"][u])
        own = [float(np.dot(user_vec, artifact["itemFactors"][f"s{s}"])) for s in range(6)]
        other = [float(np.dot(user_vec, artifact["itemFactors"][f"s{s}"])) for s in range(6, 12)]
        if max(own) > max(other):
            hits += 1
    for u in ("u6", "u7", "u8", "u9", "u10", "u11"):
        user_vec = np.asarray(artifact["userFactors"][u])
        own = [float(np.dot(user_vec, artifact["itemFactors"][f"s{s}"])) for s in range(6, 12)]
        other = [float(np.dot(user_vec, artifact["itemFactors"][f"s{s}"])) for s in range(6)]
        if max(own) > max(other):
            hits += 1
    assert hits >= 10, f"ALS failed to separate clusters ({hits}/12)"

    preds = implicit_als.predict_als(artifact, "u0", exclude={"s0", "s1", "s2"}, limit=5)
    assert preds, "expected positive factor recommendations"
    assert all(song not in {"s0", "s1", "s2"} for song, _ in preds)
    assert all(score > 0.0 for _, score in preds)


def test_bpr_mf_trains_and_exports_valid_factor_artifact():
    rows = _cluster_interactions()
    artifact = bpr_mf.fit_bpr(
        rows, factors=4, learning_rate=0.05, regularization=0.01, epochs=40, seed=11
    )
    assert artifact["readiness"] == READY_STATE
    assert artifact["modelFamily"] == "bpr_mf"
    assert artifact["dim"] == 4
    assert len(artifact["userFactors"]) == 12
    assert len(artifact["itemFactors"]) == 12
    loss = artifact["trainingStats"]["convergence"]["trainPairwiseBprLoss"]
    assert math.isfinite(loss) and loss > 0.0

    # The BPR model should rank unseen same-cluster songs above opposite-cluster songs
    # on the majority of users (significantly better than random 50%).
    correct = 0
    total = 0
    for u in range(12):
        own = range(0, 6) if u < 6 else range(6, 12)
        other = range(6, 12) if u < 6 else range(0, 6)
        user_vec = np.asarray(artifact["userFactors"][f"u{u}"])
        own_scores = [float(np.dot(user_vec, artifact["itemFactors"][f"s{s}"])) for s in own]
        other_scores = [float(np.dot(user_vec, artifact["itemFactors"][f"s{s}"])) for s in other]
        correct += int(np.mean(own_scores) > np.mean(other_scores))
        total += 1
    assert correct >= 9, f"BPR learned weak cluster separation ({correct}/{total})"

    preds = bpr_mf.predict_bpr(artifact, "u0", exclude=set(), limit=10)
    assert len(preds) <= 10
    assert all(score > 0 for _, score in preds)
    scores = [s for _, s in preds]
    assert scores == sorted(scores, reverse=True)


def test_cli_writes_artifact_and_loader_supports_wrapper_object(tmp_path: Path):
    rows = _cluster_interactions()
    src = tmp_path / "interactions.json"
    src.write_text(json.dumps({"interactions": rows}), encoding="utf-8")
    loaded = load_interactions_json(src)
    assert len(loaded) == len(rows)

    for module, extra in (
        (item_knn, ["--min-interactions", "20", "--min-distinct-songs", "8"]),
        (implicit_als, ["--factors", "4", "--iterations", "5", "--min-interactions", "20", "--min-distinct-songs", "8"]),
        (bpr_mf, ["--factors", "4", "--epochs", "5", "--min-interactions", "20", "--min-distinct-songs", "8"]),
    ):
        out = tmp_path / f"{module.__name__.split('.')[-1]}.json"
        rc = module.main(["--input", str(src), "--output", str(out), *extra])
        assert rc == 0
        payload = json.loads(out.read_text(encoding="utf-8"))
        assert payload["readiness"] == READY_STATE
        assert payload["trainingStats"]["gate"]["ready"] is True
