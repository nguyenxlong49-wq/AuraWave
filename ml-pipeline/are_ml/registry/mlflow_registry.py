"""Model registry with gated lifecycle promotion and optional MLflow sync (Phase 8).

Lifecycle::

    staging --(quality gate)--> canary --(quality gate)--> production --> archived
       \\________________________ archived <_______________________/

Promotion gate (locked policy, overridable via ``PromotionPolicy``):
- Candidate ``ndcgAt10`` must be strictly greater than the active baseline's.
  For the very first model (no baseline) it must be > 0.
- Candidate ``recallAt20`` must be strictly greater than the active baseline's
  (or > 0 for the first model).
- Candidate ``diversity`` must not drop by more than 10% relative to the baseline.

The local JSON registry is always available (no external dependency) and mirrors the
``model_versions`` table fields so records can be registered directly into SQLite/Postgres.
MLflow is an optional adapter: if ``mlflow`` is not installed, sync calls return an honest
``{"synced": false, "reason": "mlflow_not_installed"}`` result instead of failing or faking.
"""

from __future__ import annotations

import importlib.util
import json
import math
import re
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Mapping, Sequence

SCHEMA_VERSION = 1
ALLOWED_FAMILIES: tuple[str, ...] = (
    "content_cosine",
    "item_knn",
    "implicit_als",
    "bpr_mf",
    "two_tower",
    "lightgbm_ltr",
    "hybrid_weighted",
)
ALLOWED_STAGES: tuple[str, ...] = ("staging", "canary", "production", "archived")
ALLOWED_TRANSITIONS: dict[str, tuple[str, ...]] = {
    "staging": ("canary", "archived"),
    "canary": ("production", "archived"),
    "production": ("archived",),
    "archived": (),
}
_SEMVER_RE = re.compile(r"^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$")


class PromotionRejected(ValueError):
    """Raised when a gated stage transition fails its quality gate."""

    def __init__(self, message: str, evaluation: Mapping[str, Any]):
        super().__init__(message)
        self.evaluation = dict(evaluation)


def invalid_transition_error(current: str, target: str) -> ValueError:
    return ValueError(f"invalid model stage transition '{current}' -> '{target}'")


@dataclass(frozen=True)
class PromotionPolicy:
    ndcg_key: str = "ndcgAt10"
    recall_key: str = "recallAt20"
    diversity_key: str = "diversity"
    max_diversity_drop: float = 0.10

    def to_dict(self) -> dict[str, Any]:
        return {
            "ndcgKey": self.ndcg_key,
            "recallKey": self.recall_key,
            "diversityKey": self.diversity_key,
            "maxDiversityDrop": self.max_diversity_drop,
        }


def _finite(value: Any) -> float | None:
    try:
        f = float(value)
    except (TypeError, ValueError):
        return None
    return f if math.isfinite(f) else None


def evaluate_promotion(
    candidate_metrics: Mapping[str, Any],
    baseline_metrics: Mapping[str, Any] | None = None,
    *,
    policy: PromotionPolicy | None = None,
) -> dict[str, Any]:
    """Evaluates the locked promotion quality gate.

    Returns ``{"passed": bool, "isFirstModel": bool, "checks": [...], "reasons": [...],
    "policy": {...}}``. Never mutates inputs.
    """
    pol = policy or PromotionPolicy()
    cand_ndcg = _finite(candidate_metrics.get(pol.ndcg_key))
    cand_recall = _finite(candidate_metrics.get(pol.recall_key))
    cand_div = _finite(candidate_metrics.get(pol.diversity_key))
    checks: list[dict[str, Any]] = []
    reasons: list[str] = []

    def add(name: str, passed: bool, candidate: Any, baseline: Any, detail: str) -> None:
        checks.append(
            {
                "name": name,
                "passed": bool(passed),
                "candidate": candidate,
                "baseline": baseline,
                "detail": detail,
            }
        )
        if not passed:
            reasons.append(detail)

    if cand_ndcg is None or cand_recall is None or cand_div is None:
        missing = [
            key
            for key, val in (
                (pol.ndcg_key, cand_ndcg),
                (pol.recall_key, cand_recall),
                (pol.diversity_key, cand_div),
            )
            if val is None
        ]
        add("required_metrics_present", False, None, None, f"missing/invalid candidate metrics: {missing}")
        return {
            "passed": False,
            "isFirstModel": baseline_metrics is None,
            "checks": checks,
            "reasons": reasons,
            "policy": pol.to_dict(),
        }

    if baseline_metrics is None:
        add(
            "first_model_positive_ndcg",
            cand_ndcg > 0.0,
            cand_ndcg,
            0.0,
            f"{pol.ndcg_key} must be > 0 for a first model (got {cand_ndcg})",
        )
        add(
            "first_model_positive_recall",
            cand_recall > 0.0,
            cand_recall,
            0.0,
            f"{pol.recall_key} must be > 0 for a first model (got {cand_recall})",
        )
        add(
            "diversity_non_negative",
            cand_div >= 0.0,
            cand_div,
            None,
            f"{pol.diversity_key} must be >= 0 (got {cand_div})",
        )
        return {
            "passed": all(c["passed"] for c in checks),
            "isFirstModel": True,
            "checks": checks,
            "reasons": reasons,
            "policy": pol.to_dict(),
        }

    base_ndcg = _finite(baseline_metrics.get(pol.ndcg_key))
    base_recall = _finite(baseline_metrics.get(pol.recall_key))
    base_div = _finite(baseline_metrics.get(pol.diversity_key))
    if base_ndcg is None or base_recall is None or base_div is None:
        add("baseline_metrics_present", False, None, dict(baseline_metrics), "baseline metrics are incomplete or non-finite")
        return {
            "passed": False,
            "isFirstModel": False,
            "checks": checks,
            "reasons": reasons,
            "policy": pol.to_dict(),
        }

    add(
        "ndcg_strictly_beats_baseline",
        cand_ndcg > base_ndcg,
        cand_ndcg,
        base_ndcg,
        f"{pol.ndcg_key} {cand_ndcg:.6f} must be strictly > baseline {base_ndcg:.6f}",
    )
    add(
        "recall_strictly_beats_baseline",
        cand_recall > base_recall,
        cand_recall,
        base_recall,
        f"{pol.recall_key} {cand_recall:.6f} must be strictly > baseline {base_recall:.6f}",
    )
    min_div = base_div * (1.0 - pol.max_diversity_drop)
    add(
        "diversity_drop_within_limit",
        cand_div >= min_div - 1e-12,
        cand_div,
        base_div,
        f"{pol.diversity_key} {cand_div:.6f} must be >= {min_div:.6f} "
        f"(baseline {base_div:.6f}, max drop {pol.max_diversity_drop:.0%})",
    )
    return {
        "passed": all(c["passed"] for c in checks),
        "isFirstModel": False,
        "checks": checks,
        "reasons": reasons,
        "policy": pol.to_dict(),
    }


def _atomic_write_json(path: Path, payload: Mapping[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".tmp")
    with tmp.open("w", encoding="utf-8", newline="\n") as fh:
        json.dump(payload, fh, ensure_ascii=False, indent=2)
        fh.write("\n")
    tmp.replace(path)


class LocalModelRegistry:
    """File-backed JSON model registry mirroring the ARE ``model_versions`` lifecycle."""

    def __init__(self, path: str | Path):
        self.path = Path(path)
        self._state: dict[str, Any] = {"schemaVersion": SCHEMA_VERSION, "models": [], "events": []}
        if self.path.exists():
            loaded = json.loads(self.path.read_text(encoding="utf-8"))
            if not isinstance(loaded, dict) or "models" not in loaded:
                raise ValueError(f"registry file {self.path} is not a valid ARE registry")
            self._state = {
                "schemaVersion": int(loaded.get("schemaVersion", SCHEMA_VERSION)),
                "models": list(loaded.get("models", [])),
                "events": list(loaded.get("events", [])),
            }

    # -- persistence ---------------------------------------------------------------
    def save(self) -> None:
        _atomic_write_json(self.path, self._state)

    # -- lookups -------------------------------------------------------------------
    def list_models(self, family: str | None = None, stage: str | None = None) -> list[dict[str, Any]]:
        out = []
        for m in self._state["models"]:
            if family is not None and m.get("modelFamily") != family:
                continue
            if stage is not None and m.get("stage") != stage:
                continue
            out.append(json.loads(json.dumps(m)))
        out.sort(key=lambda m: (m.get("modelFamily", ""), m.get("trainedAt", 0), m.get("semver", "")))
        return out

    def get(self, model_family: str, semver: str) -> dict[str, Any] | None:
        for m in self._state["models"]:
            if m.get("modelFamily") == model_family and m.get("semver") == semver:
                return json.loads(json.dumps(m))
        return None

    def get_by_id(self, model_version_id: str) -> dict[str, Any] | None:
        for m in self._state["models"]:
            if m.get("modelVersionId") == model_version_id:
                return json.loads(json.dumps(m))
        return None

    def production_model(self, model_family: str) -> dict[str, Any] | None:
        candidates = [
            m
            for m in self._state["models"]
            if m.get("modelFamily") == model_family and m.get("stage") == "production"
        ]
        if not candidates:
            return None
        candidates.sort(key=lambda m: (m.get("promotedAt") or 0, m.get("trainedAt") or 0))
        return json.loads(json.dumps(candidates[-1]))

    def history(self) -> list[dict[str, Any]]:
        return json.loads(json.dumps(self._state["events"]))

    # -- registration --------------------------------------------------------------
    def register(
        self,
        model_family: str,
        semver: str,
        *,
        metrics: Mapping[str, Any],
        artifact_uri: str = "",
        min_interactions_gate: int = 0,
        trained_at: int | None = None,
        run_id: str | None = None,
        notes: str = "",
        metadata: Mapping[str, Any] | None = None,
    ) -> dict[str, Any]:
        if model_family not in ALLOWED_FAMILIES:
            raise ValueError(f"unsupported model_family '{model_family}' (allowed: {ALLOWED_FAMILIES})")
        if not _SEMVER_RE.match(semver):
            raise ValueError(f"semver '{semver}' must be semantic versioning (e.g. 1.0.0)")
        if min_interactions_gate < 0:
            raise ValueError("min_interactions_gate must be >= 0")
        if self.get(model_family, semver) is not None:
            raise ValueError(f"model {model_family}@{semver} already registered")
        if not isinstance(metrics, Mapping):
            raise ValueError("metrics must be a mapping")
        clean_metrics: dict[str, Any] = {}
        for key, value in metrics.items():
            if isinstance(value, bool):
                clean_metrics[str(key)] = value
            elif isinstance(value, (int, float)):
                if not math.isfinite(float(value)):
                    raise ValueError(f"metric '{key}' is non-finite")
                clean_metrics[str(key)] = value
            elif value is None or isinstance(value, (str, list, dict)):
                clean_metrics[str(key)] = value
            else:
                raise ValueError(f"metric '{key}' has unsupported type {type(value).__name__}")

        now = int(time.time()) if trained_at is None else int(trained_at)
        record: dict[str, Any] = {
            "modelVersionId": f"{model_family}_{semver.replace('.', '_')}",
            "modelFamily": model_family,
            "semver": semver,
            "stage": "staging",
            "metrics": clean_metrics,
            "artifactUri": artifact_uri,
            "minInteractionsGate": int(min_interactions_gate),
            "trainedAt": now,
            "promotedAt": None,
            "registeredAt": int(time.time()),
            "runId": run_id,
            "notes": notes,
            "metadata": dict(metadata or {}),
        }
        self._state["models"].append(record)
        self._append_event(now, record, "staging", "staging", "registered", None)
        self.save()
        return json.loads(json.dumps(record))

    def _append_event(
        self,
        ts: int,
        record: Mapping[str, Any],
        from_stage: str,
        to_stage: str,
        reason: str,
        evaluation: Mapping[str, Any] | None,
    ) -> None:
        self._state["events"].append(
            {
                "timestamp": int(ts),
                "modelVersionId": record.get("modelVersionId"),
                "modelFamily": record.get("modelFamily"),
                "semver": record.get("semver"),
                "fromStage": from_stage,
                "toStage": to_stage,
                "reason": reason,
                "evaluation": dict(evaluation) if evaluation is not None else None,
            }
        )

    # -- lifecycle -----------------------------------------------------------------
    def transition(
        self,
        model_family: str,
        semver: str,
        target_stage: str,
        *,
        reason: str = "",
        baseline_metrics: Mapping[str, Any] | None = None,
        now: int | None = None,
        policy: PromotionPolicy | None = None,
    ) -> dict[str, Any]:
        """Transitions a model between stages, enforcing the promotion quality gate.

        Raises ``PromotionRejected`` (no state change) if a canary/production promotion
        fails the gate, and ``ValueError`` on invalid transitions or unknown models.
        """
        if target_stage not in ALLOWED_STAGES:
            raise ValueError(f"unknown stage '{target_stage}'")
        target_record: dict[str, Any] | None = None
        for m in self._state["models"]:
            if m.get("modelFamily") == model_family and m.get("semver") == semver:
                target_record = m
                break
        if target_record is None:
            raise KeyError(f"model {model_family}@{semver} is not registered")
        current = str(target_record["stage"])
        if target_stage not in ALLOWED_TRANSITIONS.get(current, ()):
            raise invalid_transition_error(current, target_stage)
        ts = int(time.time()) if now is None else int(now)
        evaluation: dict[str, Any] | None = None

        if target_stage in ("canary", "production"):
            if not reason:
                raise ValueError("a reason is required for promotion transitions")
            baseline_record = self.production_model(model_family)
            if baseline_record is None:
                # No production model yet: fall back to the newest canary model of the same
                # family as the active baseline so a sibling candidate cannot bypass the gate.
                canaries = [
                    m
                    for m in self._state["models"]
                    if m.get("modelFamily") == model_family
                    and m.get("stage") == "canary"
                    and m is not target_record
                ]
                if canaries:
                    canaries.sort(key=lambda m: (m.get("promotedAt") or 0, m.get("trainedAt") or 0))
                    baseline_record = canaries[-1]
            if baseline_record is not None and baseline_record.get("semver") == semver:
                baseline_record = None
            baseline = (
                dict(baseline_metrics)
                if baseline_metrics is not None
                else (baseline_record.get("metrics") if baseline_record is not None else None)
            )
            evaluation = evaluate_promotion(target_record.get("metrics", {}), baseline, policy=policy)
            if not evaluation["passed"]:
                raise PromotionRejected(
                    f"promotion gate rejected {model_family}@{semver} {current}->{target_stage}: "
                    + "; ".join(evaluation["reasons"]),
                    evaluation,
                )

        # Supersede any existing production model of the same family.
        superseded: list[str] = []
        if target_stage == "production":
            for m in self._state["models"]:
                if (
                    m is not target_record
                    and m.get("modelFamily") == model_family
                    and m.get("stage") == "production"
                ):
                    m["stage"] = "archived"
                    m["archivedAt"] = ts
                    superseded.append(str(m.get("modelVersionId")))
                    self._append_event(
                        ts,
                        m,
                        "production",
                        "archived",
                        f"superseded by {model_family}@{semver}",
                        None,
                    )

        target_record["stage"] = target_stage
        if target_stage == "production":
            target_record["promotedAt"] = ts
        if target_stage == "archived":
            target_record["archivedAt"] = ts
        self._append_event(ts, target_record, current, target_stage, reason, evaluation)
        self.save()
        result = json.loads(json.dumps(target_record))
        result["_transition"] = {
            "fromStage": current,
            "toStage": target_stage,
            "evaluation": evaluation,
            "superseded": superseded,
        }
        return result

    def try_transition(
        self,
        model_family: str,
        semver: str,
        target_stage: str,
        **kwargs: Any,
    ) -> dict[str, Any]:
        """Non-raising wrapper around :meth:`transition` for pipeline reporting."""
        try:
            record = self.transition(model_family, semver, target_stage, **kwargs)
            return {"promoted": True, "record": record, "evaluation": record["_transition"]["evaluation"]}
        except PromotionRejected as exc:
            return {"promoted": False, "rejected": True, "evaluation": dict(exc.evaluation), "error": str(exc)}


class MlflowRegistryAdapter:
    """Optional MLflow tracking adapter. Never fabricates a sync when MLflow is absent."""

    def __init__(self, tracking_uri: str | None = None, experiment_name: str = "aurawave-are"):
        self.tracking_uri = tracking_uri
        self.experiment_name = experiment_name

    @property
    def available(self) -> bool:
        try:
            return importlib.util.find_spec("mlflow") is not None
        except Exception:
            return False

    def sync_record(
        self,
        record: Mapping[str, Any],
        *,
        params: Mapping[str, Any] | None = None,
        artifact_paths: Sequence[str | Path] | None = None,
        tags: Mapping[str, str] | None = None,
    ) -> dict[str, Any]:
        """Logs a registry record to MLflow if installed; otherwise reports honestly."""
        if not self.available:
            return {
                "synced": False,
                "reason": "mlflow_not_installed",
                "modelVersionId": record.get("modelVersionId"),
            }
        try:
            import mlflow  # type: ignore

            if self.tracking_uri:
                mlflow.set_tracking_uri(self.tracking_uri)
            mlflow.set_experiment(self.experiment_name)
            metrics = record.get("metrics", {}) or {}
            with mlflow.start_run(run_name=str(record.get("runId") or record.get("modelVersionId"))) as run:
                flat_params: dict[str, Any] = {
                    "modelFamily": record.get("modelFamily"),
                    "semver": record.get("semver"),
                    "stage": record.get("stage"),
                    "artifactUri": record.get("artifactUri"),
                    "modelVersionId": record.get("modelVersionId"),
                    "minInteractionsGate": record.get("minInteractionsGate"),
                }
                flat_params.update(params or {})
                for key, val in flat_params.items():
                    if val is not None and isinstance(val, (str, int, float, bool)):
                        mlflow.log_param(str(key), val)
                for key, val in metrics.items():
                    if isinstance(val, (int, float)) and not isinstance(val, bool):
                        mlflow.log_metric(str(key), float(val))
                for key, val in (tags or {}).items():
                    mlflow.set_tag(str(key), str(val))
                for path in artifact_paths or []:
                    p = Path(path)
                    if p.exists():
                        mlflow.log_artifact(str(p))
                return {
                    "synced": True,
                    "reason": None,
                    "runId": run.info.run_id,
                    "modelVersionId": record.get("modelVersionId"),
                }
        except Exception as exc:  # pragma: no cover - depends on external MLflow server
            return {
                "synced": False,
                "reason": f"mlflow_error: {exc}",
                "modelVersionId": record.get("modelVersionId"),
            }
