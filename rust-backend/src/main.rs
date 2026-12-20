mod lyrics;
mod models;
mod recommend;
mod stream;
mod ytmusic;

use axum::{
    body::Body,
    extract::{Path as AxumPath, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::future::join_all;
use models::{
    AppState, HomeCacheEntry, HomeSection, SharedState, TasteEventPayload, TrackMeta,
};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock};
use tower_http::cors::CorsLayer;
use tower_http::services::ServeDir;

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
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

async fn api_health(State(state): State<SharedState>) -> impl IntoResponse {
    let ytdlp_ready = state.ytdlp_path.exists() || state.bundled_ytdlp.exists();
    let cached_count = stream::read_cache_index(&state.cache_index_file).len();
    Json(json!({
        "ok": true,
        "engine": "AuraWave Rust Backend (Axum + Tokio)",
        "backendLanguage": "Rust",
        "ytdlpReady": ytdlp_ready,
        "cachedTracks": cached_count
    }))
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
        ("vn-hot", "Thịnh hành tại Việt Nam", "Những bài hát được nghe nhiều nhất tuần này", "nhạc trẻ V-Pop hot nhất"),
        ("vpop-new", "V-Pop mới phát hành", "Bản phát hành mới từ các nghệ sĩ Việt", "V-Pop mới nhất"),
        ("usuk", "Top Global US-UK", "Bảng xếp hạng toàn cầu", "top global pop hits"),
        ("kpop", "K-Pop đang lên", "Idol, comeback và hit Hàn Quốc", "K-Pop trending hits"),
        ("chill", "Chill & Acoustic Việt", "Thư giãn, học tập và làm việc", "nhạc Indie Acoustic Việt chill"),
    ];

    let futs = specs.iter().map(|(id, title, sub, q)| {
        let st = state.clone();
        async move {
            let mut tracks = tokio::time::timeout(
                Duration::from_secs(8),
                ytmusic::search_songs(&st, q),
            )
            .await
            .ok()
            .unwrap_or_default();
            tracks.truncate(12);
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

    // Pre-warm top 2 tracks in background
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

    *state.home_cache.write().await = Some(HomeCacheEntry {
        sections: sections.clone(),
        created_at: Instant::now(),
    });

    Json(json!({ "sections": sections }))
}

async fn api_search(
    State(state): State<SharedState>,
    Query(q): Query<SearchQuery>,
) -> impl IntoResponse {
    let query = q.q.unwrap_or_default();
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Json(json!({ "tracks": [] }));
    }
    let tracks = ytmusic::search_songs(&state, trimmed).await;
    if let Some(first) = tracks.first() {
        let st = state.clone();
        let vid = first.video_id.clone();
        let ti = first.title.clone();
        let ar = first.artist.clone();
        tokio::spawn(async move {
            stream::prewarm_track(st, vid, ti, ar).await;
        });
    }
    Json(json!({ "tracks": tracks }))
}

async fn api_suggest_keywords(
    State(state): State<SharedState>,
    Query(q): Query<SearchQuery>,
) -> impl IntoResponse {
    let query = q.q.unwrap_or_default();
    let (keywords, _) = ytmusic::fetch_music_suggestions(&state, &query).await;
    Json(json!({ "keywords": keywords }))
}

async fn api_suggest_tracks(
    State(state): State<SharedState>,
    Query(q): Query<SearchQuery>,
) -> impl IntoResponse {
    let query = q.q.unwrap_or_default();
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Json(json!({ "tracks": [] }));
    }

    let (keywords, mut instant_songs) = ytmusic::fetch_music_suggestions(&state, trimmed).await;
    if instant_songs.len() < 5 {
        let target = if trimmed.chars().count() == 1 && !keywords.is_empty() {
            keywords[0].as_str()
        } else {
            trimmed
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
        let vid: String = item
            .video_id
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if vid.is_empty() {
            continue;
        }
        let st = state.clone();
        let ti = item.title.unwrap_or_default();
        let ar = item.artist.unwrap_or_default();
        tokio::spawn(async move {
            stream::prewarm_track(st, vid, ti, ar).await;
        });
    }

    Json(json!({ "ok": true, "queued": count }))
}

async fn api_cache(State(state): State<SharedState>) -> impl IntoResponse {
    let idx = stream::read_cache_index(&state.cache_index_file);
    let valid: Vec<TrackMeta> = idx
        .into_values()
        .filter(|e| {
            std::fs::metadata(&e.file_path)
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
        })
        .collect();
    Json(json!({ "tracks": valid }))
}

async fn api_img(
    State(state): State<SharedState>,
    Query(q): Query<ImgQuery>,
) -> Response {
    let raw = q.u.unwrap_or_default();
    let Ok(parsed) = reqwest::Url::parse(&raw) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let host = parsed.host_str().unwrap_or("");
    let allowed = parsed.scheme() == "https"
        && (host.ends_with("ytimg.com")
            || host.ends_with("googleusercontent.com")
            || host.ends_with("ggpht.com"));
    if !allowed {
        return StatusCode::FORBIDDEN.into_response();
    }

    match state
        .http
        .get(parsed)
        .header("User-Agent", "Mozilla/5.0 AuraWave-Rust/2.1")
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            let ct = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("image/jpeg")
                .to_string();
            if let Ok(bytes) = resp.bytes().await {
                return Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, ct)
                    .header(header::CACHE_CONTROL, "public, max-age=86400")
                    .body(Body::from(bytes))
                    .unwrap();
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
    let video_id: String = raw_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if video_id.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }

    let meta = TrackMeta {
        id: video_id.clone(),
        video_id: video_id.clone(),
        title: q.title.unwrap_or_else(|| video_id.clone()),
        artist: q.artist.unwrap_or_else(|| "Unknown Artist".into()),
        album: q.album.unwrap_or_else(|| "Single".into()),
        duration_sec: q.duration_sec.unwrap_or(0),
        duration_text: q.duration_text.unwrap_or_else(|| "0:00".into()),
        cover_url: q
            .cover_url
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", video_id)),
        cached: Some(true),
        source: Some("ytmusic".into()),
        reason: None,
    };

    stream::serve_audio_stream(state, video_id, meta, headers).await
}

async fn api_lyrics(
    State(state): State<SharedState>,
    Query(q): Query<LyricsQuery>,
) -> impl IntoResponse {
    let title = q.title.unwrap_or_default();
    if title.trim().is_empty() {
        return Json(models::LyricsResponse {
            synced: false,
            plain_text: None,
            lines: Vec::new(),
            source: "none".into(),
            matched_title: None,
        });
    }
    let artist = q.artist.unwrap_or_default();
    let video_id = q.video_id.unwrap_or_default();
    let dur = q.duration.unwrap_or(0.0);

    let res = lyrics::resolve_lyrics(&state, &video_id, &title, &artist, dur).await;
    Json(res)
}

async fn api_taste_event(
    State(state): State<SharedState>,
    Json(payload): Json<TasteEventPayload>,
) -> impl IntoResponse {
    recommend::record_taste_event(&state, payload).await;
    Json(json!({ "ok": true }))
}

async fn api_recommendations(State(state): State<SharedState>) -> impl IntoResponse {
    let recs = recommend::build_recommendations(&state).await;
    Json(recs)
}

#[tokio::main]
async fn main() {
    let port: u16 = std::env::var("AURAWAVE_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(47831);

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

    let bin_dir = data_dir.join("bin");
    let cache_audio_dir = data_dir.join("cache").join("audio");
    let cache_index_file = data_dir.join("cache").join("index.json");
    let taste_file = data_dir.join("taste_profile.json");
    let ytdlp_path = bin_dir.join("yt-dlp.exe");
    let bundled_ytdlp = root_dir.join("server").join("bin").join("yt-dlp.exe");

    let _ = std::fs::create_dir_all(&bin_dir);
    let _ = std::fs::create_dir_all(&cache_audio_dir);

    // Force IPv4 local bind (0.0.0.0) on reqwest sockets so YouTube CDN ip= signatures NEVER mismatch IPv6/IPv4!
    let http = reqwest::Client::builder()
        .local_address(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
        .pool_max_idle_per_host(24)
        .pool_idle_timeout(Duration::from_secs(45))
        .tcp_keepalive(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::limited(6))
        .build()
        .expect("Failed to build IPv4 HTTP client");

    let initial_taste = recommend::load_taste_profile(&taste_file);
    let mut initial_known = HashMap::new();
    for t in ytmusic::starter_tracks() {
        initial_known.insert(t.video_id.clone(), t);
    }

    let state: SharedState = Arc::new(AppState {
        http,
        cache_audio_dir,
        cache_index_file,
        taste_file,
        ytdlp_path,
        bundled_ytdlp,
        stream_cache: RwLock::new(HashMap::new()),
        fallback_id_map: RwLock::new(HashMap::new()),
        active_downloads: Mutex::new(HashMap::new()),
        search_cache: RwLock::new(HashMap::new()),
        suggest_cache: RwLock::new(HashMap::new()),
        lyrics_cache: RwLock::new(HashMap::new()),
        known_tracks: RwLock::new(initial_known),
        home_cache: RwLock::new(None),
        taste: RwLock::new(initial_taste),
    });

    let app = Router::new()
        .route("/api/health", get(api_health))
        .route("/api/discover", get(api_discover))
        .route("/api/home", get(api_home))
        .route("/api/search", get(api_search))
        .route("/api/suggest-keywords", get(api_suggest_keywords))
        .route("/api/suggest-tracks", get(api_suggest_tracks))
        .route("/api/prewarm", post(api_prewarm))
        .route("/api/cache", get(api_cache))
        .route("/api/img", get(api_img))
        .route("/api/stream/:video_id", get(api_stream))
        .route("/api/lyrics", get(api_lyrics))
        .route("/api/taste/event", post(api_taste_event))
        .route("/api/recommendations", get(api_recommendations))
        .fallback_service(ServeDir::new(static_dir))
        .layer(CorsLayer::permissive())
        .with_state(state);

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    println!("[AuraWave-Rust] Native Rust Audio Backend listening on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("Failed to bind port");
    axum::serve(listener, app).await.expect("Server error");
}
