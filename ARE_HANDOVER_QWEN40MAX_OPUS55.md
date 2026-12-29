# BẢNG BÀN GIAO KỸ THUẬT ĐA TÁC TỬ (MULTI-AGENT HANDOVER BOARD)
## AuraWave Recommendation Engine (ARE) — Phân Công Cho **Opus 5.5** & **Qwen 4.0-Max**

> **Hai AI Agent Tiếp Nhận:** **Opus 5.5** & **Qwen 4.0-Max**  
> **Hiến Pháp Bắt Buộc Đọc:** `AGENTS.md` (Mục 1–5)  
> **Skill Chung Bắt Buộc Nạp:** `.agents/skills/are-recommendation-engine/SKILL.md`  
> **Skill Riêng Cho Opus 5.5:** `.agents/skills/are-opus55-backend-ui/SKILL.md`  
> **Skill Riêng Cho Qwen 4.0-Max:** `.agents/skills/are-qwen40max-ml-ranking/SKILL.md`  
> **Trạng Thái Bàn Giao Hiện Tại:** **PHASE 0 (Repository Audit) & PHASE 1 (Architecture & Dual-Mode 14-Table Database) ĐÃ HOÀN TẤT & KIỂM THỬ 100% (`30/30` Rust tests PASS, `0` warnings).**

---

## 1. Ma Trận Phân Công Nhánh & Quyền Sở Hữu File (`1 Agent = 1 Branch`, `0` Xung Đột Merge)

Mỗi Agent làm việc độc lập trên nhánh Git riêng được tách trực tiếp từ nền tảng **Phase 1 Verified Baseline**, chỉ chỉnh sửa các file thuộc quyền sở hữu của mình và giao tiếp qua hợp đồng kiểu dữ liệu chung tại `rust-backend/src/are/contracts.rs`:

| AI Agent | Nhánh Git Riêng | Các Phase Phụ Trách | Phạm Vi File & Thư Mục Sở Hữu Độc Quyền | Skill Bắt Buộc Nạp |
| :--- | :--- | :--- | :--- | :--- |
| **Opus 5.5** | `feat/opus55-are-backend-api-ui` | **Phase 2, Phase 3, Phase 7, Phase 9A** | `rust-backend/src/are/{events,profile,features,content_based,context_aware,api,openapi,rate_limit}.rs`, `rust-backend/src/{main,recommend}.rs`, `src/**`, `tests/**` | `are-recommendation-engine` + `are-opus55-backend-ui` |
| **Qwen 4.0-Max** | `feat/qwen40max-are-ml-ranking-ops` | **Phase 4, Phase 5, Phase 6, Phase 8, Phase 9B** | `ml-pipeline/**`, `rust-backend/src/are/{collab,lgbm_scorer,hybrid,reranker,two_tower,monitoring}.rs`, `Dockerfile.*`, `docker-compose.yml`, `.env.example`, `.github/workflows/are-ci.yml`, `docs/**` | `are-recommendation-engine` + `are-qwen40max-ml-ranking` |

---

## 2. Những Gì Đã Hoàn Thành & Xác Minh Trước Khi Bàn Giao (`[x] PHASE 0` & `[x] PHASE 1`)

### [x] PHASE 0: Repository Audit (`Verified`)
- Báo cáo kiểm toán toàn diện kiến trúc Rust/React/Electron/Android, `EncryptedMongoVault` (`AES-256-GCM + DPAPI`), `track_filter.rs` và `verified_registry.rs`.
- Baseline kiểm thử trước khi thêm ARE: `21/21` Rust tests PASS, `3/3` Frontend tests PASS, `tsc --noEmit` `0` lỗi, Android `v3.10` CI xanh 100%.

### [x] PHASE 1: Architecture, Dual-Mode 14-Table Database & Inter-Agent Contracts (`Implemented` / `Tested` / `Verified`)
- **Database Migrations (14 Bảng Chuẩn Hóa + Bảng Quản Lý Migration):**
  - `migrations/postgres/0001_are_core_schema.sql` (PostgreSQL 16: `user_profiles`, `user_preferences`, `artists`, `genres`, `songs`, `song_artists`, `song_genres`, `song_sources`, `user_events`, `user_song_interactions`, `playlists`, `playlist_songs`, `model_versions`, `recommendation_logs` với đầy đủ PK, FK, `UNIQUE`, `CHECK`, Indexes, `TIMESTAMPTZ`).
  - `migrations/postgres/0002_are_pgvector.sql` (`vector(128)` + HNSW `vector_cosine_ops` index).
  - `migrations/sqlite/0001_are_core_schema.sql` (Bản đối xứng 1:1 chạy chế độ WAL + `PRAGMA foreign_keys = ON` cho `AuraWave.exe` standalone khi máy người dùng không cài Docker/PostgreSQL).
- **Modules Rust Đã Triển Khai & Pass `30/30` Unit Tests (`0` Warnings):**
  - `rust-backend/src/are/domain.rs`: Canonical UUIDv5 deterministic IDs (`art_*`, `gen_*`, `sng_*`, `src_*`), 10 `EventType`s, 4 `EligibilityStatus`es, 5 `RecommendationSurface`s, validation contracts.
  - `rust-backend/src/are/eligibility.rs`: **Module O (`ContentEligibilityService`)** bọc trực tiếp `track_filter::analyze` + `verified_registry` sang `Eligible | Restricted | Hidden | Unknown` (không vu oan nhạc Indie chưa xác minh là AI).
  - `rust-backend/src/are/providers.rs`: **Module C (`YouTubeMusicProviderAdapter`)** chuẩn hóa `TrackMeta` thành `NormalizedSongBundle`, gộp các biến thể MV/Audio về cùng `CanonicalSong`, tách nghệ sĩ chính & kết hợp, nhận diện ngôn ngữ (`vi`/`en`/`ko`/`ja`/`zh`) và thể loại/mood.
  - `rust-backend/src/are/storage.rs`: **`DualModeAreStorage`** (`tokio-postgres` khi có `DATABASE_URL` + `rusqlite` bundled WAL mặc định), `ingest_bundle` nguyên tử, `record_event_idempotent`, chống SQL Injection 100% bằng parameterized queries.
  - `rust-backend/src/are/cache.rs`: **`DualModeCache`** (Async Redis 7 RESP2 client khi có `REDIS_URL` + In-Memory TTL/SETNX L1 fallback).
  - `rust-backend/src/are/contracts.rs`: Hợp đồng giao tiếp chung giữa nhánh **Opus 5.5** và nhánh **Qwen 4.0-Max** (`RetrievalCandidate`, `CandidateSignals`, `ReasonCode` xuất lời giải thích tiếng Việt tự nhiên không lộ điểm số ML, `PublicRecommendedTrack`, `RankingRequestContext`, `ModelReadinessState`).
  - `rust-backend/src/are/mod.rs` & `rust-backend/src/main.rs`: Khởi tạo `AreEngine::open`, tự động đồng bộ không phá hủy (`bootstrap_from_encrypted_vault`) từ `EncryptedMongoVault`, hiển thị `areStorageEngine` trong `/api/health`.

---

## 3. Lưu Ý Môi Trường Sống Còn Trên Máy Windows Này (Cả 2 Agent Phải Tuân Thủ)

1. **Biên dịch Rust bắt buộc dùng MinGW GNU (`x86_64-pc-windows-gnu`):**
   Máy không cài MSVC `link.exe` và không cài `cmake`. Mọi lệnh Cargo phải chạy kèm `PATH` sau trong PowerShell 5.1 (không dùng `&&`, dùng `;`):
   ```powershell
   $env:PATH = "$env:USERPROFILE\.cargo\bin;C:\msys64\ucrt64\bin;$env:PATH"; cargo test --manifest-path rust-backend/Cargo.toml --target x86_64-pc-windows-gnu
   ```
   Giữ nguyên `polodb_core = "=4.4.0"` và `uuid = "=1.6.1"` trong `Cargo.toml`.
2. **Hạ tầng cục bộ:** Máy không cài sẵn `docker`, `psql`, `redis-server`, `uv` (và lệnh `python` trần là stub của Windows Store — tuyệt đối không gọi `python` trần trên Windows PowerShell).
   - Mọi tính năng DB/Cache trong Rust phải hoạt động ở cả **Enterprise Mode (`PostgreSQL 16 + pgvector + Redis 7`)** lẫn **Desktop Standalone Mode (`SqliteAreStorage + DualModeCache`)**.
   - Code Python ML (`ml-pipeline/`) của **Qwen 4.0-Max** sẽ được kiểm thử tự động trên Linux container qua workflow GitHub Actions `.github/workflows/are-ci.yml` (`python:3.11` + `pgvector/pgvector:pg16` + `redis:7`).
3. **15 Quy Tắc Bất Khả Xâm Phạm:**
   - Bảo toàn 100% trình phát nhạc `/api/stream/:id`, mọi route `/api/*` hiện có và `EncryptedMongoVault` (`9/9` controls trong `/api/security/audit` phải luôn `true`).
   - Không lưu trữ trái phép luồng âm thanh bên thứ ba vào PostgreSQL; không bypass DRM/auth.
   - Không hardcode dữ liệu giả, không bịa đặt metric AI/Deep Learning, không coi bài chưa nghe là negative feedback, không lộ con số score nội bộ ra UI.

---

## 4. Checklist Chi Tiết Các Phase Bàn Giao (`Phase 2` → `Phase 9`)

### PHẦN A — NHIỆM VỤ CỦA **OPUS 5.5** (`Branch: feat/opus55-are-backend-api-ui`) — **ĐÃ HOÀN TẤT 100% (`42/42` Rust Tests + `6/6` UI Tests + `9/9` MASVS PASS)**

#### [x] PHASE 2: Event Tracking & Real-Time Taste Profile (`events.rs`, `profile.rs`, `online_store.rs`, `recommend.rs`)
- Hỗ trợ đủ 10 loại event (`play`, `playback_progress`, `complete`, `skip`, `replay`, `like`, `dislike`, `add_to_playlist`, `remove_from_playlist`, `search`) kèm `event_id`, `user_id`, `song_id`, `session_id`, `timestamp`, `playback_position`, `song_duration`, `source_platform`, `event_version`.
- Idempotency 2 tầng (`DualModeCache` + `UNIQUE(event_id)` trong DB), xử lý bất đồng bộ qua `tokio::sync::mpsc` worker có retry exponential backoff (3 lần), tôn trọng `privacy_opt_out` (kèm xóa sạch lịch sử khi `purge_history = true`), tuyệt đối không coi bài chưa nghe là negative feedback.
- Cập nhật incremental `UserProfileRecord` (`top_artist_weights`, `top_genre_weights` có hệ số suy giảm theo thời gian + EMA trên 128-d `taste_embedding` + xóa cache `are:recs:<user_id>:*` khi có tương tác mạnh).
- Chuyển tiếp sự kiện từ `/api/taste/event` sang ARE để tương thích ngược hoàn toàn.

#### [x] PHASE 3: Feature Engineering, Content-Based & Context-Aware (`features.rs`, `content_based.rs`, `context_aware.rs`)
- Sinh vector **128-d L2-normalized Song Embedding** nhất quán (FNV-1a 64 ổn định đa nền tảng) từ `genre`, `artist` + `verified_authority`, `language`, `energy`/`mood`/`duration`, và character trigram hash projection.
- Truy vấn Cosine Similarity (`pgvector` `<=>` HNSW trên Postgres / dot-product trên SQLite/RAM) + MMR đa dạng nghệ sĩ trên 1,500 bài trong **`< 20ms`**.
- Chấm điểm `context_score` theo phiên nghe (`session_id`, phát hiện skip fatigue `>= 3` lần liên tiếp) và khung giờ (`morning`/`focus`/`evening`/`late_night`) không suy diễn thông tin cá nhân nhạy cảm.

#### [x] PHASE 7: REST API `/v1/*`, OpenAPI 3.1 & Tích Hợp Giao Diện Liquid Glass Minimal (`api.rs`, `openapi.rs`, `rate_limit.rs`, `src/lib/areApi.ts`, `src/App.tsx`, `tests/are.test.ts`)
- Hoàn thiện đủ 8 endpoint `/v1/*` (`for-you`, `similar/{song_id}`, `daily-mix`, `discover`, `radio/{song_id}`, `POST /v1/events`, `GET /v1/profile/taste`, `PUT /v1/profile/preferences`) + `GET /v1/openapi.json` (`3.1.0`) + `GET /v1/internal/catalog-status`.
- Áp dụng Token-Bucket Rate Limiting (`HTTP 429` + `Retry-After`), Pagination (`limit`, `offset`), xác thực client `X-AuraWave-Token`, chống IDOR chéo `user_id` (`HTTP 403`) và xác thực nội bộ ML `X-ARE-Service-Token`.
- Tích hợp đủ 7 khu vực lên UI (`src/lib/areApi.ts`, `src/App.tsx`): *For You*, *Daily Mix*, *Discover Weekly*, *Similar Songs*, *Because You Listened*, *Recommended Artists*, *Music Radio* với loading/empty/error states và câu giải thích tiếng Việt từ `ReasonCode` (0% lộ internal score, bảo toàn 100% trình phát `<audio>`).

#### [x] PHASE 9A: Kiểm Toán Bảo Mật OWASP MASVS, Load Benchmark & Đóng Gói `AuraWave.exe`
- Đạt **`9 / 9` OWASP MASVS v2.1 controls**, chống SQLi (`'; DROP TABLE songs; --`), AuthN (`401`), AuthZ IDOR (`403`), Rate Limit (`429`).
- Load Benchmark trực tiếp trên bản Release LTO đã cài đặt: **`P50 = 18.90ms`, `P95 = 29.32ms`, `P99 = 43.86ms`**.
- Đã đóng gói `electron/aurawave-server.exe` + `release/app.asar` (SHA-256 `24c93e902f42972bcc4a2284ac909627b1f9a235a0b5c69e601480548aa71065`) và cập nhật `C:\Users\ADMIN\AppData\Local\Programs\AuraWave\AuraWave.exe`.

---

### PHẦN B — NHIỆM VỤ CỦA **QWEN 4.0-MAX** (`Branch: feat/qwen40max-are-ml-ranking-ops`)

#### [x] PHASE 4: Collaborative Filtering (`collab.rs` + `ml-pipeline/are_ml/collab/`)
- Triển khai `Item-based KNN` trực tuyến trong Rust (`collab.rs`) trên ma trận implicit feedback (`user_song_interactions`) kèm nạp factor embeddings từ `model_versions`.
- Viết bộ huấn luyện Python (`item_knn.py`, `implicit_als.py`, `bpr_mf.py`) và khóa ngưỡng dữ liệu `min_interactions_gate` (trả `ModelReadinessState::PipelineReadyAwaitingVolume` minh bạch khi cold-start).
- **Qwen 4.0-Max Verified:** `collab.rs` (Item-KNN + shrunk cosine + ALS/BPR factor loader + SQLite/Postgres loaders + gate `>=20 interactions & >=8 songs`) + `ml-pipeline/are_ml/collab/{common,item_knn,implicit_als,bpr_mf}.py`; Rust `41 passed, 1 ignored`; Python `pytest ml-pipeline/tests/test_collab.py` `8 passed`; Python↔Rust fixture round-trip verified.

#### [x] PHASE 5: Hybrid Ranking Engine, LightGBM Tree Scorer & MMR Re-Ranker (`hybrid.rs`, `lgbm_scorer.rs`, `reranker.rs`, `lightgbm_ltr.py`)
- Kết hợp chuẩn hóa `CandidateSignals` bằng Weighted Baseline theo từng `RecommendationSurface` VÀ bộ chấm điểm cây quyết định JSON `LightGbmTreeScorer` chạy trực tiếp trong Rust `< 5ms` (tự động fallback về Weighted Baseline khi chưa có artifact LightGBM đạt chuẩn hoặc ML lỗi).
- Triển khai `reranker.rs` (MMR Diversity, giới hạn `max_same_artist_in_batch`, đa dạng thể loại, `freshness`/`novelty`, loại trừ `excluded_artist_ids`/`excluded_song_ids` và lọc qua `ContentEligibilityService`).
- **Qwen 4.0-Max Verified:** `lgbm_scorer.rs` (native LightGBM JSON parser/scorer: numeric + categorical splits, `missing_type` None/Zero/NaN, `default_left`, `average_output`, feature-name routing; khớp tuyệt đối `booster.predict` của LightGBM 4.7 với sai số `< 1e-9`) + `hybrid.rs` (Weighted Baseline 5 surface tổng trọng số `= 1.0`, blend `0.75/0.25`, min-max normalization, circuit breaker khi batch `> 5ms` hoặc score non-finite, `PipelineReadyAwaitingVolume` / `FallbackDegraded` / `ActiveProduction` / `CanaryEvaluation`) + `reranker.rs` (hard filters, artist cap + no back-to-back, MMR `λ = clamp(0.95 - 0.50*discovery_ratio, 0.45, 0.95)`, novelty/freshness boost, prefix-consistent pagination) + `ml-pipeline/are_ml/ranking/lightgbm_ltr.py` (LGBMRanker `lambdarank`, export `dump_model()` JSON, gate `min_rows=20 / min_queries=2` trả awaiting không tạo model giả); Rust `64 passed, 0 failed, 1 ignored`; Python `pytest tests/test_collab.py tests/test_ranking.py` `15 passed`.

#### [x] PHASE 6: Deep Learning Retrieval (`two_tower.py`, `seq_eval.py`, `two_tower.rs`)
- Xây dựng mạng `PyTorch` **Two-Tower** (`UserEncoder` + `SongEncoder` → vector `128-d` L2-normalized với InfoNCE/BPR loss) + module tra cứu `two_tower.rs`.
- Đánh giá định lượng khả năng tích hợp `SASRec`, `GRU4Rec`, `BERT4Rec` trong `seq_eval.py` (ghi rõ `PipelineReadyAwaitingVolume` nếu chưa đủ dữ liệu chuỗi dài — tuyệt đối không giả lập kết quả).
- **Qwen 4.0-Max Verified:** `two_tower.py` (`UserEncoder`/`SongEncoder` MLP với `hidden_dims` + `l2_normalize`, loss `InfoNCE (label smoothing) + bpr_weight * BPR`, gate `>=20 interactions / >=8 songs / >=2 users`, artifact awaiting có `userEncoder=songEncoder=null` và embedding rỗng) + `two_tower.rs` (`TwoTowerArtifact` validate chặt schema/dim/norm, `MlpEncoder` relu/gelu/tanh/linear/l2_normalize, `TwoTowerRetriever` top-K cosine, encode online cho cold-start user, `similar_songs`, `EmbeddingSource`, `PipelineReadyAwaitingVolume` không trả hit) + `seq_eval.py` (chỉ đánh giá tính khả thi định lượng: gate `users>=20, events>=500, avg len>=5, sequences>=20`, BERT4Rec yêu cầu `>=2x`, `metrics=null`, không huấn luyện/không bịa số); fixture thật từ PyTorch `two_tower_artifact.json` + `two_tower_expected.json` (Rust khớp Python encoding/top-K sai số `< 2e-4`); Rust `72 passed, 0 failed, 1 ignored`; Python `pytest tests/test_deep.py` `9 passed`.

#### [x] PHASE 8: MLOps Pipeline, 8 Chỉ Số Offline Evaluation & Monitoring (`pipeline.py`, `metrics.py`, `mlflow_registry.py`, `monitoring.rs`)
- Pipeline khép kín với **Temporal Train/Validation/Test Split** (chống data leakage 100%).
- Tính đủ 8 chỉ số: `Recall@K`, `Precision@K`, `NDCG@K`, `MAP@K`, `Coverage`, `Diversity`, `Novelty`, `Calibration`.
- Quản lý vòng đời model qua MLflow (`Staging → Canary → Production` có Quality Gate) và giám sát độ trễ/tỷ lệ fallback qua `recommendation_logs` (`monitoring.rs`).
- **Qwen 4.0-Max Verified:** `monitoring.rs` (`summarize_logs` + nearest-rank p50/p95/p99, fallback/empty-result rate, breakdown theo surface & model, alert Info/Warning/Critical cấu hình được, `summarize_logs_from_sqlite` đọc read-only qua kết nối riêng, `MonitoringTelemetry` atomic counters) + `are_ml/evaluation/metrics.py` (đủ 8 metrics deterministic, dedupe top-K, novelty dùng popularity floor cho bài chưa nghe, calibration KL có smoothing) + `are_ml/registry/mlflow_registry.py` (`LocalModelRegistry` lưu atomic JSON, lifecycle `staging→canary→production→archived` + auto-archive bản cũ, gate bắt buộc strictly beat baseline `ndcgAt10`/`recallAt20` và diversity drop `<= 10%`, baseline fallback sang canary mới nhất; `MlflowRegistryAdapter` báo trung thực `mlflow_not_installed` khi chưa cài MLflow) + `are_ml/pipeline.py` (validate/clean, temporal split theo timestamp group với guard `max(train)<min(val)`, `max(val)<min(test)`, fit baseline chỉ trên train, evaluate trên test, register/promote + CLI). Rust `78 passed, 0 failed, 1 ignored`; Python `pytest tests/test_mlops.py` `13 passed`.

#### [x] PHASE 9B: Dockerization, CI/CD (`pgvector` + `redis` + `pytest`) & Tài Liệu Vận Hành
- Tạo `Dockerfile.backend`, `Dockerfile.ml`, `docker-compose.yml` (`pgvector/pgvector:pg16`, `redis:7-alpine`, `aurawave-backend`, `are-ml`), `.env.example`.
- Tạo `.github/workflows/are-ci.yml` chạy tự động Rust + PostgreSQL `pgvector` + Redis 7 + Python 3.11 `pytest` (`torch`, `lightgbm`, `scikit-learn`, `mlflow`).
- Viết tài liệu `docs/ARE_ARCHITECTURE.md` và `docs/ARE_BACKUP_RECOVERY.md`.
- **Qwen 4.0-Max Verified:** `Dockerfile.backend` (multi-stage Node 22 Vite build + Rust bookworm `cargo build --release --locked` + Debian slim runtime non-root, healthcheck `/api/health`, socat bridge `47832→127.0.0.1:47831` do `main.rs` Opus-owned bind cứng loopback) + `Dockerfile.ml` (`python:3.11-slim`, torch CPU wheel, `libgomp1`, `pip install -e ".[dev]"`, non-root, CMD `pytest tests -q`) + `docker-compose.yml` (4 services, healthchecks, named volumes, zero secret cứng) + `.env.example` (placeholder, tracked bằng `git add -f`) + `.dockerignore` + `.github/workflows/are-ci.yml` (jobs `rust-tests` với service `pgvector/pgvector:pg16` + `redis:7-alpine` + kiểm tra `CREATE EXTENSION vector` + test Postgres ignored + release build; `ml-tests` Python 3.11 cài torch CPU + `.[dev]` + verify import `mlflow/torch/lightgbm/sklearn` + `pytest tests -v`; `docker-config` validate compose + `docker build --check`) + `docs/ARE_ARCHITECTURE.md` + `docs/ARE_BACKUP_RECOVERY.md` + `ml-pipeline/tests/test_ops_config.py` (5 test tĩnh kiểm tra hợp đồng Docker/Compose/CI/`.env`/docs, YAML parse bằng PyYAML). Không có Docker/PostgreSQL/MLflow local nên image build, compose up và live MLflow sync chưa chạy thực tế (CI sẽ chạy khi push); Rust `78 passed, 0 failed, 1 ignored`; Python `pytest tests` `42 passed`.

---

## 5. Quy Trình Hợp Nhất Cuối Cùng (Integration Merge Gate → `main`)

1. **Qwen 4.0-Max** hoàn tất & pass toàn bộ tests trên `feat/qwen40max-are-ml-ranking-ops` (cung cấp `collab`, `hybrid`, `reranker`, `lgbm_scorer`, `two_tower`, `monitoring`, `ml-pipeline/`, Docker & CI).
2. **Opus 5.5** hoàn tất & pass toàn bộ tests trên `feat/opus55-are-backend-api-ui` (cung cấp `events`, `profile`, `features`, `content_based`, `context_aware`, `/v1/*` API & 7 khu vực UI).
3. Hợp nhất `feat/qwen40max-are-ml-ranking-ops` + `feat/opus55-are-backend-api-ui` thông qua hợp đồng chung `rust-backend/src/are/contracts.rs`, chạy full regression suite (`cargo test`, `npm run lint`, `npm run test:ui`, `npx vite build`, GitHub Actions `are-ci.yml` + `android-apk.yml`), kiểm tra `9/9` MASVS controls rồi mới fast-forward/merge vào `main`.
