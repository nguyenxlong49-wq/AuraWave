"""PyTorch Two-Tower retrieval trainer & JSON exporter for ARE (Phase 6).

Architecture
------------
- ``UserEncoder``: MLP ``user_feature_dim -> hidden_dims -> 128`` with L2-normalized output.
- ``SongEncoder``: MLP ``song_feature_dim -> hidden_dims -> 128`` with L2-normalized output.
- Loss: in-batch InfoNCE (temperature-scaled cross entropy with label smoothing to soften
  false negatives) + weighted BPR loss over uniform catalog negatives.

Negative-sampling policy
------------------------
Interactions with non-positive implicit weight (skip-only / dislike-only) are **excluded**
from the training set entirely — they are never forced to be positives. Unplayed songs are
never written back as negative feedback; uniform catalog samples are used purely as a
ranking-objective proxy inside BPR/InfoNCE, never persisted as user feedback.

Artifact schema (camelCase) is locked with ``rust-backend/src/are/two_tower.rs``.
When the locked CF data volume gate is closed, the artifact is exported with
``readiness = "pipeline_ready_awaiting_volume"``, ``userEncoder = songEncoder = null`` and
empty embedding maps. No model is fabricated.

Usage::

    py -m are_ml.deep.two_tower --input bundle.json --output two_tower.json
"""

from __future__ import annotations

import argparse
import json
import math
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Mapping, Sequence

from ..collab.common import (
    GateConfig,
    evaluate_gate,
    implicit_feedback_weight,
    write_json,
)

SCHEMA_VERSION = 1
READY_STATE = "active_production"
AWAITING_STATE = "pipeline_ready_awaiting_volume"
DEFAULT_EMBEDDING_DIM = 128


@dataclass(frozen=True)
class TwoTowerGateConfig:
    min_interactions_gate: int = 20
    min_distinct_songs: int = 8
    min_distinct_users: int = 2


def _camel(record: Mapping[str, Any], snake: str, camel: str, default: Any = None) -> Any:
    if snake in record:
        return record[snake]
    if camel in record:
        return record[camel]
    return default


def _extract_positives(interactions: Sequence[Mapping[str, Any]]) -> list[tuple[str, str]]:
    """Positive (user, song) pairs sorted deterministically; weight must be > 0."""
    counts: dict[tuple[str, str], float] = {}
    for row in interactions:
        uid = str(_camel(row, "user_id", "userId", "") or "")
        sid = str(_camel(row, "song_id", "songId", "") or "")
        if not uid or not sid:
            continue
        w = implicit_feedback_weight(row)
        if not math.isfinite(w):
            continue
        counts[(uid, sid)] = counts.get((uid, sid), 0.0) + w
    positives = [(u, s) for (u, s), w in counts.items() if w > 1e-12]
    positives.sort()
    return positives


def _evaluate_two_tower_gate(
    interactions: Sequence[Mapping[str, Any]], cfg: TwoTowerGateConfig
) -> dict[str, Any]:
    base = evaluate_gate(
        interactions,
        GateConfig(
            min_interactions_gate=cfg.min_interactions_gate,
            min_distinct_songs=cfg.min_distinct_songs,
        ),
    )
    users = int(base.get("distinctUsers", 0))
    ready = bool(base["ready"]) and users >= cfg.min_distinct_users
    return {
        **base,
        "ready": ready,
        "state": READY_STATE if ready else AWAITING_STATE,
        "minDistinctUsers": cfg.min_distinct_users,
    }


def _clean_vector(vec: Sequence[float], dim: int, name: str) -> list[float]:
    if len(vec) != dim:
        raise ValueError(f"{name} must have length {dim}, got {len(vec)}")
    out = [float(v) for v in vec]
    if any(not math.isfinite(v) for v in out):
        raise ValueError(f"{name} contains non-finite values")
    return out


def _round_list(values: Sequence[float], digits: int = 6) -> list[float]:
    return [round(float(v), digits) for v in values]


def _round_matrix(rows: Sequence[Sequence[float]], digits: int = 6) -> list[list[float]]:
    return [[round(float(v), digits) for v in row] for row in rows]


def _build_mlp(input_dim: int, hidden_dims: Sequence[int], embedding_dim: int) -> Any:
    import torch.nn as nn

    dims = [int(input_dim), *[int(h) for h in hidden_dims], int(embedding_dim)]
    layers: list[Any] = []
    for i in range(len(dims) - 1):
        layers.append(nn.Linear(dims[i], dims[i + 1]))
        if i < len(dims) - 2:
            layers.append(nn.ReLU())
    return nn.Sequential(*layers)


def _export_encoder(model: Any, activation_hidden: str = "relu") -> dict[str, Any]:
    """Exports an ``nn.Sequential`` of Linear/ReLU into the Rust ``MlpEncoder`` JSON."""
    import torch.nn as nn

    linear_layers: list[Any] = [m for m in model if isinstance(m, nn.Linear)]
    if not linear_layers:
        raise ValueError("encoder has no linear layers")
    exported: list[dict[str, Any]] = []
    for idx, linear in enumerate(linear_layers):
        is_last = idx == len(linear_layers) - 1
        weight = linear.weight.detach().cpu().numpy().tolist()  # (out, in)
        bias = linear.bias.detach().cpu().numpy().tolist()  # (out,)
        exported.append(
            {
                "inFeatures": int(linear.in_features),
                "outFeatures": int(linear.out_features),
                "weight": _round_matrix(weight),
                "bias": _round_list(bias),
                "activation": "l2_normalize" if is_last else activation_hidden,
            }
        )
    return {
        "inputDim": int(linear_layers[0].in_features),
        "outputDim": int(linear_layers[-1].out_features),
        "layers": exported,
    }


def encode_with_artifact(encoder: Mapping[str, Any], features: Sequence[float]) -> list[float]:
    """Pure-Python (f64) mirror of Rust ``MlpEncoder::encode`` for parity tests."""
    x = [float(v) for v in features]
    if len(x) != int(encoder["inputDim"]):
        raise ValueError(
            f"feature length {len(x)} != encoder inputDim {encoder['inputDim']}"
        )
    for layer in encoder["layers"]:
        in_f = int(layer["inFeatures"])
        out_f = int(layer["outFeatures"])
        if len(x) != in_f:
            raise ValueError("layer input dimension mismatch")
        weight = layer["weight"]
        bias = layer["bias"]
        y = [float(bias[o]) for o in range(out_f)]
        for o in range(out_f):
            row = weight[o]
            acc = float(bias[o])
            for i in range(in_f):
                acc += float(row[i]) * x[i]
            y[o] = acc
        act = str(layer["activation"])
        if act == "relu":
            y = [v if v > 0.0 else 0.0 for v in y]
        elif act == "tanh":
            y = [math.tanh(v) for v in y]
        elif act == "gelu":
            y = [0.5 * v * (1.0 + math.erf(v / math.sqrt(2.0))) for v in y]
        elif act == "linear":
            pass
        elif act == "l2_normalize":
            norm = math.sqrt(sum(v * v for v in y))
            if norm > 1e-12:
                y = [v / norm for v in y]
        else:
            raise ValueError(f"unsupported activation '{act}'")
        x = y
    return x


def encode_user_python(artifact: Mapping[str, Any], features: Sequence[float]) -> list[float]:
    return encode_with_artifact(artifact["userEncoder"], features)


def encode_song_python(artifact: Mapping[str, Any], features: Sequence[float]) -> list[float]:
    return encode_with_artifact(artifact["songEncoder"], features)


def _cosine(a: Sequence[float], b: Sequence[float]) -> float:
    if len(a) != len(b) or not a:
        return 0.0
    na = math.sqrt(sum(float(x) * float(x) for x in a))
    nb = math.sqrt(sum(float(x) * float(x) for x in b))
    if na <= 1e-12 or nb <= 1e-12:
        return 0.0
    dot = sum(float(x) * float(y) for x, y in zip(a, b))
    return max(-1.0, min(1.0, dot / (na * nb)))


def top_k_python(
    artifact: Mapping[str, Any],
    user_id: str,
    *,
    exclude: set[str] | None = None,
    k: int = 10,
    user_features: Sequence[float] | None = None,
) -> list[tuple[str, float]]:
    """Offline retrieval from an exported artifact; mirrors ``TwoTowerRetriever``."""
    if artifact.get("readiness") != READY_STATE:
        return []
    user_vec: Sequence[float] | None = artifact.get("userEmbeddings", {}).get(user_id)
    if user_vec is None and user_features is not None:
        user_vec = encode_user_python(artifact, user_features)
    if user_vec is None:
        return []
    skipped = set(exclude or ())
    scored: list[tuple[str, float]] = []
    for song_id, vec in artifact.get("songEmbeddings", {}).items():
        if song_id in skipped:
            continue
        scored.append((song_id, _cosine(user_vec, vec)))
    scored.sort(key=lambda kv: (-kv[1], kv[0]))
    return scored[: max(0, k)]


def export_two_tower_artifact(
    *,
    user_encoder: Mapping[str, Any],
    song_encoder: Mapping[str, Any],
    user_embeddings: Mapping[str, Sequence[float]],
    song_embeddings: Mapping[str, Sequence[float]],
    semver: str,
    dim: int,
    gate: Mapping[str, Any],
    training_stats: Mapping[str, Any],
) -> dict[str, Any]:
    """Builds the JSON artifact consumed by Rust ``two_tower.rs``."""
    if dim <= 0:
        raise ValueError("dim must be > 0")
    return {
        "schemaVersion": SCHEMA_VERSION,
        "modelFamily": "two_tower",
        "semver": semver,
        "dim": int(dim),
        "readiness": READY_STATE if gate.get("ready") else AWAITING_STATE,
        "minInteractionsGate": int(gate.get("minInteractionsGate", 0)),
        "minUsersGate": int(gate.get("minDistinctUsers", 0)),
        "minDistinctSongs": int(gate.get("minDistinctSongs", 0)),
        "userFeatureDim": int(user_encoder["inputDim"]),
        "songFeatureDim": int(song_encoder["inputDim"]),
        "userEncoder": dict(user_encoder),
        "songEncoder": dict(song_encoder),
        "userEmbeddings": {
            str(uid): _round_list(vec) for uid, vec in sorted(user_embeddings.items())
        },
        "songEmbeddings": {
            str(sid): _round_list(vec) for sid, vec in sorted(song_embeddings.items())
        },
        "trainingStats": dict(training_stats),
    }


def fit_two_tower(
    interactions: Sequence[Mapping[str, Any]],
    user_features: Mapping[str, Sequence[float]],
    song_features: Mapping[str, Sequence[float]],
    *,
    semver: str = "0.1.0",
    embedding_dim: int = DEFAULT_EMBEDDING_DIM,
    hidden_dims: Sequence[int] = (64,),
    epochs: int = 30,
    batch_size: int = 32,
    learning_rate: float = 0.01,
    temperature: float = 0.2,
    bpr_weight: float = 0.5,
    label_smoothing: float = 0.05,
    seed: int = 42,
    gate_config: TwoTowerGateConfig | None = None,
) -> dict[str, Any]:
    """Trains the Two-Tower encoders with InfoNCE + BPR and exports a Rust-ready artifact."""
    if embedding_dim <= 0:
        raise ValueError("embedding_dim must be > 0")
    if epochs <= 0:
        raise ValueError("epochs must be > 0")
    if batch_size <= 0:
        raise ValueError("batch_size must be > 0")
    if temperature <= 0 or not math.isfinite(temperature):
        raise ValueError("temperature must be > 0")
    if learning_rate <= 0:
        raise ValueError("learning_rate must be > 0")
    if not (0.0 <= label_smoothing < 1.0):
        raise ValueError("label_smoothing must be in [0, 1)")
    if bpr_weight < 0:
        raise ValueError("bpr_weight must be >= 0")
    if not hidden_dims or any(int(h) <= 0 for h in hidden_dims):
        raise ValueError("hidden_dims must contain positive integers")

    cfg = gate_config or TwoTowerGateConfig()
    gate = _evaluate_two_tower_gate(interactions, cfg)
    hyper = {
        "embeddingDim": int(embedding_dim),
        "hiddenDims": [int(h) for h in hidden_dims],
        "epochs": int(epochs),
        "batchSize": int(batch_size),
        "learningRate": float(learning_rate),
        "temperature": float(temperature),
        "bprWeight": float(bpr_weight),
        "labelSmoothing": float(label_smoothing),
        "seed": int(seed),
        "loss": "infonce_plus_bpr",
    }

    user_dim = len(next(iter(user_features.values()))) if user_features else 0
    song_dim = len(next(iter(song_features.values()))) if song_features else 0
    if user_features:
        for uid, vec in user_features.items():
            _clean_vector(vec, user_dim, f"user_features[{uid}]")
    if song_features:
        for sid, vec in song_features.items():
            _clean_vector(vec, song_dim, f"song_features[{sid}]")

    base_stats: dict[str, Any] = {"gate": gate, "hyperparameters": hyper}
    if not gate["ready"]:
        # Awaiting artifacts intentionally carry `null` encoders and empty embedding maps:
        # no model was trained, and Rust never serves an untrained tower.
        return {
            "schemaVersion": SCHEMA_VERSION,
            "modelFamily": "two_tower",
            "semver": semver,
            "dim": int(embedding_dim),
            "readiness": AWAITING_STATE,
            "minInteractionsGate": int(gate.get("minInteractionsGate", cfg.min_interactions_gate)),
            "minUsersGate": int(cfg.min_distinct_users),
            "minDistinctSongs": int(gate.get("minDistinctSongs", cfg.min_distinct_songs)),
            "userFeatureDim": max(1, user_dim),
            "songFeatureDim": max(1, song_dim),
            "userEncoder": None,
            "songEncoder": None,
            "userEmbeddings": {},
            "songEmbeddings": {},
            "trainingStats": {
                **base_stats,
                "skippedReason": "insufficient_interactions_gate",
            },
        }

    positives = _extract_positives(interactions)
    if not positives:
        raise ValueError("gate opened but no positive interactions were found")

    user_ids = sorted({u for u, _ in positives})
    song_ids = sorted({s for _, s in positives})
    for uid in user_ids:
        if uid not in user_features:
            raise ValueError(f"missing user feature vector for '{uid}'")
    for sid in song_ids:
        if sid not in song_features:
            raise ValueError(f"missing song feature vector for '{sid}'")
    if user_dim <= 0 or song_dim <= 0:
        raise ValueError("user/song feature vectors must be non-empty")

    try:
        import torch
        import torch.nn.functional as F
    except Exception as exc:  # pragma: no cover - torch is part of the [deep] extra
        raise RuntimeError(
            "torch is required for Two-Tower training (pip install 'aurawave-are-ml[deep]')"
        ) from exc

    torch.manual_seed(int(seed))
    user_index = {uid: i for i, uid in enumerate(user_ids)}
    song_index = {sid: i for i, sid in enumerate(song_ids)}
    user_tensor = torch.tensor(
        [[float(v) for v in user_features[uid]] for uid in user_ids], dtype=torch.float32
    )
    song_tensor = torch.tensor(
        [[float(v) for v in song_features[sid]] for sid in song_ids], dtype=torch.float32
    )
    pair_u = torch.tensor([user_index[u] for u, _ in positives], dtype=torch.long)
    pair_s = torch.tensor([song_index[s] for _, s in positives], dtype=torch.long)

    positive_sets: dict[int, set[int]] = {i: set() for i in range(len(user_ids))}
    for u, s in positives:
        positive_sets[user_index[u]].add(song_index[s])

    user_encoder = _build_mlp(user_dim, hidden_dims, embedding_dim)
    song_encoder = _build_mlp(song_dim, hidden_dims, embedding_dim)
    params = list(user_encoder.parameters()) + list(song_encoder.parameters())
    optimizer = torch.optim.Adam(params, lr=float(learning_rate))
    gen = torch.Generator().manual_seed(int(seed))
    n_pairs = len(positives)

    def enc_user(idx: Any) -> Any:
        return F.normalize(user_encoder(user_tensor[idx]), p=2, dim=-1)

    def enc_song(idx: Any) -> Any:
        return F.normalize(song_encoder(song_tensor[idx]), p=2, dim=-1)

    epoch_losses: list[float] = []
    epoch_infonce: list[float] = []
    epoch_bpr: list[float] = []
    user_encoder.train()
    song_encoder.train()
    for _epoch in range(int(epochs)):
        perm = torch.randperm(n_pairs, generator=gen)
        total_loss = 0.0
        total_nce = 0.0
        total_bpr = 0.0
        batches = 0
        for start in range(0, n_pairs, int(batch_size)):
            batch_idx = perm[start : start + int(batch_size)]
            if batch_idx.numel() < 2:
                continue
            bu = pair_u[batch_idx]
            bs = pair_s[batch_idx]
            u_emb = enc_user(bu)
            s_emb = enc_song(bs)

            # In-batch InfoNCE with label smoothing (softens assumed negatives).
            logits = (u_emb @ s_emb.T) / float(temperature)
            targets = torch.arange(bu.numel(), dtype=torch.long)
            nce = F.cross_entropy(logits, targets, label_smoothing=float(label_smoothing))

            # BPR against uniform catalog samples that the user has not positively engaged
            # (never persisted as negative user feedback — objective proxy only).
            neg_idx = []
            for row_i, u_i in enumerate(bu.tolist()):
                pos_s = int(bs[row_i].item())
                chosen = pos_s
                for _ in range(16):
                    cand = int(torch.randint(len(song_ids), (1,), generator=gen).item())
                    if cand != pos_s and cand not in positive_sets[u_i]:
                        chosen = cand
                        break
                neg_idx.append(chosen)
            neg_tensor = torch.tensor(neg_idx, dtype=torch.long)
            neg_emb = enc_song(neg_tensor)
            pos_scores = (u_emb * s_emb).sum(dim=-1)
            neg_scores = (u_emb * neg_emb).sum(dim=-1)
            bpr = -F.logsigmoid(pos_scores - neg_scores).mean()

            loss = nce + float(bpr_weight) * bpr
            optimizer.zero_grad()
            loss.backward()
            optimizer.step()
            total_loss += float(loss.item())
            total_nce += float(nce.item())
            total_bpr += float(bpr.item())
            batches += 1
        if batches > 0:
            epoch_losses.append(total_loss / batches)
            epoch_infonce.append(total_nce / batches)
            epoch_bpr.append(total_bpr / batches)

    user_encoder.eval()
    song_encoder.eval()
    with torch.no_grad():
        all_user_emb = F.normalize(user_encoder(user_tensor), p=2, dim=-1).cpu().numpy().tolist()
        all_song_emb = F.normalize(song_encoder(song_tensor), p=2, dim=-1).cpu().numpy().tolist()

    # Embeddings for every song/user that has a feature vector (encoded via the trained tower).
    extra_users = sorted(uid for uid in user_features if uid not in user_index)
    extra_songs = sorted(sid for sid in song_features if sid not in song_index)
    with torch.no_grad():
        if extra_users:
            extra_u_t = torch.tensor(
                [[float(v) for v in user_features[uid]] for uid in extra_users], dtype=torch.float32
            )
            extra_u = F.normalize(user_encoder(extra_u_t), p=2, dim=-1).cpu().numpy().tolist()
        else:
            extra_u = []
        if extra_songs:
            extra_s_t = torch.tensor(
                [[float(v) for v in song_features[sid]] for sid in extra_songs], dtype=torch.float32
            )
            extra_s = F.normalize(song_encoder(extra_s_t), p=2, dim=-1).cpu().numpy().tolist()
        else:
            extra_s = []

    user_embeddings: dict[str, list[float]] = {
        uid: all_user_emb[i] for i, uid in enumerate(user_ids)
    }
    user_embeddings.update({uid: extra_u[i] for i, uid in enumerate(extra_users)})
    song_embeddings: dict[str, list[float]] = {
        sid: all_song_emb[i] for i, sid in enumerate(song_ids)
    }
    song_embeddings.update({sid: extra_s[i] for i, sid in enumerate(extra_songs)})

    training_stats: dict[str, Any] = {
        "gate": gate,
        "hyperparameters": hyper,
        "trainPositives": n_pairs,
        "trainUsers": len(user_ids),
        "trainSongs": len(song_ids),
        "epochsCompleted": len(epoch_losses),
        "finalLoss": round(epoch_losses[-1], 6) if epoch_losses else None,
        "finalInfoNce": round(epoch_infonce[-1], 6) if epoch_infonce else None,
        "finalBpr": round(epoch_bpr[-1], 6) if epoch_bpr else None,
        "lossHistory": [round(v, 6) for v in epoch_losses],
        "note": "training objective in-sample only; held-out metrics belong to evaluation/metrics.py",
    }
    return export_two_tower_artifact(
        user_encoder=_export_encoder(user_encoder),
        song_encoder=_export_encoder(song_encoder),
        user_embeddings=user_embeddings,
        song_embeddings=song_embeddings,
        semver=semver,
        dim=embedding_dim,
        gate=gate,
        training_stats=training_stats,
    )


def evaluate_two_tower_artifact(
    artifact: Mapping[str, Any],
    user_features: Mapping[str, Sequence[float]],
    song_features: Mapping[str, Sequence[float]],
    *,
    probes: Sequence[tuple[str, Sequence[float]]] | None = None,
    top_k: int = 5,
    exclude: set[str] | None = None,
) -> dict[str, Any]:
    """Deterministic probe outputs used by tests & parity checks with Rust."""
    if artifact.get("readiness") != READY_STATE:
        return {"userEncoded": {}, "songEncoded": {}, "topK": {}}
    user_encoded: dict[str, list[float]] = {}
    song_encoded: dict[str, list[float]] = {}
    for name, vec in (probes or []):
        user_encoded[name] = encode_user_python(artifact, vec)
    for name, vec in song_features.items():
        song_encoded[name] = encode_song_python(artifact, vec)
    topk: dict[str, list[list[Any]]] = {}
    for uid in artifact.get("userEmbeddings", {}):
        topk[uid] = [
            [sid, score]
            for sid, score in top_k_python(artifact, uid, exclude=exclude, k=top_k)
        ]
    return {"userEncoded": user_encoded, "songEncoded": song_encoded, "topK": topk}


def load_two_tower_artifact(path: str | Path) -> dict[str, Any]:
    return json.loads(Path(path).read_text(encoding="utf-8"))


def load_bundle_json(path: str | Path) -> dict[str, Any]:
    """Loads a training bundle: interactions + user/song feature maps."""
    payload = json.loads(Path(path).read_text(encoding="utf-8"))
    if not isinstance(payload, dict):
        raise ValueError("two-tower bundle must be a JSON object")
    interactions = payload.get("interactions", [])
    user_features = payload.get("userFeatures", payload.get("user_features", {}))
    song_features = payload.get("songFeatures", payload.get("song_features", {}))
    if not isinstance(interactions, list) or not isinstance(user_features, dict) or not isinstance(song_features, dict):
        raise ValueError("bundle needs interactions[], userFeatures{} and songFeatures{}")
    return {
        "interactions": interactions,
        "userFeatures": user_features,
        "songFeatures": song_features,
    }


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Train ARE PyTorch Two-Tower encoders")
    parser.add_argument("--input", required=True, help="bundle JSON with interactions/userFeatures/songFeatures")
    parser.add_argument("--output", required=True)
    parser.add_argument("--semver", default="0.1.0")
    parser.add_argument("--embedding-dim", type=int, default=DEFAULT_EMBEDDING_DIM)
    parser.add_argument("--hidden-dims", default="64", help="comma-separated hidden layer sizes")
    parser.add_argument("--epochs", type=int, default=30)
    parser.add_argument("--batch-size", type=int, default=32)
    parser.add_argument("--learning-rate", type=float, default=0.01)
    parser.add_argument("--temperature", type=float, default=0.2)
    parser.add_argument("--bpr-weight", type=float, default=0.5)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--min-interactions", type=int, default=20)
    parser.add_argument("--min-distinct-songs", type=int, default=8)
    parser.add_argument("--min-distinct-users", type=int, default=2)
    args = parser.parse_args(argv)

    bundle = load_bundle_json(args.input)
    hidden = [int(x) for x in args.hidden_dims.split(",") if x.strip()]
    artifact = fit_two_tower(
        bundle["interactions"],
        bundle["userFeatures"],
        bundle["songFeatures"],
        semver=args.semver,
        embedding_dim=args.embedding_dim,
        hidden_dims=hidden,
        epochs=args.epochs,
        batch_size=args.batch_size,
        learning_rate=args.learning_rate,
        temperature=args.temperature,
        bpr_weight=args.bpr_weight,
        seed=args.seed,
        gate_config=TwoTowerGateConfig(
            min_interactions_gate=args.min_interactions,
            min_distinct_songs=args.min_distinct_songs,
            min_distinct_users=args.min_distinct_users,
        ),
    )
    out = write_json(args.output, artifact)
    print(
        f"[two_tower] readiness={artifact['readiness']} dim={artifact['dim']} "
        f"users={len(artifact['userEmbeddings'])} songs={len(artifact['songEmbeddings'])} -> {out}"
    )
    return 0


if __name__ == "__main__":  # pragma: no cover
    raise SystemExit(main())
