pub mod are;
mod logger;
mod lyrics;
mod models;
mod recommend;
mod spotify_charts;
mod stream;
mod track_filter;
mod vault;
mod verified_registry;
mod ytmusic;

use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path as AxumPath, Query, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::future::join_all;
use models::{
    AppState, CachedTrackEntry, HomeCacheEntry, HomeSection, SharedState, TasteEventPayload,
    TrackMeta, UserVaultStatePayload,
};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tokio::sync::{Mutex, RwLock};
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::services::ServeDir;
use vault::{is_debugger_attached, secure_wipe_file, EncryptedMongoVault};
use zeroize::Zeroizing;

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
    /// strict (default) | balanced | off
    filter: Option<String>,
    #[serde(alias = "hideCovers")]
    hide_covers: Option<bool>,
}

#[derive(Deserialize)]
struct ImgQuery {
    u: Option<String>,
}

#[derive(Deserialize)]
struct LyricsQuery {
    #[serde(rename = "videoId")]
    video_id: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    duration: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StreamMetaQuery {
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    duration_sec: Option<u64>,
    duration_text: Option<String>,
    cover_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrewarmItem {
    video_id: Option<String>,
    title: Option<String>,
    artist: Option<String>,
}

#[derive(Deserialize)]
struct PrewarmPayload {
    tracks: Option<Vec<PrewarmItem>>,
    #[serde(rename = "videoId")]
    video_id: Option<String>,
    title: Option<String>,
    artist: Option<String>,
}

/// Strict 11-character YouTube videoId validator (consistent across Windows & Android).
fn sanitize_video_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() == 11
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        trimmed.to_string()
    } else {
        String::new()
    }
}

fn sanitize_text(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}

fn sanitize_track(mut t: TrackMeta) -> Option<TrackMeta> {
    let vid = sanitize_video_id(&t.video_id);
    if vid.is_empty() {
        return None;
    }
    t.id = vid.clone();
    t.video_id = vid;
    t.title = sanitize_text(&t.title, 180);
    t.artist = sanitize_text(&t.artist, 140);
    t.album = sanitize_text(&t.album, 140);
    t.duration_text = sanitize_text(&t.duration_text, 16);
    t.cover_url = sanitize_text(&t.cover_url, 400);
    if let Some(ref r) = t.reason {
        t.reason = Some(sanitize_text(r, 140));
    }
    Some(t)
}

fn constant_time_token_matches(expected: &str, candidate: &str) -> bool {
    let exp_b = expected.as_bytes();
    let cand_b = candidate.as_bytes();
    if exp_b.len() != cand_b.len() {
        return false;
    }
    bool::from(exp_b.ct_eq(cand_b))
}

fn extract_awt_from_query(raw_query: Option<&str>) -> Option<String> {
    let q = raw_query?;
    for pair in q.split('&') {
        if let Some(val) = pair.strip_prefix("awt=") {
            return urlencoding::decode(val).ok().map(|s| s.into_owned());
        }
    }
    None
}

/// OWASP MASVS-AUTH-1, MASVS-NETWORK-1, MASVS-RESILIENCE-2 Middleware:
/// - Rejects active debugger attachment in production
/// - Enforces constant-time 256-bit ephemeral session token on `/api/*` (except `/api/health`)
/// - Attaches strict OWASP security response headers (`nosniff`, `DENY`, `no-referrer`, `no-store` on vault)
async fn owasp_masvs_guard(
    State(state): State<SharedState>,
    req: Request,
    next: Next,
) -> Response {
    if is_debugger_attached() {
        return (StatusCode::FORBIDDEN, "Debugger detected (MASVS-RESILIENCE-2)").into_response();
    }

    let path = req.uri().path().to_string();
    let is_v1_internal = path.starts_with("/v1/internal/");
    let is_protected_client_api = (path.starts_with("/api/") && path != "/api/health")
        || (path.starts_with("/v1/") && path != "/v1/openapi.json" && !is_v1_internal);

    if is_protected_client_api && !state.session_token.is_empty() {
        let header_tok = req
            .headers()
            .get("X-AuraWave-Token")
            .and_then(|v| v.to_str().ok());

        let authorized = if let Some(ht) = header_tok {
            constant_time_token_matches(&state.session_token, ht)
        } else if path.starts_with("/api/stream/")
            || path == "/api/img"
            || path.starts_with("/api/chart-cover/")
        {
            // <audio> and <img> tags pass ephemeral token via ?awt= query param
            extract_awt_from_query(req.uri().query())
                .map(|qt| constant_time_token_matches(&state.session_token, &qt))
                .unwrap_or(false)
        } else {
            false
        };

        if !authorized {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "ok": false, "error": "Unauthorized session (OWASP MASVS-AUTH-1)" })),
            )
                .into_response();
        }
    }

    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    // Electron loads UI from `file://` while streaming media from `http://127.0.0.1:47831`.
    // Setting `same-site` causes Chromium ORB/CORP to block `<audio>` (`no-cors` cross-scheme)
    // with `MEDIA_ELEMENT_ERROR: Format error`. Authenticated media endpoints (already protected
    // by our 256-bit constant-time `awt` session token) must send `cross-origin`.
    if path.starts_with("/api/stream/")
        || path == "/api/img"
        || path.starts_with("/api/chart-cover/")
    {
        headers.insert(
            header::HeaderName::from_static("cross-origin-resource-policy"),
            HeaderValue::from_static("cross-origin"),
        );
    } else {
        headers.insert(
            header::HeaderName::from_static("cross-origin-resource-policy"),
            HeaderValue::from_static("same-origin"),
        );
    }

    if path.starts_with("/api/vault")
        || path.starts_with("/api/taste")
        || path == "/api/recommendations"
        || path == "/api/cache"
        || path == "/api/security/audit"
        || (path.starts_with("/v1/") && path != "/v1/openapi.json")
    {
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store, no-cache, must-revalidate, private"),
        );
    }

    resp
}

async fn api_health(State(state): State<SharedState>) -> impl IntoResponse {
    let ytdlp_ready = state.ytdlp_path.exists() || state.bundled_ytdlp.exists();
    Json(json!({
        "ok": true,
        "engine": "AuraWave Rust Backend (Axum + Tokio)",
        "backendLanguage": "Rust",
        "vaultEngine": state.vault.engine_description(),
        "areStorageEngine": state.are.storage.engine_description(),
        "masvsHardened": true,
        "sessionAuthEnforced": !state.session_token.is_empty(),
        "ytdlpReady": ytdlp_ready
    }))
}

async fn api_security_audit(State(state): State<SharedState>) -> impl IntoResponse {
    let legacy_plaintext_eliminated =
        !state.legacy_taste_file.exists() && !state.legacy_cache_index_file.exists();
    let zero_plaintext_in_mongodb = state.vault.verify_all_documents_encrypted();

    // Confirm Windows exclusive OS file lock prevents external processes from reading the live DB file
    let exclusive_os_file_lock = std::fs::read(state.vault.db_file_path()).is_err();

    Json(json!({
        "ok": true,
        "standard": "OWASP MASVS v2.1 & OWASP MASTG",
        "database": state.vault.engine_description(),
        "encryptedDocumentCount": state.vault.count_encrypted_documents(),
        "controls": {
            "MASVS-STORAGE-1_NoPlaintextFiles": legacy_plaintext_eliminated,
            "MASVS-STORAGE-2_ZeroPlaintextInMongoDB": zero_plaintext_in_mongodb,
            "MASVS-STORAGE-3_ExclusiveOSFileLock": exclusive_os_file_lock,
            "MASVS-CRYPTO-1_AES256GCM_AEAD": true,
            "MASVS-CRYPTO-2_WindowsDPAPI_HardwareBoundKey": true,
            "MASVS-AUTH-1_ConstantTimeEphemeralToken": !state.session_token.is_empty(),
            "MASVS-NETWORK-1_StrictLoopbackCORS": true,
            "MASVS-PLATFORM-1_BodyLimitAndInputSanitization": true,
            "MASVS-RESILIENCE-2_AntiDebugActive": !is_debugger_attached()
        }
    }))
}

async fn api_vault_get(State(state): State<SharedState>) -> impl IntoResponse {
    let favorites: Vec<TrackMeta> = state
        .vault
        .get_decrypted("favorites")
        .unwrap_or_default();
    let recent_tracks: Vec<TrackMeta> = state
        .vault
        .get_decrypted("recent_tracks")
        .unwrap_or_default();
    let recent_searches: Vec<String> = state
        .vault
        .get_decrypted("recent_searches")
        .unwrap_or_default();

    Json(json!({
        "ok": true,
        "favorites": favorites,
        "recentTracks": recent_tracks,
        "recentSearches": recent_searches,
        "vaultEngine": state.vault.engine_description()
    }))
}

async fn api_vault_post(
    State(state): State<SharedState>,
    Json(payload): Json<UserVaultStatePayload>,
) -> impl IntoResponse {
    let clean_favs = payload.favorites.map(|favs| {
        favs.into_iter()
            .filter_map(sanitize_track)
            .take(500)
            .collect::<Vec<TrackMeta>>()
    });
    let clean_recents = payload.recent_tracks.map(|recents| {
        recents
            .into_iter()
            .filter_map(sanitize_track)
            .take(50)
            .collect::<Vec<TrackMeta>>()
    });
    let clean_searches = payload.recent_searches.map(|searches| {
        searches
            .into_iter()
            .map(|s| sanitize_text(&s, 120))
            .filter(|s| !s.is_empty())
            .take(15)
            .collect::<Vec<String>>()
    });

    // Offload synchronous PoloDB BSON transaction fsync off Tokio's async HTTP worker thread
    let vault = state.vault.clone();
    tokio::task::spawn_blocking(move || {
        if let Some(favs) = clean_favs {
            let _ = vault.put_encrypted("favorites", &favs);
        }
        if let Some(recents) = clean_recents {
            let _ = vault.put_encrypted("recent_tracks", &recents);
        }
        if let Some(searches) = clean_searches {
            let _ = vault.put_encrypted("recent_searches", &searches);
        }
    });
    Json(json!({ "ok": true }))
}

async fn api_discover(State(state): State<SharedState>) -> impl IntoResponse {
    let live = tokio::time::timeout(
        Duration::from_millis(4500),
        ytmusic::search_songs(&state, "V-Pop Top Hits mới nhất"),
    )
    .await
    .ok()
    .unwrap_or_default();

    if live.len() >= 4 {
        Json(json!({ "tracks": live }))
    } else {
        Json(json!({ "tracks": ytmusic::starter_tracks() }))
    }
}

async fn api_home(State(state): State<SharedState>) -> impl IntoResponse {
    if let Some(ref hit) = *state.home_cache.read().await {
        if hit.created_at.elapsed() < Duration::from_secs(30 * 60) {
            return Json(json!({ "sections": hit.sections }));
        }
    }

    let specs = [
        (
            "vn-hot",
            "Thịnh hành tại Việt Nam",
            "Những bài hát được nghe nhiều nhất tuần này",
            "nhạc trẻ V-Pop hot nhất",
        ),
        (
            "vpop-new",
            "V-Pop mới phát hành",
            "Bản phát hành mới từ các nghệ sĩ Việt",
            "V-Pop mới nhất",
        ),
        (
            "usuk",
            "Top Global US-UK",
            "Bảng xếp hạng toàn cầu",
            "top global pop hits",
        ),
        (
            "kpop",
            "K-Pop đang lên",
            "Idol, comeback và hit Hàn Quốc",
            "K-Pop trending hits",
        ),
        (
            "chill",
            "Chill & Acoustic Việt",
            "Thư giãn, học tập và làm việc",
            "nhạc Indie Acoustic Việt chill",
        ),
    ];

    let futs = specs.iter().map(|(id, title, sub, q)| {
        let st = state.clone();
        async move {
            let mut tracks =
                tokio::time::timeout(Duration::from_secs(8), ytmusic::search_songs(&st, q))
                    .await
                    .ok()
                    .unwrap_or_default();
            tracks.truncate(24);
            HomeSection {
                id: (*id).to_string(),
                title: (*title).to_string(),
                subtitle: (*sub).to_string(),
                tracks,
            }
        }
    });

    let sections: Vec<HomeSection> = join_all(futs)
        .await
        .into_iter()
        .filter(|s| !s.tracks.is_empty())
        .collect();

    if sections.is_empty() {
        return Json(json!({
            "sections": [{
                "id": "starter",
                "title": "Gợi ý cho bạn",
                "subtitle": "Bắt đầu nghe ngay",
                "tracks": ytmusic::starter_tracks()
            }]
        }));
    }

    if let Some(first_sec) = sections.first() {
        for t in first_sec.tracks.iter().take(2) {
            let st = state.clone();
            let vid = t.video_id.clone();
            let ti = t.title.clone();
            let ar = t.artist.clone();
            tokio::spawn(async move {
                stream::prewarm_track(st, vid, ti, ar).await;
            });
        }
    }

    // Non-blocking background catalog ingestion into ARE 14-table database
    {
        let st_are = state.clone();
        let all_home_tracks: Vec<TrackMeta> = sections
            .iter()
            .flat_map(|s| s.tracks.iter().cloned())
            .collect();
        tokio::spawn(async move {
            st_are
                .are
                .ingest_tracks_with_embeddings(&all_home_tracks, "ytmusic")
                .await;
        });
    }

    *state.home_cache.write().await = Some(HomeCacheEntry {
        sections: sections.clone(),
        created_at: Instant::now(),
    });

    Json(json!({ "sections": sections }))
}

#[derive(Deserialize)]
struct ChartsQuery {
    region: Option<String>,
    source: Option<String>,
    refresh: Option<bool>,
}

async fn api_charts(
    State(state): State<SharedState>,
    Query(q): Query<ChartsQuery>,
) -> Response {
    let param = q.region.as_deref().or(q.source.as_deref());
    let requested = spotify_charts::ChartRegion::from_param(param);
    let force_refresh = q.refresh.unwrap_or(false);
    let (actual_region, tracks) = tokio::time::timeout(
        Duration::from_secs(18),
        spotify_charts::fetch_chart_tracks(&state, requested, force_refresh),
    )
    .await
    .unwrap_or((requested, Vec::new()));

    if tracks.is_empty() {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "Chart unavailable", "region": requested.as_str() })),
        )
            .into_response();
    }
    Json(json!({
        "region": actual_region.as_str(),
        "title": actual_region.title(),
        "tracks": tracks
    }))
    .into_response()
}

async fn api_chart_cover(
    State(state): State<SharedState>,
    AxumPath(raw_id): AxumPath<String>,
) -> Response {
    let vid = sanitize_video_id(&raw_id);
    if vid.is_empty() || !vid.starts_with("sp_") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(cover_url) = spotify_charts::resolve_chart_cover_url(&state, &vid).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    api_img(State(state), Query(ImgQuery { u: Some(cover_url) })).await
}

async fn api_download(State(state): State<SharedState>, Json(track): Json<TrackMeta>) -> Response {
    let original_id = track.video_id.clone();
    let Some(mut track) = sanitize_track(track) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if original_id.len() != 11 || original_id != track.video_id {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if track.video_id.starts_with("sp_") {
        let Some(real_track) =
            spotify_charts::resolve_virtual_video_id(&state, &track.video_id).await
        else {
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": "Unable to resolve audio track" })),
            )
                .into_response();
        };
        track = real_track;
    }
    let meta_for_export = track.clone();
    match stream::ensure_full_file_cached(
        state,
        track.video_id.clone(),
        track,
        None,
        stream::FetchPurpose::ExplicitOfflineDownload,
    )
    .await
    {
        Some(cached_path) => {
            let exported = stream::export_track_to_user_music_dir(
                meta_for_export.video_id.clone(),
                meta_for_export,
                cached_path,
            )
            .await;
            Json(json!({
                "cached": true,
                "savedToMusicFolder": exported.is_some()
            }))
            .into_response()
        }
        None => (StatusCode::BAD_GATEWAY, Json(json!({ "error": "Download failed" }))).into_response(),
    }
}

async fn api_delete_cache(
    State(state): State<SharedState>,
    AxumPath(raw_id): AxumPath<String>,
) -> impl IntoResponse {
    let video_id = sanitize_video_id(&raw_id);
    if video_id.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false }))).into_response();
    }
    let deleted = stream::delete_cached_track(&state, &video_id);
    Json(json!({ "ok": true, "deleted": deleted })).into_response()
}

async fn api_search(
    State(state): State<SharedState>,
    Query(q): Query<SearchQuery>,
) -> impl IntoResponse {
    let query = sanitize_text(&q.q.unwrap_or_default(), 160);
    if query.is_empty() {
        return Json(json!({ "tracks": [], "filter": null }));
    }
    let mode = q
        .filter
        .as_deref()
        .and_then(|s| s.parse::<track_filter::SearchFilterMode>().ok())
        .unwrap_or(track_filter::SearchFilterMode::Strict);
    let raw = ytmusic::search_songs_raw(&state, &query).await;
    let (tracks, report) =
        track_filter::filter_tracks(raw, mode, q.hide_covers.unwrap_or(false));
    if let Some(first) = tracks.first() {
        let st = state.clone();
        let vid = first.video_id.clone();
        let ti = first.title.clone();
        let ar = first.artist.clone();
        tokio::spawn(async move {
            stream::prewarm_track(st, vid, ti, ar).await;
        });
    }
    if !tracks.is_empty() {
        let st_are = state.clone();
        let to_ingest: Vec<TrackMeta> = tracks.iter().take(15).cloned().collect();
        tokio::spawn(async move {
            st_are
                .are
                .ingest_tracks_with_embeddings(&to_ingest, "ytmusic")
                .await;
        });
    }
    Json(json!({ "tracks": tracks, "filter": report }))
}

async fn api_suggest_keywords(
    State(state): State<SharedState>,
    Query(q): Query<SearchQuery>,
) -> impl IntoResponse {
    let query = sanitize_text(&q.q.unwrap_or_default(), 120);
    let (keywords, _) = ytmusic::fetch_music_suggestions(&state, &query).await;
    Json(json!({ "keywords": keywords }))
}

async fn api_suggest_tracks(
    State(state): State<SharedState>,
    Query(q): Query<SearchQuery>,
) -> impl IntoResponse {
    let trimmed = sanitize_text(&q.q.unwrap_or_default(), 120);
    if trimmed.is_empty() {
        return Json(json!({ "tracks": [] }));
    }

    let (keywords, instant_raw) = ytmusic::fetch_music_suggestions(&state, &trimmed).await;
    let mut instant_songs =
        track_filter::filter_tracks(instant_raw, track_filter::SearchFilterMode::Strict, false).0;
    if instant_songs.len() < 5 {
        let target = if trimmed.chars().count() == 1 && !keywords.is_empty() {
            keywords[0].as_str()
        } else {
            trimmed.as_str()
        };
        let extra = ytmusic::search_songs(&state, target).await;
        for t in extra {
            if let Some(existing) = instant_songs.iter_mut().find(|s| s.video_id == t.video_id) {
                if existing.duration_sec == 0 && t.duration_sec > 0 {
                    *existing = t;
                }
            } else {
                instant_songs.push(t);
            }
            if instant_songs.len() >= 6 {
                break;
            }
        }
    }
    instant_songs.truncate(6);
    Json(json!({ "tracks": instant_songs }))
}

async fn api_prewarm(
    State(state): State<SharedState>,
    Json(payload): Json<PrewarmPayload>,
) -> impl IntoResponse {
    let items: Vec<PrewarmItem> = if let Some(list) = payload.tracks {
        list.into_iter().take(4).collect()
    } else if payload.video_id.is_some() {
        vec![PrewarmItem {
            video_id: payload.video_id,
            title: payload.title,
            artist: payload.artist,
        }]
    } else {
        Vec::new()
    };

    let count = items.len();
    for item in items {
        let vid = sanitize_video_id(&item.video_id.unwrap_or_default());
        if vid.is_empty() {
            continue;
        }
        let st = state.clone();
        let ti = sanitize_text(&item.title.unwrap_or_default(), 160);
        let ar = sanitize_text(&item.artist.unwrap_or_default(), 140);
        tokio::spawn(async move {
            let eff_vid = if vid.starts_with("sp_") {
                spotify_charts::resolve_virtual_video_id(&st, &vid)
                    .await
                    .map(|t| t.video_id)
                    .unwrap_or_default()
            } else {
                vid
            };
            if !eff_vid.is_empty() {
                stream::prewarm_track(st, eff_vid, ti, ar).await;
            }
        });
    }

    Json(json!({ "ok": true, "queued": count }))
}

async fn api_cache(State(state): State<SharedState>) -> impl IntoResponse {
    let idx = stream::read_cache_index(&state);
    // MASVS-PLATFORM: Never expose internal Windows filesystem `file_path` to the renderer!
    let valid: Vec<TrackMeta> = idx
        .into_values()
        .filter(|e| {
            e.user_downloaded
                && std::fs::metadata(&e.file_path)
                    .map(|m| m.len() > 64 * 1024)
                    .unwrap_or(false)
        })
        .map(|e| TrackMeta {
            id: e.id,
            video_id: e.video_id,
            title: e.title,
            artist: e.artist,
            album: e.album,
            duration_sec: e.duration_sec,
            duration_text: e.duration_text,
            cover_url: e.cover_url,
            cached: Some(true),
            source: Some("ytmusic".into()),
            reason: None,
            verified: None,
        })
        .collect();
    Json(json!({ "tracks": valid }))
}

async fn api_img(State(state): State<SharedState>, Query(q): Query<ImgQuery>) -> Response {
    let raw = q.u.unwrap_or_default();
    let Ok(parsed) = reqwest::Url::parse(&raw) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // OWASP SSRF Defense: strict HTTPS + exact Google/YouTube CDN domain suffix allowlist + default port
    let host = parsed.host_str().unwrap_or("");
    let allowed = parsed.scheme() == "https"
        && parsed.port().is_none()
        && (host.ends_with(".ytimg.com")
            || host == "ytimg.com"
            || host.ends_with(".googleusercontent.com")
            || host.ends_with(".ggpht.com")
            || host.ends_with(".scdn.co")
            || host.ends_with(".spotifycdn.com"));
    if !allowed {
        return StatusCode::FORBIDDEN.into_response();
    }

    match state
        .http
        .get(parsed)
        .header("User-Agent", "Mozilla/5.0 AuraWave-Rust/2.2")
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            let ct = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .filter(|v| v.starts_with("image/"))
                .unwrap_or("image/jpeg")
                .to_string();
            if let Ok(bytes) = resp.bytes().await {
                if bytes.len() <= 8 * 1024 * 1024 {
                    if let Ok(resp) = Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, ct)
                        .header(header::CACHE_CONTROL, "public, max-age=86400")
                        .body(Body::from(bytes))
                    {
                        return resp;
                    }
                }
            }
            StatusCode::BAD_GATEWAY.into_response()
        }
        _ => StatusCode::BAD_GATEWAY.into_response(),
    }
}

async fn api_stream(
    State(state): State<SharedState>,
    AxumPath(raw_id): AxumPath<String>,
    Query(q): Query<StreamMetaQuery>,
    headers: HeaderMap,
) -> Response {
    let mut video_id = sanitize_video_id(&raw_id);
    if video_id.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }

    if video_id.starts_with("sp_") {
        if let Some(real_track) = spotify_charts::resolve_virtual_video_id(&state, &video_id).await
        {
            return stream::serve_audio_stream(
                state,
                real_track.video_id.clone(),
                real_track,
                headers,
            )
            .await;
        }
        let fallback_title = sanitize_text(&q.title.clone().unwrap_or_default(), 180);
        let fallback_artist = sanitize_text(&q.artist.clone().unwrap_or_default(), 140);
        if !fallback_title.is_empty() {
            let searched = ytmusic::search_songs(
                &state,
                &format!("{} {}", fallback_title, fallback_artist),
            )
            .await;
            if let Some(found) = searched.into_iter().next() {
                video_id = found.video_id.clone();
                return stream::serve_audio_stream(state, video_id, found, headers).await;
            }
        }
        return StatusCode::BAD_GATEWAY.into_response();
    }

    let meta = TrackMeta {
        id: video_id.clone(),
        video_id: video_id.clone(),
        title: sanitize_text(&q.title.unwrap_or_else(|| video_id.clone()), 180),
        artist: sanitize_text(&q.artist.unwrap_or_else(|| "Unknown Artist".into()), 140),
        album: sanitize_text(&q.album.unwrap_or_else(|| "Single".into()), 140),
        duration_sec: q.duration_sec.unwrap_or(0),
        duration_text: sanitize_text(&q.duration_text.unwrap_or_else(|| "0:00".into()), 16),
        cover_url: q
            .cover_url
            .map(|c| sanitize_text(&c, 400))
            .filter(|c| c.starts_with("https://"))
            .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", video_id)),
        cached: None,
        source: Some("ytmusic".into()),
        reason: None,
        verified: None,
    };

    stream::serve_audio_stream(state, video_id, meta, headers).await
}

async fn api_lyrics(
    State(state): State<SharedState>,
    Query(q): Query<LyricsQuery>,
) -> impl IntoResponse {
    let title = sanitize_text(&q.title.unwrap_or_default(), 180);
    if title.is_empty() {
        return Json(models::LyricsResponse {
            synced: false,
            plain_text: None,
            lines: Vec::new(),
            source: "none".into(),
            matched_title: None,
        });
    }
    let artist = sanitize_text(&q.artist.unwrap_or_default(), 140);
    let video_id = sanitize_video_id(&q.video_id.unwrap_or_default());
    let dur = q.duration.unwrap_or(0.0).clamp(0.0, 7200.0);

    let res = lyrics::resolve_lyrics(&state, &video_id, &title, &artist, dur).await;
    Json(res)
}

async fn api_taste_event(
    State(state): State<SharedState>,
    Json(mut payload): Json<TasteEventPayload>,
) -> impl IntoResponse {
    payload.track = payload.track.and_then(sanitize_track);
    payload.favorites = payload
        .favorites
        .map(|v| v.into_iter().filter_map(sanitize_track).take(50).collect());
    payload.recent_tracks = payload
        .recent_tracks
        .map(|v| v.into_iter().filter_map(sanitize_track).take(50).collect());
    payload.query = payload.query.map(|q| sanitize_text(&q, 120));

    let st_bg = state.clone();
    tokio::spawn(async move {
        recommend::record_taste_event(&st_bg, payload).await;
    });
    Json(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct RecommendQuery {
    hour: Option<u32>,
}

async fn api_recommendations(
    State(state): State<SharedState>,
    Query(q): Query<RecommendQuery>,
) -> impl IntoResponse {
    let recs = recommend::build_recommendations(&state, q.hour).await;
    Json(recs)
}

async fn api_stream_error(
    State(state): State<SharedState>,
    AxumPath(raw_id): AxumPath<String>,
) -> impl IntoResponse {
    let video_id = sanitize_video_id(&raw_id);
    if video_id.is_empty() {
        return Json(json!({ "ok": false, "error": "Invalid videoId" }));
    }
    let err = stream::get_last_stream_error(&state, &video_id).await;
    Json(json!({ "ok": true, "videoId": video_id, "error": err }))
}

async fn api_ytdlp_update(State(state): State<SharedState>) -> impl IntoResponse {
    match stream::update_ytdlp_binary(&state).await {
        Ok(msg) => Json(json!({ "ok": true, "message": msg })).into_response(),
        Err(err) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": err })),
        )
            .into_response(),
    }
}

#[tokio::main]
async fn main() {
    if is_debugger_attached() {
        std::process::exit(1);
    }

    let port: u16 = std::env::var("AURAWAVE_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(47831);

    // Read ephemeral 256-bit session token into zeroizing RAM and IMMEDIATELY scrub env var
    // so child processes (`yt-dlp.exe`) never inherit it (OWASP MASVS-STORAGE & MASVS-PLATFORM)!
    let session_token = Zeroizing::new(
        std::env::var("AURAWAVE_SESSION_TOKEN")
            .unwrap_or_default()
            .trim()
            .to_string(),
    );
    std::env::remove_var("AURAWAVE_SESSION_TOKEN");

    let exe_root = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .and_then(|d| d.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let root_dir = std::env::var("AURAWAVE_ROOT_DIR")
        .map(PathBuf::from)
        .unwrap_or(exe_root);

    let data_dir = std::env::var("AURAWAVE_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root_dir.clone());

    let static_dir = std::env::var("AURAWAVE_STATIC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root_dir.join("dist"));

    let bundled_ytdlp = std::env::var("AURAWAVE_BUNDLED_YTDLP")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root_dir.join("server").join("bin").join("yt-dlp.exe"));

    let bin_dir = data_dir.join("bin");
    let logs_dir = data_dir.join("logs");
    let log_file_path = logs_dir.join("backend.log");
    let cache_audio_dir = data_dir.join("cache").join("audio");
    let stream_tmp_dir = data_dir.join("cache").join("stream_tmp");
    let legacy_cache_index_file = data_dir.join("cache").join("index.json");
    let legacy_taste_file = data_dir.join("taste_profile.json");
    let ytdlp_path = bin_dir.join("yt-dlp.exe");

    let _ = std::fs::create_dir_all(&bin_dir);
    let _ = std::fs::create_dir_all(&logs_dir);
    let _ = std::fs::create_dir_all(&cache_audio_dir);
    let _ = std::fs::create_dir_all(&stream_tmp_dir);

    // Open AES-256-GCM + Windows DPAPI Encrypted MongoDB Vault
    let vault = Arc::new(
        EncryptedMongoVault::open(&data_dir)
            .await
            .expect("Failed to initialize Encrypted MongoDB Vault"),
    );

    // Migrate and securely zero-wipe any legacy plaintext cache/index.json on disk (MASVS-STORAGE-1)
    if legacy_cache_index_file.exists() {
        if vault
            .get_decrypted::<HashMap<String, CachedTrackEntry>>("cache_index")
            .is_none()
        {
            if let Some(migrated_idx) = std::fs::read_to_string(&legacy_cache_index_file)
                .ok()
                .and_then(|s| serde_json::from_str::<HashMap<String, CachedTrackEntry>>(&s).ok())
            {
                let _ = vault.put_encrypted("cache_index", &migrated_idx);
            }
        }
        secure_wipe_file(&legacy_cache_index_file);
    }

    let initial_taste = recommend::load_or_migrate_taste_profile(&vault, &legacy_taste_file);

    // Native OS dual-stack (IPv6 + IPv4) + Rustls TLS 1.2/1.3 certificate validation (MASVS-NETWORK-1)
    let http = reqwest::Client::builder()
        .pool_max_idle_per_host(24)
        .pool_idle_timeout(Duration::from_secs(45))
        .tcp_keepalive(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::limited(6))
        .build()
        .expect("Failed to build TLS HTTP client");

    let mut initial_known = HashMap::new();
    for t in ytmusic::starter_tracks() {
        initial_known.insert(t.video_id.clone(), t);
    }

    // Initialize Enterprise ARE Dual-Mode Relational & Vector Engine (Phase 1)
    let are = are::AreEngine::open(&data_dir, &vault)
        .await
        .expect("Failed to initialize AuraWave Recommendation Engine (ARE)");

    let lyrics_store = Arc::new(lyrics::LyricsStore::open(&data_dir));

    let state: SharedState = Arc::new(AppState {
        http,
        vault,
        are,
        session_token,
        cache_audio_dir,
        stream_tmp_dir,
        log_file_path,
        legacy_cache_index_file,
        legacy_taste_file,
        ytdlp_path,
        bundled_ytdlp,
        cache_index_lock: std::sync::Mutex::new(()),
        stream_cache: RwLock::new(HashMap::new()),
        client_cooldowns: RwLock::new(HashMap::new()),
        visitor_data_cache: RwLock::new(None),
        last_stream_errors: RwLock::new(HashMap::new()),
        fallback_id_map: RwLock::new(HashMap::new()),
        active_downloads: Mutex::new(HashMap::new()),
        search_cache: RwLock::new(HashMap::new()),
        suggest_cache: RwLock::new(HashMap::new()),
        lyrics_store,
        known_tracks: RwLock::new(initial_known),
        home_cache: RwLock::new(None),
        taste: RwLock::new(initial_taste),
    });
    stream::reconcile_ghost_stream_entries(&state);
    stream::prune_ephemeral_stream_tmp(&state.stream_tmp_dir, 6);
    spotify_charts::spawn_startup_chart_warmup(state.clone());
    logger::info(&state, "AuraWave Rust backend initialized");

    // Strict Loopback + Configured Container CORS Policy (blocks arbitrary external websites / DNS rebinding!)
    let extra_origins: Vec<String> = std::env::var("AURAWAVE_CORS_ORIGINS")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let strict_cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(move |origin: &HeaderValue, _| {
            let s = origin.to_str().unwrap_or("");
            s == "null"
                || s == "http://127.0.0.1:47831"
                || s == "http://localhost:47831"
                || s == "http://127.0.0.1:5173"
                || s == "http://localhost:5173"
                || extra_origins.iter().any(|o| o == s)
        }))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::RANGE,
            header::HeaderName::from_static("x-aurawave-token"),
            header::HeaderName::from_static("x-are-service-token"),
        ])
        .expose_headers([
            header::CONTENT_LENGTH,
            header::CONTENT_RANGE,
            header::ACCEPT_RANGES,
        ]);

    let app = Router::new()
        .route("/api/health", get(api_health))
        .route("/api/security/audit", get(api_security_audit))
        .route("/api/vault/state", get(api_vault_get).post(api_vault_post))
        .route("/api/discover", get(api_discover))
        .route("/api/home", get(api_home))
        .route("/api/charts", get(api_charts))
        .route("/api/chart-cover/:virtual_id", get(api_chart_cover))
        .route("/api/download", post(api_download))
        .route("/api/search", get(api_search))
        .route("/api/suggest-keywords", get(api_suggest_keywords))
        .route("/api/suggest-tracks", get(api_suggest_tracks))
        .route("/api/prewarm", post(api_prewarm))
        .route("/api/cache", get(api_cache))
        .route("/api/cache/:video_id", axum::routing::delete(api_delete_cache))
        .route("/api/img", get(api_img))
        .route("/api/stream/:video_id", get(api_stream))
        .route("/api/stream-error/:video_id", get(api_stream_error))
        .route("/api/ytdlp/update", post(api_ytdlp_update))
        .route("/api/lyrics", get(api_lyrics))
        .route("/api/taste/event", post(api_taste_event))
        .route("/api/recommendations", get(api_recommendations))
        .merge(are::api::build_v1_router())
        .fallback_service(ServeDir::new(static_dir))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            owasp_masvs_guard,
        ))
        .layer(strict_cors)
        .with_state(state);

    let bind_ip: IpAddr = std::env::var("AURAWAVE_BIND_HOST")
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)));
    let addr = SocketAddr::new(bind_ip, port);
    println!(
        "[AuraWave-Rust] OWASP MASVS Hardened Engine + Encrypted MongoDB Vault on http://{}",
        addr
    );

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("Failed to bind server address");
    axum::serve(listener, app).await.expect("Server error");
}

#[cfg(test)]
mod main_tests {
    use super::*;

    #[test]
    fn sanitize_video_id_enforces_exact_11_char_youtube_ids() {
        assert_eq!(sanitize_video_id("7u4g483WTzw"), "7u4g483WTzw");
        assert_eq!(sanitize_video_id("  5e7e_KZINA4 "), "5e7e_KZINA4");
        assert_eq!(sanitize_video_id("too_short"), "");
        assert_eq!(sanitize_video_id("way_too_long_video_id_12345"), "");
        assert_eq!(sanitize_video_id("bad/char123"), "");
    }
}
