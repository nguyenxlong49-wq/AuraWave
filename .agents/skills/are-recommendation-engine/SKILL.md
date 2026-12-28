---
name: are-recommendation-engine
description: Architecture, Dual-Mode Database, ML Pipeline, Security Invariants, and Phase 1-9 Execution Playbook for building the Enterprise AuraWave Recommendation Engine (ARE) by Qwen 4.0 and collaborating agents.
---

# Skill: AuraWave Recommendation Engine (ARE) — Execution Playbook for Qwen 4.0

Load this skill BEFORE implementing any phase (Phase 1 through Phase 9) of the **AuraWave Recommendation Engine (ARE)**.

---

## 1. Critical Workstation & Build Environment Facts (Windows Host)

1. **Git Baseline:** Fork your working branch from `main` (`commit f4f04b0`, tag `android-v3.10`):
   ```powershell
   git checkout -b feat/qwen40-are-engine
   git branch --show-current
   ```
2. **Rust Toolchain (MinGW GNU Target Required):**
   - MSVC `link.exe` is **NOT** installed on this host. Always compile & test Rust with `--target x86_64-pc-windows-gnu` and MinGW on `PATH`:
     ```powershell
     $env:PATH = "$env:USERPROFILE\.cargo\bin;C:\msys64\ucrt64\bin;$env:PATH"
     cargo test --manifest-path rust-backend/Cargo.toml --target x86_64-pc-windows-gnu
     cargo build --manifest-path rust-backend/Cargo.toml --release --target x86_64-pc-windows-gnu
     ```
   - Keep `polodb_core = "=4.4.0"` pinned in `rust-backend/Cargo.toml` (`4.4.1+` pulls CMake `zstd-sys`).
   - Prefer pure-Rust crates (`rusqlite` with `bundled` feature if SQLite fallback is used, `sqlx` with `rustls`) that do not require CMake or OpenSSL C headers.
3. **Node / Frontend Toolchain:**
   - Node.js is at `D:\node.exe`. Run checks via:
     ```powershell
     npm run lint      # tsc --noEmit
     npm run test:ui   # tsx --test tests/queue.test.ts
     npx vite build
     ```
4. **Local Infrastructure Reality (`Docker` / `PostgreSQL` / `Redis` / `Python`):**
   - `docker`, `psql`, `redis-server`, and `uv` are **NOT** pre-installed on this Windows desktop, and bare `python` is the Windows Store stub.
   - **MANDATORY DUAL-MODE RULE:**
     - Author full **PostgreSQL 16 + `pgvector` + Redis 7** migrations (`migrations/*.sql`), `docker-compose.yml`, and GitHub Actions CI service-container tests (`pgvector/pgvector:pg16`, `redis:7`, `python:3.11`).
     - Simultaneously provide an **Embedded Desktop Adapter** (e.g., `rusqlite` bundled SQLite running the same logical relational tables + in-process Rust Cosine/HNSW vector index + TTL cache) whenever `DATABASE_URL` / `REDIS_URL` are unset, so standalone `AuraWave.exe` NEVER crashes on startup!

---

## 2. Non-Negotiable Security, Audio & UI Invariants

1. **Preserve `EncryptedMongoVault` (`rust-backend/src/vault.rs`):**
   - Never delete or break `EncryptedMongoVault` (`AES-256-GCM + Windows DPAPI`) or `/api/security/audit` (all 9 OWASP MASVS v2.1 checks must remain `true`).
   - Keep `owasp_masvs_guard` (`X-AuraWave-Token` constant-time session token for client APIs) and add separate `ARE_SERVICE_TOKEN` constant-time header auth (`X-ARE-Service-Token`) for internal ML admin/registry endpoints.
2. **Reuse Existing AI Music Detection (`Module O — ContentEligibilityService`):**
   - **DO NOT** rewrite AI music detection from scratch. Wrap `crate::track_filter::analyze(&TrackMeta) -> TrackSignals` (`rust-backend/src/track_filter.rs`) and `crate::verified_registry` (`rust-backend/src/verified_registry.rs`) into:
     - `Eligible`: `!is_ai && !is_medley && !is_remix`
     - `Restricted`: `(is_cover || is_remix) && !is_ai && !is_medley`
     - `Hidden`: `is_ai || is_ai_cover || is_medley`
     - `Unknown`: unverified tracks with zero AI indicators (never falsely label as AI without evidence!).
3. **Preserve Existing Endpoints & Playback:**
   - Keep all existing `/api/*` routes (`/api/stream/:id`, `/api/search`, `/api/charts`, `/api/lyrics`, `/api/recommendations`, `/api/taste/event`, `/api/vault/state`, `/api/cache`) 100% functional while adding versioned `/v1/*` endpoints.
   - Never store copyrighted third-party audio streams permanently in PostgreSQL; store canonical metadata + `song_sources` provider IDs only.
4. **UI Invariants (`DESIGN_SYSTEM_RULES.md`):**
   - Keep Liquid Glass Minimal v3.0 tokens (`src/styles/tokens.css` & `MinimalGlass.kt`).
   - Never re-add manual lyric offset buttons (`-0.5s/+0.5s`); keep Karaoke `"Thu nhỏ"` at `opacity: 0.34`; never show raw internal ML numeric scores on UI cards (use human-readable explanations in Vietnamese).
5. **Honest ML Engineering:**
   - Never fabricate evaluation metrics or fake Deep Learning outputs.
   - Gate Collaborative Filtering & Deep Learning models on minimum interaction thresholds; fall back gracefully to Content-Based + Context-Aware + Hybrid Weighted Ranker when data is sparse or ML service is unreachable.

---

## 3. Required 14-Table Schema & `/v1/*` API Contract

### Database Tables (`migrations/0001_are_schema.sql`)
`user_profiles`, `user_preferences`, `songs` (with `embedding vector(128)` on Postgres / `BLOB` on SQLite), `artists`, `genres`, `song_artists`, `song_genres`, `song_sources`, `user_events`, `user_song_interactions`, `playlists`, `playlist_songs`, `recommendation_logs`, `model_versions`.

### Versioned REST Endpoints (`/v1/*`)
- `GET /v1/recommendations/for-you`
- `GET /v1/recommendations/similar/{song_id}`
- `GET /v1/recommendations/daily-mix`
- `GET /v1/recommendations/discover`
- `GET /v1/recommendations/radio/{song_id}`
- `POST /v1/events` (`play`, `playback_progress`, `complete`, `skip`, `replay`, `like`, `dislike`, `add_to_playlist`, `remove_from_playlist`, `search` — with `event_id` idempotency!)
- `GET /v1/profile/taste`
- `PUT /v1/profile/preferences`
- `GET /v1/openapi.json`
