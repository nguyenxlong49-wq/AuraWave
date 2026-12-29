"""Phase 8 — Offline Evaluation: 8 recommendation quality metrics.

Metrics implemented (all deterministic, no random sampling):
1. ``Recall@K`` — share of relevant items recovered in the top-K list.
2. ``Precision@K`` — share of top-K slots that are relevant.
3. ``NDCG@K`` — graded/binary normalized discounted cumulative gain.
4. ``MAP@K`` — mean average precision at K.
5. ``Coverage`` — catalog share reached by the recommendation lists.
6. ``Diversity`` — intra-list diversity (1 - mean pairwise cosine similarity).
7. ``Novelty`` — mean self-information ``-log2(popularity / total)`` of recommended items.
8. ``Calibration`` — mean KL divergence between a user's genre preference distribution and
   the genre distribution of the recommended list (lower is better).
"""

from .metrics import (
    calibration,
    coverage,
    diversity,
    evaluate_recommendations,
    map_at_k,
    ndcg_at_k,
    novelty,
    precision_at_k,
    recall_at_k,
)

__all__ = [
    "calibration",
    "coverage",
    "diversity",
    "evaluate_recommendations",
    "map_at_k",
    "ndcg_at_k",
    "novelty",
    "precision_at_k",
    "recall_at_k",
]
