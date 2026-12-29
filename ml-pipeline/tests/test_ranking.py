"""Phase 5 — LightGBM LambdaRank trainer & pure-Python dump_model scorer tests."""

from __future__ import annotations

import json
from pathlib import Path

import numpy as np
import pytest

from are_ml.ranking import lightgbm_ltr
from are_ml.ranking.lightgbm_ltr import (
    AWAITING_STATE,
    FEATURE_NAMES,
    FEATURE_NAMES_CAMEL,
    READY_STATE,
    LtrGateConfig,
    canonicalize_features,
    evaluate_dumped_model,
    extract_booster_model,
    fit_lightgbm_ltr,
    load_queries_json,
)

FIXTURES = Path(__file__).resolve().parent / "fixtures"


def _synthetic_queries(n_queries: int = 6, per_query: int = 8, seed: int = 3) -> list[dict]:
    rng = np.random.default_rng(seed)
    queries: list[dict] = []
    for qi in range(n_queries):
        features = rng.random((per_query, 8)).round(4).tolist()
        # Relevance is a real (noisy) function of content + collaborative + novelty signals.
        labels: list[int] = []
        for row in features:
            latent = 2.2 * row[0] + 1.7 * row[1] + 0.9 * row[3] + 0.6 * row[7]
            labels.append(int(min(3, max(0, round(latent)))))
        if max(labels) == 0:
            labels[0] = 2
        queries.append({"queryId": f"q{qi}", "features": features, "labels": labels})
    return queries


def test_feature_names_match_rust_lock():
    assert FEATURE_NAMES == (
        "content_similarity",
        "collaborative_score",
        "deep_two_tower_score",
        "context_score",
        "trending_popularity",
        "verified_authority",
        "freshness_bonus",
        "novelty_bonus",
    )
    assert FEATURE_NAMES_CAMEL == (
        "contentSimilarity",
        "collaborativeScore",
        "deepTwoTowerScore",
        "contextScore",
        "trendingPopularity",
        "verifiedAuthority",
        "freshnessBonus",
        "noveltyBonus",
    )


def test_gate_blocks_small_data_and_returns_awaiting_artifact_without_model():
    tiny = _synthetic_queries(n_queries=1, per_query=4)
    artifact = fit_lightgbm_ltr(tiny)
    assert artifact["readiness"] == AWAITING_STATE
    assert artifact["lightgbmModel"] is None
    assert artifact["numTrees"] == 0
    assert artifact["modelFamily"] == "lightgbm_ltr"
    assert artifact["featureNames"] == list(FEATURE_NAMES)
    assert artifact["trainingStats"]["skippedReason"] == "insufficient_ltr_data_gate"
    assert artifact["trainingStats"]["gate"]["ready"] is False
    assert extract_booster_model(artifact) is None

    # Queries with no positive relevance labels also fail the gate.
    no_positives = [
        {"queryId": f"q{i}", "features": [[0.2] * 8, [0.4] * 8], "labels": [0, 0]}
        for i in range(5)
    ]
    gated = fit_lightgbm_ltr(no_positives)
    assert gated["readiness"] == AWAITING_STATE
    assert gated["lightgbmModel"] is None


def test_real_lambdarank_training_exports_rust_compatible_json(tmp_path: Path):
    queries = _synthetic_queries()
    artifact = fit_lightgbm_ltr(
        queries,
        n_estimators=12,
        learning_rate=0.2,
        num_leaves=6,
        max_depth=3,
        min_child_samples=4,
        seed=7,
    )
    assert artifact["readiness"] == READY_STATE
    assert artifact["schemaVersion"] == 1
    assert artifact["modelFamily"] == "lightgbm_ltr"
    assert artifact["numTrees"] > 0
    model = extract_booster_model(artifact)
    assert model is not None
    assert model["feature_names"] == list(FEATURE_NAMES)
    assert len(model["tree_info"]) == artifact["numTrees"]
    assert int(model["num_class"]) == 1
    assert int(model["num_tree_per_iteration"]) == 1
    assert artifact["trainingStats"]["trainDiagnostics"]["trainRows"] == 48
    assert "in-sample" in artifact["trainingStats"]["trainDiagnostics"]["note"]

    # The pure-Python mirror of the Rust evaluator must reproduce LightGBM's own
    # predictions on unseen feature rows to floating point tolerance. The trainer is
    # fully deterministic, so refitting via the same helper produces the identical
    # booster that was exported into `lightgbmModel`.
    x_rows: list[list[float]] = []
    y_rows: list[int] = []
    groups: list[int] = []
    for q in queries:
        x_rows.extend(q["features"])
        y_rows.extend(q["labels"])
        groups.append(len(q["features"]))
    booster = lightgbm_ltr._train_booster(
        x_rows,
        y_rows,
        groups,
        n_estimators=12,
        learning_rate=0.2,
        num_leaves=6,
        max_depth=3,
        min_child_samples=4,
        lambdarank_truncation_level=10,
        seed=7,
    )
    assert json.loads(json.dumps(booster.dump_model())) == model
    rng = np.random.default_rng(99)
    probe = rng.random((20, 8))
    py_scores = evaluate_dumped_model(model, probe.tolist())
    lgb_scores = booster.predict(probe)
    assert np.allclose(py_scores, lgb_scores, atol=1e-9)
    assert all(np.isfinite(py_scores))
    _ = tmp_path


def test_python_evaluator_matches_rust_fixture_predictions():
    model = json.loads((FIXTURES / "lightgbm_ltr_example.json").read_text(encoding="utf-8"))
    expected = json.loads((FIXTURES / "lightgbm_ltr_expected.json").read_text(encoding="utf-8"))
    predictions = evaluate_dumped_model(model, expected["queries"])
    for got, want in zip(predictions, expected["predictions"]):
        assert got == pytest.approx(want, abs=1e-9)


def test_feature_aliasing_and_camel_case_rows_are_permuted_correctly():
    camel_row = {
        "contentSimilarity": 0.1,
        "collaborativeScore": 0.2,
        "deepTwoTowerScore": 0.3,
        "contextScore": 0.4,
        "trendingPopularity": 0.5,
        "verifiedAuthority": 0.6,
        "freshnessBonus": 0.7,
        "noveltyBonus": 0.8,
    }
    assert canonicalize_features([camel_row]) == [[0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8]]

    # Incoming order reversed via explicit featureNames -> permuted back to canonical.
    reversed_row = [0.8, 0.7, 0.6, 0.5, 0.4, 0.3, 0.2, 0.1]
    reordered = canonicalize_features(
        [reversed_row], feature_names=list(reversed(FEATURE_NAMES))
    )
    assert reordered == [[0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8]]

    # Non-finite values become 0.0, never crash the scorer.
    cleaned = canonicalize_features([[float("nan"), 0.5, float("inf"), 0.0, 0.0, 0.0, 0.0, 0.0]])
    assert cleaned == [[0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]]

    with pytest.raises(ValueError):
        canonicalize_features([[0.1] * 7])
    with pytest.raises(ValueError):
        canonicalize_features([[0.1] * 8], feature_names=["bogus"] * 8)


def test_load_queries_json_accepts_list_queries_and_flat_rows(tmp_path: Path):
    queries = _synthetic_queries(n_queries=2, per_query=3)
    list_file = tmp_path / "list.json"
    list_file.write_text(json.dumps(queries), encoding="utf-8")
    loaded = load_queries_json(list_file)
    assert len(loaded) == 2
    assert loaded[0]["queryId"] == "q0"
    assert len(loaded[0]["features"]) == 3

    # {"featureNames": reversed, "queries": [...]} -> permuted to canonical.
    reversed_names = list(reversed(FEATURE_NAMES))
    payload = {
        "featureNames": reversed_names,
        "queries": [
            {
                "queryId": "x",
                "features": [[0.8, 0.7, 0.6, 0.5, 0.4, 0.3, 0.2, 0.1]],
                "labels": [1],
            }
        ],
    }
    names_file = tmp_path / "names.json"
    names_file.write_text(json.dumps(payload), encoding="utf-8")
    parsed = load_queries_json(names_file)
    assert parsed[0]["features"] == [[0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8]]

    rows_file = tmp_path / "rows.json"
    rows_file.write_text(
        json.dumps(
            {
                "rows": [
                    {"queryId": "a", "features": [0.1] * 8, "label": 0},
                    {"queryId": "a", "features": [0.9] * 8, "label": 2},
                    {"queryId": "b", "features": [0.3] * 8, "label": 1},
                ]
            }
        ),
        encoding="utf-8",
    )
    grouped = load_queries_json(rows_file)
    assert [q["queryId"] for q in grouped] == ["a", "b"]
    assert grouped[0]["labels"] == [0, 2]
    assert grouped[1]["labels"] == [1]


def test_cli_writes_trained_artifact_and_gate_respects_overrides(tmp_path: Path):
    queries = _synthetic_queries()
    src = tmp_path / "queries.json"
    src.write_text(json.dumps(queries), encoding="utf-8")
    out = tmp_path / "ltr.json"
    rc = lightgbm_ltr.main(
        [
            "--input",
            str(src),
            "--output",
            str(out),
            "--n-estimators",
            "6",
            "--num-leaves",
            "4",
            "--max-depth",
            "2",
            "--min-rows",
            "20",
            "--min-queries",
            "2",
        ]
    )
    assert rc == 0
    payload = json.loads(out.read_text(encoding="utf-8"))
    assert payload["readiness"] == READY_STATE
    assert payload["numTrees"] == 6
    assert payload["lightgbmModel"]["feature_names"] == list(FEATURE_NAMES)

    tiny_out = tmp_path / "ltr_tiny.json"
    rc = lightgbm_ltr.main(
        [
            "--input",
            str(src),
            "--output",
            str(tiny_out),
            "--min-rows",
            "1000",
        ]
    )
    assert rc == 0
    tiny = json.loads(tiny_out.read_text(encoding="utf-8"))
    assert tiny["readiness"] == AWAITING_STATE
    assert tiny["lightgbmModel"] is None
