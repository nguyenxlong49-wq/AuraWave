"""Phase 8 — Model Registry: local JSON lifecycle registry + optional MLflow adapter."""

from .mlflow_registry import (
    ALLOWED_FAMILIES,
    ALLOWED_STAGES,
    LocalModelRegistry,
    MlflowRegistryAdapter,
    PromotionPolicy,
    PromotionRejected,
    evaluate_promotion,
    invalid_transition_error,
)

__all__ = [
    "ALLOWED_FAMILIES",
    "ALLOWED_STAGES",
    "LocalModelRegistry",
    "MlflowRegistryAdapter",
    "PromotionPolicy",
    "PromotionRejected",
    "evaluate_promotion",
    "invalid_transition_error",
]
