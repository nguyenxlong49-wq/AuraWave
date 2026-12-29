# Báo cáo Qwen 4.0-Max — ARE Phases 4, 5, 6, 8, 9B

> Nhánh: `feat/qwen40max-are-ml-ranking-ops` (base `a968c99`).
> Ngày hoàn tất: 2026-12-29. Báo cáo phản ánh đúng những gì đã code, test và kiểm chứng thực tế;
> không có metric ML nào được bịa.

## Tóm tắt trạng thái

| Phase | Nội dung | Rust tests | Python tests | Trạng thái |
| --- | --- | --- | --- | --- |
| 4 | Collaborative Filtering (ItemKNN / Implicit ALS / BPR-MF) | 12 tests trong `collab.rs` | 8 tests `test_collab.py` | Hoàn tất |
| 5 | Hybrid ranking, LightGBM tree scorer, MMR reranker | 6 + 8 + 10 tests (`lgbm_scorer`, `hybrid`, `reranker`) | 7 tests `test_ranking.py` | Hoàn tất |
| 6 | PyTorch Two-Tower, Rust retriever, sequential feasibility | 8 tests `two_tower.rs` | 9 tests `test_deep.py` | Hoàn tất |
| 8 | Pipeline, 8 metrics, registry/MLflow adapter, monitoring | 6 tests `monitoring.rs` | 13 tests `test_mlops.py` | Hoàn tất |
| 9B | Dockerfiles, compose, `.env.example`, CI, docs | — | 5 tests `test_ops_config.py` | Hoàn tất |

**Tổng kiểm thử cuối cùng**

- Rust: `cargo test --manifest-path rust-backend/Cargo.toml --target x86_64-pc-windows-gnu`
  → `78 passed; 0 failed; 1 ignored` (test ignored là `enterprise_postgres_loader_reads_interactions`,
  được chạy trên CI với service `pgvector/pgvector:pg16`).
- Python: `py -m pytest tests -q` trong `ml-pipeline/` → `42 passed`.
- CLI smoke: `py -m are_ml.pipeline --help` và `py -m are_ml.deep.seq_eval --help` hoạt động
  (không còn cảnh báo `runpy` nhờ lazy exports ở `are_ml/deep/__init__.py`).

## Báo cáo 12 mục theo phase

### Phase 4 — Collaborative Filtering

1. **Implemented:** `rust-backend/src/are/collab.rs` — implicit feedback weighting khóa 1:1 với
   Python (`liked +4.0`, `playlist_add ×3.5`, `replay ×3.0`, `complete ×2.2`,
   `max_completion_ratio ≥ 0.5 +0.5`, `skip ×-1.2`, `disliked -4.5`).
2. **Implemented:** fallback về `implicit_score` đã lưu khi bản ghi không có bất kỳ bộ đếm chi tiết
   nào; không có counter và score 0 thì trọng số 0 (loại khỏi ma trận CF). Bài chưa nghe **không
   bao giờ** là negative feedback.
3. **Implemented:** gate mặc định `min_interactions_gate = 20`, `min_distinct_songs = 8`; gate
   dưới ngưỡng trả trạng thái `PipelineReadyAwaitingVolume`, không phát hit CF giả.
4. **Implemented:** `ItemKnn` (shrunk cosine), `ImplicitAls`, `BprMf` và `FactorArtifact` loader —
   chỉ nạp đường dẫn local hoặc `file://`, từ chối URI remote và artifact có gate yếu hơn
   `ModelVersionRecord`.
5. **Implemented:** schema artifact camelCase `schemaVersion`, `modelFamily`
   (`implicit_als` | `bpr_mf`), `semver`, `dim > 0` (kể cả khi awaiting), `readiness`,
   `minInteractionsGate`, `userFactors`, `itemFactors`, `trainingStats`.
6. **Implemented (Python):** `are_ml/collab/{common,item_knn,implicit_als,bpr_mf}.py` xuất artifact
   đúng schema; khi thiếu volume xuất `pipeline_ready_awaiting_volume` với factor rỗng.
7. **Tested (Rust):** `collab.rs` 12 unit tests (weights, gate, artifact validation, loader,
   ranking, awaiting); test ignored `enterprise_postgres_loader_reads_interactions` đọc
   `user_song_interactions` từ PostgreSQL thật.
8. **Tested (Python):** `tests/test_collab.py` 8 tests (weighting, gate, ItemKNN, ALS, BPR-MF,
   artifact schema, awaiting, fixture generation).
9. **Verified:** fixture `als_factor_model.json` / `als_awaiting_volume.json` sinh từ Python được
   Rust nạp và cho kết quả khớp; sau Phase 4 Rust đạt `41 passed, 0 failed, 1 ignored`.
10. **Verified:** trọng số Rust ↔ Python khớp nhau từng hằng số; không có tương tác âm tự động
    nào được tạo cho bài chưa nghe.
11. **Production Ready:** sẵn sàng tích hợp qua `contracts.rs`; artifact production phục vụ CF
    native Rust không cần Python.
12. **Production Ready (lưu ý):** chất lượng CF phụ thuộc dữ liệu tương tác thật; artifact phải
    được pipeline huấn luyện và promote qua gate trước khi rời trạng thái awaiting.

### Phase 5 — Hybrid Ranking, LightGBM LTR & Reranker

1. **Implemented:** `lgbm_scorer.rs` parse trực tiếp JSON `Booster.dump_model()` (không cần
   LightGBM native); hỗ trợ split số `<=` và categorical `==`, `missing_type`
   (`None`/`Zero`/`NaN`), `default_left`, `average_output`, routing theo tên feature
   (`snake_case`, `camelCase`, `Column_i`).
2. **Implemented:** `lgbm_scorer.rs` từ chối model rỗng, thiếu/thừa feature, sai cấu trúc,
   multiclass hoặc JSON hỏng; 8 feature khóa: `content_similarity`, `collaborative_score`,
   `deep_two_tower_score`, `context_score`, `trending_popularity`, `verified_authority`,
   `freshness_bonus`, `novelty_bonus`.
3. **Implemented:** `hybrid.rs` Weighted Baseline cho 5 surface, mỗi bộ trọng số tổng đúng `1.0`
   (ForYou `.26/.24/.14/.14/.08/.06/.04/.04`, Similar `.42/.18/.12/.08/.06/.06/.04/.04`,
   DailyMix `.22/.22/.12/.18/.06/.08/.06/.06`, Discover `.14/.16/.14/.10/.06/.08/.14/.18`,
   Radio `.30/.22/.12/.12/.08/.06/.05/.05`); signal clamp `[0,1]`, NaN → 0.
4. **Implemented:** `hybrid.rs` min-max normalize margin LightGBM theo từng batch, blend
   `0.75 * lgbm + 0.25 * baseline`; circuit breaker mặc định `5.0 ms`/batch, mở sau `2` lần vượt
   liên tiếp hoặc điểm non-finite → `FallbackDegraded` với `fallback_reason` minh bạch
   (`no_lgbm_artifact_configured`, `lgbm_latency_budget_exceeded:...`, `lgbm_non_finite_score`,
   `circuit_breaker_open`).
5. **Implemented:** `reranker.rs` hard filters (excluded songs/artists, thiếu provider/track id,
   unavailable set, `ContentEligibilityService::is_allowed`), artist cap
   `max_same_artist_in_batch.clamp(1,10)` và tránh 2 bài cùng artist liền nhau.
6. **Implemented:** `reranker.rs` MMR `λ = clamp(0.95 - 0.50*discovery_ratio, 0.45, 0.95)`,
   novelty/freshness boost, phân trang ổn định theo prefix, `RerankStats` ghi số ứng viên bị lọc
   theo từng lý do.
7. **Implemented (Python):** `are_ml/ranking/lightgbm_ltr.py` — LGBMRanker `lambdarank`, gate
   `min_rows=20 / min_queries=2 / min_positive_groups=2`, artifact awaiting `lightgbmModel=null`,
   `evaluate_dumped_model` thuần Python, CLI.
8. **Tested (Rust):** 24 tests mới — `lgbm_scorer` 6, `hybrid` 8, `reranker` 10; tổng Rust sau
   Phase 5 `64 passed, 0 failed, 1 ignored`.
9. **Tested (Python):** `tests/test_ranking.py` 7 tests; `test_collab.py + test_ranking.py` →
   `15 passed`.
10. **Verified:** dự đoán Rust khớp `booster.predict` của LightGBM 4.7 trên fixture
    `lightgbm_ltr_example.json` / `lightgbm_ltr_expected.json` với sai số `< 1e-9`; mọi bộ trọng
    số surface được test tổng `1.0`; circuit breaker và fallback có test riêng.
11. **Production Ready:** hệ thống chạy đầy đủ chỉ với Weighted Baseline (không cần artifact
    LightGBM); khi có artifact production đạt gate, LightGBM được dùng và tự fallback nếu quá
    `5 ms` hoặc lỗi.
12. **Production Ready (lưu ý):** `trainingStats.trainDiagnostics` chỉ là chỉ số in-sample, không
    phải cam kết chất lượng tổng quát hóa; chất lượng thực tế chờ dữ liệu và đánh giá test split.

### Phase 6 — Deep Learning Retrieval

1. **Implemented (Rust):** `two_tower.rs` `TwoTowerArtifact` validate chặt schema (`schemaVersion=1`,
   `modelFamily=two_tower`), `dim` trong `1..=4096`, encoder dims khớp `userFeatureDim` /
   `songFeatureDim` / `dim`, trọng số hữu hạn, embedding L2-normalized (dung sai ±0.05), artifact
   chưa servable không được mang embedding.
2. **Implemented (Rust):** `MlpEncoder` tính `f64` rồi ép `f32`; hỗ trợ `relu`, `gelu` (xấp xỉ erf
   A&S 7.1.26), `tanh`, `linear`, `l2_normalize`.
3. **Implemented (Rust):** `TwoTowerRetriever` (`encode_user`, `encode_song`,
   `resolve_user_embedding`, `retrieve`, `similar_songs`, `score_song`, `song_embedding`) với
   `EmbeddingSource::{Precomputed, Encoded, Missing}`, cosine top-K, loại trừ `exclude` + seed,
   tie-break `song_id` tăng dần, lỗi `TwoTowerError`; awaiting luôn trả `candidates=[]`.
4. **Implemented (Python):** `are_ml/deep/two_tower.py` — `UserEncoder`/`SongEncoder` MLP
   (`relu`/`gelu`/`tanh`/`linear` + `l2_normalize`), loss `InfoNCE in-batch` (label smoothing 0.05)
   + `bpr_weight * BPR` với negative đều từ catalog (không ghi thành negative feedback).
5. **Implemented (Python):** gate `TwoTowerGateConfig(min_interactions_gate=20,
   min_distinct_songs=8, min_distinct_users=2)`; export artifact camelCase (`userEncoder`,
   `songEncoder`, `userEmbeddings`, `songEmbeddings`, `trainingStats`); artifact awaiting có
   encoder `null`, embedding rỗng; CLI.
6. **Implemented (Python):** `are_ml/deep/seq_eval.py` chỉ đánh giá tính khả thi chuỗi cho
   `SASRec`/`GRU4Rec`/`BERT4Rec` — gate `min_users_with_sequences=20`, `min_total_events=500`,
   `min_avg_sequence_length=5.0`, `min_sequences_meeting_min_len=20`, `min_sequence_length=5`;
   BERT4Rec yêu cầu thêm `>= 2x`; `metrics=null`, không huấn luyện/không bịa số, khuyến nghị
   `sasrec`.
7. **Tested (Rust):** `two_tower.rs` 8 tests (validation, activations, encoding parity, retrieval,
   exclusions, awaiting, errors); tổng Rust sau Phase 6 `72 passed, 0 failed, 1 ignored`.
8. **Tested (Python):** `tests/test_deep.py` 9 tests (train/loss giảm, cluster ranking, artifact
   schema, CLI bundle, awaiting artifact, seq_eval gate/loader/CLI, fixture consistency).
9. **Verified:** fixture huấn luyện thật bằng PyTorch (`embedding_dim=16`, hidden `(12,)`,
   40 epochs, seed 17): Rust khớp encoding user/song và top-K với Python sai số `< 2e-4`.
10. **Verified:** artifact awaiting (128-d, encoder `null`, embedding rỗng) bị từ chối encode và
    luôn trả `candidates=[]`; `seq_eval.py` khi thiếu dữ liệu trả
    `pipeline_ready_awaiting_volume` kèm `missingRequirements` cụ thể.
11. **Production Ready:** serving native Rust không cần Python/torch lúc chạy; artifact phải đạt
    gate và readiness `active_production`/`canary_evaluation` mới phục vụ.
12. **Production Ready (lưu ý):** khi dữ liệu chuỗi đạt gate, việc huấn luyện mô hình tuần tự thực
    tế (với metric test split thật) là công việc tiếp theo; hiện engine dùng Two-Tower + CF.

### Phase 8 — MLOps Pipeline, 8 Metrics & Monitoring

1. **Implemented (Python):** `evaluation/metrics.py` đủ 8 chỉ số `Recall@K`, `Precision@K`,
   `NDCG@K`, `MAP@K`, `Coverage`, `Diversity`, `Novelty`, `Calibration`; ranking metric dedupe
   top-K, MAP chia `min(|relevant|, K)`.
2. **Implemented (Python):** `Novelty` dùng popularity floor 1 cho item chưa nghe; `Calibration`
   tính KL đối xứng có smoothing giữa phân bố genre ưa thích và genre được gợi ý; user không có
   relevant item bị bỏ qua (không tính là thất bại).
3. **Implemented (Python):** `registry/mlflow_registry.py` — `LocalModelRegistry` lưu JSON nguyên
   tử, family khớp CHECK list, semver regex, stage `staging/canary/production/archived`, chuyển
   stage hợp lệ `staging → canary|archived`, `canary → production|archived`,
   `production → archived`; promote lên production tự archive bản production cũ.
4. **Implemented (Python):** promotion gate bắt buộc non-empty `reason`, strictly beat baseline
   `ndcgAt10` & `recallAt20`, diversity giảm `≤ 10%`; baseline resolution: production cùng family
   → canary mới nhất cùng family (trừ target) → first-model gate (`ndcg>0`, `recall>0`), override
   bằng `baseline_metrics`; `PromotionRejected` kèm `.evaluation`; `try_transition` không raise.
5. **Implemented (Python):** `MlflowRegistryAdapter` trả trung thực
   `{"synced": false, "reason": "mlflow_not_installed"}` khi chưa cài/không kết nối được MLflow.
6. **Implemented (Python):** `pipeline.py` — `validate_and_clean`, `temporal_split` theo nhóm
   timestamp nguyên vẹn với guard `max(train) < min(val)` và `max(val) < min(test)` (tối thiểu 3
   timestamp phân biệt), `HybridBaselineScorer` weights `content .40 / collab .30 / pop .15 /
   freshness .15` fit chỉ trên train, `evaluate_split` trên test.
7. **Implemented (Python):** `run_pipeline` trả report gồm `recommendationsTop10`, `gatePreview`,
   registry info, `mlflowSync`; bỏ qua registration khi `evaluatedUsers <= 0` với lý do
   `no_evaluated_users_in_test_split`; CLI `--input --output --registry --baseline-metrics
   --promote-to {none,canary,production} --semver --artifact-uri --min-interactions-gate --mlflow`.
8. **Implemented (Rust):** `monitoring.rs` — `summarize_logs` (totals, fallback/empty rate,
   nearest-rank p50/p95/p99, latency min/max/mean, breakdown theo surface & model, alerts
   `Info`/`Warning`/`Critical`, DTO camelCase).
9. **Implemented (Rust):** `MonitoringConfig` mặc định `min_samples=20`, fallback `.20/.50`,
   p95 `150/300 ms`, empty-result `.05/.20`; `summarize_logs_from_sqlite` (kết nối read-only độc
   lập, query `created_at >= ?1`); `MonitoringTelemetry` atomic counters lock-free.
10. **Tested (Python):** `tests/test_mlops.py` 13 tests; toàn bộ Python suite `42 passed` (gồm 5
    tests tĩnh Phase 9B).
11. **Tested (Rust):** `monitoring.rs` 6 tests (percentile nearest-rank, breakdown, alert levels,
    empty logs, telemetry, đọc SQLite thật qua `SqliteAreStorage`); tổng Rust `78 passed,
    0 failed, 1 ignored`.
12. **Verified / Production Ready:** pipeline deterministic (2 lần chạy cùng input → metrics giống
    nhau); split không rò rỉ tương lai; model yếu hơn baseline bị reject và giữ nguyên stage;
    metric non-finite bị chặn; production cũ tự archived; SQLite thiếu bảng/file báo lỗi sạch.
    Local registry + monitoring chạy không phụ thuộc dịch vụ ngoài; MLflow là tùy chọn, chưa cài
    local (adapter test ở nhánh unavailable, CI Python 3.11 cài `mlflow>=2.10` để xác minh import).

### Phase 9B — Docker, CI/CD & Tài liệu vận hành

1. **Implemented:** `Dockerfile.backend` — multi-stage Node 22 (`npm ci --ignore-scripts`,
   `npx vite build`) → Rust bookworm (`cargo build --release --locked`, copy `rust-backend/` +
   `migrations/` giữ đúng layout cho `include_str!`) → Debian slim non-root, healthcheck
   `/api/health`.
2. **Implemented:** socat bridge tạm thời `47832 → 127.0.0.1:47831` trong `Dockerfile.backend`
   vì `main.rs` (Opus-owned) bind cứng loopback; tài liệu hóa việc bỏ bridge khi Opus thêm
   `AURAWAVE_BIND_HOST`.
3. **Implemented:** `Dockerfile.ml` — `python:3.11-slim` + `libgomp1`, cài torch CPU từ
   `https://download.pytorch.org/whl/cpu`, `pip install -e ".[dev]"`, non-root user, volumes
   `/data` `/models`, CMD `python -m pytest tests -q`.
4. **Implemented:** `docker-compose.yml` 4 service (`postgres` `pgvector/pgvector:pg16`, `redis`
   `redis:7-alpine --appendonly yes`, `aurawave-backend`, `are-ml`), healthcheck + `depends_on:
   service_healthy`, 5 named volume, không hardcode secret; `.dockerignore` loại `.git`, data cá
   nhân, `.env`, cache.
5. **Implemented:** `.env.example` chỉ chứa placeholder/giá trị rỗng đã tài liệu hóa, track bằng
   `git add -f` do `.gitignore` bỏ qua `.env.*`.
6. **Implemented:** `.github/workflows/are-ci.yml` job `rust-tests` — service pgvector pg16 +
   redis 7, kiểm tra `CREATE EXTENSION vector`, `cargo test --locked`, test PostgreSQL
   `-- --ignored`, `cargo build --release --locked`.
7. **Implemented:** workflow job `ml-tests` — Python 3.11, torch CPU, `pip install -e ".[dev]"`,
   verify import `mlflow/torch/lightgbm/sklearn/scipy/numpy`, `pytest tests -v --durations=10`,
   CLI smoke `are_ml.pipeline --help` + `are_ml.deep.seq_eval --help`; job `docker-config`
   (`docker compose --env-file .env.example config -q`, `docker build --check`).
8. **Implemented:** `docs/ARE_ARCHITECTURE.md` (module map, data flow, trọng số/feature/gate/artifact
   schema, 8 metrics, registry gate, monitoring alerts, topology, giới hạn merge) và
   `docs/ARE_BACKUP_RECOVERY.md` (SQLite `VACUUM INTO`, `pg_dump`/`pg_restore` pgvector, Redis,
   registry/artifacts, rollback, sự cố, restore drill, bảo mật backup).
9. **Tested:** `ml-pipeline/tests/test_ops_config.py` 5 tests kiểm tra hợp đồng Docker/Compose/CI/
   `.env.example`/docs; YAML workflow (trigger `"on"` được quote đúng) & compose parse thành công
   bằng PyYAML.
10. **Verified (tĩnh):** không có secret thật trong `.env.example`; compose đúng 4 service/5
    volume/port mapping; workflow có đủ trigger `push`/`pull_request`/`workflow_dispatch`; toàn bộ
    Python suite `42 passed`.
11. **Verified (chưa chạy thực tế):** môi trường local không có Docker/PostgreSQL/MLflow nên
    `docker build`, `docker compose up`, live PostgreSQL enterprise test và live MLflow sync chưa
    chạy; chúng sẽ do GitHub Actions thực thi sau khi push.
12. **Production Ready (lưu ý):** `vault.rs` chưa persist key ngoài Windows nên vault trong
    container Linux là ephemeral (nguồn bền vững là PostgreSQL/pgvector); CI Linux chưa được chạy
    thử trên máy local — cần theo dõi lần chạy workflow đầu tiên sau khi push.
