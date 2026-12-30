use crate::vault::EncryptedMongoVault;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{watch, Mutex, RwLock};
use zeroize::Zeroizing;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackMeta {
    pub id: String,
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_sec: u64,
    pub duration_text: String,
    pub cover_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedTrackEntry {
    pub id: String,
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_sec: u64,
    pub duration_text: String,
    pub cover_url: String,
    pub cached: bool,
    pub file_path: String,
    #[serde(default)]
    pub user_downloaded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeSection {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub tracks: Vec<TrackMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    pub time_sec: f64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricsResponse {
    pub synced: bool,
    pub plain_text: Option<String>,
    pub lines: Vec<LyricLine>,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_title: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ResolvedStream {
    pub resolved_video_id: String,
    pub itag: u64,
    pub url: String,
    pub mime: String,
    pub ext: String,
    pub user_agent: String,
    pub client_tag: String,
    pub full_range_ok: bool,
    pub total_size: u64,
    pub head_buf: Option<Bytes>,
    pub created_at: Instant,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TasteProfile {
    pub artist_scores: HashMap<String, f64>,
    pub artist_display: HashMap<String, String>,
    pub seed_tracks: Vec<TrackMeta>,
    pub recent_queries: Vec<String>,
    pub played_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TasteEventPayload {
    pub event_type: String, // "play" | "like" | "unlike" | "search" | "sync"
    pub track: Option<TrackMeta>,
    pub favorites: Option<Vec<TrackMeta>>,
    pub recent_tracks: Option<Vec<TrackMeta>>,
    pub query: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartPlaylist {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub badge: String,
    pub gradient: [String; 2],
    pub tracks: Vec<TrackMeta>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationsResponse {
    pub top_artists: Vec<String>,
    pub seed_titles: Vec<String>,
    pub tracks: Vec<TrackMeta>,
    pub smart_playlists: Vec<SmartPlaylist>,
}

pub struct SuggestEntry {
    pub keywords: Vec<String>,
    pub songs: Vec<TrackMeta>,
    pub created_at: Instant,
}

pub struct SearchEntry {
    pub tracks: Vec<TrackMeta>,
    pub created_at: Instant,
}

pub struct HomeCacheEntry {
    pub sections: Vec<HomeSection>,
    pub created_at: Instant,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UserVaultStatePayload {
    pub favorites: Option<Vec<TrackMeta>>,
    pub recent_tracks: Option<Vec<TrackMeta>>,
    pub recent_searches: Option<Vec<String>>,
}

pub type DownloadWatchRx = watch::Receiver<Option<Result<PathBuf, String>>>;

pub struct AppState {
    pub http: reqwest::Client,
    pub vault: Arc<EncryptedMongoVault>,
    pub are: Arc<crate::are::AreEngine>,
    pub session_token: Zeroizing<String>,
    pub cache_audio_dir: PathBuf,
    pub stream_tmp_dir: PathBuf,
    pub log_file_path: PathBuf,
    pub legacy_cache_index_file: PathBuf,
    pub legacy_taste_file: PathBuf,
    pub ytdlp_path: PathBuf,
    pub bundled_ytdlp: PathBuf,

    pub cache_index_lock: std::sync::Mutex<()>,
    pub stream_cache: RwLock<HashMap<String, ResolvedStream>>,
    pub client_cooldowns: RwLock<HashMap<String, Instant>>,
    pub visitor_data_cache: RwLock<Option<(String, Instant)>>,
    pub last_stream_errors: RwLock<HashMap<String, (String, Instant)>>,
    pub fallback_id_map: RwLock<HashMap<String, String>>,
    pub active_downloads: Mutex<HashMap<String, DownloadWatchRx>>,
    pub search_cache: RwLock<HashMap<String, SearchEntry>>,
    pub suggest_cache: RwLock<HashMap<String, SuggestEntry>>,
    pub lyrics_cache: RwLock<HashMap<String, LyricsResponse>>,
    pub known_tracks: RwLock<HashMap<String, TrackMeta>>,
    pub home_cache: RwLock<Option<HomeCacheEntry>>,
    pub taste: RwLock<TasteProfile>,
}

pub type SharedState = Arc<AppState>;
