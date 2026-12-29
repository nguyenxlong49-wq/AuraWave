# AuraWave Recommendation Engine (ARE) — Sao lưu & Khôi phục (Backup & Recovery Runbook)

> Phạm vi: dữ liệu và artifact của ARE (Phases 4–9B) trên cả chế độ Desktop Standalone
> (SQLite WAL + vault cục bộ) và Enterprise (PostgreSQL 16 + pgvector + Redis 7).
> Nguyên tắc: **không commit dữ liệu cá nhân, vault, `.env` hoặc artifact chứa dữ liệu người dùng
> thật lên Git.** Mọi bản backup phải được mã hóa khi lưu trữ ngoài máy và kiểm thử khôi phục định kỳ.

## 1. Danh mục dữ liệu cần bảo vệ

| Thành phần | Vị trí / nguồn | Vai trò | Bắt buộc backup? |
| --- | --- | --- | --- |
| SQLite ARE DB (standalone) | `<AURAWAVE_DATA_DIR>/vault/are_relational.sqlite` (+ `-wal`, `-shm`) | Bảng quan hệ + vector 128-d: `songs`, `user_events`, `user_song_interactions`, `model_versions`, `recommendation_logs`, `are_schema_migrations` | Có |
| Encrypted Mongo Vault | `<AURAWAVE_DATA_DIR>/vault/aurawave_mongo.db` + `master.dpapi` (+ `.kek.seed` hoặc `AURAWAVE_VAULT_KEY_SECRET` trên Linux) | Favorites/recent tracks mã hóa AES-256-GCM; `master.dpapi` bọc bằng DPAPI (Windows) hoặc Envelope KEK `0600` (Linux) | Có (cùng cặp) |
| PostgreSQL 16 + pgvector (enterprise) | `DATABASE_URL` (service `postgres`) | Nguồn dữ liệu chính thức; extension `vector`, cột `songs.embedding vector(128)` + HNSW index | Có |
| Redis 7 | Service `redis`, volume `are_redis_data` | Cache + distributed rate-limit (AOF bật) | Không bắt buộc (tái tạo được) |
| Model registry JSON | `ARE_MODEL_REGISTRY` (mặc định `/data/registry.json` trong compose) | Vòng đời model, metrics, lịch sử chuyển stage | Có |
| Model artifacts | `ARE_MODEL_DIR` (`/models`): `*.json` (CF factor, LightGBM dump, Two-Tower) | Trọng số/model serving | Có (khớp checksum registry) |
| MLflow tracking (tùy chọn) | Server/DB MLflow ngoài | Thí nghiệm, params/metrics/artifacts | Tùy môi trường |
| Cấu hình & bí mật | `.env` (từ `.env.example`), secret store | `POSTGRES_PASSWORD`, `AURAWAVE_SESSION_TOKEN`, `AURAWAVE_MONGODB_URI`... | Có (lưu trong secret manager, không commit) |

Thư mục `vault/`, `cache/`, `*.db`, `*.polo`, `*.dpapi`, `.env*` đã nằm trong `.gitignore`.

## 2. Chiến lược & tần suất đề xuất

| Hạng mục | Tần suất | Kiểu backup | Ghi chú |
| --- | --- | --- | --- |
| SQLite ARE DB + Mongo vault | Hằng ngày + trước mỗi lần nâng cấp app | Online `VACUUM INTO` (khuyến nghị) hoặc copy sau khi dừng app | Giữ 7 bản daily + 4 bản weekly |
| PostgreSQL | Hằng ngày + trước migration/release | `pg_dump -Fc` (custom format) + `pg_dumpall --globals-only` | Kiểm tra `pg_restore --list` sau khi dump |
| Registry + artifacts | Mỗi lần promote/đăng ký model mới | Snapshot thư mục + checksum SHA-256 | Bản backup registry phải đi cùng artifact tương ứng |
| Redis | Không bắt buộc | AOF/RDB trong `are_redis_data` | Có thể `FLUSHALL` và tái tạo từ DB |
| MLflow | Theo chính sách ML platform | Backup DB backend + artifact store | Nếu không dùng MLflow, bỏ qua |

**Mục tiêu khôi phục gợi ý (không phải SLA cứng):** RPO ≤ 24 giờ cho dữ liệu tương tác (≤ 15 phút
nếu bật WAL archiving/PITR cho PostgreSQL); RTO ≤ 30 phút cho khôi phục từ dump daily trên một máy.

## 3. Quy trình backup

### 3.1 SQLite (Desktop Standalone)

DB đang chạy ở `journal_mode=WAL` và bị khóa độc quyền trên Windows khi app mở. Cách an toàn nhất
là dùng SQLite online backup (`VACUUM INTO` hoặc backup API) qua Python stdlib, không cần cài
`sqlite3.exe`:

```powershell
# Dừng AuraWave trước khi backup vault (khuyến nghị), hoặc dùng VACUUM INTO khi chỉ backup SQLite.
$dataDir = Join-Path $env:APPDATA "AuraWave"   # thay bằng AURAWAVE_DATA_DIR thực tế
$db = Join-Path $dataDir "vault\are_relational.sqlite"
$out = "D:\backups\are\are_relational_$(Get-Date -Format 'yyyyMMdd_HHmmss').sqlite"
New-Item -ItemType Directory -Force -Path (Split-Path $out) | Out-Null
@"
import sqlite3, sys
src, dst = sys.argv[1], sys.argv[2]
con = sqlite3.connect(src)
con.execute("VACUUM INTO ?", (dst,))
print("backup ok:", dst)
"@ | Set-Content -Encoding utf8 "$env:TEMP\are_sqlite_backup.py"
py "$env:TEMP\are_sqlite_backup.py" "$db" "$out"
```

- `VACUUM INTO` tạo bản sao nhất quán đã gộp WAL, không cần dừng app (nhưng vẫn khuyến nghị dừng
  trước khi copy toàn bộ thư mục `vault/`).
- Nếu dừng app: copy **cả thư mục** `vault\` (gồm `are_relational.sqlite`, `-wal`, `-shm`,
  `aurawave_mongo.db` và `master.dpapi` trên Windows) để bảo toàn cặp khóa DPAPI.
- Ghi checksum: `Get-FileHash $out -Algorithm SHA256 | Format-List`.
- Kiểm tra bản backup:
  ```powershell
  py -c "import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); print(c.execute('PRAGMA integrity_check').fetchall()); print(c.execute('PRAGMA foreign_key_check').fetchall()); print(c.execute('SELECT version, checksum_sha256 FROM are_schema_migrations').fetchall())" $out
  ```

### 3.2 PostgreSQL 16 + pgvector (Enterprise)

```bash
# Dump toàn bộ database (custom format, nén, cho phép pg_restore chọn lọc)
export PGPASSWORD='<POSTGRES_PASSWORD>'
pg_dump -h 127.0.0.1 -U aurawave -d aurawave -Fc -Z 6 -f are_$(date +%Y%m%d_%H%M%S).dump

# Dump roles/globals (không chứa dữ liệu bảng)
pg_dumpall -h 127.0.0.1 -U aurawave --globals-only -f are_globals_$(date +%Y%m%d).sql

# Xác minh dump đọc được
pg_restore --list are_*.dump | head -n 40
sha256sum are_*.dump > SHA256SUMS
```

Lưu ý pgvector: dump có chứa `CREATE EXTENSION vector` và các cột/index `vector(128)`; target
PostgreSQL **bắt buộc** là image có extension `vector` (ví dụ `pgvector/pgvector:pg16`). Bản dump
không chứa binary của extension.

### 3.3 Redis

- AOF bật qua `--appendonly yes` (xem `docker-compose.yml`), dữ liệu nằm trong volume `are_redis_data`.
- Có thể `BGSAVE`/copy `dump.rdb` hoặc backup volume; tuy nhiên Redis chỉ là cache/rate-limit nên
  khi mất có thể khởi động lại rỗng mà không ảnh hưởng tính đúng đắn của gợi ý.

### 3.4 Model registry & artifacts

```powershell
# Snapshot thư mục models (registry.json + artifact JSON) kèm checksum
$modelsDir = "<ARE_MODEL_DIR>"
$stamp = Get-Date -Format 'yyyyMMdd_HHmmss'
Compress-Archive -Path "$modelsDir\*" -DestinationPath "D:\backups\are\are_models_$stamp.zip" -Force
Get-ChildItem $modelsDir -Recurse -File | Get-FileHash -Algorithm SHA256 |
  Select-Object Path, Hash | Export-Csv "D:\backups\are\are_models_$stamp.sha256.csv" -NoTypeInformation
```

- `artifactUri` hợp lệ chỉ dùng đường dẫn local hoặc `file://` (Rust từ chối URI remote);
  registry snapshot và artifact phải được backup cùng nhau để không mất tính toàn vẹn.
- Artifact awaiting (`pipeline_ready_awaiting_volume`, encoder/factor rỗng) cũng thuộc registry;
  khôi phục chúng giữ nguyên trạng thái chờ dữ liệu, không tự động biến thành production.

### 3.5 MLflow (nếu dùng)

- Backup DB backend (Postgres/MySQL/SQLite của MLflow) + artifact store (S3/MinIO/Shared FS) theo
  chính sách của ML platform. Adapter của ARE chỉ đồng bộ khi `mlflow` được cài và truy cập được;
  nếu không, pipeline ghi nhận `{"synced": false, "reason": "mlflow_not_installed"}` trong report.

## 4. Quy trình khôi phục (Restore Runbook)

### 4.1 SQLite Standalone

1. Dừng AuraWave backend/Electron để nhả khóa file.
2. Sao lưu thư mục `vault/` hiện tại sang chỗ khác (để tránh ghi đè mất dữ liệu mới hơn).
3. Chép bản backup `are_relational.sqlite` vào `<AURAWAVE_DATA_DIR>/vault/are_relational.sqlite`,
   xóa `are_relational.sqlite-wal` và `-shm` cũ (nếu còn) để tránh WAL lệch với DB đã khôi phục.
4. Khôi phục `aurawave_mongo.db` và `master.dpapi` **cùng nhau**; `master.dpapi` chỉ giải mã được
   dưới đúng Windows user/máy đã tạo (DPAPI user-bound). Nếu đổi máy/user, vault sẽ không đọc được
   các bản ghi cũ — giữ máy cũ để export hoặc chấp nhận mất vault mã hóa và khôi phục từ nguồn khác.
5. Kiểm tra:
   ```powershell
   py -c "import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); print(c.execute('PRAGMA integrity_check').fetchall()); print([ (t, c.execute(f'SELECT COUNT(*) FROM {t}').fetchone()[0]) for t in ['songs','user_events','user_song_interactions','model_versions','recommendation_logs'] ])" "<AURAWAVE_DATA_DIR>\vault\are_relational.sqlite"
   ```
6. Khởi động lại app, gọi `GET /api/health` (công khai, không cần token) — trường `areStorageEngine`
   phải hiển thị SQLite WAL; chạy `cargo test`/`pytest` nếu cần xác nhận bản build.

### 4.2 PostgreSQL + pgvector

```bash
export PGPASSWORD='<POSTGRES_PASSWORD>'
# 1) (Tùy chọn) Tạo DB đích mới nếu cần
createdb -h 127.0.0.1 -U aurawave aurawave_restore
# 2) Bật extension trước khi restore (nếu dump không tự tạo được do quyền)
psql -h 127.0.0.1 -U aurawave -d aurawave_restore -c "CREATE EXTENSION IF NOT EXISTS vector;"
# 3) Restore
pg_restore -h 127.0.0.1 -U aurawave -d aurawave_restore --clean --if-exists --no-owner -Fc are_YYYYMMDD_HHMMSS.dump
# 4) Kiểm tra schema + extension + index HNSW
psql -h 127.0.0.1 -U aurawave -d aurawave_restore -c "SELECT extname, extversion FROM pg_extension WHERE extname='vector';"
psql -h 127.0.0.1 -U aurawave -d aurawave_restore -c "SELECT version, checksum_sha256 FROM are_schema_migrations ORDER BY version;"
psql -h 127.0.0.1 -U aurawave -d aurawave_restore -c "SELECT indexname FROM pg_indexes WHERE tablename IN ('songs','user_profiles') AND indexdef ILIKE '%hnsw%';"
psql -h 127.0.0.1 -U aurawave -d aurawave_restore -c "SELECT (SELECT COUNT(*) FROM songs) AS songs, (SELECT COUNT(*) FROM user_song_interactions) AS interactions, (SELECT COUNT(*) FROM model_versions) AS models, (SELECT COUNT(*) FROM recommendation_logs) AS logs;"
```

- Nếu khôi phục đè lên DB đang chạy (`--clean --if-exists`), nên dừng `aurawave-backend` trước.
- Sau khi restore vào DB tên khác, cập nhật `DATABASE_URL` trong `.env` rồi khởi động lại backend.
- Migration được backend tự chạy idempotently (`0001_are_core_schema.sql`,
  `0002_are_pgvector.sql`); nếu checksum trong `are_schema_migrations` không khớp, backend sẽ báo
  lỗi thay vì âm thầm bỏ qua.

### 4.3 Redis

1. (Tùy chọn) Khôi phục volume `are_redis_data` từ backup.
2. Nếu không có backup hoặc dữ liệu cache sai: `redis-cli -h 127.0.0.1 -p 6379 FLUSHDB` (hoặc xóa
   volume `are_redis_data` khi stack đã dừng). Cache và rate-limit sẽ tự tái tạo.

### 4.4 Registry & artifacts

1. Giải nén snapshot vào `ARE_MODEL_DIR` (giữ nguyên cấu trúc tên file mà `artifactUri` tham chiếu).
2. Đối chiếu checksum CSV; loại bỏ artifact không khớp checksum.
3. Kiểm tra registry hợp lệ (JSON object có `models`/`events`):
   ```powershell
   py -c "import json,sys; d=json.load(open(sys.argv[1],encoding='utf-8')); print('models', len(d['models']), 'events', len(d['events']), 'current production:', [(m['modelFamily'], m['semver']) for m in d['models'] if m['stage']=='production'])" "<ARE_MODEL_DIR>\registry.json"
   ```
4. Khởi động backend/dịch vụ ML; `MlflowRegistryAdapter` không cần khôi phục để serving hoạt động.
5. **Rollback model xấu:** vì `archived` là trạng thái cuối trong registry, không "hồi sinh" trực
   tiếp mà:
   - Khôi phục file `registry.json` từ backup ngay trước lần promote xấu (nếu chấp nhận mất lịch sử
     sự kiện sau đó), **hoặc**
   - Đăng ký lại artifact tốt trước đó dưới semver mới (ví dụ `1.0.1`), chạy lại gate với baseline
     phù hợp rồi promote `staging → canary → production`. Cách này giữ nguyên audit trail.
   - Nếu artifact hiện hành lỗi/không đọc được, Rust tự fallback về Weighted Baseline
     (`no_lgbm_artifact_configured`/`FallbackDegraded`) nên dịch vụ không bị ngừng.

## 5. Kịch bản sự cố & hành động

| Kịch bản | Phát hiện | Hành động khôi phục |
| --- | --- | --- |
| SQLite hỏng/corrupt | `PRAGMA integrity_check` khác `ok`; backend báo lỗi storage | Dừng app → giữ file hỏng để điều tra → khôi phục bản `VACUUM INTO` gần nhất (§4.1) → kiểm tra counts |
| Mất PostgreSQL volume | `pg_isready` fail / container khởi động lại báo thiếu DB | Tạo volume sạch → khởi động `pgvector/pgvector:pg16` → restore dump mới nhất (§4.2) → healthcheck backend |
| Redis mất dữ liệu | Cache miss tăng, rate-limit reset | Khởi động Redis rỗng/AOF restore (§4.3); không cần sửa DB |
| Model vừa promote làm giảm chất lượng | Alert fallback/latency, metric online xấu đi | Rollback theo §4.4 (registry backup hoặc đăng ký lại semver mới); theo dõi `monitoring.rs` snapshot |
| Artifact model hỏng | Backend log lỗi `InvalidArtifact` / `Io`; readiness `FallbackDegraded` | Khôi phục artifact từ snapshot checksum khớp; nếu không có, chạy `weighted_baseline()` |
| Mất file `registry.json` | `ARE_MODEL_REGISTRY` không tồn tại | Restore snapshot registry + artifacts; nếu registry mất hẳn, artifact vẫn dùng được nếu backend nạp trực tiếp theo cấu hình |
| Mất `vault/` trên Windows | Không có favorites/recent đã mã hóa | Restore cả `aurawave_mongo.db` + `master.dpapi` cùng lúc; nếu khác máy/user DPAPI sẽ không giải mã |
| Vault container Linux khởi động lại mất dữ liệu | Vault rỗng sau restart | Đã biết: `vault.rs` chưa persist key ngoài Windows; dùng PostgreSQL làm nguồn chính, chờ Opus bổ sung key store |

## 6. Kiểm thử khôi phục định kỳ (Restore Drill)

Thực hiện tối thiểu mỗi quý (hoặc trước mỗi release lớn) trên môi trường tách biệt:

1. Chọn bản backup mới nhất; xác minh checksum SHA-256.
2. Khôi phục SQLite vào thư mục tạm hoặc PostgreSQL vào database tạm `aurawave_restore` (§4).
3. Chạy các kiểm tra toàn vẹn:
   - SQLite: `PRAGMA integrity_check` = `ok`, `PRAGMA foreign_key_check` rỗng, `are_schema_migrations`
     có đủ version, bảng `model_versions`/`recommendation_logs` truy vấn được.
   - PostgreSQL: extension `vector` hiện diện, index HNSW tồn tại, `are_schema_migrations` khớp
     checksum, counts > 0 với dữ liệu thật.
4. Khởi động backend trỏ vào bản restore (`DATABASE_URL` tạm), gọi `GET /api/health`.
5. Chạy bộ kiểm thử hồi quy trên mã nguồn hiện tại:
   ```powershell
   $env:PATH = "$env:USERPROFILE\.cargo\bin;C:\msys64\ucrt64\bin;$env:PATH"
   cargo test --manifest-path rust-backend/Cargo.toml
   cd ml-pipeline; py -m pytest tests -q
   ```
6. Ghi lại thời gian khôi phục thực tế, lỗi gặp phải và cập nhật runbook này.

## 7. Bảo mật khi lưu trữ backup

- Mã hóa backup at-rest (BitLocker/age/GPG/S3 SSE-KMS) trước khi rời máy.
- Không đưa `POSTGRES_PASSWORD`, `AURAWAVE_SESSION_TOKEN`, `AURAWAVE_MONGODB_URI` vào backup
  không mã hóa; dùng secret manager và xoay vòng khi nghi ngờ lộ.
- Giới hạn quyền đọc thư mục backup; kiểm tra định kỳ danh sách bản backup và xóa bản hết hạn.
- Không bao giờ đặt backup dưới thư mục bị Git theo dõi (đặc biệt `.env`, `vault/`, `*.db`,
  `master.dpapi`).
