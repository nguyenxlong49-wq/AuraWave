//! Module A & Section 5 — Event Collection Service.
//!
//! Features:
//! - Full support for all 10 ARE behavioral events (`play`, `playback_progress`, `complete`,
//!   `skip`, `replay`, `like`, `dislike`, `add_to_playlist`, `remove_from_playlist`, `search`).
//! - Schema & anti-manipulation validation (`event_version`, timestamp skew guard, duration/position
//!   sanity bounds, strict identifier sanitization).
//! - 2-Layer Idempotency & Duplicate Detection:
//!   1. `DualModeCache` committed-event marker (`are:evt_done:<event_id>`, TTL 24h)
//!   2. ACID `UNIQUE(event_id)` in `DualModeAreStorage::record_event_idempotent`
//! - Asynchronous processing via bounded `tokio::sync::mpsc` worker with 3x exponential-backoff
//!   retry (`40ms -> 120ms -> 360ms`) + deterministic synchronous ingestion for tests & critical writes.
//! - Privacy opt-out enforcement & automatic catalog entity resolution when a client attaches `track`.

use crate::are::cache::DualModeCache;
use crate::are::domain::{
    unix_now_sec, AreError, AreResult, EventType, SourcePlatform, UserEventRecord,
    DEFAULT_EMBEDDING_DIM, DEFAULT_LOCAL_USER_ID,
};
use crate::are::features::build_song_embedding;
use crate::are::online_store::SongWithRelations;
use crate::are::profile::{validate_identifier, UserTasteProfileService};
use crate::are::providers::normalize_track_to_bundle;
use crate::are::storage::DualModeAreStorage;
use crate::models::{TasteEventPayload, TrackMeta};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

pub const CURRENT_EVENT_SCHEMA_VERSION: i16 = 1;
const DEDUP_DONE_TTL: Duration = Duration::from_secs(86_400);
const MAX_FUTURE_SKEW_SEC: i64 = 86_400;
const MIN_VALID_TIMESTAMP_SEC: i64 = 946_684_800; // 2000-01-01T00:00:00Z

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingEventPayload {
    pub event_id: String,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub song_id: Option<String>,
    #[serde(default)]
    pub video_id: Option<String>,
    pub session_id: String,
    pub event_type: String,
    #[serde(default)]
    pub event_version: Option<i16>,
    #[serde(default)]
    pub timestamp: Option<i64>,
    #[serde(default, alias = "playbackPositionSec")]
    pub playback_position: Option<f64>,
    #[serde(default, alias = "songDurationSec")]
    pub song_duration: Option<f64>,
    #[serde(default)]
    pub source_platform: Option<String>,
    #[serde(default)]
    pub search_query: Option<String>,
    #[serde(default)]
    pub track: Option<TrackMeta>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IngestStatus {
    Accepted,
    QueuedAsync,
    DuplicateIgnored,
    PrivacyOptedOut,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventIngestReceipt {
    pub event_id: String,
    pub status: IngestStatus,
    pub duplicate: bool,
    pub canonical_song_id: Option<String>,
    pub event_version: i16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventPipelineStats {
    pub accepted_total: u64,
    pub duplicate_total: u64,
    pub privacy_dropped_total: u64,
    pub retry_total: u64,
    pub failed_total: u64,
}

#[derive(Default)]
struct PipelineCounters {
    accepted: AtomicU64,
    duplicates: AtomicU64,
    privacy_dropped: AtomicU64,
    retries: AtomicU64,
    failed: AtomicU64,
}

pub struct EventCollectionService {
    storage: Arc<DualModeAreStorage>,
    cache: Arc<DualModeCache>,
    profile: Arc<UserTasteProfileService>,
    tx: mpsc::Sender<IncomingEventPayload>,
    counters: Arc<PipelineCounters>,
}

impl EventCollectionService {
    pub fn new(
        storage: Arc<DualModeAreStorage>,
        cache: Arc<DualModeCache>,
        profile: Arc<UserTasteProfileService>,
    ) -> Arc<Self> {
        let (tx, mut rx) = mpsc::channel::<IncomingEventPayload>(2048);
        let counters = Arc::new(PipelineCounters::default());
        let svc = Arc::new(Self {
            storage,
            cache,
            profile,
            tx,
            counters,
        });

        let worker_svc = svc.clone();
        tokio::spawn(async move {
            while let Some(payload) = rx.recv().await {
                let mut delay_ms = 40_u64;
                for attempt in 0..=3 {
                    match worker_svc.ingest_now(payload.clone()).await {
                        Ok(_) | Err(AreError::Validation(_)) | Err(AreError::NotFound(_)) => break,
                        Err(_) if attempt < 3 => {
                            worker_svc.counters.retries.fetch_add(1, Ordering::Relaxed);
                            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                            delay_ms *= 3;
                        }
                        Err(_) => {
                            worker_svc.counters.failed.fetch_add(1, Ordering::Relaxed);
                            break;
                        }
                    }
                }
            }
        });

        svc
    }

    pub fn stats(&self) -> EventPipelineStats {
        EventPipelineStats {
            accepted_total: self.counters.accepted.load(Ordering::Relaxed),
            duplicate_total: self.counters.duplicates.load(Ordering::Relaxed),
            privacy_dropped_total: self.counters.privacy_dropped.load(Ordering::Relaxed),
            retry_total: self.counters.retries.load(Ordering::Relaxed),
            failed_total: self.counters.failed.load(Ordering::Relaxed),
        }
    }

    fn done_cache_key(event_id: &str) -> String {
        format!("are:evt_done:{}", event_id)
    }

    /// Validates incoming event payload strictly against schema, version, and anti-manipulation rules.
    pub fn validate_and_parse(
        &self,
        payload: &IncomingEventPayload,
    ) -> AreResult<(
        String,
        String,
        String,
        EventType,
        i16,
        f64,
        f64,
        SourcePlatform,
        Option<String>,
        i64,
    )> {
        let event_id = validate_identifier(&payload.event_id, "event_id")?;
        if event_id.len() < 6 {
            return Err(AreError::Validation("event_id length must be 6..=64".into()));
        }

        let raw_uid = payload
            .user_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_LOCAL_USER_ID);
        let user_id = validate_identifier(raw_uid, "user_id")?;
        let session_id = validate_identifier(&payload.session_id, "session_id")?;

        let event_type = EventType::parse(&payload.event_type).ok_or_else(|| {
            AreError::Validation(format!("Unsupported event_type '{}'", payload.event_type))
        })?;

        let version = payload.event_version.unwrap_or(CURRENT_EVENT_SCHEMA_VERSION);
        if version != CURRENT_EVENT_SCHEMA_VERSION {
            return Err(AreError::Validation(format!(
                "Unsupported event_version {} (supported: {})",
                version, CURRENT_EVENT_SCHEMA_VERSION
            )));
        }

        let pos = payload.playback_position.unwrap_or(0.0);
        let dur = payload
            .song_duration
            .or_else(|| payload.track.as_ref().map(|t| t.duration_sec as f64))
            .unwrap_or(0.0);
        if !pos.is_finite() || pos < 0.0 || pos > 18_000.0 {
            return Err(AreError::Validation(
                "playback_position must be a finite number in 0..=18000".into(),
            ));
        }
        if !dur.is_finite() || dur < 0.0 || dur > 14_400.0 {
            return Err(AreError::Validation(
                "song_duration must be a finite number in 0..=14400".into(),
            ));
        }
        // Event manipulation defense: reject impossible playback positions exceeding song duration
        if dur > 1.0 && pos > dur * 1.25 + 10.0 {
            return Err(AreError::Validation(
                "playback_position exceeds song_duration bounds".into(),
            ));
        }

        let platform = match payload.source_platform.as_deref() {
            Some(raw) if !raw.trim().is_empty() => SourcePlatform::parse(raw).ok_or_else(|| {
                AreError::Validation(format!("Unsupported source_platform '{}'", raw))
            })?,
            _ => SourcePlatform::Windows,
        };

        let now = unix_now_sec();
        let occurred_at = payload.timestamp.unwrap_or(now);
        if occurred_at < MIN_VALID_TIMESTAMP_SEC || occurred_at > now + MAX_FUTURE_SKEW_SEC {
            return Err(AreError::Validation(
                "timestamp out of acceptable bounds".into(),
            ));
        }

        let clean_query = payload.search_query.as_ref().map(|q| {
            q.chars()
                .filter(|c| !c.is_control())
                .take(160)
                .collect::<String>()
                .trim()
                .to_string()
        });

        if event_type == EventType::Search
            && clean_query.as_deref().unwrap_or("").is_empty()
        {
            return Err(AreError::Validation(
                "search events require a non-empty search_query".into(),
            ));
        }

        if event_type != EventType::Search
            && payload.song_id.as_deref().unwrap_or("").trim().is_empty()
            && payload.video_id.as_deref().unwrap_or("").trim().is_empty()
            && payload.track.is_none()
        {
            return Err(AreError::Validation(
                "Non-search events require song_id, video_id, or track metadata".into(),
            ));
        }

        Ok((
            event_id,
            user_id,
            session_id,
            event_type,
            version,
            pos,
            dur,
            platform,
            clean_query,
            occurred_at,
        ))
    }

    /// Resolves a canonical `song_id` (and ensures its 128-d feature embedding is persisted).
    async fn resolve_or_ingest_song(
        &self,
        payload: &IncomingEventPayload,
    ) -> AreResult<Option<SongWithRelations>> {
        if let Some(ref track) = payload.track {
            if !track.video_id.trim().is_empty() {
                let mut bundle = normalize_track_to_bundle(track, "ytmusic")?;
                self.storage.ingest_bundle(&bundle).await?;
                if let Some(mut rel) = self
                    .storage
                    .load_song_with_relations(&bundle.song.song_id)
                    .await?
                {
                    if rel.song.embedding.len() != DEFAULT_EMBEDDING_DIM {
                        let emb = build_song_embedding(&rel);
                        let _ = self
                            .storage
                            .update_song_embedding(&rel.song.song_id, &emb)
                            .await;
                        rel.song.embedding = emb.clone();
                        bundle.song.embedding = emb;
                    }
                    return Ok(Some(rel));
                }
            }
        }

        if let Some(ref raw_sid) = payload.song_id {
            let sid = raw_sid.trim();
            if !sid.is_empty() {
                if let Some(mut rel) = self.storage.load_song_with_relations(sid).await? {
                    if rel.song.embedding.len() != DEFAULT_EMBEDDING_DIM {
                        let emb = build_song_embedding(&rel);
                        let _ = self.storage.update_song_embedding(sid, &emb).await;
                        rel.song.embedding = emb;
                    }
                    return Ok(Some(rel));
                }
                // Allow passing a provider video_id in `song_id` when 11-char YouTube ID is used
                if let Some(mapped) = self
                    .storage
                    .resolve_song_id_by_provider("ytmusic", sid)
                    .await?
                {
                    return self.storage.load_song_with_relations(&mapped).await;
                }
                return Err(AreError::NotFound(format!("Unknown song_id '{}'", sid)));
            }
        }

        if let Some(ref vid) = payload.video_id {
            let trimmed = vid.trim();
            if !trimmed.is_empty() {
                if let Some(mapped) = self
                    .storage
                    .resolve_song_id_by_provider("ytmusic", trimmed)
                    .await?
                {
                    return self.storage.load_song_with_relations(&mapped).await;
                }
                return Err(AreError::NotFound(format!(
                    "Unknown provider video_id '{}'",
                    trimmed
                )));
            }
        }

        Ok(None)
    }

    /// Deterministically validates, deduplicates, persists, and updates the user's real-time
    /// taste profile immediately.
    pub async fn ingest_now(
        &self,
        payload: IncomingEventPayload,
    ) -> AreResult<EventIngestReceipt> {
        let (
            event_id,
            user_id,
            session_id,
            event_type,
            event_version,
            pos,
            dur,
            platform,
            clean_query,
            occurred_at,
        ) = self.validate_and_parse(&payload)?;

        // Layer-1 fast cache duplicate check
        let done_key = Self::done_cache_key(&event_id);
        if self.cache.get(&done_key).await.is_some() {
            self.counters.duplicates.fetch_add(1, Ordering::Relaxed);
            return Ok(EventIngestReceipt {
                event_id,
                status: IngestStatus::DuplicateIgnored,
                duplicate: true,
                canonical_song_id: None,
                event_version,
            });
        }

        // Check privacy opt-out BEFORE persisting any song interaction
        let current_profile = self.profile.get_profile(&user_id).await?;
        if current_profile.privacy_opt_out {
            self.counters
                .privacy_dropped
                .fetch_add(1, Ordering::Relaxed);
            return Ok(EventIngestReceipt {
                event_id,
                status: IngestStatus::PrivacyOptedOut,
                duplicate: false,
                canonical_song_id: None,
                event_version,
            });
        }

        let song_rel = if event_type == EventType::Search {
            None
        } else {
            self.resolve_or_ingest_song(&payload).await?
        };
        let canonical_song_id = song_rel.as_ref().map(|r| r.song.song_id.clone());

        let effective_dur = if dur > 0.0 {
            dur
        } else {
            song_rel
                .as_ref()
                .map(|r| r.song.duration_sec as f64)
                .unwrap_or(0.0)
        };

        let record = UserEventRecord {
            event_id: event_id.clone(),
            user_id,
            song_id: canonical_song_id.clone(),
            session_id,
            event_type,
            event_version,
            playback_position_sec: pos,
            song_duration_sec: effective_dur,
            source_platform: platform,
            search_query: clean_query,
            occurred_at,
        };

        // Layer-2 ACID idempotency check + interaction matrix upsert
        let newly_inserted = self.storage.record_event_idempotent(&record).await?;
        self.cache.set(&done_key, "1", DEDUP_DONE_TTL).await;

        if !newly_inserted {
            self.counters.duplicates.fetch_add(1, Ordering::Relaxed);
            return Ok(EventIngestReceipt {
                event_id,
                status: IngestStatus::DuplicateIgnored,
                duplicate: true,
                canonical_song_id,
                event_version,
            });
        }

        self.counters.accepted.fetch_add(1, Ordering::Relaxed);
        self.profile
            .apply_event_increment(&record, song_rel.as_ref())
            .await?;

        Ok(EventIngestReceipt {
            event_id,
            status: IngestStatus::Accepted,
            duplicate: false,
            canonical_song_id,
            event_version,
        })
    }

    /// Validates synchronously (returning HTTP 400 errors immediately to caller), checks fast
    /// Layer-1 duplicate & privacy opt-out, then dispatches to the async `mpsc` retry worker.
    pub async fn submit_async(
        &self,
        payload: IncomingEventPayload,
    ) -> AreResult<EventIngestReceipt> {
        let (event_id, user_id, _, _, event_version, _, _, _, _, _) =
            self.validate_and_parse(&payload)?;

        if self.cache.get(&Self::done_cache_key(&event_id)).await.is_some() {
            self.counters.duplicates.fetch_add(1, Ordering::Relaxed);
            return Ok(EventIngestReceipt {
                event_id,
                status: IngestStatus::DuplicateIgnored,
                duplicate: true,
                canonical_song_id: None,
                event_version,
            });
        }

        let current_profile = self.profile.get_profile(&user_id).await?;
        if current_profile.privacy_opt_out {
            self.counters
                .privacy_dropped
                .fetch_add(1, Ordering::Relaxed);
            return Ok(EventIngestReceipt {
                event_id,
                status: IngestStatus::PrivacyOptedOut,
                duplicate: false,
                canonical_song_id: None,
                event_version,
            });
        }

        match self.tx.try_send(payload.clone()) {
            Ok(()) => Ok(EventIngestReceipt {
                event_id,
                status: IngestStatus::QueuedAsync,
                duplicate: false,
                canonical_song_id: None,
                event_version,
            }),
            // Backpressure fallback: execute inline so zero valid events are ever lost
            Err(_) => self.ingest_now(payload).await,
        }
    }

    /// Backwards-compatibility bridge from legacy `/api/taste/event` into ARE `EventCollectionService`.
    pub fn bridge_legacy_taste_event(&self, legacy: &TasteEventPayload) {
        let mut batch = Vec::new();
        match legacy.event_type.as_str() {
            "play" | "like" | "skip" => {
                if let Some(ref t) = legacy.track {
                    let pos = if legacy.event_type == "skip" { 10.0 } else { 0.0 };
                    batch.push(IncomingEventPayload {
                        event_id: format!("leg_{}_{}", legacy.event_type, Uuid::new_v4().simple()),
                        user_id: Some(DEFAULT_LOCAL_USER_ID.to_string()),
                        song_id: None,
                        video_id: Some(t.video_id.clone()),
                        session_id: "ses_desktop_legacy".to_string(),
                        event_type: legacy.event_type.clone(),
                        event_version: Some(CURRENT_EVENT_SCHEMA_VERSION),
                        timestamp: Some(unix_now_sec()),
                        playback_position: Some(pos),
                        song_duration: Some(t.duration_sec as f64),
                        source_platform: Some("windows".to_string()),
                        search_query: None,
                        track: Some(t.clone()),
                    });
                }
            }
            "unlike" => {
                if let Some(ref t) = legacy.track {
                    batch.push(IncomingEventPayload {
                        event_id: format!("leg_unlk_{}", Uuid::new_v4().simple()),
                        user_id: Some(DEFAULT_LOCAL_USER_ID.to_string()),
                        song_id: None,
                        video_id: Some(t.video_id.clone()),
                        session_id: "ses_desktop_legacy".to_string(),
                        event_type: "remove_from_playlist".to_string(),
                        event_version: Some(CURRENT_EVENT_SCHEMA_VERSION),
                        timestamp: Some(unix_now_sec()),
                        playback_position: Some(0.0),
                        song_duration: Some(t.duration_sec as f64),
                        source_platform: Some("windows".to_string()),
                        search_query: None,
                        track: Some(t.clone()),
                    });
                }
            }
            "search" => {
                if let Some(ref q) = legacy.query {
                    if !q.trim().is_empty() {
                        batch.push(IncomingEventPayload {
                            event_id: format!("leg_srch_{}", Uuid::new_v4().simple()),
                            user_id: Some(DEFAULT_LOCAL_USER_ID.to_string()),
                            song_id: None,
                            video_id: None,
                            session_id: "ses_desktop_legacy".to_string(),
                            event_type: "search".to_string(),
                            event_version: Some(CURRENT_EVENT_SCHEMA_VERSION),
                            timestamp: Some(unix_now_sec()),
                            playback_position: Some(0.0),
                            song_duration: Some(0.0),
                            source_platform: Some("windows".to_string()),
                            search_query: Some(q.clone()),
                            track: None,
                        });
                    }
                }
            }
            "sync" => {
                if let Some(ref favs) = legacy.favorites {
                    for t in favs.iter().take(20) {
                        batch.push(IncomingEventPayload {
                            event_id: format!("sync_like_{}", t.video_id),
                            user_id: Some(DEFAULT_LOCAL_USER_ID.to_string()),
                            song_id: None,
                            video_id: Some(t.video_id.clone()),
                            session_id: "ses_vault_sync".to_string(),
                            event_type: "like".to_string(),
                            event_version: Some(CURRENT_EVENT_SCHEMA_VERSION),
                            timestamp: Some(unix_now_sec()),
                            playback_position: Some(0.0),
                            song_duration: Some(t.duration_sec as f64),
                            source_platform: Some("windows".to_string()),
                            search_query: None,
                            track: Some(t.clone()),
                        });
                    }
                }
                if let Some(ref recents) = legacy.recent_tracks {
                    for t in recents.iter().take(20) {
                        batch.push(IncomingEventPayload {
                            event_id: format!("sync_play_{}", t.video_id),
                            user_id: Some(DEFAULT_LOCAL_USER_ID.to_string()),
                            song_id: None,
                            video_id: Some(t.video_id.clone()),
                            session_id: "ses_vault_sync".to_string(),
                            event_type: "play".to_string(),
                            event_version: Some(CURRENT_EVENT_SCHEMA_VERSION),
                            timestamp: Some(unix_now_sec()),
                            playback_position: Some(0.0),
                            song_duration: Some(t.duration_sec as f64),
                            source_platform: Some("windows".to_string()),
                            search_query: None,
                            track: Some(t.clone()),
                        });
                    }
                }
            }
            _ => {}
        }

        for item in batch {
            let _ = self.tx.try_send(item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::are::storage::SqliteAreStorage;

    fn sample_track(vid: &str, title: &str, artist: &str) -> TrackMeta {
        TrackMeta {
            id: vid.into(),
            video_id: vid.into(),
            title: title.into(),
            artist: artist.into(),
            album: "Single".into(),
            duration_sec: 240,
            duration_text: "4:00".into(),
            cover_url: format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", vid),
            cached: None,
            source: Some("ytmusic".into()),
            reason: None,
            verified: None,
        }
    }

    fn build_service() -> (Arc<DualModeAreStorage>, Arc<UserTasteProfileService>, Arc<EventCollectionService>) {
        let storage = Arc::new(DualModeAreStorage::Sqlite(
            SqliteAreStorage::open_in_memory().unwrap(),
        ));
        let cache = Arc::new(DualModeCache::new_in_memory(512));
        let profile = Arc::new(UserTasteProfileService::new(storage.clone(), cache.clone()));
        let events = EventCollectionService::new(storage.clone(), cache, profile.clone());
        (storage, profile, events)
    }

    #[tokio::test]
    async fn supports_all_10_event_types_and_enforces_two_layer_idempotency() {
        let (storage, profile, events) = build_service();
        let track = sample_track("7u4g483WTzw", "Nơi Này Có Anh", "Sơn Tùng M-TP");

        let all_types = [
            ("play", 0.0),
            ("playback_progress", 140.0),
            ("complete", 240.0),
            ("skip", 12.0),
            ("replay", 0.0),
            ("like", 80.0),
            ("dislike", 30.0),
            ("add_to_playlist", 90.0),
            ("remove_from_playlist", 90.0),
        ];

        for (idx, (etype, pos)) in all_types.iter().enumerate() {
            let payload = IncomingEventPayload {
                event_id: format!("evt_kind_{:02}_{}", idx, etype),
                user_id: Some("usr_test_listener".into()),
                song_id: None,
                video_id: Some(track.video_id.clone()),
                session_id: "ses_all10".into(),
                event_type: (*etype).to_string(),
                event_version: Some(1),
                timestamp: Some(unix_now_sec()),
                playback_position: Some(*pos),
                song_duration: Some(240.0),
                source_platform: Some("windows".into()),
                search_query: None,
                track: if idx == 0 { Some(track.clone()) } else { None },
            };
            let receipt = events.ingest_now(payload.clone()).await.unwrap();
            assert!(!receipt.duplicate);
            assert_eq!(receipt.status, IngestStatus::Accepted);

            // Replay exact same event_id -> duplicate ignored, zero double-counting!
            let dup = events.ingest_now(payload).await.unwrap();
            assert!(dup.duplicate);
            assert_eq!(dup.status, IngestStatus::DuplicateIgnored);
        }

        // 10th event type: search
        let search_ev = IncomingEventPayload {
            event_id: "evt_kind_10_search".into(),
            user_id: Some("usr_test_listener".into()),
            song_id: None,
            video_id: None,
            session_id: "ses_all10".into(),
            event_type: "search".into(),
            event_version: Some(1),
            timestamp: Some(unix_now_sec()),
            playback_position: Some(0.0),
            song_duration: Some(0.0),
            source_platform: Some("android".into()),
            search_query: Some("Sơn Tùng acoustic".into()),
            track: None,
        };
        let s_rec = events.ingest_now(search_ev).await.unwrap();
        assert_eq!(s_rec.status, IngestStatus::Accepted);

        assert_eq!(
            storage.count_user_events("usr_test_listener").await.unwrap(),
            10
        );
        let stats = events.stats();
        assert_eq!(stats.accepted_total, 10);
        assert_eq!(stats.duplicate_total, 9);

        // Verify unplayed song in catalog has ZERO negative interaction row
        let unplayed = sample_track("5e7e_KZINA4", "Bài Này Chill Phết", "Đen Vâu, MIN");
        let unplayed_bundle = normalize_track_to_bundle(&unplayed, "ytmusic").unwrap();
        storage.ingest_bundle(&unplayed_bundle).await.unwrap();
        let interactions = storage
            .list_user_interactions("usr_test_listener", 50)
            .await
            .unwrap();
        assert_eq!(interactions.len(), 1);
        assert!(interactions.iter().all(|i| i.song_id != unplayed_bundle.song.song_id));

        let prof = profile.get_profile("usr_test_listener").await.unwrap();
        assert_eq!(prof.total_events, 10);
    }

    #[tokio::test]
    async fn rejects_manipulated_timestamps_versions_and_positions() {
        let (_, _, events) = build_service();
        let track = sample_track("7u4g483WTzw", "Nơi Này Có Anh", "Sơn Tùng M-TP");

        // Unsupported future schema version
        let bad_ver = IncomingEventPayload {
            event_id: "evt_bad_ver_01".into(),
            user_id: None,
            song_id: None,
            video_id: None,
            session_id: "ses_1".into(),
            event_type: "play".into(),
            event_version: Some(99),
            timestamp: None,
            playback_position: Some(0.0),
            song_duration: Some(200.0),
            source_platform: Some("windows".into()),
            search_query: None,
            track: Some(track.clone()),
        };
        assert!(events.ingest_now(bad_ver).await.is_err());

        // Manipulated playback_position > duration * 1.25 + 10
        let bad_pos = IncomingEventPayload {
            event_id: "evt_bad_pos_01".into(),
            event_version: Some(1),
            playback_position: Some(900.0),
            song_duration: Some(200.0),
            user_id: None,
            song_id: None,
            video_id: None,
            session_id: "ses_1".into(),
            event_type: "playback_progress".into(),
            timestamp: None,
            source_platform: Some("windows".into()),
            search_query: None,
            track: Some(track.clone()),
        };
        assert!(events.ingest_now(bad_pos).await.is_err());

        // Manipulated timestamp 10 days in the future
        let bad_ts = IncomingEventPayload {
            event_id: "evt_bad_ts_001".into(),
            event_version: Some(1),
            playback_position: Some(10.0),
            song_duration: Some(200.0),
            timestamp: Some(unix_now_sec() + 10 * 86_400),
            user_id: None,
            song_id: None,
            video_id: None,
            session_id: "ses_1".into(),
            event_type: "play".into(),
            source_platform: Some("windows".into()),
            search_query: None,
            track: Some(track),
        };
        assert!(events.ingest_now(bad_ts).await.is_err());
    }
}
