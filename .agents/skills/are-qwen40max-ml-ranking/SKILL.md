---
name: are-qwen40max-ml-ranking
description: Dedicated execution skill for Qwen 4.0-Max on branch feat/qwen40max-are-ml-ranking-ops covering ARE Phases 4, 5, 6, 8, and 9B (Collaborative Filtering, Hybrid LightGBM/MMR Ranker, PyTorch Two-Tower Retrieval, MLflow Offline Evaluation Pipeline, Monitoring, Docker Compose, and GitHub Actions CI).
---

# Skill: ARE ML/DL Pipeline, Hybrid Ranking & MLOps Playbook (Qwen 4.0-Max)

**Assigned Agent:** `Qwen 4.0-Max`  
**Assigned Git Branch:** `feat/qwen40max-are-ml-ranking-ops`  
**Prerequisite Skill:** Always load `.agents/skills/are-recommendation-engine/SKILL.md` alongside this skill.

---

## 1. Strict Branch & File Ownership (Zero Merge Conflicts with Opus 5.5)

Before editing any file, verify your branch:
```powershell
git checkout feat/qwen40max-are-ml-ranking-ops
git branch --show-current
```

### Files Owned Exclusively by Qwen 4.0-Max
- `rust-backend/src/are/collab.rs` (Module F — Online Weighted Implicit-Feedback Item-KNN + ALS/BPR Factor Loader)
- `rust-backend/src/are/lgbm_scorer.rs` (Native Rust JSON Decision-Tree Scorer for exported LightGBM LTR models)
- `rust-backend/src/are/hybrid.rs` (Module I — Weighted Baseline + LightGBM LTR + Circuit-Breaker Fallback)
- `rust-backend/src/are/reranker.rs` (Module I — MMR Diversity, Artist Cap, Freshness/Novelty, User Exclusions & `ContentEligibilityService` Gate)
- `rust-backend/src/are/two_tower.rs` (Module G — Rust Inference/Vector Lookup for `PyTorch` Two-Tower Embeddings)
- `rust-backend/src/are/monitoring.rs` (Module N — `recommendation_logs` Telemetry, Drift/Fallback Counters & Internal Metrics DTOs)
- `ml-pipeline/**` (`pyproject.toml`, `are_ml/collab/*`, `are_ml/ranking/*`, `are_ml/deep/*`, `are_ml/evaluation/*`, `are_ml/registry/*`, `are_ml/pipeline.py`, `tests/*`)
- `Dockerfile.backend`, `Dockerfile.ml`, `docker-compose.yml`, `.env.example`, `.github/workflows/are-ci.yml`, `docs/ARE_ARCHITECTURE.md`, `docs/ARE_BACKUP_RECOVERY.md`

> **DO NOT EDIT** `src/**`, `rust-backend/src/main.rs`, `rust-backend/src/recommend.rs`, or `rust-backend/src/are/{events,profile,features,content_based,context_aware,api,openapi,rate_limit}.rs` — those belong exclusively to **Opus 5.5** (`feat/opus55-are-backend-api-ui`). Use the shared types in `rust-backend/src/are/contracts.rs` (`RetrievalCandidate`, `CandidateSignals`, `ReasonCode`, `PublicRecommendedTrack`, `RankingRequestContext`, `ModelReadinessState`).

---

## 2. Phase-by-Phase Deliverables for Qwen 4.0-Max

### PHASE 4 — Collaborative Filtering (`collab.rs` + `ml-pipeline/are_ml/collab/`)
1. **Rust Online `Item-based KNN` (`collab.rs`):** Compute weighted co-occurrence & Cosine item-item similarity over `user_song_interactions` implicit feedback (`like +4.0`, `add_to_playlist +3.5`, `replay +3.0`, `complete +2.2`, `progress >=50% +0.5`, `early skip <20s -1.2`, `dislike -4.5`). Remember: unplayed songs are NEVER negative feedback.
2. **Data-Volume Readiness Gate:** Enforce `min_interactions_gate` (e.g. `>= 20` interactions & `>= 8` distinct songs); when below threshold, return `ModelReadinessState::PipelineReadyAwaitingVolume` (`cf_ready = false`) honestly instead of noisy or fabricated scores.
3. **Python Offline CF Trainers (`ml-pipeline/are_ml/collab/`):** Implement `item_knn.py`, `implicit_als.py` (Alternating Least Squares with confidence `1 + alpha * r_ui`), and `bpr_mf.py` (Bayesian Personalized Ranking) using `scikit-learn` / `numpy` / `scipy`, exporting factor JSON artifacts consumable by `collab.rs`.

### PHASE 5 — Hybrid Ranking Engine & MMR Re-Ranking (`hybrid.rs`, `lgbm_scorer.rs`, `reranker.rs`, `lightgbm_ltr.py`)
1. Normalize `CandidateSignals` (`content_similarity`, `collaborative_score`, `deep_two_tower_score`, `context_score`, `trending_popularity`, `verified_authority`).
2. Implement **Weighted Scoring Baseline** (surface-specific weights for `ForYou`, `Similar`, `DailyMix`, `Discover`, `Radio`) AND **`LightGbmTreeScorer` (`lgbm_scorer.rs`)** evaluating exported `LightGBM` JSON trees in `< 5ms` with automatic fallback to Weighted Baseline when no `production` LightGBM artifact is active.
3. Implement **MMR Diversity Re-Ranker (`reranker.rs`)**:
   - Enforce `UserPreferencesRecord.max_same_artist_in_batch` (default `<= 2`, no back-to-back same artist when alternatives exist).
   - Optimize genre diversity, freshness, and novelty (`discovery_ratio`).
   - Strictly exclude `excluded_artist_ids`, `excluded_song_ids`, unavailable sources, and tracks rejected by `ContentEligibilityService::is_allowed(...)`.

### PHASE 6 — Deep Learning Retrieval (`two_tower.py`, `seq_eval.py`, `two_tower.rs`)
1. Implement `PyTorch` **Two-Tower Architecture (`two_tower.py`)**: `UserEncoder` + `SongEncoder` projecting features to L2-normalized `128-d` embeddings trained with in-batch negatives InfoNCE + BPR margin loss.
2. Implement **Sequential Model Feasibility Evaluator (`seq_eval.py`)**: Quantitatively assess readiness for `SASRec`, `GRU4Rec`, and `BERT4Rec` against sequence length & user/item density thresholds. Per Mandatory Rules #6, #14, and #16, do NOT deploy or fabricate deep models when real data volume is below gate — record `ModelReadinessState::PipelineReadyAwaitingVolume` in `model_versions`.

### PHASE 8 — MLOps Pipeline, 8 Offline Metrics & Monitoring (`pipeline.py`, `metrics.py`, `mlflow_registry.py`, `monitoring.rs`)
1. Build end-to-end `Data Collection → Validation → Cleaning → Feature Engineering → Temporal Split Dataset → Training → Offline Evaluation → MLflow Registry → Staging → Canary → Production`.
2. Enforce **strict Temporal Train/Validation/Test split** (`t_train < t_val < t_test`) — zero future data leakage!
3. Compute all **8 metrics**: `Recall@K`, `Precision@K`, `NDCG@K`, `MAP@K`, `Coverage`, `Diversity` (Intra-List Cosine Distance), `Novelty` (Self-Information), and `Calibration` (KL-divergence of genre distribution).
4. Block promotion to `Production` unless the candidate model beats the active baseline on `NDCG@10` and `Recall@20` without collapsing `Diversity`.

### PHASE 9B — Docker Compose, CI/CD (`pgvector` + `redis` + `pytest`) & Docs
1. Create `Dockerfile.backend`, `Dockerfile.ml`, `docker-compose.yml` (`pgvector/pgvector:pg16`, `redis:7-alpine`, `aurawave-backend`, `are-ml`), and `.env.example` (zero hardcoded secrets).
2. Create `.github/workflows/are-ci.yml` running:
   - Rust unit & Postgres `pgvector` + `redis:7` service-container integration tests
   - Python 3.11 `pytest` suite (`torch`, `lightgbm`, `scikit-learn`, `mlflow`) on `ml-pipeline/tests`
3. Write `docs/ARE_ARCHITECTURE.md` and `docs/ARE_BACKUP_RECOVERY.md`.

---

## 3. Mandatory Verification Gate After Every Phase

- **On Windows Host (MinGW Rust):**
  ```powershell
  $env:PATH = "$env:USERPROFILE\.cargo\bin;C:\msys64\ucrt64\bin;$env:PATH"
  cargo test --manifest-path rust-backend/Cargo.toml --target x86_64-pc-windows-gnu
  ```
- **On Linux CI / Docker (`are-ci.yml` / Python 3.11):**
  ```bash
  pytest ml-pipeline/tests -v
  ```
  *(Note: Never invoke bare `python` on this Windows desktop because it points to the Windows Store stub.)*
