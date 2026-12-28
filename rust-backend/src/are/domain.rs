use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// Fixed UUIDv5 namespace for deterministic AuraWave Canonical Entity Resolution.
pub const AURAWAVE_ENTITY_NAMESPACE: Uuid = Uuid::from_bytes([
    0x6a, 0x91, 0xc4, 0x2e, 0x8b, 0x17, 0x4d, 0x53, 0x9f, 0x12, 0x34, 0x7a, 0xe1, 0x50, 0x88, 0x21,
]);

pub const DEFAULT_EMBEDDING_DIM: usize = 128;
pub const DEFAULT_LOCAL_USER_ID: &str = "usr_local_owner";

pub fn unix_now_sec() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn canonical_artist_id(normalized_name: &str) -> String {
    let key = format!("artist:{}", normalized_name.trim().to_ascii_lowercase());
    format!("art_{}", Uuid::new_v5(&AURAWAVE_ENTITY_NAMESPACE, key.as_bytes()).simple())
}

pub fn canonical_genre_id(slug: &str) -> String {
    let key = format!("genre:{}", slug.trim().to_ascii_lowercase());
    format!("gen_{}", Uuid::new_v5(&AURAWAVE_ENTITY_NAMESPACE, key.as_bytes()).simple())
}

pub fn canonical_song_id(normalized_title: &str, primary_artist_id: &str) -> String {
    let key = format!(
        "song:{}|{}",
        normalized_title.trim().to_ascii_lowercase(),
        primary_artist_id.trim()
    );
    format!("sng_{}", Uuid::new_v5(&AURAWAVE_ENTITY_NAMESPACE, key.as_bytes()).simple())
}

pub fn canonical_source_id(provider: &str, provider_track_id: &str) -> String {
    let key = format!("source:{}:{}", provider.trim().to_ascii_lowercase(), provider_track_id.trim());
    format!("src_{}", Uuid::new_v5(&AURAWAVE_ENTITY_NAMESPACE, key.as_bytes()).simple())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AreError {
    Validation(String),
    Storage(String),
    NotFound(String),
    Provider(String),
}

impl fmt::Display for AreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validation(m) => write!(f, "Validation error: {}", m),
            Self::Storage(m) => write!(f, "Storage error: {}", m),
            Self::NotFound(m) => write!(f, "Not found: {}", m),
            Self::Provider(m) => write!(f, "Provider error: {}", m),
        }
    }
}

impl std::error::Error for AreError {}

pub type AreResult<T> = Result<T, AreError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EligibilityStatus {
    Eligible,
    Restricted,
    Hidden,
    Unknown,
}

impl EligibilityStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Eligible => "eligible",
            Self::Restricted => "restricted",
            Self::Hidden => "hidden",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_db(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "eligible" => Self::Eligible,
            "restricted" => Self::Restricted,
            "hidden" => Self::Hidden,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationSurface {
    ForYou,
    Similar,
    DailyMix,
    Discover,
    Radio,
}

impl RecommendationSurface {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ForYou => "for_you",
            Self::Similar => "similar",
            Self::DailyMix => "daily_mix",
            Self::Discover => "discover",
            Self::Radio => "radio",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    Play,
    PlaybackProgress,
    Complete,
    Skip,
    Replay,
    Like,
    Dislike,
    AddToPlaylist,
    RemoveFromPlaylist,
    Search,
}

impl EventType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Play => "play",
            Self::PlaybackProgress => "playback_progress",
            Self::Complete => "complete",
            Self::Skip => "skip",
            Self::Replay => "replay",
            Self::Like => "like",
            Self::Dislike => "dislike",
            Self::AddToPlaylist => "add_to_playlist",
            Self::RemoveFromPlaylist => "remove_from_playlist",
            Self::Search => "search",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "play" => Some(Self::Play),
            "playback_progress" => Some(Self::PlaybackProgress),
            "complete" => Some(Self::Complete),
            "skip" => Some(Self::Skip),
            "replay" => Some(Self::Replay),
            "like" => Some(Self::Like),
            "dislike" => Some(Self::Dislike),
            "add_to_playlist" => Some(Self::AddToPlaylist),
            "remove_from_playlist" => Some(Self::RemoveFromPlaylist),
            "search" => Some(Self::Search),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourcePlatform {
    Windows,
    Android,
    IosPwa,
    Web,
    Api,
}

impl SourcePlatform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Android => "android",
            Self::IosPwa => "ios_pwa",
            Self::Web => "web",
            Self::Api => "api",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "windows" | "desktop" | "electron" => Some(Self::Windows),
            "android" => Some(Self::Android),
            "ios_pwa" | "ios" => Some(Self::IosPwa),
            "web" => Some(Self::Web),
            "api" => Some(Self::Api),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserProfileRecord {
    pub user_id: String,
    pub display_name: String,
    pub preferred_languages: Vec<String>,
    pub taste_embedding: Vec<f32>,
    pub top_artist_weights: HashMap<String, f64>,
    pub top_genre_weights: HashMap<String, f64>,
    pub total_events: i64,
    pub privacy_opt_out: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Default for UserProfileRecord {
    fn default() -> Self {
        let now = unix_now_sec();
        Self {
            user_id: DEFAULT_LOCAL_USER_ID.to_string(),
            display_name: "AuraWave Listener".to_string(),
            preferred_languages: vec!["vi".into(), "en".into()],
            taste_embedding: Vec::new(),
            top_artist_weights: HashMap::new(),
            top_genre_weights: HashMap::new(),
            total_events: 0,
            privacy_opt_out: false,
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserPreferencesRecord {
    pub user_id: String,
    pub allow_explicit: bool,
    pub allow_covers: bool,
    pub allow_remixes: bool,
    pub discovery_ratio: f64,
    pub max_same_artist_in_batch: i32,
    pub preferred_genres: Vec<String>,
    pub excluded_artist_ids: Vec<String>,
    pub excluded_song_ids: Vec<String>,
    pub updated_at: i64,
}

impl Default for UserPreferencesRecord {
    fn default() -> Self {
        Self {
            user_id: DEFAULT_LOCAL_USER_ID.to_string(),
            allow_explicit: true,
            allow_covers: false,
            allow_remixes: false,
            discovery_ratio: 0.35,
            max_same_artist_in_batch: 2,
            preferred_genres: Vec::new(),
            excluded_artist_ids: Vec::new(),
            excluded_song_ids: Vec::new(),
            updated_at: unix_now_sec(),
        }
    }
}

impl UserPreferencesRecord {
    pub fn validate(&self) -> AreResult<()> {
        if self.user_id.trim().is_empty() || self.user_id.len() > 64 {
            return Err(AreError::Validation("Invalid user_id".into()));
        }
        if !(0.0..=1.0).contains(&self.discovery_ratio) {
            return Err(AreError::Validation(
                "discovery_ratio must be between 0.0 and 1.0".into(),
            ));
        }
        if !(1..=10).contains(&self.max_same_artist_in_batch) {
            return Err(AreError::Validation(
                "max_same_artist_in_batch must be between 1 and 10".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanonicalArtist {
    pub artist_id: String,
    pub canonical_name: String,
    pub normalized_name: String,
    pub is_verified: bool,
    pub verified_label: Option<String>,
    pub authority_score: f64,
    pub country_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenreRecord {
    pub genre_id: String,
    pub slug: String,
    pub display_name: String,
    pub parent_slug: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanonicalSong {
    pub song_id: String,
    pub canonical_title: String,
    pub normalized_title: String,
    pub primary_artist_id: String,
    pub album_title: String,
    pub duration_sec: u32,
    pub language_code: String,
    pub release_year: Option<i32>,
    pub tempo_bpm: Option<f64>,
    pub energy: f64,
    pub valence_mood: String,
    pub cover_url: String,
    pub eligibility_status: EligibilityStatus,
    pub eligibility_reason: Option<String>,
    pub popularity_score: f64,
    pub embedding: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SongSourceRecord {
    pub source_id: String,
    pub song_id: String,
    pub provider: String,
    pub provider_track_id: String,
    pub territory_codes: Vec<String>,
    pub is_available: bool,
    pub license_status: String,
    pub last_verified_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserEventRecord {
    pub event_id: String,
    pub user_id: String,
    pub song_id: Option<String>,
    pub session_id: String,
    pub event_type: EventType,
    pub event_version: i16,
    pub playback_position_sec: f64,
    pub song_duration_sec: f64,
    pub source_platform: SourcePlatform,
    pub search_query: Option<String>,
    pub occurred_at: i64,
}

impl UserEventRecord {
    pub fn validate(&self) -> AreResult<()> {
        if self.event_id.trim().len() < 6 || self.event_id.len() > 64 {
            return Err(AreError::Validation("event_id length must be 6..=64".into()));
        }
        if self.user_id.trim().is_empty() || self.user_id.len() > 64 {
            return Err(AreError::Validation("Invalid user_id".into()));
        }
        if self.session_id.trim().is_empty() || self.session_id.len() > 64 {
            return Err(AreError::Validation("Invalid session_id".into()));
        }
        if self.playback_position_sec < 0.0 || !self.playback_position_sec.is_finite() {
            return Err(AreError::Validation("playback_position_sec must be >= 0".into()));
        }
        if self.song_duration_sec < 0.0 || !self.song_duration_sec.is_finite() {
            return Err(AreError::Validation("song_duration_sec must be >= 0".into()));
        }
        if self.event_type != EventType::Search && self.song_id.as_deref().unwrap_or("").is_empty()
        {
            return Err(AreError::Validation(
                "Non-search events must reference a valid song_id".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserSongInteractionRecord {
    pub user_id: String,
    pub song_id: String,
    pub play_count: i32,
    pub complete_count: i32,
    pub skip_count: i32,
    pub replay_count: i32,
    pub liked: bool,
    pub disliked: bool,
    pub playlist_add_count: i32,
    pub max_completion_ratio: f64,
    pub implicit_score: f64,
    pub first_interacted_at: i64,
    pub last_interacted_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelVersionRecord {
    pub model_version_id: String,
    pub model_family: String,
    pub semver: String,
    pub stage: String,
    pub metrics_json: String,
    pub artifact_uri: String,
    pub min_interactions_gate: i32,
    pub trained_at: i64,
    pub promoted_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationLogRecord {
    pub request_id: String,
    pub user_id: String,
    pub surface: RecommendationSurface,
    pub seed_song_id: Option<String>,
    pub model_version_id: Option<String>,
    pub candidate_count: i32,
    pub returned_song_ids: Vec<String>,
    pub latency_ms: i32,
    pub fallback_used: bool,
    pub created_at: i64,
}
