//! AuraWave Recommendation Engine (ARE) — Enterprise Modular Core.
//!
//! Phase 1 Foundations:
//! - `domain`: Strongly-typed entities, Canonical UUIDv5 IDs, validation contracts.
//! - `eligibility`: Module O adapter over `track_filter` + `verified_registry`.
//! - `providers`: Module C `MusicProviderAdapter` + Canonical Entity Resolution.
//! - `storage`: Dual-Mode Relational & Vector DB (`PostgreSQL 16 + pgvector` / `Embedded SQLite WAL`).

pub mod cache;
pub mod collab;
pub mod contracts;
pub mod domain;
pub mod eligibility;
pub mod hybrid;
pub mod lgbm_scorer;
pub mod monitoring;
pub mod providers;
pub mod reranker;
pub mod storage;
pub mod two_tower;

use crate::are::cache::DualModeCache;

use crate::are::domain::{
    unix_now_sec, EventType, SourcePlatform, UserEventRecord, DEFAULT_LOCAL_USER_ID,
};
use crate::are::providers::{normalize_track_to_bundle, YouTubeMusicProviderAdapter};
use crate::are::storage::DualModeAreStorage;
use crate::models::TrackMeta;
use crate::vault::EncryptedMongoVault;
use std::path::Path;
use std::sync::Arc;

pub struct AreEngine {
    pub storage: DualModeAreStorage,
    pub cache: DualModeCache,
    pub ytmusic_provider: YouTubeMusicProviderAdapter,
}

impl AreEngine {
    /// Initializes ARE Dual-Mode Database, applies migrations, and non-destructively hydrates
    /// initial canonical catalog + interactions from `EncryptedMongoVault` on first boot.
    pub async fn open(data_dir: &Path, vault: &EncryptedMongoVault) -> Result<Arc<Self>, String> {
        let storage = DualModeAreStorage::open(data_dir)
            .await
            .map_err(|e| e.to_string())?;

        let engine = Arc::new(Self {
            storage,
            cache: DualModeCache::from_env(),
            ytmusic_provider: YouTubeMusicProviderAdapter::new(),
        });

        engine.bootstrap_from_encrypted_vault(vault).await;
        Ok(engine)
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

        let now = unix_now_sec();
        if let Some(favs) = vault.get_decrypted::<Vec<TrackMeta>>("favorites") {
            for t in favs.iter().take(100) {
                if let Ok(bundle) = normalize_track_to_bundle(t, "ytmusic") {
                    if self.storage.ingest_bundle(&bundle).await.is_ok() {
                        let ev = UserEventRecord {
                            event_id: format!("boot_like_{}", t.video_id),
                            user_id: DEFAULT_LOCAL_USER_ID.to_string(),
                            song_id: Some(bundle.song.song_id),
                            session_id: "ses_vault_bootstrap".to_string(),
                            event_type: EventType::Like,
                            event_version: 1,
                            playback_position_sec: 0.0,
                            song_duration_sec: t.duration_sec as f64,
                            source_platform: SourcePlatform::Windows,
                            search_query: None,
                            occurred_at: now,
                        };
                        let _ = self.storage.record_event_idempotent(&ev).await;
                    }
                }
            }
        }

        if let Some(recents) = vault.get_decrypted::<Vec<TrackMeta>>("recent_tracks") {
            for t in recents.iter().take(50) {
                if let Ok(bundle) = normalize_track_to_bundle(t, "ytmusic") {
                    if self.storage.ingest_bundle(&bundle).await.is_ok() {
                        let ev = UserEventRecord {
                            event_id: format!("boot_play_{}", t.video_id),
                            user_id: DEFAULT_LOCAL_USER_ID.to_string(),
                            song_id: Some(bundle.song.song_id),
                            session_id: "ses_vault_bootstrap".to_string(),
                            event_type: EventType::Play,
                            event_version: 1,
                            playback_position_sec: 0.0,
                            song_duration_sec: t.duration_sec as f64,
                            source_platform: SourcePlatform::Windows,
                            search_query: None,
                            occurred_at: now,
                        };
                        let _ = self.storage.record_event_idempotent(&ev).await;
                    }
                }
            }
        }
    }
}
