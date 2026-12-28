---
name: are-opus55-backend-ui
description: Dedicated execution skill for Opus 5.5 on branch feat/opus55-are-backend-api-ui covering ARE Phases 2, 3, 7, and 9A (Rust Event Tracking, Real-Time Taste Profile, 128-d Content/Context Retrieval, /v1/* REST API, OpenAPI 3.1, Liquid Glass UI Integration, and OWASP MASVS Security Audit).
---

# Skill: ARE Backend, `/v1/*` API & Liquid Glass UI Playbook (Opus 5.5)

**Assigned Agent:** `Opus 5.5`  
**Assigned Git Branch:** `feat/opus55-are-backend-api-ui`  
**Prerequisite Skill:** Always load `.agents/skills/are-recommendation-engine/SKILL.md` alongside this skill.

---

## 1. Strict Branch & File Ownership (Zero Merge Conflicts with Qwen 4.0-Max)

Before editing any file, verify your branch:
```powershell
git checkout feat/opus55-are-backend-api-ui
git branch --show-current
```

### Files Owned Exclusively by Opus 5.5
- `rust-backend/src/are/events.rs` (Module A — Event Collection Service)
- `rust-backend/src/are/profile.rs` (Module B — Real-Time User Taste Profile Service)
- `rust-backend/src/are/features.rs` (Module D — 128-d Deterministic Song Feature Engineering)
- `rust-backend/src/are/content_based.rs` (Module E — Cosine / `pgvector` `<=>` Vector Retrieval)
- `rust-backend/src/are/context_aware.rs` (Module H — Session Momentum & Time-of-Day Context Scoring)
- `rust-backend/src/are/api.rs`, `openapi.rs`, `rate_limit.rs` (Module J — `/v1/*` REST API + OpenAPI 3.1 + Token Bucket Rate Limiter)
- `rust-backend/src/main.rs`, `rust-backend/src/recommend.rs` (Mounting `/v1/*` routes & bridging legacy `/api/taste/event`)
- `src/lib/areApi.ts`, `src/App.tsx`, `src/components/**`, `tests/**` (Windows Frontend Liquid Glass Minimal v3.0 Integration)

> **DO NOT EDIT** `ml-pipeline/**`, `Dockerfile.*`, `docker-compose.yml`, `.github/workflows/are-ci.yml`, or `rust-backend/src/are/{collab,hybrid,reranker,lgbm_scorer,two_tower,monitoring}.rs` — those belong exclusively to **Qwen 4.0-Max** (`feat/qwen40max-are-ml-ranking-ops`). Communicate purely via `rust-backend/src/are/contracts.rs` (`RetrievalCandidate`, `CandidateSignals`, `ReasonCode`, `PublicRecommendedTrack`, `RankingRequestContext`).

---

## 2. Phase-by-Phase Deliverables for Opus 5.5

### PHASE 2 — Event Tracking & Real-Time Taste Profile (`events.rs`, `profile.rs`)
1. Support all **10 event types**: `play`, `playback_progress`, `complete`, `skip`, `replay`, `like`, `dislike`, `add_to_playlist`, `remove_from_playlist`, `search`.
2. Enforce strict validation (`event_id` 6..=64 chars, `user_id`, `session_id`, `event_version == 1`, `playback_position >= 0`, `song_duration >= 0`, timestamp skew guard).
3. **2-Layer Idempotency:** Layer-1 `DualModeCache::set_nx("are:dedup:<event_id>")` + Layer-2 DB `UNIQUE(event_id)` in `DualModeAreStorage::record_event_idempotent`. Replaying the same `event_id` MUST return `200 OK` (`duplicate: true`) without double-counting interactions.
4. **Async Worker + Retry:** Bounded `tokio::sync::mpsc` ingestion worker with 3x exponential-backoff retry.
5. **Privacy & Feedback Rules:** Honor `user_profiles.privacy_opt_out`; NEVER treat unplayed songs as negative feedback.
6. **Incremental Taste Updates:** Exponential recency decay on `top_artist_weights` & `top_genre_weights` + EMA update on 128-d `taste_embedding` + cache invalidation (`are:recs:<user_id>:*`) on explicit feedback (`like`/`dislike`/`skip`/`replay`).
7. Bridge legacy `/api/taste/event` in `rust-backend/src/recommend.rs` so existing UI interactions flow automatically into ARE.

### PHASE 3 — Feature Engineering, Content-Based & Context-Aware (`features.rs`, `content_based.rs`, `context_aware.rs`)
1. Build deterministic **128-d L2-normalized Song Embeddings** from genre multi-hot, artist hashed/verified authority features, language (`vi`/`en`/`ko`/`ja`/`zh`), energy/mood/duration buckets, and character n-gram hash projections.
2. Persist embeddings to `songs` (`vector(128)` on PostgreSQL `pgvector` / `embedding_json` + in-RAM matrix on SQLite) and serve Cosine Similarity retrieval in `< 20ms`.
3. Compute `context_score` from session momentum, consecutive-skip fatigue detection, and local hour bucket (`morning`/`focus`/`evening`/`late_night`) without inferring sensitive personal traits.

### PHASE 7 — `/v1/*` REST API, OpenAPI 3.1 & 7 Frontend Surfaces (`api.rs`, `openapi.rs`, `rate_limit.rs`, `src/**`)
1. Implement all required endpoints:
   - `GET /v1/recommendations/for-you`
   - `GET /v1/recommendations/similar/{song_id}`
   - `GET /v1/recommendations/daily-mix`
   - `GET /v1/recommendations/discover`
   - `GET /v1/recommendations/radio/{song_id}`
   - `POST /v1/events`
   - `GET /v1/profile/taste`
   - `PUT /v1/profile/preferences`
   - `GET /v1/openapi.json`
2. Protect client routes via `owasp_masvs_guard` (`X-AuraWave-Token`), internal ML routes via constant-time `X-ARE-Service-Token` (`ARE_SERVICE_TOKEN` env var), per-user Token-Bucket Rate Limiting (`HTTP 429`), and pagination (`limit`, `offset`).
3. Render all **7 UI surfaces** in `src/App.tsx` (*For You*, *Daily Mix*, *Discover Weekly*, *Similar Songs*, *Because You Listened*, *Recommended Artists*, *Music Radio*) using Liquid Glass Minimal v3.0 tokens, loading/empty/error states, and `ReasonCode::to_vietnamese_explanation` (NEVER show raw numeric ML scores!). Keep `<audio>` playback 100% untouched.

### PHASE 9A — Security Audit, Load Benchmark & Desktop Packaging
1. Verify SQLi immunity (100% parameterized queries), user data isolation, rate-limiting, `9/9` controls in `/api/security/audit`, and P95 recommendation latency.
2. Rebuild `aurawave-server.exe` (`--release --target x86_64-pc-windows-gnu`), copy to `electron/aurawave-server.exe`, and run `node scripts/build-protected-asar.mjs`.

---

## 3. Mandatory Verification Gate After Every Phase

Run and include exact outputs in your 12-item Phase Report (`Implemented / Tested / Verified / Production Ready`):
```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;C:\msys64\ucrt64\bin;$env:PATH"
cargo test --manifest-path rust-backend/Cargo.toml --target x86_64-pc-windows-gnu
npm run lint
npm run test:ui
npx vite build
```
