"""Sequential recommendation integration feasibility (SASRec, GRU4Rec, BERT4Rec).

This module performs a **quantitative feasibility & data-gate evaluation only**. It never
trains a model or reports invented accuracy metrics. When listening sequences are too short
or too sparse, every architecture reports ``pipeline_ready_awaiting_volume`` together with an
exact list of missing requirements. When the data gate is met, the report describes the
recommended architecture, parameter budget, and the exact integration contract — real
offline metrics must then come from an actual training run and temporal evaluation split.

Usage::

    py -m are_ml.deep.seq_eval --input sequences.json --output seq_feasibility.json
"""

from __future__ import annotations

import argparse
import json
import math
import statistics
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Mapping, Sequence

from ..collab.common import write_json

SCHEMA_VERSION = 1
FEASIBLE_STATE = "feasible_for_integration"
AWAITING_STATE = "pipeline_ready_awaiting_volume"


@dataclass(frozen=True)
class SeqGateConfig:
    """Minimum long-sequence data volume required before training sequence models."""

    min_users_with_sequences: int = 20
    min_total_events: int = 500
    min_avg_sequence_length: float = 5.0
    min_sequences_meeting_min_len: int = 20
    min_sequence_length: int = 5


def _torch_available() -> bool:
    try:
        import torch  # type: ignore  # noqa: F401

        return True
    except Exception:
        return False


def _normalize_sequence_entry(entry: Mapping[str, Any]) -> dict[str, Any]:
    user_id = str(entry.get("userId", entry.get("user_id", "")) or "")
    raw_ids = entry.get("songIds")
    if raw_ids is None:
        raw_ids = entry.get("song_ids")
    if raw_ids is None:
        events = entry.get("events", [])
        if isinstance(events, list):
            raw_ids = [
                ev.get("songId", ev.get("song_id", ""))
                for ev in events
                if isinstance(ev, Mapping)
            ]
        else:
            raw_ids = []
    song_ids = [str(s) for s in raw_ids if s is not None and str(s) != ""]
    return {"userId": user_id, "songIds": song_ids}


def load_sequences_json(path: str | Path) -> list[dict[str, Any]]:
    """Loads listening sequences from JSON (list, ``{"sequences": [...]}``, or interactions)."""
    payload = json.loads(Path(path).read_text(encoding="utf-8"))
    if isinstance(payload, list):
        entries = payload
    elif isinstance(payload, dict) and "sequences" in payload:
        entries = payload["sequences"]
    elif isinstance(payload, dict) and "interactions" in payload:
        grouped: dict[str, list[tuple[float, str]]] = {}
        order: list[str] = []
        for i, row in enumerate(payload["interactions"]):
            if not isinstance(row, Mapping):
                continue
            uid = str(row.get("userId", row.get("user_id", "")) or "")
            sid = str(row.get("songId", row.get("song_id", "")) or "")
            if not uid or not sid:
                continue
            ts = row.get("occurredAt", row.get("occurred_at", row.get("timestamp", i)))
            try:
                ts_f = float(ts)
            except (TypeError, ValueError):
                ts_f = float(i)
            if uid not in grouped:
                grouped[uid] = []
                order.append(uid)
            grouped[uid].append((ts_f, sid))
        entries = [
            {
                "userId": uid,
                "songIds": [sid for _, sid in sorted(grouped[uid], key=lambda p: p[0])],
            }
            for uid in order
        ]
    else:
        raise ValueError("sequences JSON must be a list or {'sequences': [...]} / {'interactions': [...]}")
    return [_normalize_sequence_entry(e) for e in entries if isinstance(e, Mapping)]


def _estimated_params(architecture: str, unique_songs: int, dim: int = 128) -> int:
    """Rough parameter budget estimate (embedding table + encoder blocks)."""
    embed = unique_songs * dim
    if architecture == "sasrec":
        # 2 transformer blocks: self-attention (4*d^2) + FFN (2*d*2d) per block + pos emb
        blocks = 2
        per_block = 4 * dim * dim + 2 * dim * (2 * dim)
        return int(embed + blocks * per_block + 50 * dim)
    if architecture == "gru4rec":
        # 3 gates: W_ih (3d*d) + W_hh (3d*d) + biases
        return int(embed + 3 * dim * dim + 3 * dim * dim + 6 * dim)
    if architecture == "bert4rec":
        blocks = 2
        per_block = 4 * dim * dim + 2 * dim * (2 * dim)
        return int(embed + 1 * dim + blocks * per_block + 64 * dim)
    raise ValueError(f"unknown architecture '{architecture}'")


def evaluate_sequential_feasibility(
    sequences: Sequence[Mapping[str, Any]],
    *,
    config: SeqGateConfig | None = None,
    embedding_dim: int = 128,
) -> dict[str, Any]:
    """Evaluates whether long-sequence data is sufficient for SASRec/GRU4Rec/BERT4Rec."""
    cfg = config or SeqGateConfig()
    if embedding_dim <= 0:
        raise ValueError("embedding_dim must be > 0")
    if cfg.min_sequence_length <= 0:
        raise ValueError("min_sequence_length must be > 0")

    lengths: list[int] = []
    songs: set[str] = set()
    users: set[str] = set()
    total_events = 0
    for entry in sequences:
        norm = _normalize_sequence_entry(entry)
        n = len(norm["songIds"])
        if n <= 0:
            continue
        lengths.append(n)
        songs.update(norm["songIds"])
        if norm["userId"]:
            users.add(norm["userId"])
        total_events += n

    avg_len = (total_events / len(lengths)) if lengths else 0.0
    median_len = float(statistics.median(lengths)) if lengths else 0.0
    max_len = max(lengths) if lengths else 0
    seq_meeting = sum(1 for n in lengths if n >= cfg.min_sequence_length)
    unique_songs = len(songs)
    repeat_rate = 1.0 - (unique_songs / total_events) if total_events > 0 else 0.0

    data_stats = {
        "usersWithSequences": len(users),
        "sequenceCount": len(lengths),
        "totalEvents": total_events,
        "avgSequenceLength": round(avg_len, 4),
        "medianSequenceLength": round(median_len, 4),
        "maxSequenceLength": max_len,
        "sequencesMeetingMinLen": seq_meeting,
        "uniqueSongs": unique_songs,
        "repeatRate": round(repeat_rate, 4),
    }
    gate = {
        "minUsersWithSequences": cfg.min_users_with_sequences,
        "minTotalEvents": cfg.min_total_events,
        "minAvgSequenceLength": cfg.min_avg_sequence_length,
        "minSequencesMeetingMinLen": cfg.min_sequences_meeting_min_len,
        "minSequenceLength": cfg.min_sequence_length,
    }

    torch_ok = _torch_available()

    def missing_for(extra: Sequence[str] = ()) -> list[str]:
        missing: list[str] = []
        if len(users) < cfg.min_users_with_sequences:
            missing.append(
                f"usersWithSequences:{len(users)}<{cfg.min_users_with_sequences}"
            )
        if total_events < cfg.min_total_events:
            missing.append(f"totalEvents:{total_events}<{cfg.min_total_events}")
        if avg_len < cfg.min_avg_sequence_length:
            missing.append(
                f"avgSequenceLength:{avg_len:.2f}<{cfg.min_avg_sequence_length:.2f}"
            )
        if seq_meeting < cfg.min_sequences_meeting_min_len:
            missing.append(
                f"sequencesMeetingMinLen:{seq_meeting}<{cfg.min_sequences_meeting_min_len}"
            )
        if not torch_ok:
            missing.append("torch_unavailable")
        missing.extend(extra)
        return missing

    architectures: list[dict[str, Any]] = []
    specs = [
        (
            "sasrec",
            "SASRec (Causal Transformer)",
            5,
            "unidirectional causal self-attention; export 128-d sequence embedding as a new CandidateSignals.deepTwoTowerScore source",
            (),
        ),
        (
            "gru4rec",
            "GRU4Rec (Recurrent Baseline)",
            5,
            "single-layer GRU over song embeddings; lowest parameter budget, useful as sequential baseline",
            (),
        ),
        (
            "bert4rec",
            "BERT4Rec (Bidirectional Cloze)",
            5,
            "masked-item prediction requires at least 2 masked positions per sequence; needs longer dense histories (min length >= 2*min_sequence_length)",
            (f"sequencesMeetingMinLen>=2x:{seq_meeting}<{2 * cfg.min_sequences_meeting_min_len}",)
            if seq_meeting < 2 * cfg.min_sequences_meeting_min_len
            else (),
        ),
    ]
    for name, display, min_len, note, extra_missing in specs:
        missing = missing_for(extra_missing)
        meets = len(missing) == 0
        architectures.append(
            {
                "name": name,
                "displayName": display,
                "readiness": FEASIBLE_STATE if meets else AWAITING_STATE,
                "meetsDataGate": meets,
                "missingRequirements": missing,
                "recommendedMinSequenceLength": min_len,
                "estimatedParams": _estimated_params(name, max(unique_songs, 1), embedding_dim),
                "requiresTorch": True,
                "metrics": None,
                "metricsNote": "not trained; no offline metrics are reported by seq_eval",
                "integrationNote": note,
            }
        )

    # Recommended when every architecture is feasible; SASRec first, GRU4Rec fallback.
    ready_names = [a["name"] for a in architectures if a["meetsDataGate"]]
    any_ready = len(ready_names) > 0
    recommended = None
    if any_ready:
        for pref in ("sasrec", "bert4rec", "gru4rec"):
            if pref in ready_names:
                recommended = pref
                break

    return {
        "schemaVersion": SCHEMA_VERSION,
        "readiness": FEASIBLE_STATE if any_ready else AWAITING_STATE,
        "dataStats": data_stats,
        "gate": gate,
        "embeddingDim": int(embedding_dim),
        "torchAvailable": torch_ok,
        "architectures": architectures,
        "recommendedArchitecture": recommended,
        "metrics": None,
        "note": (
            "Integration feasibility only. No sequential model is trained here and no accuracy "
            "numbers are fabricated; when the gate is closed the engine remains on Two-Tower + "
            "collaborative retrieval with PipelineReadyAwaitingVolume."
        ),
    }


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Evaluate sequential recommendation feasibility")
    parser.add_argument("--input", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument("--embedding-dim", type=int, default=128)
    parser.add_argument("--min-users", type=int, default=20)
    parser.add_argument("--min-total-events", type=int, default=500)
    parser.add_argument("--min-avg-length", type=float, default=5.0)
    parser.add_argument("--min-sequences-meeting-len", type=int, default=20)
    parser.add_argument("--min-sequence-length", type=int, default=5)
    args = parser.parse_args(argv)

    sequences = load_sequences_json(args.input)
    report = evaluate_sequential_feasibility(
        sequences,
        embedding_dim=args.embedding_dim,
        config=SeqGateConfig(
            min_users_with_sequences=args.min_users,
            min_total_events=args.min_total_events,
            min_avg_sequence_length=args.min_avg_length,
            min_sequences_meeting_min_len=args.min_sequences_meeting_len,
            min_sequence_length=args.min_sequence_length,
        ),
    )
    out = write_json(args.output, report)
    print(
        f"[seq_eval] readiness={report['readiness']} "
        f"recommended={report['recommendedArchitecture']} -> {out}"
    )
    return 0


if __name__ == "__main__":  # pragma: no cover
    raise SystemExit(main())
