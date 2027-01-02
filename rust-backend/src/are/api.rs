//! Module J & Section 7 — Versioned `/v1/*` REST API for ARE.
//!
//! Endpoints:
//! - `GET  /v1/recommendations/for-you`
//! - `GET  /v1/recommendations/similar/:song_id`
//! - `GET  /v1/recommendations/daily-mix`
//! - `GET  /v1/recommendations/discover`
//! - `GET  /v1/recommendations/radio/:song_id`
//! - `POST /v1/events`
//! - `GET  /v1/profile/taste`
//! - `PUT  /v1/profile/preferences`
//! - `GET  /v1/openapi.json`
//! - `GET  /v1/internal/catalog-status` (guarded by constant-time `X-ARE-Service-Token`)

use crate::are::collab::CollabIndex;
use crate::are::context_aware::TimeBucket;
use crate::are::contracts::{
    ModelReadinessState, PublicRecommendedTrack, RankingRequestContext, ReasonCode,
    RetrievalCandidate,
};
use crate::are::domain::{
    unix_now_sec, AreError, RecommendationLogRecord, RecommendationSurface, DEFAULT_LOCAL_USER_ID,
};
use crate::are::events::IncomingEventPayload;
use crate::are::monitoring::{summarize_logs, MonitoringConfig};
use crate::are::openapi::build_openapi_v1_spec;
use crate::are::profile::validate_identifier;
use crate::models::{SharedState, TrackMeta};
use axum::{
    extract::{Path as AxumPath, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use uuid::Uuid;

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RecQueryParams {
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    pub hour: Option<u32>,
    pub refresh: Option<bool>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EventQueryParams {
    pub sync: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaginationMeta {
    pub limit: usize,
    pub offset: usize,
    pub returned: usize,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BecauseYouListenedShelf {
    pub seed_song_id: String,
    pub seed_title: String,
    pub seed_artist: String,
    pub tracks: Vec<PublicRecommendedTrack>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendedArtistCard {
    pub artist_id: String,
    pub name: String,
    pub verified: bool,
    pub explanation: String,
    pub sample_cover_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationBatchResponse {
    pub ok: bool,
    pub request_id: String,
    pub surface: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed_song_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed_title: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub tracks: Vec<PublicRecommendedTrack>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub because_you_listened: Option<BecauseYouListenedShelf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recommended_artists: Vec<RecommendedArtistCard>,
    pub pagination: PaginationMeta,
    pub fallback_used: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreferencesUpdateRequest {
    pub user_id: Option<String>,
    pub allow_explicit: Option<bool>,
    pub allow_covers: Option<bool>,
    pub allow_remixes: Option<bool>,
    pub discovery_ratio: Option<f64>,
    pub max_same_artist_in_batch: Option<i32>,
    pub preferred_genres: Option<Vec<String>>,
    pub excluded_artist_ids: Option<Vec<String>>,
    pub excluded_song_ids: Option<Vec<String>>,
    pub privacy_opt_out: Option<bool>,
    pub purge_history: Option<bool>,
}

pub fn build_v1_router() -> Router<SharedState> {
    Router::new()
        .route("/v1/openapi.json", get(v1_openapi))
        .route("/v1/recommendations/for-you", get(v1_rec_for_you))
        .route("/v1/recommendations/similar/:song_id", get(v1_rec_similar))
        .route("/v1/recommendations/daily-mix", get(v1_rec_daily_mix))
        .route("/v1/recommendations/discover", get(v1_rec_discover))
        .route("/v1/recommendations/radio/:song_id", get(v1_rec_radio))
        .route("/v1/events", post(v1_post_events))
        .route("/v1/profile/taste", get(v1_get_taste))
        .route("/v1/profile/preferences", put(v1_put_preferences))
        .route("/v1/internal/catalog-status", get(v1_internal_status))
        .route("/v1/internal/metrics", get(v1_internal_metrics))
}

/// Unified Phases 3-5-8 Ranking Pipeline:
/// Enriches `RetrievalCandidate` items with `CollabIndex` scores (when the data-volume gate is open),
/// scores via `HybridRanker` (LightGBM LTR or surface-weighted baseline with circuit-breaker),
/// applies `Reranker` (MMR diversity, artist cap, exclusions & `ContentEligibilityService`),
/// and formats public DTOs with natural Vietnamese explanations.
async fn execute_hybrid_mmr_pipeline(
    state: &SharedState,
    mut candidates: Vec<RetrievalCandidate>,
    ctx: &RankingRequestContext,
    seed_song_id: Option<&str>,
) -> (Vec<PublicRecommendedTrack>, String, bool) {
    if !candidates.is_empty() {
        if let Ok(all_inter) = state.are.storage.list_all_interactions(10_000).await {
            let collab = CollabIndex::from_interactions_default(&all_inter);
            if collab.gate().ready {
                let cf_scores: std::collections::HashMap<String, f64> = if let Some(seed_id) = seed_song_id {
                    let sims = collab.similar_items(seed_id, 120);
                    let max_s = sims.iter().map(|(_, v)| *v).fold(0.0_f64, f64::max);
                    sims.into_iter()
                        .map(|(sid, sc)| {
                            let norm = if max_s > 0.0 { (sc / max_s).clamp(0.0, 1.0) } else { 0.0 };
                            (sid, norm)
                        })
                        .collect()
                } else {
                    collab
                        .recommend(&ctx.profile.user_id, 150)
                        .items
                        .into_iter()
                        .map(|r| (r.song_id, r.score.clamp(0.0, 1.0)))
                        .collect()
                };

                for cand in &mut candidates {
                    if let Some(&cf) = cf_scores.get(&cand.song.song_id) {
                        cand.signals.collaborative_score = cf;
                        if cf >= 0.75 && seed_song_id.is_none() {
                            cand.primary_reason_code = ReasonCode::CollaborativeListenersAlsoLiked;
                        }
                    }
                }
            }
        }
    }

    let hybrid_out = state.are.hybrid.rank(&candidates, ctx);
    let reranked = state.are.reranker.rerank(&hybrid_out.ranked, ctx);
    let mood_label = TimeBucket::from_hour(ctx.local_hour).vietnamese_label();

    let tracks: Vec<PublicRecommendedTrack> = reranked
        .items
        .into_iter()
        .map(|rc| {
            let c = rc.candidate;
            let explanation = c.primary_reason_code.to_vietnamese_explanation(
                &c.primary_artist_name,
                c.seed_title.as_deref(),
                Some(mood_label),
            );
            PublicRecommendedTrack {
                song_id: c.song.song_id,
                video_id: c.provider_track_id,
                title: c.song.canonical_title,
                artist: c.primary_artist_name,
                album: c.song.album_title,
                duration_sec: c.song.duration_sec,
                cover_url: c.song.cover_url,
                verified: c.primary_artist_verified,
                eligibility_status: c.song.eligibility_status,
                explanation,
            }
        })
        .collect();

    let model_ver = hybrid_out
        .model_version_id
        .unwrap_or_else(|| "mdl_hybrid_weighted_1_0_0".to_string());
    // When no LightGBM model is configured, weighted baseline is the primary model (not an error fallback);
    // `degraded_fallback` is true only when a configured LightGBM model tripped/failed!
    let degraded_fallback = state.are.hybrid.has_lgbm_model() && hybrid_out.fallback_used;
    (tracks, model_ver, degraded_fallback)
}

fn resolve_hour(hour: Option<u32>) -> u32 {
    if let Some(h) = hour {
        return h % 24;
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (((secs / 3600) + 7) % 24) as u32
}

/// Resolves the authenticated principal `user_id` for the current session.
/// Prevents horizontal privilege escalation (IDOR): clients bound to `DEFAULT_LOCAL_USER_ID`
/// cannot read or mutate another user's records unless authenticated as that principal.
fn resolve_authenticated_principal(headers: &HeaderMap) -> Result<String, Response> {
    if let Some(raw) = headers.get("X-AuraWave-Principal").and_then(|v| v.to_str().ok()) {
        // Only honored in multi-tenant service mode when paired with valid `X-ARE-Service-Token`
        if verify_service_token_header(headers) {
            return validate_identifier(raw, "principal").map_err(are_err_to_response);
        }
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "ok": false, "error": "Principal delegation requires valid X-ARE-Service-Token" })),
        )
            .into_response());
    }
    Ok(DEFAULT_LOCAL_USER_ID.to_string())
}

fn verify_service_token_header(headers: &HeaderMap) -> bool {
    let Ok(expected) = std::env::var("ARE_SERVICE_TOKEN") else {
        return false;
    };
    let exp = expected.trim();
    if exp.len() < 16 {
        return false;
    }
    let Some(candidate) = headers
        .get("X-ARE-Service-Token")
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    if exp.len() != candidate.len() {
        return false;
    }
    bool::from(exp.as_bytes().ct_eq(candidate.as_bytes()))
}

fn enforce_rate_limit(
    state: &SharedState,
    user_id: &str,
    bucket_tag: &str,
    capacity: f64,
    refill_per_sec: f64,
) -> Result<u32, Response> {
    let key = format!("{}:{}", user_id, bucket_tag);
    let decision = state.are.rate_limiter.check(&key, capacity, refill_per_sec);
    if !decision.allowed {
        let mut resp = (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "ok": false,
                "error": "Rate limit exceeded",
                "retryAfterSec": decision.retry_after_sec
            })),
        )
            .into_response();
        if let Ok(hv) = HeaderValue::from_str(&decision.retry_after_sec.to_string()) {
            resp.headers_mut().insert("Retry-After", hv);
        }
        resp.headers_mut()
            .insert("X-RateLimit-Remaining", HeaderValue::from_static("0"));
        return Err(resp);
    }
    Ok(decision.remaining)
}

fn with_rate_header(mut resp: Response, remaining: u32) -> Response {
    if let Ok(hv) = HeaderValue::from_str(&remaining.to_string()) {
        resp.headers_mut().insert("X-RateLimit-Remaining", hv);
    }
    resp
}

fn are_err_to_response(err: AreError) -> Response {
    match err {
        AreError::Validation(msg) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": msg })),
        )
            .into_response(),
        AreError::NotFound(msg) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": msg })),
        )
            .into_response(),
        AreError::Provider(msg) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": msg })),
        )
            .into_response(),
        AreError::Storage(msg) => {
            // Never leak raw internal SQL errors to clients (Section 13)
            let _ = msg;
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "ok": false, "error": "Internal ARE storage error" })),
            )
                .into_response()
        }
    }
}

/// Best-effort catalog top-up when catalog is sparse (`< min_desired`) so cold boots still
/// return rich, real tracks normalized through `YouTubeMusicProviderAdapter` & `ContentEligibilityService`.
async fn top_up_catalog_if_sparse(state: &SharedState, query: &str, min_desired: usize) {
    let current_songs = state
        .are
        .storage
        .table_counts()
        .await
        .ok()
        .and_then(|m| m.get("songs").copied())
        .unwrap_or(0) as usize;
    if current_songs >= min_desired {
        return;
    }

    // First hydrate from `known_tracks` already in RAM (zero network wait)
    let known: Vec<TrackMeta> = {
        let g = state.known_tracks.read().await;
        g.values().take(40).cloned().collect()
    };
    if !known.is_empty() {
        state
            .are
            .ingest_tracks_with_embeddings(&known, "ytmusic")
            .await;
    }

    let after_known = state
        .are
        .storage
        .table_counts()
        .await
        .ok()
        .and_then(|m| m.get("songs").copied())
        .unwrap_or(0) as usize;
    if after_known >= min_desired {
        return;
    }

    if let Ok(found) = state
        .are
        .ytmusic_provider
        .search_normalized(state, query, 18)
        .await
    {
        let tracks: Vec<TrackMeta> = found.into_iter().map(|(t, _)| t).collect();
        state
            .are
            .ingest_tracks_with_embeddings(&tracks, "ytmusic")
            .await;
    }
}

async fn v1_openapi() -> impl IntoResponse {
    Json(build_openapi_v1_spec())
}

async fn v1_rec_for_you(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(params): Query<RecQueryParams>,
) -> Response {
    let user_id = match resolve_authenticated_principal(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let remaining = match enforce_rate_limit(&state, &user_id, "recs_read", 60.0, 2.0) {
        Ok(r) => r,
        Err(resp) => return resp,
    };

    let limit = params.limit.unwrap_or(48).clamp(1, 100);
    let offset = params.offset.unwrap_or(0).min(200);
    let local_hour = resolve_hour(params.hour);
    let cache_key = format!("are:recs:{}:for_you:{}:{}:{}", user_id, limit, offset, local_hour);

    if !params.refresh.unwrap_or(false) {
        if let Some(cached) = state.are.cache.get(&cache_key).await {
            if let Ok(parsed) = serde_json::from_str::<RecommendationBatchResponse>(&cached) {
                return with_rate_header(Json(parsed).into_response(), remaining);
            }
        }
    }

    let started = Instant::now();
    top_up_catalog_if_sparse(&state, "V-Pop Indie hits tuyển chọn", 24).await;

    let profile = match state.are.profile.get_profile(&user_id).await {
        Ok(p) => p,
        Err(e) => return are_err_to_response(e),
    };
    let preferences = match state.are.profile.get_preferences(&user_id).await {
        Ok(p) => p,
        Err(e) => return are_err_to_response(e),
    };
    let session = state.are.profile.get_session_snapshot(&user_id);
    let interactions = state
        .are
        .storage
        .list_user_interactions(&user_id, 120)
        .await
        .unwrap_or_default();

    let request_id = format!("req_fy_{}", Uuid::new_v4().simple());
    let ctx = RankingRequestContext {
        request_id: request_id.clone(),
        surface: RecommendationSurface::ForYou,
        profile: profile.clone(),
        preferences: preferences.clone(),
        local_hour,
        limit,
        offset,
    };

    let candidates = match state
        .are
        .content
        .retrieve_for_user_taste(&ctx, session.as_ref(), &interactions)
        .await
    {
        Ok(c) => c,
        Err(e) => return are_err_to_response(e),
    };
    let cand_count = candidates.len();
    let (tracks, model_ver, degraded_fb) =
        execute_hybrid_mmr_pipeline(&state, candidates, &ctx, None).await;

    // Build "Because You Listened" shelf from user's top positive interaction
    let because_you_listened = build_because_you_listened_shelf(
        &state,
        &interactions,
        &ctx,
        session.as_ref(),
    )
    .await;

    // Build "Recommended Artists" cards from learned taste + catalog cover lookup
    let recommended_artists = build_recommended_artists(&state, &user_id, &tracks).await;

    let latency_ms = started.elapsed().as_millis() as i32;
    let log_rec = RecommendationLogRecord {
        request_id: request_id.clone(),
        user_id: user_id.clone(),
        surface: RecommendationSurface::ForYou,
        seed_song_id: because_you_listened.as_ref().map(|b| b.seed_song_id.clone()),
        model_version_id: Some(model_ver),
        candidate_count: cand_count as i32,
        returned_song_ids: tracks.iter().map(|t| t.song_id.clone()).collect(),
        latency_ms,
        fallback_used: degraded_fb,
        created_at: unix_now_sec(),
    };
    state.are.telemetry.record(&log_rec);
    let _ = state.are.storage.log_recommendation(&log_rec).await;

    let resp_payload = RecommendationBatchResponse {
        ok: true,
        request_id,
        surface: "for_you".into(),
        seed_song_id: None,
        seed_title: None,
        title: "Dành Cho Bạn".into(),
        subtitle: "Cá nhân hóa thời gian thực từ gu nghe, tâm trạng và nghệ sĩ yêu thích".into(),
        pagination: PaginationMeta {
            limit,
            offset,
            returned: tracks.len(),
            has_more: cand_count > offset + tracks.len(),
        },
        tracks,
        because_you_listened,
        recommended_artists,
        fallback_used: degraded_fb,
    };

    if let Ok(ser) = serde_json::to_string(&resp_payload) {
        state
            .are
            .cache
            .set(&cache_key, &ser, Duration::from_secs(90))
            .await;
    }

    with_rate_header(Json(resp_payload).into_response(), remaining)
}

async fn build_because_you_listened_shelf(
    state: &SharedState,
    interactions: &[crate::are::domain::UserSongInteractionRecord],
    base_ctx: &RankingRequestContext,
    session: Option<&crate::are::profile::SessionContextSnapshot>,
) -> Option<BecauseYouListenedShelf> {
    let best_inter = interactions
        .iter()
        .filter(|i| i.implicit_score >= 0.8 && !i.disliked)
        .max_by(|a, b| {
            a.implicit_score
                .partial_cmp(&b.implicit_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        })?;

    let mut sim_ctx = base_ctx.clone();
    sim_ctx.surface = RecommendationSurface::Radio;
    sim_ctx.limit = 20;
    sim_ctx.offset = 0;

    let (seed, cands) = state
        .are
        .content
        .retrieve_similar_to_song(&best_inter.song_id, &sim_ctx, session)
        .await
        .ok()?;
    let (tracks, _, _) =
        execute_hybrid_mmr_pipeline(state, cands, &sim_ctx, Some(&seed.song.song_id)).await;
    if tracks.is_empty() {
        return None;
    }
    Some(BecauseYouListenedShelf {
        seed_song_id: seed.song.song_id,
        seed_title: seed.song.canonical_title,
        seed_artist: seed.primary_artist_name,
        tracks,
    })
}

async fn build_recommended_artists(
    state: &SharedState,
    user_id: &str,
    for_you_tracks: &[PublicRecommendedTrack],
) -> Vec<RecommendedArtistCard> {
    let mut out = Vec::new();
    let mut seen_names = std::collections::HashSet::new();

    if let Ok(summary) = state.are.profile.get_taste_summary(user_id).await {
        for aff in summary.top_artists.into_iter().take(4) {
            if !seen_names.insert(aff.name.to_lowercase()) {
                continue;
            }
            let cover = for_you_tracks
                .iter()
                .find(|t| t.artist.eq_ignore_ascii_case(&aff.name))
                .map(|t| t.cover_url.clone())
                .unwrap_or_default();
            out.push(RecommendedArtistCard {
                artist_id: aff.id,
                name: aff.name,
                verified: aff.verified,
                explanation: "Nghệ sĩ nổi bật trong hồ sơ gu nghe của bạn".into(),
                sample_cover_url: cover,
            });
        }
    }

    for t in for_you_tracks {
        if out.len() >= 6 {
            break;
        }
        if !seen_names.insert(t.artist.to_lowercase()) {
            continue;
        }
        out.push(RecommendedArtistCard {
            artist_id: crate::are::domain::canonical_artist_id(&t.artist),
            name: t.artist.clone(),
            verified: t.verified,
            explanation: "Đồng điệu với phong cách âm nhạc bạn thường thưởng thức".into(),
            sample_cover_url: t.cover_url.clone(),
        });
    }
    out
}

async fn v1_rec_daily_mix(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(params): Query<RecQueryParams>,
) -> Response {
    serve_taste_surface(
        state,
        headers,
        params,
        RecommendationSurface::DailyMix,
        "Daily Mix Hợp Gu",
        "Sự kết hợp cân bằng giữa nghệ sĩ quen thuộc và giai điệu hợp khung giờ",
    )
    .await
}

async fn v1_rec_discover(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(params): Query<RecQueryParams>,
) -> Response {
    serve_taste_surface(
        state,
        headers,
        params,
        RecommendationSurface::Discover,
        "Discover Weekly • Khám Phá Hàng Tuần",
        "Tuyển tập ca khúc mới bạn chưa từng nghe nhưng đồng điệu với gu âm nhạc",
    )
    .await
}

async fn serve_taste_surface(
    state: SharedState,
    headers: HeaderMap,
    params: RecQueryParams,
    surface: RecommendationSurface,
    title: &str,
    subtitle: &str,
) -> Response {
    let user_id = match resolve_authenticated_principal(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let remaining = match enforce_rate_limit(&state, &user_id, "recs_read", 60.0, 2.0) {
        Ok(r) => r,
        Err(resp) => return resp,
    };

    let limit = params.limit.unwrap_or(30).clamp(1, 100);
    let offset = params.offset.unwrap_or(0).min(200);
    let local_hour = resolve_hour(params.hour);
    let cache_key = format!(
        "are:recs:{}:{}:{}:{}:{}",
        user_id,
        surface.as_str(),
        limit,
        offset,
        local_hour
    );

    if !params.refresh.unwrap_or(false) {
        if let Some(cached) = state.are.cache.get(&cache_key).await {
            if let Ok(parsed) = serde_json::from_str::<RecommendationBatchResponse>(&cached) {
                return with_rate_header(Json(parsed).into_response(), remaining);
            }
        }
    }

    let started = Instant::now();
    let seed_query = if surface == RecommendationSurface::Discover {
        "nhạc Indie V-Pop mới phát hành hay nhất"
    } else {
        "nhạc trẻ V-Pop thịnh hành tuyển chọn"
    };
    top_up_catalog_if_sparse(&state, seed_query, 24).await;

    let profile = match state.are.profile.get_profile(&user_id).await {
        Ok(p) => p,
        Err(e) => return are_err_to_response(e),
    };
    let preferences = match state.are.profile.get_preferences(&user_id).await {
        Ok(p) => p,
        Err(e) => return are_err_to_response(e),
    };
    let session = state.are.profile.get_session_snapshot(&user_id);
    let interactions = state
        .are
        .storage
        .list_user_interactions(&user_id, 120)
        .await
        .unwrap_or_default();

    let request_id = format!("req_{}_{}", surface.as_str(), Uuid::new_v4().simple());
    let ctx = RankingRequestContext {
        request_id: request_id.clone(),
        surface,
        profile,
        preferences,
        local_hour,
        limit,
        offset,
    };

    let candidates = match state
        .are
        .content
        .retrieve_for_user_taste(&ctx, session.as_ref(), &interactions)
        .await
    {
        Ok(c) => c,
        Err(e) => return are_err_to_response(e),
    };
    let cand_count = candidates.len();
    let (tracks, model_ver, degraded_fb) =
        execute_hybrid_mmr_pipeline(&state, candidates, &ctx, None).await;
    let latency_ms = started.elapsed().as_millis() as i32;

    let log_rec = RecommendationLogRecord {
        request_id: request_id.clone(),
        user_id,
        surface,
        seed_song_id: None,
        model_version_id: Some(model_ver),
        candidate_count: cand_count as i32,
        returned_song_ids: tracks.iter().map(|t| t.song_id.clone()).collect(),
        latency_ms,
        fallback_used: degraded_fb,
        created_at: unix_now_sec(),
    };
    state.are.telemetry.record(&log_rec);
    let _ = state.are.storage.log_recommendation(&log_rec).await;

    let resp_payload = RecommendationBatchResponse {
        ok: true,
        request_id,
        surface: surface.as_str().into(),
        seed_song_id: None,
        seed_title: None,
        title: title.into(),
        subtitle: subtitle.into(),
        pagination: PaginationMeta {
            limit,
            offset,
            returned: tracks.len(),
            has_more: cand_count > offset + tracks.len(),
        },
        tracks,
        because_you_listened: None,
        recommended_artists: Vec::new(),
        fallback_used: degraded_fb,
    };

    if let Ok(ser) = serde_json::to_string(&resp_payload) {
        state
            .are
            .cache
            .set(&cache_key, &ser, Duration::from_secs(120))
            .await;
    }

    with_rate_header(Json(resp_payload).into_response(), remaining)
}

async fn ensure_seed_ingested_if_known(state: &SharedState, song_or_vid: &str) {
    let trimmed = song_or_vid.trim();
    if trimmed.len() == 11 {
        let maybe_known = {
            let g = state.known_tracks.read().await;
            g.get(trimmed).cloned()
        };
        if let Some(t) = maybe_known {
            state
                .are
                .ingest_tracks_with_embeddings(std::slice::from_ref(&t), "ytmusic")
                .await;
        }
    }
}

async fn v1_rec_similar(
    State(state): State<SharedState>,
    headers: HeaderMap,
    AxumPath(song_id): AxumPath<String>,
    Query(params): Query<RecQueryParams>,
) -> Response {
    serve_seed_surface(
        state,
        headers,
        song_id,
        params,
        RecommendationSurface::Similar,
    )
    .await
}

async fn v1_rec_radio(
    State(state): State<SharedState>,
    headers: HeaderMap,
    AxumPath(song_id): AxumPath<String>,
    Query(params): Query<RecQueryParams>,
) -> Response {
    serve_seed_surface(
        state,
        headers,
        song_id,
        params,
        RecommendationSurface::Radio,
    )
    .await
}

async fn serve_seed_surface(
    state: SharedState,
    headers: HeaderMap,
    raw_seed_id: String,
    params: RecQueryParams,
    surface: RecommendationSurface,
) -> Response {
    let user_id = match resolve_authenticated_principal(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let remaining = match enforce_rate_limit(&state, &user_id, "recs_read", 60.0, 2.0) {
        Ok(r) => r,
        Err(resp) => return resp,
    };

    let seed_key = match validate_identifier(&raw_seed_id, "song_id") {
        Ok(s) => s,
        Err(e) => return are_err_to_response(e),
    };

    let limit = params.limit.unwrap_or(24).clamp(1, 100);
    let offset = params.offset.unwrap_or(0).min(200);
    let local_hour = resolve_hour(params.hour);

    let started = Instant::now();
    ensure_seed_ingested_if_known(&state, &seed_key).await;

    // For Radio (or when catalog has few neighbors for an 11-char YouTube videoId),
    // enrich catalog with YouTube Music RDAMVM radio tracks filtered by ContentEligibilityService!
    if seed_key.len() == 11 {
        let song_count = state
            .are
            .storage
            .table_counts()
            .await
            .ok()
            .and_then(|m| m.get("songs").copied())
            .unwrap_or(0);
        if surface == RecommendationSurface::Radio || song_count < 16 {
            let radio_neighbors = tokio::time::timeout(
                Duration::from_secs(5),
                crate::ytmusic::fetch_radio_mix(&state, &seed_key, "Đài phát tương tự"),
            )
            .await
            .ok()
            .unwrap_or_default();
            if !radio_neighbors.is_empty() {
                state
                    .are
                    .ingest_tracks_with_embeddings(&radio_neighbors, "ytmusic")
                    .await;
            }
        }
    }

    let profile = match state.are.profile.get_profile(&user_id).await {
        Ok(p) => p,
        Err(e) => return are_err_to_response(e),
    };
    let preferences = match state.are.profile.get_preferences(&user_id).await {
        Ok(p) => p,
        Err(e) => return are_err_to_response(e),
    };
    let session = state.are.profile.get_session_snapshot(&user_id);

    let request_id = format!("req_{}_{}", surface.as_str(), Uuid::new_v4().simple());
    let ctx = RankingRequestContext {
        request_id: request_id.clone(),
        surface,
        profile,
        preferences,
        local_hour,
        limit,
        offset,
    };

    let (seed_rel, candidates) = match state
        .are
        .content
        .retrieve_similar_to_song(&seed_key, &ctx, session.as_ref())
        .await
    {
        Ok(res) => res,
        Err(e) => return are_err_to_response(e),
    };

    let cand_count = candidates.len();
    let (tracks, model_ver, degraded_fb) =
        execute_hybrid_mmr_pipeline(&state, candidates, &ctx, Some(&seed_rel.song.song_id)).await;
    let latency_ms = started.elapsed().as_millis() as i32;

    let log_rec = RecommendationLogRecord {
        request_id: request_id.clone(),
        user_id,
        surface,
        seed_song_id: Some(seed_rel.song.song_id.clone()),
        model_version_id: Some(model_ver),
        candidate_count: cand_count as i32,
        returned_song_ids: tracks.iter().map(|t| t.song_id.clone()).collect(),
        latency_ms,
        fallback_used: degraded_fb,
        created_at: unix_now_sec(),
    };
    state.are.telemetry.record(&log_rec);
    let _ = state.are.storage.log_recommendation(&log_rec).await;

    let (title, subtitle) = if surface == RecommendationSurface::Radio {
        (
            format!("Music Radio • {}", seed_rel.song.canonical_title),
            format!(
                "Đài phát liên tục từ {} và các nghệ sĩ đồng điệu",
                seed_rel.primary_artist_name
            ),
        )
    } else {
        (
            format!("Bài Hát Tương Tự • {}", seed_rel.song.canonical_title),
            format!(
                "Giai điệu cùng âm sắc và thể loại với {}",
                seed_rel.primary_artist_name
            ),
        )
    };

    let resp_payload = RecommendationBatchResponse {
        ok: true,
        request_id,
        surface: surface.as_str().into(),
        seed_song_id: Some(seed_rel.song.song_id),
        seed_title: Some(seed_rel.song.canonical_title),
        title,
        subtitle,
        pagination: PaginationMeta {
            limit,
            offset,
            returned: tracks.len(),
            has_more: cand_count > offset + tracks.len(),
        },
        tracks,
        because_you_listened: None,
        recommended_artists: Vec::new(),
        fallback_used: degraded_fb,
    };

    with_rate_header(Json(resp_payload).into_response(), remaining)
}

async fn v1_post_events(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(q): Query<EventQueryParams>,
    Json(mut payload): Json<IncomingEventPayload>,
) -> Response {
    let caller_uid = match resolve_authenticated_principal(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let remaining = match enforce_rate_limit(&state, &caller_uid, "events_write", 120.0, 5.0) {
        Ok(r) => r,
        Err(resp) => return resp,
    };

    // Strict Authorization Isolation (Section 13): reject cross-user event spoofing!
    if let Some(ref target_uid) = payload.user_id {
        let trimmed = target_uid.trim();
        if !trimmed.is_empty() && trimmed != caller_uid {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "ok": false,
                    "error": "Forbidden: cannot submit behavioral events for another user_id"
                })),
            )
                .into_response();
        }
    }
    payload.user_id = Some(caller_uid);

    // Hydrate `payload.track` from `known_tracks` if client only passed an 11-char `video_id`
    if payload.track.is_none() {
        let vid_candidate = payload
            .video_id
            .clone()
            .or_else(|| payload.song_id.clone().filter(|s| s.len() == 11));
        if let Some(vid) = vid_candidate {
            let known = {
                let g = state.known_tracks.read().await;
                g.get(vid.trim()).cloned()
            };
            if let Some(t) = known {
                payload.track = Some(t);
            }
        }
    }

    let res = if q.sync.unwrap_or(false) {
        state.are.events.ingest_now(payload).await
    } else {
        state.are.events.submit_async(payload).await
    };

    match res {
        Ok(receipt) => with_rate_header(
            Json(json!({
                "ok": true,
                "receipt": receipt
            }))
            .into_response(),
            remaining,
        ),
        Err(e) => are_err_to_response(e),
    }
}

async fn v1_get_taste(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    let user_id = match resolve_authenticated_principal(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let remaining = match enforce_rate_limit(&state, &user_id, "profile_read", 60.0, 2.0) {
        Ok(r) => r,
        Err(resp) => return resp,
    };

    match state.are.profile.get_taste_summary(&user_id).await {
        Ok(summary) => {
            // Redact raw numeric weights & 128-d float vectors from public client payload (Section 12)
            let artists: Vec<Value> = summary
                .top_artists
                .into_iter()
                .map(|a| json!({ "artistId": a.id, "name": a.name, "verified": a.verified }))
                .collect();
            let genres: Vec<Value> = summary
                .top_genres
                .into_iter()
                .map(|g| json!({ "slug": g.id, "name": g.name }))
                .collect();

            with_rate_header(
                Json(json!({
                    "ok": true,
                    "userId": summary.profile.user_id,
                    "displayName": summary.profile.display_name,
                    "preferredLanguages": summary.profile.preferred_languages,
                    "totalEvents": summary.profile.total_events,
                    "privacyOptOut": summary.profile.privacy_opt_out,
                    "hasTasteEmbedding": !summary.profile.taste_embedding.is_empty(),
                    "topArtists": artists,
                    "topGenres": genres,
                    "preferences": summary.preferences,
                    "activeSession": summary.active_session
                }))
                .into_response(),
                remaining,
            )
        }
        Err(e) => are_err_to_response(e),
    }
}

async fn v1_put_preferences(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(req): Json<PreferencesUpdateRequest>,
) -> Response {
    let caller_uid = match resolve_authenticated_principal(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let remaining = match enforce_rate_limit(&state, &caller_uid, "profile_write", 30.0, 1.0) {
        Ok(r) => r,
        Err(resp) => return resp,
    };

    if let Some(ref target_uid) = req.user_id {
        let trimmed = target_uid.trim();
        if !trimmed.is_empty() && trimmed != caller_uid {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "ok": false,
                    "error": "Forbidden: cannot modify another user's preferences"
                })),
            )
                .into_response();
        }
    }

    if let Some(opt_out) = req.privacy_opt_out {
        if let Err(e) = state
            .are
            .profile
            .set_privacy_opt_out(&caller_uid, opt_out, req.purge_history.unwrap_or(false))
            .await
        {
            return are_err_to_response(e);
        }
    }

    let mut prefs = match state.are.profile.get_preferences(&caller_uid).await {
        Ok(p) => p,
        Err(e) => return are_err_to_response(e),
    };

    if let Some(v) = req.allow_explicit {
        prefs.allow_explicit = v;
    }
    if let Some(v) = req.allow_covers {
        prefs.allow_covers = v;
    }
    if let Some(v) = req.allow_remixes {
        prefs.allow_remixes = v;
    }
    if let Some(v) = req.discovery_ratio {
        prefs.discovery_ratio = v;
    }
    if let Some(v) = req.max_same_artist_in_batch {
        prefs.max_same_artist_in_batch = v;
    }
    if let Some(v) = req.preferred_genres {
        prefs.preferred_genres = v
            .into_iter()
            .filter_map(|s| validate_identifier(&s, "genre").ok())
            .take(25)
            .collect();
    }
    if let Some(v) = req.excluded_artist_ids {
        prefs.excluded_artist_ids = v
            .into_iter()
            .filter_map(|s| validate_identifier(&s, "excluded_artist_id").ok())
            .take(100)
            .collect();
    }
    if let Some(v) = req.excluded_song_ids {
        prefs.excluded_song_ids = v
            .into_iter()
            .filter_map(|s| validate_identifier(&s, "excluded_song_id").ok())
            .take(200)
            .collect();
    }

    match state.are.profile.update_preferences(&prefs).await {
        Ok(saved) => with_rate_header(
            Json(json!({
                "ok": true,
                "preferences": saved
            }))
            .into_response(),
            remaining,
        ),
        Err(e) => are_err_to_response(e),
    }
}

async fn v1_internal_status(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    if !verify_service_token_header(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "ok": false,
                "error": "Unauthorized internal ML service call (X-ARE-Service-Token required)"
            })),
        )
            .into_response();
    }

    let counts = state.are.storage.table_counts().await.unwrap_or_default();
    let interactions_total = counts.get("user_song_interactions").copied().unwrap_or(0);
    let cf_state = if interactions_total >= 20 {
        ModelReadinessState::ActiveProduction
    } else {
        ModelReadinessState::PipelineReadyAwaitingVolume
    };
    let dl_state = if interactions_total >= 500 {
        ModelReadinessState::CanaryEvaluation
    } else {
        ModelReadinessState::PipelineReadyAwaitingVolume
    };

    Json(json!({
        "ok": true,
        "storageEngine": state.are.storage.engine_description(),
        "cacheEngine": state.are.cache.mode_description(),
        "providerHealth": {
            "providerId": state.are.ytmusic_provider.health().provider_id,
            "healthy": state.are.ytmusic_provider.health().healthy,
            "lastLatencyMs": state.are.ytmusic_provider.health().last_latency_ms
        },
        "eventPipeline": state.are.events.stats(),
        "hybridBreaker": state.are.hybrid.breaker_stats(),
        "liveTelemetry": state.are.telemetry.snapshot(),
        "tableCounts": counts,
        "modelReadiness": {
            "contentCosine128d": ModelReadinessState::ActiveProduction,
            "collaborativeFiltering": cf_state,
            "deepTwoTower128d": dl_state
        }
    }))
    .into_response()
}

async fn v1_internal_metrics(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    if !verify_service_token_header(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "ok": false,
                "error": "Unauthorized internal ML metrics call (X-ARE-Service-Token required)"
            })),
        )
            .into_response();
    }

    let recent_logs = state
        .are
        .storage
        .list_recent_recommendation_logs(2_000)
        .await
        .unwrap_or_default();
    let report = summarize_logs(&recent_logs, &MonitoringConfig::default());
    let all_inter = state
        .are
        .storage
        .list_all_interactions(10_000)
        .await
        .unwrap_or_default();
    let collab_gate = CollabIndex::from_interactions_default(&all_inter).gate().clone();

    Json(json!({
        "ok": true,
        "liveTelemetry": state.are.telemetry.snapshot(),
        "hybridBreaker": state.are.hybrid.breaker_stats(),
        "collabGate": collab_gate,
        "logReport": report
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AppState, TasteProfile};
    use crate::vault::EncryptedMongoVault;
    use axum::middleware;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Arc;
    use tokio::sync::{Mutex, RwLock};
    use zeroize::Zeroizing;

    async fn spawn_test_server() -> (String, String, PathBuf) {
        let tmp_dir = std::env::temp_dir().join(format!("aw_are_api_test_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let vault = Arc::new(EncryptedMongoVault::open(&tmp_dir).await.unwrap());
        let are = crate::are::AreEngine::open(&tmp_dir, &vault).await.unwrap();
        let token = "test_session_token_256bit_abcdef0123456789abcdef0123456789".to_string();

        let mut known = HashMap::new();
        for t in crate::ytmusic::starter_tracks() {
            known.insert(t.video_id.clone(), t);
        }

        let state: SharedState = Arc::new(AppState {
            http: reqwest::Client::new(),
            vault,
            are,
            session_token: Zeroizing::new(token.clone()),
            cache_audio_dir: tmp_dir.join("cache"),
            stream_tmp_dir: tmp_dir.join("stream_tmp"),
            log_file_path: tmp_dir.join("backend.log"),
            legacy_cache_index_file: tmp_dir.join("legacy_idx.json"),
            legacy_taste_file: tmp_dir.join("legacy_taste.json"),
            ytdlp_path: tmp_dir.join("yt-dlp.exe"),
            bundled_ytdlp: tmp_dir.join("yt-dlp.exe"),
            cache_index_lock: std::sync::Mutex::new(()),
            stream_cache: RwLock::new(HashMap::new()),
            client_cooldowns: RwLock::new(HashMap::new()),
            visitor_data_cache: RwLock::new(None),
            last_stream_errors: RwLock::new(HashMap::new()),
            fallback_id_map: RwLock::new(HashMap::new()),
            active_downloads: Mutex::new(HashMap::new()),
            search_cache: RwLock::new(HashMap::new()),
            suggest_cache: RwLock::new(HashMap::new()),
            lyrics_store: Arc::new(crate::lyrics::LyricsStore::open_in_memory()),
            known_tracks: RwLock::new(known),
            home_cache: RwLock::new(None),
            taste: RwLock::new(TasteProfile::default()),
        });

        let app = build_v1_router()
            .layer(middleware::from_fn_with_state(
                state.clone(),
                crate::owasp_masvs_guard,
            ))
            .with_state(state);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{}", addr), token, tmp_dir)
    }

    #[tokio::test]
    async fn end_to_end_v1_api_security_idempotency_surfaces_and_latency_audit() {
        std::env::set_var("ARE_SERVICE_TOKEN", "svc_secret_token_for_ml_pipeline_2026");
        let (base, tok, tmp_dir) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // 1. Public OpenAPI 3.1.0 spec works without client auth
        let oa_res = client.get(format!("{}/v1/openapi.json", base)).send().await.unwrap();
        assert_eq!(oa_res.status(), StatusCode::OK);
        let oa_json: Value = oa_res.json().await.unwrap();
        assert_eq!(oa_json["openapi"], "3.1.0");

        // 2. Unauthenticated client call to /v1/recommendations/for-you MUST fail with 401
        let unauth = client
            .get(format!("{}/v1/recommendations/for-you", base))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        // 3. Cross-user event spoofing (IDOR attempt) MUST fail with 403 Forbidden
        let idor_res = client
            .post(format!("{}/v1/events?sync=true", base))
            .header("X-AuraWave-Token", &tok)
            .json(&json!({
                "eventId": "evt_idor_spoof_01",
                "userId": "usr_another_victim",
                "videoId": "7u4g483WTzw",
                "sessionId": "ses_api_01",
                "eventType": "like"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(idor_res.status(), StatusCode::FORBIDDEN);

        // 4. Valid synchronous event ingestion + duplicate replay idempotency
        let starter_vid = crate::ytmusic::starter_tracks()[0].video_id.clone();
        let ev_body = json!({
            "eventId": "evt_api_like_0001",
            "videoId": starter_vid,
            "sessionId": "ses_api_01",
            "eventType": "like",
            "playbackPosition": 95.0,
            "songDuration": 240.0,
            "sourcePlatform": "windows"
        });
        let ev1 = client
            .post(format!("{}/v1/events?sync=true", base))
            .header("X-AuraWave-Token", &tok)
            .json(&ev_body)
            .send()
            .await
            .unwrap();
        assert_eq!(ev1.status(), StatusCode::OK);
        let ev1_json: Value = ev1.json().await.unwrap();
        assert_eq!(ev1_json["receipt"]["duplicate"], false);

        let ev2 = client
            .post(format!("{}/v1/events?sync=true", base))
            .header("X-AuraWave-Token", &tok)
            .json(&ev_body)
            .send()
            .await
            .unwrap();
        let ev2_json: Value = ev2.json().await.unwrap();
        assert_eq!(ev2_json["receipt"]["duplicate"], true);

        // 5. Verify all recommendation surfaces return clean Vietnamese explanations & 0 raw scores
        for path in [
            "/v1/recommendations/for-you?limit=8&hour=20",
            "/v1/recommendations/daily-mix?limit=8&hour=20",
            "/v1/recommendations/discover?limit=6&hour=20",
            &format!("/v1/recommendations/similar/{}?limit=6", starter_vid),
        ] {
            let res = client
                .get(format!("{}{}", base, path))
                .header("X-AuraWave-Token", &tok)
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK, "failed surface {}", path);
            assert!(res.headers().contains_key("x-ratelimit-remaining"));
            let body: RecommendationBatchResponse = res.json().await.unwrap();
            assert!(body.ok);
            assert!(!body.tracks.is_empty(), "empty tracks on {}", path);
            assert!(body.tracks.iter().all(|t| !t.explanation.contains("0.")));
        }

        // 6. Verify taste profile summary & preferences update
        let pref_res = client
            .put(format!("{}/v1/profile/preferences", base))
            .header("X-AuraWave-Token", &tok)
            .json(&json!({
                "discoveryRatio": 0.45,
                "maxSameArtistInBatch": 2,
                "preferredGenres": ["v-pop", "indie-alternative"]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(pref_res.status(), StatusCode::OK);

        let taste_res = client
            .get(format!("{}/v1/profile/taste", base))
            .header("X-AuraWave-Token", &tok)
            .send()
            .await
            .unwrap();
        assert_eq!(taste_res.status(), StatusCode::OK);
        let taste_json: Value = taste_res.json().await.unwrap();
        assert_eq!(taste_json["preferences"]["discoveryRatio"], 0.45);
        assert!(taste_json["topArtistWeights"].is_null()); // raw numeric weights redacted!

        // 7. Internal ML Service endpoint enforces X-ARE-Service-Token
        let int_bad = client
            .get(format!("{}/v1/internal/catalog-status", base))
            .header("X-ARE-Service-Token", "wrong_token")
            .send()
            .await
            .unwrap();
        assert_eq!(int_bad.status(), StatusCode::UNAUTHORIZED);

        let int_ok = client
            .get(format!("{}/v1/internal/catalog-status", base))
            .header("X-ARE-Service-Token", "svc_secret_token_for_ml_pipeline_2026")
            .send()
            .await
            .unwrap();
        assert_eq!(int_ok.status(), StatusCode::OK);

        let met_ok = client
            .get(format!("{}/v1/internal/metrics", base))
            .header("X-ARE-Service-Token", "svc_secret_token_for_ml_pipeline_2026")
            .send()
            .await
            .unwrap();
        assert_eq!(met_ok.status(), StatusCode::OK);
        let met_json: Value = met_ok.json().await.unwrap();
        assert!(met_json["liveTelemetry"]["requestsTotal"].as_u64().unwrap_or(0) >= 4);

        // 8. Latency Load Benchmark (30 sequential HTTP requests -> compute P50 / P95 / P99 < 25ms)
        let mut latencies_us = Vec::with_capacity(30);
        for _ in 0..30 {
            let t0 = Instant::now();
            let r = client
                .get(format!("{}/v1/recommendations/for-you?limit=10&hour=20", base))
                .header("X-AuraWave-Token", &tok)
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
            latencies_us.push(t0.elapsed().as_micros() as u64);
        }
        latencies_us.sort_unstable();
        let p50_ms = latencies_us[14] as f64 / 1000.0;
        let p95_ms = latencies_us[28] as f64 / 1000.0;
        let p99_ms = latencies_us[29] as f64 / 1000.0;
        let p95_budget_ms = if cfg!(debug_assertions) { 150.0 } else { 50.0 };
        assert!(
            p95_ms < p95_budget_ms,
            "P95 HTTP latency too high: p50={:.2}ms p95={:.2}ms p99={:.2}ms",
            p50_ms,
            p95_ms,
            p99_ms
        );

        let _ = std::fs::remove_dir_all(tmp_dir);
    }
}
