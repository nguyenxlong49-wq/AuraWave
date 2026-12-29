# AuraWave Recommendation Engine (ARE) — Kiến trúc Hệ thống

> Nhánh sở hữu: `feat/qwen40max-are-ml-ranking-ops` (Qwen 4.0-Max) — Phases 4, 5, 6, 8, 9B.
> Hợp đồng dùng chung với Opus 5.5 nằm tại `rust-backend/src/are/contracts.rs` (không sửa đổi).

## 1. Tổng quan & Phân vùng sở hữu

ARE là hệ thống gợi ý local-first cho AuraWave, chạy hoàn toàn bằng Rust ở chế độ serving
(không cần Python/GPU lúc phục vụ) và dùng Python cho huấn luyện/đánh giá offline.

| Tầng | Rust (serving) | Python (offline training/MLOps) |
| --- | --- | --- |
| Implicit feedback & CF | `rust-backend/src/are/collab.rs` | `ml-pipeline/are_ml/collab/{common,item_knn,implicit_als,bpr_mf}.py` |
| Hybrid ranking & LightGBM | `hybrid.rs`, `lgbm_scorer.rs` | `are_ml/ranking/lightgbm_ltr.py` |
| Re-ranking (MMR, filters) | `reranker.rs` | — |
| Deep retrieval (Two-Tower) | `two_tower.rs` | `are_ml/deep/two_tower.py` |
| Sequential feasibility | — | `are_ml/deep/seq_eval.py` |
| Offline evaluation (8 metrics) | — | `are_ml/evaluation/metrics.py` |
| Model registry / lifecycle | — | `are_ml/registry/mlflow_registry.py` |
| Offline pipeline | — | `are_ml/pipeline.py` |
| Monitoring & alerts | `monitoring.rs` | — |
| Hạ tầng | `Dockerfile.backend`, `docker-compose.yml`, `.env.example` | `Dockerfile.ml`, `.github/workflows/are-ci.yml` |

Các file thuộc Opus 5.5 (`storage.rs`, `main.rs`, `events.rs`, `profile.rs`, `features.rs`,
`content_based.rs`, `context_aware.rs`, `api.rs`, `openapi.rs`, `rate_limit.rs`, `contracts.rs`,
`src/**`, `tests/**`) **không bị chỉnh sửa** trên nhánh này; thay đổi duy nhất ở phía Rust dùng
chung là các dòng `pub mod` bổ sung trong `rust-backend/src/are/mod.rs`.

### Trạng thái sẵn sàng mô hình (`ModelReadinessState`)

| Giá trị (snake_case) | Ý nghĩa |
| --- | --- |
| `active_production` | Model đã huấn luyện, vượt quality gate, phục vụ production |
| `canary_evaluation` | Model đang đánh giá canary (trả điểm nhưng có thể bị hạ cấp) |
| `pipeline_ready_awaiting_volume` | Pipeline sẵn sàng nhưng dữ liệu chưa đạt gate — **không bao giờ trả hit/kết quả giả** |
| `fallback_degraded` | Lỗi runtime (circuit breaker, artifact lỗi) — dùng baseline deterministic |

## 2. Luồng đề xuất end-to-end

```text
User events (like, play, skip, dislike, playlist_add, complete...)
        │
        ▼
[1] Implicit feedback weighting (khóa 1:1 Rust ↔ Python)
        │
        ▼
[2] Retrieval
    ├─ Content-based (Opus: content_based.rs, context_aware.rs)
    ├─ Collaborative Filtering (collab.rs): ItemKNN / Implicit ALS / BPR-MF
    └─ Two-Tower (two_tower.rs): cosine top-K trên embedding 128-d, encode online cho cold-start
        │  CandidateSignals { contentSimilarity, collaborativeScore, deepTwoTowerScore,
        │                     contextScore, trendingPopularity, verifiedAuthority,
        │                     freshnessBonus, noveltyBonus }
        ▼
[3] Hybrid Ranking (hybrid.rs)
    ├─ Weighted Baseline theo 5 surface (luôn khả dụng, deterministic)
    └─ LightGbmTreeScorer (native Rust, JSON dump_model, batch < 5ms, circuit breaker)
        │  RankedCandidate { finalScore, baselineScore, lgbmRawScore, lgbmNormalizedScore }
        ▼
[4] Re-ranking (reranker.rs)
    ├─ Hard filters: excluded songs/artists, unavailable set, eligibility service, empty IDs
    ├─ Artist cap + không xếp 2 bài cùng artist liền nhau khi còn lựa chọn
    ├─ MMR diversity + novelty/freshness boost theo discovery_ratio
    └─ Pagination ổn định theo prefix
        ▼
[5] API/UI (Opus) + RecommendationLogRecord → recommendation_logs
        ▼
[6] Monitoring (monitoring.rs): snapshot, p50/p95/p99, fallback rate, alerts
```

## 3. Implicit feedback & Collaborative Filtering (Phase 4)

### 3.1 Trọng số tương tác (khóa giữa `collab.rs` và `are_ml/collab/common.py`)

| Tín hiệu | Trọng số |
| --- | --- |
| `liked` | `+4.0` |
| `playlist_add_count` | `+3.5` mỗi lần |
| `replay_count` | `+3.0` mỗi lần |
| `complete_count` | `+2.2` mỗi lần |
| `max_completion_ratio >= 0.5` | `+0.5` (một lần) |
| `skip_count` | `-1.2` mỗi lần |
| `disliked` | `-4.5` |

- Nếu bản ghi không có bất kỳ bộ đếm chi tiết nào, hệ thống fallback về `implicit_score` đã lưu;
  nếu cũng bằng 0 thì trọng số là 0 (bị loại khỏi ma trận CF).
- **Bài chưa từng nghe không bao giờ bị coi là negative feedback.** Chỉ tương tác tường minh
  (`disliked`, `skip_count` khi có phát) mới tạo trọng số âm.

### 3.2 Data gate & artifact

- Gate mặc định: `min_interactions_gate = 20`, `min_distinct_songs = 8`.
- Artifact JSON (camelCase): `schemaVersion`, `modelFamily` (`implicit_als` | `bpr_mf`),
  `semver`, `dim` (luôn > 0 kể cả khi awaiting; map rỗng được phép), `readiness`,
  `minInteractionsGate`, `userFactors`, `itemFactors`, `trainingStats`.
- `FactorArtifact::from_model_version_record` chỉ nạp đường dẫn local hoặc `file://`; từ chối URI
  remote và artifact có gate yếu hơn `min_interactions_gate` trong `ModelVersionRecord`.
- Khi chưa đủ volume, Python xuất artifact `pipeline_ready_awaiting_volume` với factor rỗng;
  Rust trả `PipelineReadyAwaitingVolume` và không phát hit CF.

## 4. Hybrid Ranking & LightGBM LTR (Phase 5)

### 4.1 Trọng số Weighted Baseline theo surface (mỗi bộ tổng = 1.0)

| Surface | content | collab | two-tower | context | trending | verified | freshness | novelty |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `for_you` | 0.26 | 0.24 | 0.14 | 0.14 | 0.08 | 0.06 | 0.04 | 0.04 |
| `similar` | 0.42 | 0.18 | 0.12 | 0.08 | 0.06 | 0.06 | 0.04 | 0.04 |
| `daily_mix` | 0.22 | 0.22 | 0.12 | 0.18 | 0.06 | 0.08 | 0.06 | 0.06 |
| `discover` | 0.14 | 0.16 | 0.14 | 0.10 | 0.06 | 0.08 | 0.14 | 0.18 |
| `radio` | 0.30 | 0.22 | 0.12 | 0.12 | 0.08 | 0.06 | 0.05 | 0.05 |

Mọi signal được clamp về `[0, 1]`; giá trị NaN/không hữu hạn được xử lý như `0`.

### 4.2 LightGBM Tree Scorer (`lgbm_scorer.rs`)

- Parse trực tiếp JSON từ `Booster.dump_model()` của LightGBM (không cần native lib).
- Hỗ trợ split số (`<=`) và categorical (`==`), `missing_type` (`None`/`Zero`/`NaN`),
  `default_left`, `average_output`, routing theo tên feature (snake_case, camelCase, `Column_i`).
- Từ chối model rỗng, sai/thiếu feature, multiclass, hoặc JSON lỗi.
- 8 feature khóa 1:1 với `are_ml/ranking/lightgbm_ltr.py`:
  `content_similarity`, `collaborative_score`, `deep_two_tower_score`, `context_score`,
  `trending_popularity`, `verified_authority`, `freshness_bonus`, `novelty_bonus`.
- Kiểm chứng: dự đoán Rust khớp `booster.predict` của LightGBM 4.7 với sai số `< 1e-9`
  (fixture `lightgbm_ltr_example.json` + `lightgbm_ltr_expected.json`).

### 4.3 Blend & circuit breaker (`hybrid.rs`)

- Margin LightGBM được min-max normalize theo từng batch request, sau đó blend
  `0.75 * lgbm_normalized + 0.25 * baseline_score` (mặc định; cấu hình được và tự chuẩn hóa).
- Circuit breaker: ngân sách latency mặc định `5.0 ms`/batch, mở sau `2` lần vượt liên tiếp
  (hoặc batch có điểm không hữu hạn). Khi mở, mọi request dùng Weighted Baseline cho tới khi
  `reset_circuit_breaker()`.
- `fallback_reason` minh bạch: `no_lgbm_artifact_configured`,
  `lgbm_latency_budget_exceeded:{actual}ms>{budget}ms`, `lgbm_non_finite_score`,
  `circuit_breaker_open`.
- LightGBM LTR gate: `LtrGateConfig(min_rows=20, min_queries=2, min_positive_groups=2)`;
  chưa đạt gate → artifact `pipeline_ready_awaiting_volume`, `lightgbmModel = null`.
- `trainingStats.trainDiagnostics` chỉ là chỉ số in-sample, không được dùng làm bằng chứng chất
  lượng tổng quát hóa.

### 4.4 Re-ranker (`reranker.rs`)

- Hard filter: `excluded_song_ids`, `excluded_artist_ids`, danh sách bài không khả dụng, bài thiếu
  provider/track id, và `ContentEligibilityService::is_allowed` (tôn trọng chính sách nội dung).
- Artist cap: `max_same_artist_in_batch.clamp(1, 10)`, đồng thời tránh xếp 2 bài cùng artist liền
  nhau nếu còn ứng viên khác.
- MMR: `λ = clamp(0.95 - 0.50 * discovery_ratio, 0.45, 0.95)`; điểm MMR trộn relevance với
  khoảng cách cosine tới các bài đã chọn. `discovery_ratio` càng cao → ưu tiên đa dạng hơn.
- Novelty/freshness boost: thay tối đa `min(0.25 * discovery_ratio, 1.0)` tỷ trọng relevance bằng
  tín hiệu `novelty_bonus`/`freshness_bonus`.
- Pagination ổn định theo prefix: thứ hạng trang N+1 nhất quán với phần đầu trang N.
- `RerankStats` ghi lại số ứng viên đầu vào/đầu ra, số bị lọc theo từng lý do, lambda, artist cap.

## 5. Deep Retrieval — Two-Tower & Sequential Feasibility (Phase 6)

### 5.1 Two-Tower (`two_tower.py` + `two_tower.rs`)

- Kiến trúc: User Tower + Song Tower (MLP với hidden `relu`/`gelu`/`tanh`, chiếu ra vector
  `dim` mặc định `128`, lớp cuối `l2_normalize`).
- Loss: `InfoNCE in-batch (label smoothing 0.05)` + `bpr_weight * BPR` với negative lấy đều từ
  catalog (chỉ là proxy mục tiêu xếp hạng, không bao giờ ghi lại thành negative feedback); chỉ cặp
  trọng số dương là positive, dòng trọng số âm bị loại khỏi positive set.
- Gate: `TwoTowerGateConfig(min_interactions_gate=20, min_distinct_songs=8, min_distinct_users=2)`
  (kế thừa gate CF và yêu cầu tối thiểu 2 user phân biệt).
- Artifact JSON (camelCase): `schemaVersion`, `modelFamily: "two_tower"`, `semver`, `dim`,
  `readiness`, `minInteractionsGate`, `minUsersGate`, `minDistinctSongs`, `userFeatureDim`,
  `songFeatureDim`, `userEncoder`/`songEncoder` (`inputDim`, `outputDim`, `layers[]` với
  `inFeatures`, `outFeatures`, `weight`, `bias`, `activation`), `userEmbeddings`, `songEmbeddings`,
  `trainingStats`. Artifact awaiting có encoder `null` và embedding rỗng.
- Rust `TwoTowerArtifact` kiểm tra: `schemaVersion=1`, `modelFamily`, `dim` trong `1..=4096`,
  encoder dimensions khớp `userFeatureDim`/`songFeatureDim`/`dim`, trọng số hữu hạn, embedding
  L2-normalized (dung sai ±0.05), artifact chưa servable không được mang embedding.
- `MlpEncoder` tính bằng `f64` rồi ép `f32`; hỗ trợ `relu`, `gelu` (xấp xỉ erf A&S 7.1.26),
  `tanh`, `linear`, `l2_normalize`.
- `TwoTowerRetriever`:
  - Ưu tiên embedding user có sẵn (`Precomputed`), nếu không có thì encode online từ feature
    (`Encoded` — cold-start/fresh taste), nếu vẫn thiếu → `Missing`, danh sách rỗng.
  - Cosine top-K, loại trừ `exclude` + seed (cho `similar_songs`), tie-break theo `song_id` tăng dần.
  - `PipelineReadyAwaitingVolume` luôn trả `candidates = []`, `embedding_source = Missing`.
  - Lỗi: `InvalidArtifact`, `Io`, `DimensionMismatch`, `NotReady(ModelReadinessState)`.
- Fixture thật `two_tower_artifact.json` + `two_tower_expected.json` từ PyTorch; Rust khớp encoding
  và top-K của Python với sai số `< 2e-4`.

### 5.2 Sequential feasibility (`seq_eval.py`) — không huấn luyện, không bịa số

- Chỉ đánh giá định lượng mức độ sẵn sàng dữ liệu chuỗi cho `SASRec`, `GRU4Rec`, `BERT4Rec`.
- Gate mặc định (`SeqGateConfig`): `min_users_with_sequences=20`, `min_total_events=500`,
  `min_avg_sequence_length=5.0`, `min_sequences_meeting_min_len=20`, `min_sequence_length=5`.
- BERT4Rec yêu cầu thêm `sequencesMeetingMinLen >= 2x` (tức `>= 40` với cấu hình mặc định).
- Report: `schemaVersion`, `readiness` (`feasible_for_integration` |
  `pipeline_ready_awaiting_volume`), `dataStats`, `gate`, `embeddingDim`, `torchAvailable`,
  `architectures` (mỗi kiến trúc có `readiness`, `meetsDataGate`, `missingRequirements`,
  `estimatedParams`, `metrics: null`), `recommendedArchitecture` (ưu tiên `sasrec`), `metrics: null`,
  `note`. Không có metric nào được bịa; khi thiếu dữ liệu, engine tiếp tục dùng Two-Tower + CF.

## 6. Offline Evaluation, MLOps Pipeline & Registry (Phase 8)

### 6.1 8 chỉ số offline (`are_ml/evaluation/metrics.py`)

| Chỉ số | Định nghĩa | Hướng tốt |
| --- | --- | --- |
| `Recall@K` | `|top-K ∩ relevant| / |relevant|` (dedupe top-K) | Cao |
| `Precision@K` | `|top-K ∩ relevant| / K` | Cao |
| `NDCG@K` | DCG chuẩn hóa theo IDCG, hỗ trợ gain phân cấp | Cao |
| `MAP@K` | trung bình precision tại từng hit, chia `min(|relevant|, K)` | Cao |
| `Coverage` | tỷ lệ item catalog xuất hiện trong các danh sách gợi ý | Cao |
| `Diversity` | `1 - cosine similarity trung bình` giữa các cặp item trong list | Cao (có giới hạn gate) |
| `Novelty` | `-log2(popularity / total)` trung bình; item chưa nghe dùng floor `popularity=1` | Cao |
| `Calibration` | KL trung bình `D_KL(pref_genre || rec_genre)` có smoothing | Thấp |

Người dùng không có relevant item trong split test được bỏ qua (không tính là thất bại, không
đánh giá ngược thành negative feedback).

### 6.2 Pipeline (`are_ml/pipeline.py`)

Các bước: **validate/clean → temporal split → fit baseline trên train → evaluate trên test →
register/promote**.

- Cleaning: loại ID thiếu, user/song không tồn tại, timestamp không hợp lệ, trọng số 0, bản ghi
  trùng `(userId, songId, occurredAt)`; giữ nguyên tương tác âm tường minh (`disliked`); sắp xếp
  deterministic theo `(occurredAt, userId, songId)`.
- Temporal split: chia theo **nhóm timestamp nguyên vẹn** (tie không bao giờ bị xé giữa các split),
  với guard bắt buộc `max(train) < min(val)` và `max(val) < min(test)`.
- Baseline mặc định: `HybridBaselineScorer` với trọng số `content 0.40 / collaborative 0.30 /
  popularity 0.15 / freshness 0.15`; loại các bài user đã tương tác dương trong train khỏi gợi ý.
- CLI: `py -m are_ml.pipeline --input bundle.json --output report.json [--registry registry.json]
  [--baseline-metrics baseline.json] [--promote-to none|canary|production] [--semver 1.0.0]
  [--artifact-uri ...] [--min-interactions-gate 20] [--mlflow]`.

### 6.3 Vòng đời model & quality gate (`are_ml/registry/mlflow_registry.py`)

- `LocalModelRegistry` lưu file JSON nguyên tử (`tmp` + rename), mirror các cột bảng
  `model_versions`: `modelVersionId`, `modelFamily`, `semver`, `stage`, `metrics`,
  `artifactUri`, `minInteractionsGate`, `trainedAt`, `promotedAt`.
- Chuyển stage hợp lệ: `staging → canary | archived`, `canary → production | archived`,
  `production → archived`, `archived` là trạng thái cuối. Luồng promotion chuẩn:
  `staging → canary → production → archived`. Khi một model lên `production`, các model
  `production` cũ cùng `modelFamily` tự động được `archived`.
- Gate promotion (bắt buộc với `canary` và `production`, phải có `reason`):
  - `ndcgAt10` **strictly greater** baseline hiện tại (`>` không phải `>=`).
  - `recallAt20` **strictly greater** baseline hiện tại.
  - `diversity` không giảm quá **10%** tương đối so với baseline.
  - Model đầu tiên (không có baseline): `ndcgAt10 > 0`, `recallAt20 > 0`, `diversity >= 0`.
  - Baseline ưu tiên: `production` model cùng family → nếu chưa có, lấy `canary` mới nhất cùng
    family (tránh candidate thứ hai vượt gate khi bản canary trước còn hiệu lực) → hoặc
    `baseline_metrics` truyền tường minh.
  - Thiếu metric hoặc giá trị non-finite → reject, không thay đổi trạng thái (`PromotionRejected`
    kèm `evaluation` chi tiết).
- `MlflowRegistryAdapter`: tùy chọn; nếu `mlflow` chưa cài hoặc lỗi kết nối, trả trung thực
  `{"synced": false, "reason": "mlflow_not_installed"}` (không giả lập sync).
- Rollback: `archived` là trạng thái cuối; để quay lại phiên bản cũ, đăng ký lại artifact đó dưới
  semver mới (ví dụ `1.0.1`) và chạy lại gate, hoặc khôi phục file registry từ backup.

## 7. Monitoring & Alerts (`monitoring.rs`)

- `summarize_logs(&[RecommendationLogRecord], &MonitoringConfig) -> MonitoringSnapshot`:
  tổng request, fallback count/rate, empty-result count/rate, số request có `modelVersionId`,
  số item trả về trung bình, candidate trung bình, latency (min/p50/p95/p99/max/mean theo
  **nearest-rank**), breakdown theo surface và theo model (kể cả nhóm unattributed), cửa sổ thời
  gian `windowStart`/`windowEnd`, `alerts`.
- `summarize_logs_from_sqlite(path, since_ts, config)`: mở kết nối `rusqlite` read-only độc lập
  (không cần sửa `storage.rs`), đọc `recommendation_logs` với `created_at >= since_ts`, báo lỗi
  rõ ràng nếu DB/file/bảng không tồn tại.
- `MonitoringTelemetry`: bộ đếm `AtomicU64` lock-free cho hot path (`record(&log)` / `snapshot()`).
- Ngưỡng alert mặc định (`min_samples_for_alerts = 20`; nếu chưa đủ mẫu chỉ phát alert `Info`
  `no_logs` / `insufficient_samples`):

| Alert | Warning | Critical |
| --- | --- | --- |
| `fallback_rate` | `> 0.20` | `> 0.50` |
| `latency.p95` | `> 150 ms` | `> 300 ms` |
| `empty_result_rate` | `> 0.05` | `> 0.20` |

Mỗi alert gồm `code`, `severity` (`info`/`warning`/`critical`), `message`, `value`, `threshold`.

## 8. Triển khai Docker & Cấu hình

### 8.1 Docker Compose (`docker-compose.yml`)

| Service | Image / Build | Vai trò | Cổng host mặc định |
| --- | --- | --- | --- |
| `postgres` | `pgvector/pgvector:pg16` | Enterprise DB + `vector` extension (128-d HNSW) | 5432 |
| `redis` | `redis:7-alpine` (AOF) | Cache + distributed rate limit | 6379 |
| `aurawave-backend` | `Dockerfile.backend` (Node build frontend + Rust release + Debian slim) | API Axum + static UI | 47831 → container 47832 |
| `are-ml` | `Dockerfile.ml` (Python 3.11 + torch CPU + LightGBM + sklearn + MLflow) | Batch/training; mặc định chạy `pytest tests -q` | — |

- Biến môi trường mẫu nằm trong `.env.example` (copy thành `.env`, không commit `.env`).
- **Cầu nối socat (tạm thời):** `main.rs` của Opus 5.5 bind cứng `127.0.0.1` theo OWASP
  MASVS-NETWORK-1. Để `docker compose` publish cổng được ngay hôm nay mà không sửa file Opus,
  `Dockerfile.backend` chạy `socat` chuyển tiếp cổng container `47832 → 127.0.0.1:47831`; healthcheck
  nội bộ vẫn gọi trực tiếp `127.0.0.1:47831/api/health`. Sau khi merge và `main.rs` hỗ trợ
  `AURAWAVE_BIND_HOST`, bỏ socat và `EXPOSE 47831` trực tiếp.
- `are-ml` là runner một lần (`restart: "no"`). Chạy job cụ thể:
  `docker compose run --rm are-ml python -m are_ml.pipeline --help`.
- Named volumes: `are_pg_data`, `are_redis_data`, `are_backend_data`, `are_ml_data`, `are_models`.
- Cảnh báo bảo mật container: trên Linux, `vault.rs` (Opus-owned) chỉ persist master key qua DPAPI
  khi `cfg(windows)`; ở container Linux key được sinh mới mỗi lần khởi động, nên xem vault cục bộ
  trong container là ephemeral cho tới khi Opus bổ sung cơ chế lưu key tương đương. Nguồn dữ liệu
  bền vững trong stack là PostgreSQL/pgvector (và SQLite volume nếu chạy standalone).

### 8.2 CI/CD (`.github/workflows/are-ci.yml`)

| Job | Nội dung |
| --- | --- |
| `rust-tests` | Service `pgvector/pgvector:pg16` + `redis:7-alpine`; kiểm tra extension `vector`; `cargo test --locked`; chạy test `enterprise_postgres_loader_reads_interactions --ignored`; `cargo build --release --locked` |
| `ml-tests` | Python 3.11; cài torch CPU từ index PyTorch; `pip install -e ".[dev]"`; kiểm tra import `mlflow, torch, lightgbm, sklearn, scipy, numpy`; `pytest tests -v`; CLI smoke `are_ml.pipeline --help`, `are_ml.deep.seq_eval --help` |
| `docker-config` | `docker compose --env-file .env.example config -q`; `docker build --check` cho cả 2 Dockerfile |

Kích hoạt khi push lên `main`/`feat/qwen40max-are-ml-ranking-ops`, pull request vào `main`,
hoặc `workflow_dispatch`, giới hạn theo path của các thành phần ARE/ML/hạ tầng.

## 9. Giới hạn đã biết & việc hợp nhất với Opus 5.5

1. `main.rs` chưa đọc `AURAWAVE_BIND_HOST` — container dùng socat bridge như mô tả ở §8.1.
2. `vault.rs` chưa persist key trên non-Windows — vault trong container Linux là ephemeral.
3. `storage.rs` dùng `playlist_add` delta `3.2` trong `implicit_score`; CF dùng trọng số khóa `3.5`
   khi có đủ bộ đếm chi tiết (nhất quán giữa `collab.rs` và Python); fallback `implicit_score` chỉ
   áp dụng khi bản ghi không có bất kỳ bộ đếm chi tiết nào.
4. Các module Python `deep/seq_eval.py` chỉ đánh giá khả thi dữ liệu; khi đạt gate, việc huấn luyện
   tuần tự thực tế là công việc tiếp theo và phải có metric thật từ split test.
5. MLflow là tùy chọn: môi trường local hiện chưa cài `mlflow`; adapter báo `mlflow_not_installed`,
   CI Python 3.11 cài `mlflow>=2.10` để kiểm tra import/đường sync.

## 10. Tham chiếu kiểm thử

| Lệnh | Phạm vi |
| --- | --- |
| `cargo test --manifest-path rust-backend/Cargo.toml` | Toàn bộ Rust (ARE Phases 1, 4–8), gồm test fixture đối chiếu Python |
| `py -m pytest tests -q` (trong `ml-pipeline/`) | CF, LightGBM LTR, Two-Tower, seq_eval, 8 metrics, registry, pipeline (37 tests) |

Fixtures đối chiếu nằm tại `ml-pipeline/tests/fixtures/`:
`als_awaiting_volume.json`, `als_factor_model.json`, `lightgbm_ltr_example.json`,
`lightgbm_ltr_expected.json`, `two_tower_artifact.json`, `two_tower_expected.json`,
`two_tower_awaiting.json`.
