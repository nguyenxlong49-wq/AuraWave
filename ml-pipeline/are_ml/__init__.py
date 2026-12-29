"""AuraWave Recommendation Engine (ARE) — ML/DL Pipeline (Qwen 4.0-Max).

Modules:
- ``are_ml.collab``     — Phase 4: Item-KNN, Implicit ALS, BPR-MF trainers.
- ``are_ml.ranking``    — Phase 5: LightGBM LTR dataset + exporter.
- ``are_ml.deep``       — Phase 6: PyTorch Two-Tower + sequential feasibility evaluator.
- ``are_ml.evaluation`` — Phase 8: 8 offline metrics + temporal split helpers.
- ``are_ml.registry``   — Phase 8: MLflow / local registry with Staging -> Canary -> Production gate.
- ``are_ml.pipeline``   — Phase 8: End-to-end MLOps pipeline.
"""

__version__ = "0.1.0"
