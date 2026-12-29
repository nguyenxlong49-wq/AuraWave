"""Phase 8 — Offline metrics, model registry lifecycle, MLflow adapter & pipeline tests."""

from __future__ import annotations

import json
import math
from pathlib import Path

import pytest

from are_ml import pipeline
from are_ml.evaluation import metrics as M
from are_ml.registry.mlflow_registry import (
    ALLOWED_FAMILIES,
    LocalModelRegistry,
    MlflowRegistryAdapter,
    PromotionPolicy,
    PromotionRejected,
    evaluate_promotion,
)
from are_ml.registry.mlflow_registry import invalid_transition_error


# ---------------------------------------------------------------------------
# 8 offline metrics
# ---------------------------------------------------------------------------


def test_ranking_metrics_match_hand_computed_values():
    rec = ["a", "b", "c", "d"]
    rel = {"a", "c", "e"}
    assert M.recall_at_k(rec, rel, 2) == pytest.approx(1 / 3)
    assert M.precision_at_k(rec, rel, 2) == pytest.approx(1 / 2)
    assert M.map_at_k(rec, rel, 2) == pytest.approx(0.5)
    expected_dcg2 = 1 / math.log2(2)
    expected_idcg2 = 1 / math.log2(2) + 1 / math.log2(3)
    assert M.ndcg_at_k(rec, rel, 2) == pytest.approx(expected_dcg2 / expected_idcg2)

    assert M.recall_at_k(rec, rel, 4) == pytest.approx(2 / 3)
    assert M.precision_at_k(rec, rel, 4) == pytest.approx(2 / 4)
    # AP@4 = (1/1 + 2/3) / min(|relevant|=3, 4).
    assert M.map_at_k(rec, rel, 4) == pytest.approx((1 + 2 / 3) / 3)
    dcg4 = 1 + 1 / math.log2(4)
    idcg4 = 1 + 1 / math.log2(3) + 1 / math.log2(4)
    assert M.ndcg_at_k(rec, rel, 4) == pytest.approx(dcg4 / idcg4)

    # Graded relevance (gains mapping) -> NDCG reflects graded gain.
    gains = {"a": 3.0, "c": 1.0}
    dcg = 3.0 / math.log2(2)
    idcg = 3.0 / math.log2(2) + 1.0 / math.log2(3)
    assert M.ndcg_at_k(rec, gains, 2) == pytest.approx(dcg / idcg)
    # Binary set with explicit gains override.
    assert M.ndcg_at_k(rec, {"a", "c"}, 2, gains={"a": 3.0, "c": 1.0}) == pytest.approx(dcg / idcg)

    # Edge cases.
    assert M.recall_at_k(rec, set(), 5) == 0.0
    assert M.precision_at_k(rec, rel, 0) == 0.0
    assert M.ndcg_at_k(rec, rel, 0) == 0.0
    assert M.map_at_k(rec, set(), 5) == 0.0
    assert M.ndcg_at_k(["x", "y"], rel, 5) == 0.0
    assert M.recall_at_k([], {"a"}, 5) == 0.0
    # Duplicate recommendations are only counted once.
    assert M.precision_at_k(["a", "a", "a"], {"a"}, 3) == pytest.approx(1 / 3)
    # Duplicate at rank 2 is skipped; hit at rank 3 has precision 2/3.
    assert M.map_at_k(["a", "a", "c"], {"a", "c"}, 3) == pytest.approx((1.0 + 2.0 / 3.0) / 2)


def test_coverage_diversity_novelty_and_calibration():
    catalog = ["a", "b", "c", "d", "e"]
    recs = [["a", "b"], ["b", "c"]]
    assert M.coverage(recs, catalog) == pytest.approx(3 / 5)
    assert M.coverage([], catalog) == 0.0
    assert M.coverage(recs, []) == 0.0
    # Recommended items outside catalog do not inflate coverage.
    assert M.coverage([["a", "zzz"]], catalog) == pytest.approx(1 / 5)

    vecs = {
        "a": [1.0, 0.0],
        "b": [1.0, 0.0],
        "c": [0.0, 1.0],
        "d": [1.0, 1.0],
    }
    # Pairs (a,b)=1.0, (a,c)=0, (b,c)=0 -> avg sim 1/3 -> diversity 2/3.
    assert M.diversity([["a", "b", "c"]], vecs) == pytest.approx(2 / 3)
    # Single-item and empty lists contribute 0.0.
    assert M.diversity([["a"]], vecs) == 0.0
    assert M.diversity([], vecs) == 0.0
    # Average across users.
    assert M.diversity([["a", "b"], ["a", "c"]], vecs) == pytest.approx((0.0 + 1.0) / 2)

    pop = {"a": 8.0, "b": 1.0}
    total = 10.0
    expected_novelty = (-math.log2(8 / 10) + -math.log2(1 / 10)) / 2
    assert M.novelty([["a", "b"]], pop, total) == pytest.approx(expected_novelty)
    # Unplayed item gets popularity floor 1 (maximum novelty, never negative/inf).
    assert M.novelty([["c"]], pop, total) == pytest.approx(-math.log2(1 / 10))
    assert M.novelty([["a"]], pop, 0.0) == 0.0

    item_genres = {"a": ["pop"], "b": ["rock"], "m": ["pop", "rock"]}
    # Identical distributions -> KL 0.
    assert M.calibration([["a", "b"]], [{"pop": 0.5, "rock": 0.5}], item_genres) == pytest.approx(0.0, abs=1e-9)
    # Pref 100% pop vs rec 50/50 -> KL = 1 bit.
    kl = M.calibration([["a", "b"]], {"u0": {"pop": 1.0}}, item_genres, user_ids=["u0"])
    assert kl == pytest.approx(1.0, abs=1e-4)
    # Multi-genre item spreads mass across its genres -> matches 50/50 exactly (smoothed ~0).
    assert M.calibration([["m"]], [{"pop": 0.5, "rock": 0.5}], item_genres) == pytest.approx(0.0, abs=1e-6)
    # Users with no prefs are skipped; lower is better.
    assert M.calibration([["a"]], [{}], item_genres) == 0.0


def test_evaluate_recommendations_aggregates_and_handles_missing_metadata():
    recs = {"u1": ["a", "b", "c"], "u2": ["b", "c"], "u3": ["a"]}
    relevant = {"u1": {"a", "c"}, "u2": {"a"}, "u3": set()}
    result = M.evaluate_recommendations(
        recs,
        relevant,
        k=2,
        catalog=["a", "b", "c", "d"],
        item_vectors={"a": [1, 0], "b": [0, 1], "c": [1, 0]},
        item_popularity={"a": 2, "b": 1},
        total_interactions=10,
        user_genre_preferences={"u1": {"g1": 1.0}, "u2": {"g1": 1.0}},
        item_genres={"a": ["g1"], "b": ["g2"], "c": ["g2"]},
    )
    assert result["evaluatedUsers"] == 2  # u3 has no relevant items -> skipped
    assert result["totalUsers"] == 3
    assert result["recallAtK"] == pytest.approx((0.5 + 0.0) / 2)
    assert result["precisionAtK"] == pytest.approx((0.5 + 0.0) / 2)
    expected_ndcg_u1 = (1 / math.log2(2)) / (1 / math.log2(2) + 1 / math.log2(3))
    assert result["ndcgAtK"] == pytest.approx(expected_ndcg_u1 / 2)
    assert result["coverage"] == pytest.approx(3 / 4)
    assert result["diversity"] is not None and 0.0 <= result["diversity"] <= 1.0
    assert result["novelty"] is not None and result["novelty"] > 0.0
    assert result["calibration"] is not None and result["calibration"] >= 0.0

    bare = M.evaluate_recommendations(recs, relevant, k=2)
    assert bare["coverage"] is None
    assert bare["diversity"] is None
    assert bare["novelty"] is None
    assert bare["calibration"] is None

    empty = M.evaluate_recommendations({}, {}, k=10)
    assert empty["evaluatedUsers"] == 0
    assert empty["recallAtK"] == 0.0 and empty["ndcgAtK"] == 0.0


# ---------------------------------------------------------------------------
# Registry & quality gate
# ---------------------------------------------------------------------------


def _good_metrics(**overrides):
    base = {"ndcgAt10": 0.72, "recallAt20": 0.81, "diversity": 0.60, "coverage": 0.5}
    base.update(overrides)
    return base


def test_promotion_gate_rules_are_strict_and_transparent():
    baseline = _good_metrics(ndcgAt10=0.70, recallAt20=0.80, diversity=0.50)

    ok = evaluate_promotion(_good_metrics(), baseline)
    assert ok["passed"] is True
    assert ok["isFirstModel"] is False
    assert [c["name"] for c in ok["checks"]] == [
        "ndcg_strictly_beats_baseline",
        "recall_strictly_beats_baseline",
        "diversity_drop_within_limit",
    ]
    assert ok["reasons"] == []

    # Strictly greater: equality fails on both ranking metrics.
    eq = evaluate_promotion(_good_metrics(ndcgAt10=0.70, recallAt20=0.80), baseline)
    assert eq["passed"] is False
    failed_names = [c["name"] for c in eq["checks"] if not c["passed"]]
    assert failed_names == ["ndcg_strictly_beats_baseline", "recall_strictly_beats_baseline"]

    # Diversity drop: exactly 10% allowed, > 10% rejected.
    drop10 = evaluate_promotion(_good_metrics(diversity=0.45), baseline)
    assert drop10["passed"] is True
    drop11 = evaluate_promotion(_good_metrics(diversity=0.44), baseline)
    assert drop11["passed"] is False
    assert [c["name"] for c in drop11["checks"] if not c["passed"]] == [
        "diversity_drop_within_limit"
    ]

    # Missing / non-finite metrics never pass.
    missing = evaluate_promotion({"ndcgAt10": 0.9, "diversity": 0.5}, baseline)
    assert missing["passed"] is False
    assert missing["checks"][0]["name"] == "required_metrics_present"
    nan = evaluate_promotion(_good_metrics(ndcgAt10=float("nan")), baseline)
    assert nan["passed"] is False
    bad_base = evaluate_promotion(_good_metrics(), {"ndcgAt10": 0.5})
    assert bad_base["passed"] is False
    assert bad_base["checks"][0]["name"] == "baseline_metrics_present"

    # First model: positive ndcg & recall required, diversity non-negative.
    first_ok = evaluate_promotion(_good_metrics(), None)
    assert first_ok["passed"] is True
    assert first_ok["isFirstModel"] is True
    first_zero = evaluate_promotion(_good_metrics(ndcgAt10=0.0), None)
    assert first_zero["passed"] is False

    # Custom policy keys.
    custom = evaluate_promotion(
        {"my_ndcg": 0.5, "my_recall": 0.5, "div": 0.4},
        {"my_ndcg": 0.4, "my_recall": 0.4, "div": 0.4},
        policy=PromotionPolicy(ndcg_key="my_ndcg", recall_key="my_recall", diversity_key="div"),
    )
    assert custom["passed"] is True


def test_registry_registration_and_gated_lifecycle(tmp_path: Path):
    reg_path = tmp_path / "registry.json"
    reg = LocalModelRegistry(reg_path)
    assert reg.list_models() == []

    with pytest.raises(ValueError):
        reg.register("unknown_family", "1.0.0", metrics=_good_metrics())
    with pytest.raises(ValueError):
        reg.register("hybrid_weighted", "v1", metrics=_good_metrics())
    with pytest.raises(ValueError):
        reg.register("hybrid_weighted", "1.0.0", metrics={"ndcgAt10": float("inf")})

    v1 = reg.register(
        "hybrid_weighted",
        "1.0.0",
        metrics=_good_metrics(ndcgAt10=0.60, recallAt20=0.70, diversity=0.50),
        artifact_uri="file:///models/v1.json",
        min_interactions_gate=20,
        trained_at=1_000,
        run_id="run_v1",
    )
    assert v1["stage"] == "staging"
    assert v1["modelVersionId"] == "hybrid_weighted_1_0_0"
    assert v1["promotedAt"] is None
    assert "hybrid_weighted" in ALLOWED_FAMILIES

    with pytest.raises(ValueError):
        reg.register("hybrid_weighted", "1.0.0", metrics=_good_metrics())  # duplicate

    # staging -> production directly is invalid.
    with pytest.raises(ValueError) as exc_info:
        reg.transition("hybrid_weighted", "1.0.0", "production", reason="skip canary")
    assert "invalid model stage transition" in str(exc_info.value)
    assert "staging" in str(invalid_transition_error("staging", "production").args[0])

    # Promotion requires a non-empty reason.
    with pytest.raises(ValueError):
        reg.transition("hybrid_weighted", "1.0.0", "canary", reason="")

    # First model with positive metrics passes the gate -> canary.
    canary = reg.transition("hybrid_weighted", "1.0.0", "canary", reason="first canary", now=2_000)
    assert canary["stage"] == "canary"
    assert canary["_transition"]["fromStage"] == "staging"
    assert canary["_transition"]["evaluation"]["passed"] is True

    # canary -> production passes against no existing production baseline.
    prod = reg.transition("hybrid_weighted", "1.0.0", "production", reason="go prod", now=3_000)
    assert prod["stage"] == "production"
    assert prod["promotedAt"] == 3_000
    assert reg.production_model("hybrid_weighted")["semver"] == "1.0.0"

    # Production -> canary is invalid.
    with pytest.raises(ValueError):
        reg.transition("hybrid_weighted", "1.0.0", "canary", reason="demote")

    # Register a weaker v2: gate rejects (not strictly better) and state is unchanged.
    reg.register(
        "hybrid_weighted",
        "2.0.0",
        metrics=_good_metrics(ndcgAt10=0.55, recallAt20=0.75, diversity=0.50),
        trained_at=4_000,
    )
    rejected = reg.try_transition("hybrid_weighted", "2.0.0", "canary", reason="try weak v2", now=5_000)
    assert rejected["promoted"] is False and rejected["rejected"] is True
    assert rejected["evaluation"]["passed"] is False
    assert reg.get("hybrid_weighted", "2.0.0")["stage"] == "staging"
    with pytest.raises(PromotionRejected) as rej:
        reg.transition("hybrid_weighted", "2.0.0", "canary", reason="try weak v2")
    assert rej.value.evaluation["passed"] is False

    # Register a stronger v3 meeting all gates (strict improvement + diversity drop <= 10%).
    reg.register(
        "hybrid_weighted",
        "3.0.0",
        metrics=_good_metrics(ndcgAt10=0.66, recallAt20=0.76, diversity=0.46),
        trained_at=6_000,
    )
    r3 = reg.transition("hybrid_weighted", "3.0.0", "canary", reason="stronger", now=7_000)
    assert r3["stage"] == "canary"
    r3p = reg.transition("hybrid_weighted", "3.0.0", "production", reason="promote stronger", now=8_000)
    assert r3p["stage"] == "production"
    assert r3p["_transition"]["superseded"] == ["hybrid_weighted_1_0_0"]
    # Old production automatically archived; exactly one production per family.
    assert reg.get("hybrid_weighted", "1.0.0")["stage"] == "archived"
    assert reg.get("hybrid_weighted", "1.0.0")["archivedAt"] == 8_000
    assert len(reg.list_models("hybrid_weighted", stage="production")) == 1

    # Archived models cannot transition anywhere.
    with pytest.raises(ValueError):
        reg.transition("hybrid_weighted", "1.0.0", "canary", reason="resurrect")

    # Explicit baseline_metrics overrides the stored production baseline.
    reg.register("hybrid_weighted", "4.0.0", metrics=_good_metrics(ndcgAt10=0.66, recallAt20=0.76, diversity=0.46), trained_at=9_000)
    low_baseline = {"ndcgAt10": 0.10, "recallAt20": 0.10, "diversity": 0.46}
    r4 = reg.transition(
        "hybrid_weighted", "4.0.0", "canary", reason="explicit baseline", baseline_metrics=low_baseline, now=9_500
    )
    assert r4["stage"] == "canary"

    # Persistence: reload from disk and verify events + models survived.
    reloaded = LocalModelRegistry(reg_path)
    assert len(reloaded.list_models()) == 4
    assert reloaded.get("hybrid_weighted", "3.0.0")["stage"] == "production"
    history = reloaded.history()
    assert any(e["fromStage"] == "canary" and e["toStage"] == "production" for e in history if e["semver"] == "1.0.0")
    assert any(e["toStage"] == "archived" and e["reason"].startswith("superseded") for e in history)
    assert all("evaluation" in e for e in history)
    assert history[-1]["toStage"] == "canary" and history[-1]["semver"] == "4.0.0"

    with pytest.raises(KeyError):
        reg.transition("hybrid_weighted", "9.9.9", "canary", reason="ghost")


def test_mlflow_adapter_reports_honestly_when_unavailable():
    class UnavailableAdapter(MlflowRegistryAdapter):
        @property
        def available(self) -> bool:
            return False

    adapter = UnavailableAdapter()
    res = adapter.sync_record({"modelVersionId": "m_1", "metrics": _good_metrics()})
    assert res == {"synced": False, "reason": "mlflow_not_installed", "modelVersionId": "m_1"}

    # The real adapter reports truthfully depending on whether mlflow is installed.
    real = MlflowRegistryAdapter()
    if not real.available:
        assert real.sync_record({"modelVersionId": "m_2"})["reason"] == "mlflow_not_installed"
    else:  # pragma: no cover - CI with mlflow installed exercises live tracking separately
        pytest.skip("mlflow is installed; live sync is covered by the CI job")


# ---------------------------------------------------------------------------
# Pipeline: clean -> temporal split -> train -> evaluate -> registry
# ---------------------------------------------------------------------------


def _bundle() -> dict:
    """3 genres x 3 songs, 6 users (2 per genre), 4 temporal days of interactions."""
    centers = {
        "pop": [1.0, 0.1, 0.0, 0.0],
        "rock": [0.0, 1.0, 0.1, 0.0],
        "jazz": [0.0, 0.1, 1.0, 0.2],
    }
    songs: dict[str, dict] = {}
    order = [("pop", "s0"), ("pop", "s1"), ("pop", "s2"), ("rock", "s3"), ("rock", "s4"), ("rock", "s5"), ("jazz", "s6"), ("jazz", "s7"), ("jazz", "s8")]
    for idx, (genre, sid) in enumerate(order):
        base = centers[genre]
        jitter = 0.01 * (idx + 1)
        songs[sid] = {
            "artistId": f"art_{idx // 3}",
            "genres": [genre, "vn-pop" if genre == "pop" else genre],
            "embedding": [base[0] + jitter, base[1] - jitter, base[2] + jitter * 0.5, base[3]],
            "releaseYear": 2021 + (idx % 4),
        }
    user_genre = {"u0": "pop", "u1": "pop", "u2": "rock", "u3": "rock", "u4": "jazz", "u5": "jazz"}
    train_songs = {
        "pop": ("s0", "s1"),
        "rock": ("s3", "s4"),
        "jazz": ("s6", "s7"),
    }
    val_song = {"pop": "s0", "rock": "s3", "jazz": "s6"}
    test_song = {"pop": "s2", "rock": "s5", "jazz": "s8"}
    users = {
        uid: {"genrePreferences": {genre: 0.85, "other": 0.15}}
        for uid, genre in user_genre.items()
    }
    base_ts = 1_700_000_000
    day = 86_400
    interactions: list[dict] = []
    for uid, genre in user_genre.items():
        for sid in train_songs[genre]:
            interactions.append(
                {
                    "userId": uid,
                    "songId": sid,
                    "liked": True,
                    "occurredAt": base_ts + 1 * day,  # day 1 -> train
                }
            )
        interactions.append(
            {
                "userId": uid,
                "songId": val_song[genre],
                "occurredAt": base_ts + 3 * day,  # day 3 -> val (after day 2? see below)
                "playCount": 2,
                "maxCompletionRatio": 1.0,
            }
        )
        interactions.append(
            {
                "userId": uid,
                "songId": test_song[genre],
                "liked": True,
                "occurredAt": base_ts + 5 * day,  # day 5 -> test
            }
        )
    # Add day 2 rows so the train split has 3 timestamp groups (12+ rows) for a 70/15/15 split.
    for uid, genre in user_genre.items():
        interactions.append(
            {
                "userId": uid,
                "songId": train_songs[genre][1],
                "playlistAddCount": 1,
                "occurredAt": base_ts + 2 * day,
            }
        )
    return {"songs": songs, "users": users, "interactions": interactions}


def test_validate_and_clean_filters_invalid_rows_and_keeps_negatives():
    bundle = _bundle()
    bundle["interactions"] += [
        {"userId": "u0", "songId": "s0", "liked": True, "occurredAt": 1_700_000_000 + 86_400},  # duplicate
        {"userId": "", "songId": "s0", "liked": True, "occurredAt": 1_700_000_000},  # missing id
        {"userId": "u0", "songId": "unknown_song", "liked": True, "occurredAt": 1_700_000_000},  # unknown song
        {"userId": "ghost_user", "songId": "s0", "liked": True, "occurredAt": 1_700_000_000},  # unknown user
        {"userId": "u0", "songId": "s0", "liked": True},  # missing timestamp
        {"userId": "u0", "songId": "s0", "occurredAt": -5},  # invalid timestamp & zero weight
        {"userId": "u0", "songId": "s0", "occurredAt": 1_700_000_000},  # zero weight (no counters)
        {"userId": "u2", "songId": "s3", "disliked": True, "occurredAt": 1_700_000_000 + 86_400 + 3_600},  # negative kept
    ]
    cleaned = pipeline.validate_and_clean(bundle)
    stats = cleaned["stats"]
    assert stats["rawInteractions"] == len(bundle["interactions"])
    assert stats["duplicatesDropped"] == 1
    assert stats["droppedMissingIds"] == 1
    assert stats["droppedUnknownSong"] == 1
    assert stats["droppedUnknownUser"] == 1
    assert stats["droppedInvalidTimestamp"] == 2
    assert stats["droppedZeroWeight"] == 1
    assert stats["keptInteractions"] == len(bundle["interactions"]) - 7
    neg = [r for r in cleaned["interactions"] if r["weight"] < 0]
    assert len(neg) == 1 and neg[0]["userId"] == "u2" and neg[0]["weight"] == pytest.approx(-4.5)
    assert cleaned["embeddingDim"] == 4
    # Sorted deterministically by (occurredAt, userId, songId).
    keys = [(r["occurredAt"], r["userId"], r["songId"]) for r in cleaned["interactions"]]
    assert keys == sorted(keys)

    with pytest.raises(ValueError):
        pipeline.validate_and_clean({"songs": {}, "interactions": []})
    with pytest.raises(ValueError):
        pipeline.validate_and_clean({"songs": {"s0": {"embedding": [1.0]}}, "interactions": "bad"})
    with pytest.raises(ValueError):
        pipeline.validate_and_clean(
            {
                "songs": {"s0": {"embedding": [1.0, 2.0]}, "s1": {"embedding": [1.0]}},
                "interactions": [],
            }
        )


def test_temporal_split_is_strict_tie_safe_and_leak_free():
    rows = (
        [{"occurredAt": 100, "userId": f"u{i}", "songId": f"s{i}"} for i in range(10)]
        + [{"occurredAt": 200, "userId": f"u{i}", "songId": f"s{i}"} for i in range(10)]
        + [{"occurredAt": 300, "userId": f"u{i}", "songId": f"s{i}"} for i in range(10)]
    )
    split = pipeline.temporal_split(rows)
    assert split["stats"]["strictlyOrdered"] is True
    assert {r["occurredAt"] for r in split["train"]} == {100}
    assert {r["occurredAt"] for r in split["val"]} == {200}
    assert {r["occurredAt"] for r in split["test"]} == {300}
    assert max(r["occurredAt"] for r in split["train"]) < min(r["occurredAt"] for r in split["val"])
    assert max(r["occurredAt"] for r in split["val"]) < min(r["occurredAt"] for r in split["test"])

    # Boundary tie group never straddles: 8 rows at ts=100, 7 rows at ts=200, 5 rows at ts=300.
    tie_rows = (
        [{"occurredAt": 100, "userId": "u", "songId": f"s{i}"} for i in range(8)]
        + [{"occurredAt": 200, "userId": "u", "songId": f"s{i}"} for i in range(7)]
        + [{"occurredAt": 300, "userId": "u", "songId": f"s{i}"} for i in range(5)]
    )
    tied = pipeline.temporal_split(tie_rows)
    # Every timestamp group stays whole inside a single split.
    for part_name in ("train", "val", "test"):
        ts_set = {r["occurredAt"] for r in tied[part_name]}
        other_ts = {
            r["occurredAt"]
            for name in ("train", "val", "test")
            if name != part_name
            for r in tied[name]
        }
        assert ts_set.isdisjoint(other_ts)

    # Huge first group still leaves at least one group for val and test.
    skewed = (
        [{"occurredAt": 100, "userId": "u", "songId": f"s{i}"} for i in range(50)]
        + [{"occurredAt": 200, "userId": "u", "songId": "s0"}]
        + [{"occurredAt": 300, "userId": "u", "songId": "s0"}]
    )
    s = pipeline.temporal_split(skewed)
    assert len(s["train"]) == 50 and len(s["val"]) == 1 and len(s["test"]) == 1

    # Errors: fewer than 3 distinct timestamps, invalid ratios, empty input.
    with pytest.raises(ValueError):
        pipeline.temporal_split([{"occurredAt": 1}, {"occurredAt": 1}, {"occurredAt": 2}])
    with pytest.raises(ValueError):
        pipeline.temporal_split(rows, train_ratio=0.5, val_ratio=0.2, test_ratio=0.2)
    with pytest.raises(ValueError):
        pipeline.temporal_split(rows, train_ratio=0.0, val_ratio=0.5, test_ratio=0.5)
    with pytest.raises(ValueError):
        pipeline.temporal_split([])


def test_pipeline_end_to_end_is_deterministic_and_all_eight_metrics_present():
    bundle = _bundle()
    report_a = pipeline.run_pipeline(bundle, semver="1.0.0", now=1_800_000_000, promote_to=None)
    report_b = pipeline.run_pipeline(bundle, semver="1.0.0", now=1_800_000_000, promote_to=None)
    assert report_a["metrics"] == report_b["metrics"], "pipeline must be deterministic"
    assert report_a["splits"] == report_b["splits"]
    assert report_a["status"] == "completed"
    assert report_a["modelFamily"] == "hybrid_weighted"
    assert report_a["registry"] is None
    assert report_a["mlflowSync"] == {"synced": False, "reason": "disabled"}

    splits = report_a["splits"]
    assert splits["strictlyOrdered"] is True
    assert splits["trainMinTs"] < splits["trainMaxTs"] < splits["valMinTs"]
    assert splits["valMinTs"] <= splits["valMaxTs"] < splits["testMinTs"] <= splits["testMaxTs"]
    assert splits["trainCount"] == 18 and splits["valCount"] == 6 and splits["testCount"] == 6

    m = report_a["metrics"]
    assert m["evaluatedUsers"] == 6
    assert m["totalTestUsers"] == 6
    assert m["catalogSize"] == 9
    assert m["testInteractions"] == 6
    # Held-out test songs share genre/embedding with each user's train history -> strong recall.
    assert m["recallAt20"] == pytest.approx(1.0)
    assert 0.0 < m["ndcgAt10"] <= 1.0
    assert 0.0 < m["precisionAt10"] <= 1.0
    assert 0.0 < m["recallAt10"] <= 1.0
    assert 0.0 < m["mapAt10"] <= 1.0
    assert 0.0 < m["coverage"] <= 1.0
    assert 0.0 <= m["diversity"] <= 1.0
    assert m["novelty"] > 0.0
    assert m["calibration"] >= 0.0
    for key in (
        "recallAt10",
        "precisionAt10",
        "ndcgAt10",
        "mapAt10",
        "recallAt20",
        "coverage",
        "diversity",
        "novelty",
        "calibration",
    ):
        assert math.isfinite(m[key])
    assert report_a["gatePreview"]["passed"] is True
    assert report_a["cleaning"]["duplicatesDropped"] == 0
    assert len(report_a["recommendationsTop10"]["u0"]) <= 10

    # Test relevance is held out: recommendations for u0 exclude train-positive s0/s1.
    recs_u0 = report_a["recommendationsTop10"]["u0"]
    assert "s0" not in recs_u0 and "s1" not in recs_u0


def test_pipeline_promotion_gate_registry_and_rejection(tmp_path: Path):
    bundle = _bundle()
    reg_path = tmp_path / "registry.json"

    # First model: registered staging -> promoted canary (first-model gate passes).
    rep1 = pipeline.run_pipeline(
        bundle,
        semver="1.0.0",
        registry_path=reg_path,
        promote_to="canary",
        now=1_800_000_000,
    )
    reg1 = rep1["registry"]
    assert reg1["registered"] is True
    assert reg1["modelVersionId"] == "hybrid_weighted_1_0_0"
    assert reg1["promotion"]["requested"] == "canary"
    assert reg1["promotion"]["allSucceeded"] is True
    assert reg1["finalStage"] == "canary"
    trans = reg1["promotion"]["transitions"]
    assert len(trans) == 1 and trans[0]["targetStage"] == "canary" and trans[0]["promoted"] is True
    assert trans[0]["evaluation"]["isFirstModel"] is True

    registry = LocalModelRegistry(reg_path)
    assert registry.get("hybrid_weighted", "1.0.0")["stage"] == "canary"

    # A second identical model cannot strictly beat the first -> rejected, stays staging.
    rep2 = pipeline.run_pipeline(
        bundle,
        semver="1.1.0",
        registry_path=reg_path,
        promote_to="production",
        now=1_800_000_100,
    )
    reg2 = rep2["registry"]
    assert reg2["registered"] is True
    assert reg2["promotion"]["requested"] == "production"
    assert reg2["promotion"]["allSucceeded"] is False
    assert reg2["finalStage"] == "staging"
    assert reg2["promotion"]["transitions"][0]["promoted"] is False
    assert LocalModelRegistry(reg_path).get("hybrid_weighted", "1.1.0")["stage"] == "staging"

    # Stronger metrics via explicit baseline allow canary; explicit weaker baseline can drive
    # the two-step promotion all the way to production.
    # Weak ranking baseline, but diversity is close enough that the <=10% drop gate passes.
    weak_baseline = {"ndcgAt10": 0.01, "recallAt20": 0.01, "diversity": 0.60}
    rep3 = pipeline.run_pipeline(
        bundle,
        semver="2.0.0",
        registry_path=reg_path,
        baseline_metrics=weak_baseline,
        promote_to="production",
        now=1_800_000_200,
    )
    reg3 = rep3["registry"]
    assert reg3["promotion"]["allSucceeded"] is True
    assert [t["targetStage"] for t in reg3["promotion"]["transitions"]] == ["canary", "production"]
    assert reg3["finalStage"] == "production"
    assert LocalModelRegistry(reg_path).get("hybrid_weighted", "2.0.0")["stage"] == "production"

    # High baseline without explicit metrics drives gate rejection on first transition.
    strong_baseline = {"ndcgAt10": 0.99, "recallAt20": 0.99, "diversity": 0.1}
    rep4 = pipeline.run_pipeline(
        bundle,
        semver="3.0.0",
        registry_path=reg_path,
        baseline_metrics=strong_baseline,
        promote_to="canary",
        now=1_800_000_300,
    )
    assert rep4["registry"]["promotion"]["allSucceeded"] is False
    assert rep4["registry"]["finalStage"] == "staging"
    assert rep4["gatePreview"]["passed"] is False


def test_pipeline_skips_registration_when_test_split_has_no_positives(tmp_path: Path):
    bundle = _bundle()
    # Replace test-day interactions with a single negative (dislike) row -> no positive relevance.
    base_ts = 1_700_000_000
    day = 86_400
    kept = [r for r in bundle["interactions"] if r["occurredAt"] < base_ts + 5 * day]
    kept.append(
        {
            "userId": "u0",
            "songId": "s2",
            "disliked": True,
            "occurredAt": base_ts + 5 * day,
        }
    )
    bundle["interactions"] = kept
    report = pipeline.run_pipeline(
        bundle, semver="1.0.0", registry_path=tmp_path / "registry.json", promote_to="canary"
    )
    assert report["metrics"]["evaluatedUsers"] == 0
    assert report["gatePreview"]["passed"] is False
    assert report["registry"]["registered"] is False
    assert report["registry"]["reason"] == "no_evaluated_users_in_test_split"
    assert not (tmp_path / "registry.json").exists()


def test_pipeline_mlflow_path_is_reported_honestly(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    class FakeAdapter:
        def sync_record(self, record, **kwargs):
            assert record["modelVersionId"] == "hybrid_weighted_1_0_0"
            assert "evaluatedOnSplit" in kwargs.get("params", {})
            return {"synced": False, "reason": "mlflow_not_installed", "modelVersionId": record["modelVersionId"]}

    monkeypatch.setattr(pipeline, "MlflowRegistryAdapter", FakeAdapter)
    report = pipeline.run_pipeline(
        _bundle(),
        semver="1.0.0",
        registry_path=tmp_path / "registry.json",
        promote_to="canary",
        use_mlflow=True,
    )
    assert report["mlflowSync"]["synced"] is False
    assert report["mlflowSync"]["reason"] == "mlflow_not_installed"

    # MLflow requested without a registry record -> honest reason, no fake sync.
    report2 = pipeline.run_pipeline(_bundle(), semver="1.0.0", registry_path=None, use_mlflow=True)
    assert report2["mlflowSync"] == {
        "synced": False,
        "reason": "nothing_to_sync_no_registered_record",
    }


def test_pipeline_cli_end_to_end(tmp_path: Path):
    bundle_path = tmp_path / "bundle.json"
    bundle_path.write_text(json.dumps(_bundle()), encoding="utf-8")
    out_path = tmp_path / "report.json"
    reg_path = tmp_path / "registry.json"
    rc = pipeline.main(
        [
            "--input",
            str(bundle_path),
            "--output",
            str(out_path),
            "--registry",
            str(reg_path),
            "--promote-to",
            "canary",
            "--semver",
            "1.2.3",
            "--artifact-uri",
            "file:///models/hybrid_1_2_3.json",
        ]
    )
    assert rc == 0
    report = json.loads(out_path.read_text(encoding="utf-8"))
    assert report["semver"] == "1.2.3"
    assert report["registry"]["finalStage"] == "canary"
    assert report["metrics"]["evaluatedUsers"] == 6
    reg = json.loads(reg_path.read_text(encoding="utf-8"))
    rec = reg["models"][0]
    assert rec["artifactUri"] == "file:///models/hybrid_1_2_3.json"
    assert rec["minInteractionsGate"] == 20

    # CLI with explicit baseline file rejecting the candidate (still exits 0, report has details).
    baseline_path = tmp_path / "baseline.json"
    baseline_path.write_text(
        json.dumps({"ndcgAt10": 0.999999, "recallAt20": 1.0, "diversity": 0.5}), encoding="utf-8"
    )
    out2 = tmp_path / "report2.json"
    rc = pipeline.main(
        [
            "--input",
            str(bundle_path),
            "--output",
            str(out2),
            "--registry",
            str(reg_path),
            "--promote-to",
            "canary",
            "--semver",
            "1.2.4",
            "--baseline-metrics",
            str(baseline_path),
        ]
    )
    assert rc == 0
    report2 = json.loads(out2.read_text(encoding="utf-8"))
    assert report2["registry"]["promotion"]["allSucceeded"] is False
    assert report2["registry"]["finalStage"] == "staging"
