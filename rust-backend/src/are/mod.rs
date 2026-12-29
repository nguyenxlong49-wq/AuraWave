//! AuraWave Recommendation Engine (ARE) — Enterprise Modular Core.
//!
//! Modules active on `feat/opus55-are-backend-api-ui`:
//! - `domain`, `contracts`, `eligibility`, `providers`, `storage`, `online_store`, `cache`
//! - `features` (Module D — 128-d L2-normalized Song Feature Engineering)
//! - `profile` (Module B — Real-Time User Taste Profile Service)
//! - `events` (Module A — 10-Event Idempotent Async Collection Service)
//! - `context_aware` (Module H — Session Momentum & Time-of-Day Context Scoring)
//! - `content_based` (Module E — 128-d Cosine / `pgvector` Retrieval & MMR Selector)

pub mod api;
pub mod cache;
pub mod content_based;
pub mod context_aware;
pub mod contracts;
pub mod domain;
pub mod eligibility;
pub mod events;
pub mod features;
pub mod online_store;
pub mod openapi;
pub mod profile;
pub mod providers;
pub mod rate_limit;
pub mod storage;

use crate::are::cache::DualModeCache;
use crate::are::content_based::ContentBasedEngine;
use crate::are::domain::{unix_now_sec, DEFAULT_LOCAL_USER_ID};
use crate::are::events::{EventCollectionService, IncomingEventPayload, CURRENT_EVENT_SCHEMA_VERSION};
use crate::are::features::build_song_embedding;
use crate::are::profile::UserTasteProfileService;
use crate::are::providers::{normalize_track_to_bundle, YouTubeMusicProviderAdapter};
use crate::are::rate_limit::TokenBucketRateLimiter;
use crate::are::storage::DualModeAreStorage;
use crate::models::TrackMeta;
use crate::vault::EncryptedMongoVault;
use std::path::Path;
use std::sync::Arc;

pub struct AreEngine {
    pub storage: Arc<DualModeAreStorage>,
    pub cache: Arc<DualModeCache>,
    pub profile: Arc<UserTasteProfileService>,
    pub events: Arc<EventCollectionService>,
    pub content: Arc<ContentBasedEngine>,
    pub rate_limiter: TokenBucketRateLimiter,
    pub ytmusic_provider: YouTubeMusicProviderAdapter,
}

impl AreEngine {
    /// Initializes ARE Dual-Mode Database, applies migrations, starts the async Event Collection
    /// worker, and non-destructively hydrates initial canonical catalog + interactions from
    /// `EncryptedMongoVault` on first boot.
    pub async fn open(data_dir: &Path, vault: &EncryptedMongoVault) -> Result<Arc<Self>, String> {
        let storage = Arc::new(
            DualModeAreStorage::open(data_dir)
                .await
                .map_err(|e| e.to_string())?,
        );
        let cache = Arc::new(DualModeCache::from_env());
        let profile = Arc::new(UserTasteProfileService::new(storage.clone(), cache.clone()));
        let events = EventCollectionService::new(storage.clone(), cache.clone(), profile.clone());
        let content = Arc::new(ContentBasedEngine::new(storage.clone()));

        let engine = Arc::new(Self {
            storage,
            cache,
            profile,
            events,
            content,
            rate_limiter: TokenBucketRateLimiter::default(),
            ytmusic_provider: YouTubeMusicProviderAdapter::new(),
        });

        engine.bootstrap_from_encrypted_vault(vault).await;
        Ok(engine)
    }

    /// Ingests a batch of provider `TrackMeta` items into the ARE canonical catalog with 128-d embeddings.
    pub async fn ingest_tracks_with_embeddings(&self, tracks: &[TrackMeta], provider: &str) {
        for t in tracks {
            if let Ok(bundle) = normalize_track_to_bundle(t, provider) {
                if self.storage.ingest_bundle(&bundle).await.is_ok() {
                    if let Ok(Some(rel)) = self
                        .storage
                        .load_song_with_relations(&bundle.song.song_id)
                        .await
                    {
                        if rel.song.embedding.is_empty() {
                            let emb = build_song_embedding(&rel);
                            let _ = self
                                .storage
                                .update_song_embedding(&bundle.song.song_id, &emb)
                                .await;
                        }
                    }
                }
            }
        }
    }

    async fn bootstrap_from_encrypted_vault(&self, vault: &EncryptedMongoVault) {
        let song_count = self
            .storage
            .table_counts()
            .await
            .ok()
            .and_then(|m| m.get("songs").copied())
            .unwrap_or(0);
        if song_count > 0 {
            return;
        }

        // Seed starter catalog so cold-start ARE endpoints always have clean verified songs immediately
        let starters = crate::ytmusic::starter_tracks();
        self.ingest_tracks_with_embeddings(&starters, "ytmusic").await;

        let now = unix_now_sec();
        if let Some(favs) = vault.get_decrypted::<Vec<TrackMeta>>("favorites") {
            for t in favs.iter().take(100) {
                let _ = self
                    .events
                    .ingest_now(IncomingEventPayload {
                        event_id: format!("boot_like_{}", t.video_id),
                        user_id: Some(DEFAULT_LOCAL_USER_ID.to_string()),
                        song_id: None,
                        video_id: Some(t.video_id.clone()),
                        session_id: "ses_vault_bootstrap".to_string(),
                        event_type: "like".to_string(),
                        event_version: Some(CURRENT_EVENT_SCHEMA_VERSION),
                        timestamp: Some(now),
                        playback_position: Some(0.0),
                        song_duration: Some(t.duration_sec as f64),
                        source_platform: Some("windows".to_string()),
                        search_query: None,
                        track: Some(t.clone()),
                    })
                    .await;
            }
        }

        if let Some(recents) = vault.get_decrypted::<Vec<TrackMeta>>("recent_tracks") {
            for t in recents.iter().take(50) {
                let _ = self
                    .events
                    .ingest_now(IncomingEventPayload {
                        event_id: format!("boot_play_{}", t.video_id),
                        user_id: Some(DEFAULT_LOCAL_USER_ID.to_string()),
                        song_id: None,
                        video_id: Some(t.video_id.clone()),
                        session_id: "ses_vault_bootstrap".to_string(),
                        event_type: "play".to_string(),
                        event_version: Some(CURRENT_EVENT_SCHEMA_VERSION),
                        timestamp: Some(now),
                        playback_position: Some(0.0),
                        song_duration: Some(t.duration_sec as f64),
                        source_platform: Some("windows".to_string()),
                        search_query: None,
                        track: Some(t.clone()),
                    })
                    .await;
            }
        }
    }
}
