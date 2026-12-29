"""Phase 6 — PyTorch Two-Tower trainer, artifact export & sequential feasibility tests."""

from __future__ import annotations

import json
import math
from pathlib import Path

import numpy as np
import pytest

from are_ml.deep import seq_eval, two_tower
from are_ml.deep.seq_eval import (
    AWAITING_STATE as SEQ_AWAITING,
    FEASIBLE_STATE as SEQ_FEASIBLE,
    SeqGateConfig,
    evaluate_sequential_feasibility,
    load_sequences_json,
)
from are_ml.deep.two_tower import (
    AWAITING_STATE,
    READY_STATE,
    TwoTowerGateConfig,
    encode_user_python,
    evaluate_two_tower_artifact,
    fit_two_tower,
    load_bundle_json,
    top_k_python,
)

FIXTURES = Path(__file__).resolve().parent / "fixtures"

SMALL_GATE = TwoTowerGateConfig(
    min_interactions_gate=8, min_distinct_songs=4, min_distinct_users=2
)


def _cluster_dataset(seed: int = 11) -> tuple[list[dict], dict[str, list[float]], dict[str, list[float]]]:
    """Two taste clusters: 6 users x 6 songs; users strongly prefer one cluster's features."""
    rng = np.random.default_rng(seed)
    cluster_song = {
        "s0": 0, "s1": 0, "s2": 0,
        "s3": 1, "s4": 1, "s5": 1,
    }
    song_features: dict[str, list[float]] = {}
    for sid, c in cluster_song.items():
        vec = rng.normal(0.0, 0.15, 4) + (np.array([1.0, 0.2, -0.3, 0.1]) if c == 0 else np.array([-0.3, 0.9, 0.6, -0.5]))
        song_features[sid] = [float(x) for x in vec]
    user_cluster = {f"u{i}": (0 if i < 3 else 1) for i in range(6)}
    user_features: dict[str, list[float]] = {}
    for uid, c in user_cluster.items():
        base = np.array([1.0, 0.2, -0.3, 0.1]) if c == 0 else np.array([-0.3, 0.9, 0.6, -0.5])
        user_features[uid] = [float(x) for x in (base + rng.normal(0.0, 0.1, 4))]
    interactions: list[dict] = []
    for uid, c in user_cluster.items():
        own = [sid for sid, sc in cluster_song.items() if sc == c]
        for sid in own:
            interactions.append({"userId": uid, "songId": sid, "liked": True})
    return interactions, user_features, song_features


def test_two_tower_gate_blocks_cold_start_and_emits_null_encoders():
    interactions = [{"userId": "u1", "songId": f"s{i}", "liked": True} for i in range(5)]
    user_features = {"u1": [0.1, 0.2, 0.3, 0.4]}
    song_features = {f"s{i}": [0.1, 0.2, 0.3, 0.4] for i in range(5)}
    artifact = fit_two_tower(interactions, user_features, song_features, embedding_dim=128)
    assert artifact["readiness"] == AWAITING_STATE
    assert artifact["modelFamily"] == "two_tower"
    assert artifact["dim"] == 128
    assert artifact["userEncoder"] is None
    assert artifact["songEncoder"] is None
    assert artifact["userEmbeddings"] == {}
    assert artifact["songEmbeddings"] == {}
    assert artifact["trainingStats"]["skippedReason"] == "insufficient_interactions_gate"
    assert artifact["trainingStats"]["gate"]["ready"] is False
    assert top_k_python(artifact, "u1") == []

    # Single-user data fails the distinct-users requirement even if interactions/songs pass.
    one_user = [{"userId": "u1", "songId": f"s{i}", "liked": True} for i in range(10)]
    songs = {f"s{i}": [0.1, 0.2, 0.3, 0.4] for i in range(10)}
    gated = fit_two_tower(one_user, {"u1": [0.1, 0.2, 0.3, 0.4]}, songs, embedding_dim=16)
    assert gated["readiness"] == AWAITING_STATE
    assert gated["trainingStats"]["gate"]["ready"] is False
    assert gated["trainingStats"]["gate"]["distinctUsers"] == 1


def test_two_tower_trains_with_infonce_plus_bpr_and_exports_schema():
    interactions, user_features, song_features = _cluster_dataset(seed=5)
    artifact = fit_two_tower(
        interactions,
        user_features,
        song_features,
        embedding_dim=16,
        hidden_dims=(12,),
        epochs=12,
        batch_size=6,
        learning_rate=0.02,
        seed=9,
        gate_config=SMALL_GATE,
    )
    assert artifact["readiness"] == READY_STATE
    assert artifact["schemaVersion"] == 1
    assert artifact["modelFamily"] == "two_tower"
    assert artifact["dim"] == 16
    assert artifact["userFeatureDim"] == 4
    assert artifact["songFeatureDim"] == 4
    assert artifact["minInteractionsGate"] == 8
    assert artifact["minUsersGate"] == 2

    for key in ("userEncoder", "songEncoder"):
        enc = artifact[key]
        assert enc["inputDim"] == 4
        assert enc["outputDim"] == 16
        layers = enc["layers"]
        assert len(layers) == 2
        assert layers[0]["inFeatures"] == 4 and layers[0]["outFeatures"] == 12
        assert layers[0]["activation"] == "relu"
        assert layers[1]["inFeatures"] == 12 and layers[1]["outFeatures"] == 16
        assert layers[1]["activation"] == "l2_normalize"
        assert len(layers[1]["weight"]) == 16 and len(layers[1]["weight"][0]) == 12
        assert len(layers[1]["bias"]) == 16

    assert set(artifact["userEmbeddings"].keys()) == set(user_features.keys())
    assert set(artifact["songEmbeddings"].keys()) == set(song_features.keys())
    for vec in list(artifact["userEmbeddings"].values()) + list(artifact["songEmbeddings"].values()):
        assert len(vec) == 16
        norm = math.sqrt(sum(v * v for v in vec))
        assert norm == pytest.approx(1.0, abs=1e-5)

    stats = artifact["trainingStats"]
    assert stats["trainPositives"] == 18
    assert stats["trainUsers"] == 6
    assert stats["trainSongs"] == 6
    assert stats["epochsCompleted"] == 12
    assert len(stats["lossHistory"]) == 12
    assert math.isfinite(stats["finalLoss"])
    assert math.isfinite(stats["finalInfoNce"]) and math.isfinite(stats["finalBpr"])
    assert "in-sample" in stats["note"]
    assert stats["hyperparameters"]["loss"] == "infonce_plus_bpr"

    # Encoders and precomputed embeddings must agree (precomputed came from the same towers).
    uid = "u0"
    encoded = encode_user_python(artifact, user_features[uid])
    precomputed = artifact["userEmbeddings"][uid]
    for a, b in zip(encoded, precomputed):
        assert a == pytest.approx(b, abs=1e-5)


def test_trained_two_tower_ranks_own_cluster_above_other_cluster():
    interactions, user_features, song_features = _cluster_dataset(seed=21)
    artifact = fit_two_tower(
        interactions,
        user_features,
        song_features,
        embedding_dim=16,
        hidden_dims=(16,),
        epochs=80,
        batch_size=6,
        learning_rate=0.02,
        temperature=0.15,
        bpr_weight=0.5,
        seed=3,
        gate_config=SMALL_GATE,
    )
    assert artifact["readiness"] == READY_STATE
    own_cluster = {"s0", "s1", "s2"}
    hits = 0
    for uid in ("u0", "u1", "u2"):
        top = top_k_python(artifact, uid, k=3)
        assert len(top) == 3
        hits += sum(1 for sid, _ in top if sid in own_cluster)
    for uid in ("u3", "u4", "u5"):
        top = top_k_python(artifact, uid, k=3)
        hits += sum(1 for sid, _ in top if sid not in own_cluster)
    assert hits >= 15, f"two-tower failed to separate clusters ({hits}/18 own-cluster in top-3)"

    # Scores are sorted descending and bounded in [-1, 1]; exclude works.
    top = top_k_python(artifact, "u0", exclude={"s0"}, k=5)
    scores = [s for _, s in top]
    assert scores == sorted(scores, reverse=True)
    assert all(-1.0 <= s <= 1.0 for s in scores)
    assert all(sid != "s0" for sid, _ in top)

    # Pure-Python encoder mirror equals the Facebook AI similarity property: cosine of L2 vectors.
    probe = evaluate_two_tower_artifact(
        artifact,
        user_features,
        song_features,
        probes=[("probe", [0.3, -0.2, 0.5, 0.1])],
        top_k=3,
    )
    assert "probe" in probe["userEncoded"] and len(probe["userEncoded"]["probe"]) == 16
    assert set(probe["songEncoded"].keys()) == set(song_features.keys())
    assert probe["topK"]["u0"][0][0] in own_cluster
    seq = evaluate_two_tower_artifact(
        artifact, user_features, song_features, top_k=2
    )["topK"]["u0"]
    assert len(seq) == 2


def test_two_tower_input_validation_errors():
    interactions, user_features, song_features = _cluster_dataset()
    with pytest.raises(ValueError):
        fit_two_tower(interactions, user_features, song_features, embedding_dim=0, gate_config=SMALL_GATE)
    with pytest.raises(ValueError):
        fit_two_tower(interactions, user_features, song_features, epochs=0, gate_config=SMALL_GATE)
    with pytest.raises(ValueError):
        fit_two_tower(interactions, user_features, song_features, temperature=0.0, gate_config=SMALL_GATE)
    with pytest.raises(ValueError):
        fit_two_tower(interactions, user_features, song_features, hidden_dims=(), gate_config=SMALL_GATE)
    with pytest.raises(ValueError):
        # Missing feature vector for an interacted user once the gate opens.
        fit_two_tower(
            interactions,
            {k: v for k, v in user_features.items() if k != "u0"},
            song_features,
            gate_config=SMALL_GATE,
        )
    bad_song = dict(song_features)
    bad_song["s0"] = [0.1, float("nan"), 0.2, 0.3]
    with pytest.raises(ValueError):
        fit_two_tower(interactions, user_features, bad_song, gate_config=SMALL_GATE)


def test_cli_bundle_training_and_awaiting_artifact(tmp_path: Path):
    interactions, user_features, song_features = _cluster_dataset()
    bundle_path = tmp_path / "bundle.json"
    bundle_path.write_text(
        json.dumps(
            {
                "interactions": interactions + [{"userId": "u0", "songId": "s0", "playCount": 1, "maxCompletionRatio": 1.0}],
                "userFeatures": user_features,
                "songFeatures": song_features,
            }
        ),
        encoding="utf-8",
    )
    bundle = load_bundle_json(bundle_path)
    assert len(bundle["interactions"]) == len(interactions) + 1
    assert set(bundle["userFeatures"]) == set(user_features)

    out = tmp_path / "two_tower.json"
    rc = two_tower.main(
        [
            "--input",
            str(bundle_path),
            "--output",
            str(out),
            "--embedding-dim",
            "8",
            "--hidden-dims",
            "6",
            "--epochs",
            "4",
            "--batch-size",
            "6",
            "--min-interactions",
            "8",
            "--min-distinct-songs",
            "4",
            "--min-distinct-users",
            "2",
        ]
    )
    assert rc == 0
    payload = json.loads(out.read_text(encoding="utf-8"))
    assert payload["readiness"] == READY_STATE
    assert payload["dim"] == 8
    assert len(payload["songEmbeddings"]) == 6

    # High gate -> awaiting artifact, no model fabricated.
    awaiting_out = tmp_path / "two_tower_awaiting.json"
    rc = two_tower.main(
        [
            "--input",
            str(bundle_path),
            "--output",
            str(awaiting_out),
            "--min-interactions",
            "10000",
        ]
    )
    assert rc == 0
    awaiting = json.loads(awaiting_out.read_text(encoding="utf-8"))
    assert awaiting["readiness"] == AWAITING_STATE
    assert awaiting["userEncoder"] is None and awaiting["songEncoder"] is None


def test_committed_fixture_is_consistent_with_exported_artifact():
    artifact = json.loads((FIXTURES / "two_tower_artifact.json").read_text(encoding="utf-8"))
    expected = json.loads((FIXTURES / "two_tower_expected.json").read_text(encoding="utf-8"))
    assert artifact["readiness"] == READY_STATE
    assert artifact["dim"] == expected["dim"]
    bundle = expected["bundle"]
    result = evaluate_two_tower_artifact(
        artifact,
        bundle["userFeatures"],
        bundle["songFeatures"],
        probes=[
            ("u0", bundle["userFeatures"]["u0"]),
            ("probe", expected["probeUserFeatures"]),
        ],
        top_k=expected["topK"],
    )
    for name, want in expected["userEncoded"].items():
        got = result["userEncoded"][name]
        assert len(got) == len(want)
        for a, b in zip(got, want):
            assert a == pytest.approx(b, abs=1e-5)
    for name, want in expected["songEncoded"].items():
        got = result["songEncoded"][name]
        for a, b in zip(got, want):
            assert a == pytest.approx(b, abs=1e-5)
    for uid, want_list in expected["topKByUser"].items():
        got_list = result["topK"][uid]
        assert len(got_list) == len(want_list)
        for (gs, gsc), (ws, wsc) in zip(got_list, want_list):
            assert gs == ws
            assert gsc == pytest.approx(wsc, abs=1e-5)


# ---------------------------------------------------------------------------
# Sequential architecture feasibility (seq_eval.py)
# ---------------------------------------------------------------------------


def test_seq_eval_blocks_short_sequences_honestly():
    short = [{"userId": f"u{i}", "songIds": ["s1", "s2"]} for i in range(3)]
    report = evaluate_sequential_feasibility(short)
    assert report["readiness"] == SEQ_AWAITING
    assert report["recommendedArchitecture"] is None
    assert report["metrics"] is None
    assert report["dataStats"]["usersWithSequences"] == 3
    assert report["dataStats"]["totalEvents"] == 6
    assert report["dataStats"]["avgSequenceLength"] == pytest.approx(2.0)
    assert report["dataStats"]["maxSequenceLength"] == 2
    names = [a["name"] for a in report["architectures"]]
    assert names == ["sasrec", "gru4rec", "bert4rec"]
    for arch in report["architectures"]:
        assert arch["readiness"] == SEQ_AWAITING
        assert arch["meetsDataGate"] is False
        assert arch["metrics"] is None
        assert arch["estimatedParams"] > 0
        assert any(req.startswith("usersWithSequences") for req in arch["missingRequirements"])
        assert any(req.startswith("totalEvents") for req in arch["missingRequirements"])
        assert any(req.startswith("avgSequenceLength") for req in arch["missingRequirements"])
    assert "No sequential model is trained" in report["note"]

    # Empty input is safe and still reports awaiting state.
    empty = evaluate_sequential_feasibility([])
    assert empty["readiness"] == SEQ_AWAITING
    assert empty["dataStats"]["sequenceCount"] == 0
    assert empty["dataStats"]["avgSequenceLength"] == 0.0
    for arch in empty["architectures"]:
        assert arch["missingRequirements"]


def test_seq_eval_marks_feasible_when_long_sequence_gate_is_met():
    sequences = [
        {
            "userId": f"u{i}",
            "songIds": [f"s{(i * 7 + j * 3) % 40}" for j in range(10)],
        }
        for i in range(60)
    ]
    report = evaluate_sequential_feasibility(sequences)
    assert report["readiness"] == SEQ_FEASIBLE
    assert report["recommendedArchitecture"] == "sasrec"
    stats = report["dataStats"]
    assert stats["usersWithSequences"] == 60
    assert stats["totalEvents"] == 600
    assert stats["avgSequenceLength"] == pytest.approx(10.0)
    assert stats["sequencesMeetingMinLen"] == 60
    assert stats["uniqueSongs"] == 40
    for arch in report["architectures"]:
        assert arch["readiness"] == SEQ_FEASIBLE
        assert arch["meetsDataGate"] is True
        assert arch["missingRequirements"] == []
        assert arch["metrics"] is None, "seq_eval must never fabricate metrics"
    by_name = {a["name"]: a for a in report["architectures"]}
    assert by_name["gru4rec"]["estimatedParams"] < by_name["sasrec"]["estimatedParams"]
    assert by_name["bert4rec"]["estimatedParams"] > 0

    # BERT4Rec requires double the dense sequences for masking -> awaiting while SASRec/GRU pass.
    strict = evaluate_sequential_feasibility(
        sequences[:25],
        config=SeqGateConfig(
            min_users_with_sequences=20,
            min_total_events=200,
            min_avg_sequence_length=5.0,
            min_sequences_meeting_min_len=20,
        ),
    )
    assert strict["readiness"] == SEQ_FEASIBLE
    by_name = {a["name"]: a for a in strict["architectures"]}
    assert by_name["sasrec"]["meetsDataGate"] is True
    assert by_name["bert4rec"]["meetsDataGate"] is False
    assert any(r.startswith("sequencesMeetingMinLen>=2x") for r in by_name["bert4rec"]["missingRequirements"])
    assert strict["recommendedArchitecture"] == "sasrec"


def test_seq_eval_loader_and_cli(tmp_path: Path):
    payload = {
        "interactions": [
            {"userId": "u1", "songId": "s2", "occurredAt": 20},
            {"userId": "u1", "songId": "s1", "occurredAt": 10},
            {"userId": "u2", "songId": "s3", "occurredAt": 5},
        ]
    }
    src = tmp_path / "interactions.json"
    src.write_text(json.dumps(payload), encoding="utf-8")
    loaded = load_sequences_json(src)
    assert loaded[0] == {"userId": "u1", "songIds": ["s1", "s2"]}
    assert loaded[1] == {"userId": "u2", "songIds": ["s3"]}

    seq_src = tmp_path / "sequences.json"
    seq_src.write_text(json.dumps({"sequences": [{"userId": "u1", "events": [{"songId": "a"}, {"songId": "b"}]}]}), encoding="utf-8")
    assert load_sequences_json(seq_src) == [{"userId": "u1", "songIds": ["a", "b"]}]

    out = tmp_path / "seq_report.json"
    rc = seq_eval.main(["--input", str(src), "--output", str(out)])
    assert rc == 0
    report = json.loads(out.read_text(encoding="utf-8"))
    assert report["readiness"] == SEQ_AWAITING
    assert report["metrics"] is None
    assert len(report["architectures"]) == 3
