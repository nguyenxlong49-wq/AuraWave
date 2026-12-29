//! Dual-Mode Relational & Vector Storage Engine for ARE (Phase 1).
//!
//! - **Enterprise Mode (`DATABASE_URL=postgres://...`):** Connects via pure-Rust `tokio-postgres`,
//!   executes `migrations/postgres/0001_are_core_schema.sql` and `0002_are_pgvector.sql` idempotently.
//! - **Standalone Desktop Mode (default when `DATABASE_URL` is unset):** Uses bundled `rusqlite`
//!   (`PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;`), executing `migrations/sqlite/0001_are_core_schema.sql`
//!   with 100% parameterized SQL across all 14 normalized tables.

use crate::are::domain::{
    unix_now_sec, AreError, AreResult, CanonicalSong, EligibilityStatus, EventType,
    ModelVersionRecord, RecommendationLogRecord, UserEventRecord, UserPreferencesRecord,
    UserProfileRecord, UserSongInteractionRecord, DEFAULT_EMBEDDING_DIM, DEFAULT_LOCAL_USER_ID,
};
use crate::are::providers::NormalizedSongBundle;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

const PG_MIGRATION_0001: &str =
    include_str!("../../../migrations/postgres/0001_are_core_schema.sql");
const PG_MIGRATION_0002: &str =
    include_str!("../../../migrations/postgres/0002_are_pgvector.sql");
const SQLITE_MIGRATION_0001: &str =
    include_str!("../../../migrations/sqlite/0001_are_core_schema.sql");

fn sha256_hex(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    format!("{:x}", hasher.finalize())
}

pub enum DualModeAreStorage {
    Sqlite(SqliteAreStorage),
    Postgres {
        pg: tokio_postgres::Client,
        pgvector_enabled: bool,
    },
}

impl DualModeAreStorage {
    /// Opens PostgreSQL 16 (+ pgvector) when `DATABASE_URL` is configured, otherwise opens
    /// the embedded ACID SQLite engine inside `<data_dir>/vault/are_relational.sqlite`.
    pub async fn open(data_dir: &Path) -> AreResult<Self> {
        if let Ok(db_url) = std::env::var("DATABASE_URL") {
            let trimmed = db_url.trim();
            if trimmed.starts_with("postgres://") || trimmed.starts_with("postgresql://") {
                let (client, connection) =
                    tokio_postgres::connect(trimmed, tokio_postgres::NoTls)
                        .await
                        .map_err(|e| {
                            AreError::Storage(format!("PostgreSQL connection failed: {}", e))
                        })?;
                tokio::spawn(async move {
                    let _ = connection.await;
                });

                client
                    .batch_execute(PG_MIGRATION_0001)
                    .await
                    .map_err(|e| {
                        AreError::Storage(format!("Postgres migration 0001 failed: {}", e))
                    })?;
                let csum1 = sha256_hex(PG_MIGRATION_0001);
                let _ = client
                    .execute(
                        "INSERT INTO are_schema_migrations (version, checksum_sha256) VALUES ($1, $2) ON CONFLICT (version) DO NOTHING",
                        &[&"0001_are_core_schema", &csum1],
                    )
                    .await;

                // Enable pgvector migration when extension is available on the PostgreSQL host
                let pgvector_enabled = client.batch_execute(PG_MIGRATION_0002).await.is_ok();
                if pgvector_enabled {
                    let csum2 = sha256_hex(PG_MIGRATION_0002);
                    let _ = client
                        .execute(
                            "INSERT INTO are_schema_migrations (version, checksum_sha256) VALUES ($1, $2) ON CONFLICT (version) DO NOTHING",
                            &[&"0002_are_pgvector", &csum2],
                        )
                        .await;
                }

                let _ = client
                    .execute(
                        "INSERT INTO user_profiles (user_id, display_name) VALUES ($1, $2) ON CONFLICT (user_id) DO NOTHING",
                        &[&DEFAULT_LOCAL_USER_ID, &"AuraWave Listener"],
                    )
                    .await;
                let _ = client
                    .execute(
                        "INSERT INTO user_preferences (user_id) VALUES ($1) ON CONFLICT (user_id) DO NOTHING",
                        &[&DEFAULT_LOCAL_USER_ID],
                    )
                    .await;

                return Ok(Self::Postgres {
                    pg: client,
                    pgvector_enabled,
                });
            }
        }

        let sqlite_dir = data_dir.join("vault");
        std::fs::create_dir_all(&sqlite_dir)
            .map_err(|e| AreError::Storage(format!("Failed to create ARE DB dir: {}", e)))?;
        let sqlite_path = sqlite_dir.join("are_relational.sqlite");
        let store = SqliteAreStorage::open_file(&sqlite_path)?;
        Ok(Self::Sqlite(store))
    }

    pub fn engine_description(&self) -> &'static str {
        match self {
            Self::Postgres {
                pgvector_enabled: true,
                ..
            } => "PostgreSQL 16 + pgvector HNSW (Enterprise Mode)",
            Self::Postgres {
                pgvector_enabled: false,
                ..
            } => "PostgreSQL 16 Relational (Enterprise Mode)",
            Self::Sqlite(_) => "Embedded SQLite WAL Relational + Vector Engine (Desktop Standalone Mode)",
        }
    }

    pub async fn ingest_bundle(&self, bundle: &NormalizedSongBundle) -> AreResult<()> {
        match self {
            Self::Sqlite(s) => s.ingest_bundle(bundle),
            Self::Postgres { pg, .. } => pg_ingest_bundle(pg, bundle).await,
        }
    }

    pub async fn record_event_idempotent(&self, ev: &UserEventRecord) -> AreResult<bool> {
        ev.validate()?;
        match self {
            Self::Sqlite(s) => s.record_event_idempotent(ev),
            Self::Postgres { pg, .. } => pg_record_event_idempotent(pg, ev).await,
        }
    }

    pub async fn table_counts(&self) -> AreResult<HashMap<String, i64>> {
        match self {
            Self::Sqlite(s) => s.table_counts(),
            Self::Postgres { pg, .. } => pg_table_counts(pg).await,
        }
    }
}

pub struct SqliteAreStorage {
    conn: Mutex<Connection>,
}

impl SqliteAreStorage {
    /// Scoped access to the guarded connection for Opus 5.5 online query modules
    /// (`are::online_store`). All callers MUST use parameterized SQL only.
    pub(crate) fn with_conn<T>(
        &self,
        f: impl FnOnce(&mut Connection) -> AreResult<T>,
    ) -> AreResult<T> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| AreError::Storage("SQLite mutex poisoned".into()))?;
        f(&mut conn)
    }

    pub fn open_file(path: &Path) -> AreResult<Self> {
        let conn = Connection::open(path)
            .map_err(|e| AreError::Storage(format!("SQLite open failed: {}", e)))?;
        Self::init_connection(conn)
    }

    pub fn open_in_memory() -> AreResult<Self> {
        let conn = Connection::open_in_memory()
            .map_err(|e| AreError::Storage(format!("SQLite in-memory open failed: {}", e)))?;
        Self::init_connection(conn)
    }

    fn init_connection(conn: Connection) -> AreResult<Self> {
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;",
        )
        .map_err(|e| AreError::Storage(format!("SQLite PRAGMA setup failed: {}", e)))?;

        conn.execute_batch(SQLITE_MIGRATION_0001)
            .map_err(|e| AreError::Storage(format!("SQLite migration 0001 failed: {}", e)))?;

        let now = unix_now_sec();
        let checksum = sha256_hex(SQLITE_MIGRATION_0001);
        conn.execute(
            "INSERT OR IGNORE INTO are_schema_migrations (version, checksum_sha256, applied_at)
             VALUES (?1, ?2, ?3)",
            params!["0001_are_core_schema", checksum, now],
        )
        .map_err(|e| AreError::Storage(e.to_string()))?;

        // Seed default owner profile, preferences, and baseline production hybrid model version
        conn.execute(
            "INSERT OR IGNORE INTO user_profiles (user_id, display_name, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?3)",
            params![DEFAULT_LOCAL_USER_ID, "AuraWave Listener", now],
        )
        .map_err(|e| AreError::Storage(e.to_string()))?;

        conn.execute(
            "INSERT OR IGNORE INTO user_preferences (user_id, updated_at) VALUES (?1, ?2)",
            params![DEFAULT_LOCAL_USER_ID, now],
        )
        .map_err(|e| AreError::Storage(e.to_string()))?;

        conn.execute(
            "INSERT OR IGNORE INTO model_versions
             (model_version_id, model_family, semver, stage, metrics_json, artifact_uri, min_interactions_gate, trained_at, promoted_at)
             VALUES (?1, 'hybrid_weighted', '1.0.0', 'production', '{\"baseline\":true}', 'builtin://hybrid_weighted_v1', 0, ?2, ?2)",
            params!["mdl_hybrid_weighted_1_0_0", now],
        )
        .map_err(|e| AreError::Storage(e.to_string()))?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn ensure_user(&self, user_id: &str) -> AreResult<()> {
        if user_id.trim().is_empty() || user_id.len() > 64 {
            return Err(AreError::Validation("Invalid user_id".into()));
        }
        let now = unix_now_sec();
        let conn = self
            .conn
            .lock()
            .map_err(|_| AreError::Storage("SQLite mutex poisoned".into()))?;
        conn.execute(
            "INSERT OR IGNORE INTO user_profiles (user_id, display_name, created_at, updated_at)
             VALUES (?1, 'AuraWave Listener', ?2, ?2)",
            params![user_id, now],
        )
        .map_err(|e| AreError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT OR IGNORE INTO user_preferences (user_id, updated_at) VALUES (?1, ?2)",
            params![user_id, now],
        )
        .map_err(|e| AreError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn get_user_profile(&self, user_id: &str) -> AreResult<Option<UserProfileRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AreError::Storage("SQLite mutex poisoned".into()))?;
        conn.query_row(
            "SELECT user_id, display_name, preferred_languages, taste_embedding_json,
                    top_artist_weights_json, top_genre_weights_json, total_events,
                    privacy_opt_out, created_at, updated_at
             FROM user_profiles WHERE user_id = ?1",
            params![user_id],
            |row| {
                let langs_raw: String = row.get(2)?;
                let emb_raw: String = row.get(3)?;
                let art_raw: String = row.get(4)?;
                let gen_raw: String = row.get(5)?;
                Ok(UserProfileRecord {
                    user_id: row.get(0)?,
                    display_name: row.get(1)?,
                    preferred_languages: serde_json::from_str(&langs_raw).unwrap_or_default(),
                    taste_embedding: serde_json::from_str(&emb_raw).unwrap_or_default(),
                    top_artist_weights: serde_json::from_str(&art_raw).unwrap_or_default(),
                    top_genre_weights: serde_json::from_str(&gen_raw).unwrap_or_default(),
                    total_events: row.get(6)?,
                    privacy_opt_out: row.get::<_, i32>(7)? != 0,
                    created_at: row.get(8)?,
                    updated_at: row.get(9)?,
                })
            },
        )
        .optional()
        .map_err(|e| AreError::Storage(e.to_string()))
    }

    pub fn upsert_user_preferences(&self, prefs: &UserPreferencesRecord) -> AreResult<()> {
        prefs.validate()?;
        self.ensure_user(&prefs.user_id)?;
        let now = unix_now_sec();
        let genres_json = serde_json::to_string(&prefs.preferred_genres).unwrap_or_else(|_| "[]".into());
        let excl_art = serde_json::to_string(&prefs.excluded_artist_ids).unwrap_or_else(|_| "[]".into());
        let excl_sng = serde_json::to_string(&prefs.excluded_song_ids).unwrap_or_else(|_| "[]".into());

        let conn = self
            .conn
            .lock()
            .map_err(|_| AreError::Storage("SQLite mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO user_preferences
             (user_id, allow_explicit, allow_covers, allow_remixes, discovery_ratio,
              max_same_artist_in_batch, preferred_genres_json, excluded_artist_ids_json,
              excluded_song_ids_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(user_id) DO UPDATE SET
               allow_explicit = excluded.allow_explicit,
               allow_covers = excluded.allow_covers,
               allow_remixes = excluded.allow_remixes,
               discovery_ratio = excluded.discovery_ratio,
               max_same_artist_in_batch = excluded.max_same_artist_in_batch,
               preferred_genres_json = excluded.preferred_genres_json,
               excluded_artist_ids_json = excluded.excluded_artist_ids_json,
               excluded_song_ids_json = excluded.excluded_song_ids_json,
               updated_at = excluded.updated_at",
            params![
                prefs.user_id,
                if prefs.allow_explicit { 1 } else { 0 },
                if prefs.allow_covers { 1 } else { 0 },
                if prefs.allow_remixes { 1 } else { 0 },
                prefs.discovery_ratio,
                prefs.max_same_artist_in_batch,
                genres_json,
                excl_art,
                excl_sng,
                now
            ],
        )
        .map_err(|e| AreError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn get_user_preferences(&self, user_id: &str) -> AreResult<UserPreferencesRecord> {
        self.ensure_user(user_id)?;
        let conn = self
            .conn
            .lock()
            .map_err(|_| AreError::Storage("SQLite mutex poisoned".into()))?;
        conn.query_row(
            "SELECT user_id, allow_explicit, allow_covers, allow_remixes, discovery_ratio,
                    max_same_artist_in_batch, preferred_genres_json, excluded_artist_ids_json,
                    excluded_song_ids_json, updated_at
             FROM user_preferences WHERE user_id = ?1",
            params![user_id],
            |row| {
                let g: String = row.get(6)?;
                let ea: String = row.get(7)?;
                let es: String = row.get(8)?;
                Ok(UserPreferencesRecord {
                    user_id: row.get(0)?,
                    allow_explicit: row.get::<_, i32>(1)? != 0,
                    allow_covers: row.get::<_, i32>(2)? != 0,
                    allow_remixes: row.get::<_, i32>(3)? != 0,
                    discovery_ratio: row.get(4)?,
                    max_same_artist_in_batch: row.get(5)?,
                    preferred_genres: serde_json::from_str(&g).unwrap_or_default(),
                    excluded_artist_ids: serde_json::from_str(&ea).unwrap_or_default(),
                    excluded_song_ids: serde_json::from_str(&es).unwrap_or_default(),
                    updated_at: row.get(9)?,
                })
            },
        )
        .map_err(|e| AreError::Storage(e.to_string()))
    }

    /// Atomically upserts Artist(s), Genre(s), CanonicalSong, Join Tables, and SongSource mapping.
    pub fn ingest_bundle(&self, bundle: &NormalizedSongBundle) -> AreResult<()> {
        let now = unix_now_sec();
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| AreError::Storage("SQLite mutex poisoned".into()))?;
        let tx = conn
            .transaction()
            .map_err(|e| AreError::Storage(e.to_string()))?;

        // 1. Primary + featured artists
        for art in std::iter::once(&bundle.primary_artist).chain(bundle.featured_artists.iter()) {
            tx.execute(
                "INSERT INTO artists
                 (artist_id, canonical_name, normalized_name, is_verified, verified_label, authority_score, country_code, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
                 ON CONFLICT(normalized_name) DO UPDATE SET
                   is_verified = MAX(artists.is_verified, excluded.is_verified),
                   authority_score = MAX(artists.authority_score, excluded.authority_score),
                   updated_at = excluded.updated_at",
                params![
                    art.artist_id,
                    art.canonical_name,
                    art.normalized_name,
                    if art.is_verified { 1 } else { 0 },
                    art.verified_label,
                    art.authority_score,
                    art.country_code,
                    now
                ],
            )
            .map_err(|e| AreError::Storage(format!("artist upsert failed: {}", e)))?;
        }

        // 2. Genres
        for (genre, _) in &bundle.genres {
            tx.execute(
                "INSERT OR IGNORE INTO genres (genre_id, slug, display_name, parent_slug, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    genre.genre_id,
                    genre.slug,
                    genre.display_name,
                    genre.parent_slug,
                    now
                ],
            )
            .map_err(|e| AreError::Storage(format!("genre upsert failed: {}", e)))?;
        }

        // 3. Canonical Song
        let emb_json = serde_json::to_string(&bundle.song.embedding).unwrap_or_else(|_| "[]".into());
        let emb_dim = if bundle.song.embedding.is_empty() {
            DEFAULT_EMBEDDING_DIM as i32
        } else {
            bundle.song.embedding.len() as i32
        };

        tx.execute(
            "INSERT INTO songs
             (song_id, canonical_title, normalized_title, primary_artist_id, album_title,
              duration_sec, language_code, release_year, tempo_bpm, energy, valence_mood,
              cover_url, eligibility_status, eligibility_reason, popularity_score,
              embedding_dim, embedding_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?18)
             ON CONFLICT(song_id) DO UPDATE SET
               duration_sec = CASE WHEN songs.duration_sec = 0 THEN excluded.duration_sec ELSE songs.duration_sec END,
               cover_url = CASE WHEN songs.cover_url = '' THEN excluded.cover_url ELSE songs.cover_url END,
               eligibility_status = excluded.eligibility_status,
               eligibility_reason = excluded.eligibility_reason,
               updated_at = excluded.updated_at",
            params![
                bundle.song.song_id,
                bundle.song.canonical_title,
                bundle.song.normalized_title,
                bundle.song.primary_artist_id,
                bundle.song.album_title,
                bundle.song.duration_sec,
                bundle.song.language_code,
                bundle.song.release_year,
                bundle.song.tempo_bpm,
                bundle.song.energy,
                bundle.song.valence_mood,
                bundle.song.cover_url,
                bundle.song.eligibility_status.as_str(),
                bundle.song.eligibility_reason,
                bundle.song.popularity_score,
                emb_dim,
                emb_json,
                now
            ],
        )
        .map_err(|e| AreError::Storage(format!("song upsert failed: {}", e)))?;

        // 4. song_artists join rows
        tx.execute(
            "INSERT OR IGNORE INTO song_artists (song_id, artist_id, role, billing_order)
             VALUES (?1, ?2, 'primary', 0)",
            params![bundle.song.song_id, bundle.primary_artist.artist_id],
        )
        .map_err(|e| AreError::Storage(e.to_string()))?;

        for (idx, feat) in bundle.featured_artists.iter().enumerate() {
            tx.execute(
                "INSERT OR IGNORE INTO song_artists (song_id, artist_id, role, billing_order)
                 VALUES (?1, ?2, 'featured', ?3)",
                params![bundle.song.song_id, feat.artist_id, (idx + 1) as i32],
            )
            .map_err(|e| AreError::Storage(e.to_string()))?;
        }

        // 5. song_genres join rows
        for (genre, conf) in &bundle.genres {
            tx.execute(
                "INSERT INTO song_genres (song_id, genre_id, confidence)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(song_id, genre_id) DO UPDATE SET
                   confidence = MAX(song_genres.confidence, excluded.confidence)",
                params![bundle.song.song_id, genre.genre_id, conf],
            )
            .map_err(|e| AreError::Storage(e.to_string()))?;
        }

        // 6. song_sources provider mapping
        let terr_json =
            serde_json::to_string(&bundle.source.territory_codes).unwrap_or_else(|_| "[\"VN\"]".into());
        tx.execute(
            "INSERT INTO song_sources
             (source_id, song_id, provider, provider_track_id, territory_codes_json, is_available, license_status, last_verified_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(provider, provider_track_id) DO UPDATE SET
               is_available = excluded.is_available,
               last_verified_at = excluded.last_verified_at",
            params![
                bundle.source.source_id,
                bundle.song.song_id,
                bundle.source.provider,
                bundle.source.provider_track_id,
                terr_json,
                if bundle.source.is_available { 1 } else { 0 },
                bundle.source.license_status,
                now
            ],
        )
        .map_err(|e| AreError::Storage(format!("song_sources upsert failed: {}", e)))?;

        tx.commit().map_err(|e| AreError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn get_song_by_provider_track(
        &self,
        provider: &str,
        provider_track_id: &str,
    ) -> AreResult<Option<CanonicalSong>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AreError::Storage("SQLite mutex poisoned".into()))?;
        conn.query_row(
            "SELECT s.song_id, s.canonical_title, s.normalized_title, s.primary_artist_id,
                    s.album_title, s.duration_sec, s.language_code, s.release_year,
                    s.tempo_bpm, s.energy, s.valence_mood, s.cover_url,
                    s.eligibility_status, s.eligibility_reason, s.popularity_score, s.embedding_json
             FROM song_sources ss
             JOIN songs s ON s.song_id = ss.song_id
             WHERE ss.provider = ?1 AND ss.provider_track_id = ?2",
            params![provider, provider_track_id],
            |row| {
                let status_str: String = row.get(12)?;
                let emb_str: String = row.get(15)?;
                Ok(CanonicalSong {
                    song_id: row.get(0)?,
                    canonical_title: row.get(1)?,
                    normalized_title: row.get(2)?,
                    primary_artist_id: row.get(3)?,
                    album_title: row.get(4)?,
                    duration_sec: row.get::<_, i64>(5)?.max(0) as u32,
                    language_code: row.get(6)?,
                    release_year: row.get(7)?,
                    tempo_bpm: row.get(8)?,
                    energy: row.get(9)?,
                    valence_mood: row.get(10)?,
                    cover_url: row.get(11)?,
                    eligibility_status: EligibilityStatus::from_db(&status_str),
                    eligibility_reason: row.get(13)?,
                    popularity_score: row.get(14)?,
                    embedding: serde_json::from_str(&emb_str).unwrap_or_default(),
                })
            },
        )
        .optional()
        .map_err(|e| AreError::Storage(e.to_string()))
    }

    /// Idempotent event ingestion + incremental `user_song_interactions` update.
    /// Returns `Ok(true)` if newly recorded, `Ok(false)` if `event_id` was already processed.
    pub fn record_event_idempotent(&self, ev: &UserEventRecord) -> AreResult<bool> {
        ev.validate()?;
        self.ensure_user(&ev.user_id)?;

        // Check user privacy opt-out before persisting behavioral telemetry
        if let Some(profile) = self.get_user_profile(&ev.user_id)? {
            if profile.privacy_opt_out {
                return Ok(false);
            }
        }

        let now = unix_now_sec();
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| AreError::Storage("SQLite mutex poisoned".into()))?;
        let tx = conn
            .transaction()
            .map_err(|e| AreError::Storage(e.to_string()))?;

        let inserted = tx
            .execute(
                "INSERT OR IGNORE INTO user_events
                 (event_id, user_id, song_id, session_id, event_type, event_version,
                  playback_position_sec, song_duration_sec, source_platform, search_query,
                  context_json, occurred_at, ingested_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, '{}', ?11, ?12)",
                params![
                    ev.event_id,
                    ev.user_id,
                    ev.song_id,
                    ev.session_id,
                    ev.event_type.as_str(),
                    ev.event_version,
                    ev.playback_position_sec,
                    ev.song_duration_sec,
                    ev.source_platform.as_str(),
                    ev.search_query,
                    ev.occurred_at,
                    now
                ],
            )
            .map_err(|e| AreError::Storage(format!("event insert failed: {}", e)))?;

        if inserted == 0 {
            // Duplicate event_id -> idempotent no-op
            return Ok(false);
        }

        tx.execute(
            "UPDATE user_profiles SET total_events = total_events + 1, updated_at = ?2 WHERE user_id = ?1",
            params![ev.user_id, now],
        )
        .map_err(|e| AreError::Storage(e.to_string()))?;

        if let Some(ref song_id) = ev.song_id {
            let ratio = if ev.song_duration_sec > 1.0 {
                (ev.playback_position_sec / ev.song_duration_sec).clamp(0.0, 1.0)
            } else {
                0.0
            };

            let (d_play, d_comp, d_skip, d_rep, d_pl, score_delta) = match ev.event_type {
                EventType::Play => (1, 0, 0, 0, 0, 1.0),
                EventType::PlaybackProgress => (0, 0, 0, 0, 0, if ratio >= 0.5 { 0.5 } else { 0.1 }),
                EventType::Complete => (0, 1, 0, 0, 0, 2.2),
                EventType::Skip => (0, 0, 1, 0, 0, if ev.playback_position_sec < 20.0 { -1.2 } else { -0.2 }),
                EventType::Replay => (0, 0, 0, 1, 0, 3.0),
                EventType::Like => (0, 0, 0, 0, 0, 4.0),
                EventType::Dislike => (0, 0, 0, 0, 0, -4.5),
                EventType::AddToPlaylist => (0, 0, 0, 0, 1, 3.2),
                EventType::RemoveFromPlaylist => (0, 0, 0, 0, -1, -1.0),
                EventType::Search => (0, 0, 0, 0, 0, 0.0),
            };

            let set_liked = if ev.event_type == EventType::Like {
                Some(1)
            } else if ev.event_type == EventType::Dislike {
                Some(0)
            } else {
                None
            };
            let set_disliked = if ev.event_type == EventType::Dislike {
                Some(1)
            } else if ev.event_type == EventType::Like {
                Some(0)
            } else {
                None
            };

            tx.execute(
                "INSERT INTO user_song_interactions
                 (user_id, song_id, play_count, complete_count, skip_count, replay_count,
                  liked, disliked, playlist_add_count, max_completion_ratio, implicit_score,
                  first_interacted_at, last_interacted_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, MAX(0, ?9), ?10, ?11, ?12, ?12)
                 ON CONFLICT(user_id, song_id) DO UPDATE SET
                   play_count = user_song_interactions.play_count + ?3,
                   complete_count = user_song_interactions.complete_count + ?4,
                   skip_count = user_song_interactions.skip_count + ?5,
                   replay_count = user_song_interactions.replay_count + ?6,
                   liked = COALESCE(?13, user_song_interactions.liked),
                   disliked = COALESCE(?14, user_song_interactions.disliked),
                   playlist_add_count = MAX(0, user_song_interactions.playlist_add_count + ?9),
                   max_completion_ratio = MAX(user_song_interactions.max_completion_ratio, ?10),
                   implicit_score = MAX(-10.0, MIN(25.0, user_song_interactions.implicit_score + ?11)),
                   last_interacted_at = ?12",
                params![
                    ev.user_id,
                    song_id,
                    d_play,
                    d_comp,
                    d_skip,
                    d_rep,
                    set_liked.unwrap_or(0),
                    set_disliked.unwrap_or(0),
                    d_pl,
                    ratio,
                    score_delta,
                    ev.occurred_at,
                    set_liked,
                    set_disliked
                ],
            )
            .map_err(|e| AreError::Storage(format!("interaction upsert failed: {}", e)))?;
        }

        tx.commit().map_err(|e| AreError::Storage(e.to_string()))?;
        Ok(true)
    }

    pub fn get_interaction(
        &self,
        user_id: &str,
        song_id: &str,
    ) -> AreResult<Option<UserSongInteractionRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AreError::Storage("SQLite mutex poisoned".into()))?;
        conn.query_row(
            "SELECT user_id, song_id, play_count, complete_count, skip_count, replay_count,
                    liked, disliked, playlist_add_count, max_completion_ratio, implicit_score,
                    first_interacted_at, last_interacted_at
             FROM user_song_interactions WHERE user_id = ?1 AND song_id = ?2",
            params![user_id, song_id],
            |row| {
                Ok(UserSongInteractionRecord {
                    user_id: row.get(0)?,
                    song_id: row.get(1)?,
                    play_count: row.get(2)?,
                    complete_count: row.get(3)?,
                    skip_count: row.get(4)?,
                    replay_count: row.get(5)?,
                    liked: row.get::<_, i32>(6)? != 0,
                    disliked: row.get::<_, i32>(7)? != 0,
                    playlist_add_count: row.get(8)?,
                    max_completion_ratio: row.get(9)?,
                    implicit_score: row.get(10)?,
                    first_interacted_at: row.get(11)?,
                    last_interacted_at: row.get(12)?,
                })
            },
        )
        .optional()
        .map_err(|e| AreError::Storage(e.to_string()))
    }

    pub fn register_model_version(&self, m: &ModelVersionRecord) -> AreResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| AreError::Storage("SQLite mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO model_versions
             (model_version_id, model_family, semver, stage, metrics_json, artifact_uri,
              min_interactions_gate, trained_at, promoted_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                m.model_version_id,
                m.model_family,
                m.semver,
                m.stage,
                m.metrics_json,
                m.artifact_uri,
                m.min_interactions_gate,
                m.trained_at,
                m.promoted_at
            ],
        )
        .map_err(|e| AreError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn append_recommendation_log(&self, log: &RecommendationLogRecord) -> AreResult<()> {
        let songs_json =
            serde_json::to_string(&log.returned_song_ids).unwrap_or_else(|_| "[]".into());
        let conn = self
            .conn
            .lock()
            .map_err(|_| AreError::Storage("SQLite mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO recommendation_logs
             (request_id, user_id, surface, seed_song_id, model_version_id,
              candidate_count, returned_song_ids_json, latency_ms, fallback_used, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                log.request_id,
                log.user_id,
                log.surface.as_str(),
                log.seed_song_id,
                log.model_version_id,
                log.candidate_count,
                songs_json,
                log.latency_ms,
                if log.fallback_used { 1 } else { 0 },
                log.created_at
            ],
        )
        .map_err(|e| AreError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn table_counts(&self) -> AreResult<HashMap<String, i64>> {
        const TABLES: &[&str] = &[
            "user_profiles",
            "user_preferences",
            "artists",
            "genres",
            "songs",
            "song_artists",
            "song_genres",
            "song_sources",
            "user_events",
            "user_song_interactions",
            "playlists",
            "playlist_songs",
            "model_versions",
            "recommendation_logs",
        ];
        let conn = self
            .conn
            .lock()
            .map_err(|_| AreError::Storage("SQLite mutex poisoned".into()))?;
        let mut counts = HashMap::with_capacity(TABLES.len());
        for tbl in TABLES {
            let sql = format!("SELECT COUNT(*) FROM {}", tbl);
            let cnt: i64 = conn
                .query_row(&sql, [], |r| r.get(0))
                .map_err(|e| AreError::Storage(format!("table count {} failed: {}", tbl, e)))?;
            counts.insert((*tbl).to_string(), cnt);
        }
        Ok(counts)
    }
}

async fn pg_ingest_bundle(pg: &tokio_postgres::Client, bundle: &NormalizedSongBundle) -> AreResult<()> {
    for art in std::iter::once(&bundle.primary_artist).chain(bundle.featured_artists.iter()) {
        pg.execute(
            "INSERT INTO artists (artist_id, canonical_name, normalized_name, is_verified, verified_label, authority_score, country_code)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (normalized_name) DO UPDATE SET
               is_verified = artists.is_verified OR EXCLUDED.is_verified,
               authority_score = GREATEST(artists.authority_score, EXCLUDED.authority_score),
               updated_at = NOW()",
            &[
                &art.artist_id,
                &art.canonical_name,
                &art.normalized_name,
                &art.is_verified,
                &art.verified_label,
                &art.authority_score,
                &art.country_code,
            ],
        )
        .await
        .map_err(|e| AreError::Storage(e.to_string()))?;
    }

    for (genre, _) in &bundle.genres {
        pg.execute(
            "INSERT INTO genres (genre_id, slug, display_name, parent_slug)
             VALUES ($1, $2, $3, $4) ON CONFLICT (slug) DO NOTHING",
            &[&genre.genre_id, &genre.slug, &genre.display_name, &genre.parent_slug],
        )
        .await
        .map_err(|e| AreError::Storage(e.to_string()))?;
    }

    let dur = bundle.song.duration_sec as i32;
    let status_str = bundle.song.eligibility_status.as_str();
    pg.execute(
        "INSERT INTO songs
         (song_id, canonical_title, normalized_title, primary_artist_id, album_title,
          duration_sec, language_code, energy, valence_mood, cover_url,
          eligibility_status, eligibility_reason, popularity_score)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
         ON CONFLICT (song_id) DO UPDATE SET
           eligibility_status = EXCLUDED.eligibility_status,
           eligibility_reason = EXCLUDED.eligibility_reason,
           updated_at = NOW()",
        &[
            &bundle.song.song_id,
            &bundle.song.canonical_title,
            &bundle.song.normalized_title,
            &bundle.song.primary_artist_id,
            &bundle.song.album_title,
            &dur,
            &bundle.song.language_code,
            &bundle.song.energy,
            &bundle.song.valence_mood,
            &bundle.song.cover_url,
            &status_str,
            &bundle.song.eligibility_reason,
            &bundle.song.popularity_score,
        ],
    )
    .await
    .map_err(|e| AreError::Storage(e.to_string()))?;

    pg.execute(
        "INSERT INTO song_sources (source_id, song_id, provider, provider_track_id, is_available, license_status)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (provider, provider_track_id) DO UPDATE SET
           is_available = EXCLUDED.is_available,
           last_verified_at = NOW()",
        &[
            &bundle.source.source_id,
            &bundle.song.song_id,
            &bundle.source.provider,
            &bundle.source.provider_track_id,
            &bundle.source.is_available,
            &bundle.source.license_status,
        ],
    )
    .await
    .map_err(|e| AreError::Storage(e.to_string()))?;

    Ok(())
}

async fn pg_record_event_idempotent(
    pg: &tokio_postgres::Client,
    ev: &UserEventRecord,
) -> AreResult<bool> {
    pg.execute(
        "INSERT INTO user_profiles (user_id) VALUES ($1) ON CONFLICT (user_id) DO NOTHING",
        &[&ev.user_id],
    )
    .await
    .map_err(|e| AreError::Storage(e.to_string()))?;

    // Privacy opt-out: never persist behavioral telemetry for opted-out users
    let opted_out: bool = pg
        .query_one(
            "SELECT privacy_opt_out FROM user_profiles WHERE user_id = $1",
            &[&ev.user_id],
        )
        .await
        .map(|r| r.get(0))
        .map_err(|e| AreError::Storage(e.to_string()))?;
    if opted_out {
        return Ok(false);
    }

    let ev_type = ev.event_type.as_str();
    let plat = ev.source_platform.as_str();
    let rows = pg
        .execute(
            "INSERT INTO user_events
             (event_id, user_id, song_id, session_id, event_type, event_version,
              playback_position_sec, song_duration_sec, source_platform, search_query, occurred_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, TO_TIMESTAMP($11::double precision))
             ON CONFLICT (event_id) DO NOTHING",
            &[
                &ev.event_id,
                &ev.user_id,
                &ev.song_id,
                &ev.session_id,
                &ev_type,
                &ev.event_version,
                &ev.playback_position_sec,
                &ev.song_duration_sec,
                &plat,
                &ev.search_query,
                &(ev.occurred_at as f64),
            ],
        )
        .await
        .map_err(|e| AreError::Storage(e.to_string()))?;

    if rows == 0 {
        return Ok(false);
    }

    let _ = pg
        .execute(
            "UPDATE user_profiles SET total_events = total_events + 1, updated_at = NOW() WHERE user_id = $1",
            &[&ev.user_id],
        )
        .await;

    // Incremental implicit-feedback matrix update (parity with SQLite mode)
    if let Some(ref song_id) = ev.song_id {
        let ratio = if ev.song_duration_sec > 1.0 {
            (ev.playback_position_sec / ev.song_duration_sec).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (d_play, d_comp, d_skip, d_rep, d_pl, score_delta): (i32, i32, i32, i32, i32, f64) =
            match ev.event_type {
                EventType::Play => (1, 0, 0, 0, 0, 1.0),
                EventType::PlaybackProgress => (0, 0, 0, 0, 0, if ratio >= 0.5 { 0.5 } else { 0.1 }),
                EventType::Complete => (0, 1, 0, 0, 0, 2.2),
                EventType::Skip => (0, 0, 1, 0, 0, if ev.playback_position_sec < 20.0 { -1.2 } else { -0.2 }),
                EventType::Replay => (0, 0, 0, 1, 0, 3.0),
                EventType::Like => (0, 0, 0, 0, 0, 4.0),
                EventType::Dislike => (0, 0, 0, 0, 0, -4.5),
                EventType::AddToPlaylist => (0, 0, 0, 0, 1, 3.2),
                EventType::RemoveFromPlaylist => (0, 0, 0, 0, -1, -1.0),
                EventType::Search => (0, 0, 0, 0, 0, 0.0),
            };
        let set_liked: Option<bool> = match ev.event_type {
            EventType::Like => Some(true),
            EventType::Dislike => Some(false),
            _ => None,
        };
        let set_disliked: Option<bool> = match ev.event_type {
            EventType::Dislike => Some(true),
            EventType::Like => Some(false),
            _ => None,
        };
        pg.execute(
            "INSERT INTO user_song_interactions
             (user_id, song_id, play_count, complete_count, skip_count, replay_count, liked, disliked,
              playlist_add_count, max_completion_ratio, implicit_score, first_interacted_at, last_interacted_at)
             VALUES ($1, $2, $3, $4, $5, $6, COALESCE($11, FALSE), COALESCE($12, FALSE), GREATEST(0, $7),
                     $8, $9, TO_TIMESTAMP($10::double precision), TO_TIMESTAMP($10::double precision))
             ON CONFLICT (user_id, song_id) DO UPDATE SET
               play_count = user_song_interactions.play_count + $3,
               complete_count = user_song_interactions.complete_count + $4,
               skip_count = user_song_interactions.skip_count + $5,
               replay_count = user_song_interactions.replay_count + $6,
               liked = COALESCE($11, user_song_interactions.liked),
               disliked = COALESCE($12, user_song_interactions.disliked),
               playlist_add_count = GREATEST(0, user_song_interactions.playlist_add_count + $7),
               max_completion_ratio = GREATEST(user_song_interactions.max_completion_ratio, $8),
               implicit_score = GREATEST(-10.0, LEAST(25.0, user_song_interactions.implicit_score + $9)),
               last_interacted_at = TO_TIMESTAMP($10::double precision)",
            &[
                &ev.user_id,
                song_id,
                &d_play,
                &d_comp,
                &d_skip,
                &d_rep,
                &d_pl,
                &ratio,
                &score_delta,
                &(ev.occurred_at as f64),
                &set_liked,
                &set_disliked,
            ],
        )
        .await
        .map_err(|e| AreError::Storage(format!("interaction upsert failed: {}", e)))?;
    }

    Ok(true)
}

async fn pg_table_counts(pg: &tokio_postgres::Client) -> AreResult<HashMap<String, i64>> {
    const TABLES: &[&str] = &[
        "user_profiles",
        "user_preferences",
        "artists",
        "genres",
        "songs",
        "song_artists",
        "song_genres",
        "song_sources",
        "user_events",
        "user_song_interactions",
        "playlists",
        "playlist_songs",
        "model_versions",
        "recommendation_logs",
    ];
    let mut counts = HashMap::with_capacity(TABLES.len());
    for tbl in TABLES {
        let sql = format!("SELECT COUNT(*) FROM {}", tbl);
        let row = pg
            .query_one(&sql, &[])
            .await
            .map_err(|e| AreError::Storage(e.to_string()))?;
        let cnt: i64 = row.get(0);
        counts.insert((*tbl).to_string(), cnt);
    }
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::are::domain::{RecommendationSurface, SourcePlatform};
    use crate::are::providers::normalize_track_to_bundle;
    use crate::models::TrackMeta;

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

    #[test]
    fn migration_creates_all_14_tables_and_seeds_defaults() {
        let store = SqliteAreStorage::open_in_memory().unwrap();
        let counts = store.table_counts().unwrap();
        assert_eq!(counts.len(), 14);
        assert_eq!(counts["user_profiles"], 1);
        assert_eq!(counts["user_preferences"], 1);
        assert_eq!(counts["model_versions"], 1);
    }

    #[test]
    fn enforces_foreign_keys_idempotent_events_and_sql_injection_safety() {
        let store = SqliteAreStorage::open_in_memory().unwrap();
        let track = sample_track("5e7e_KZINA4", "Nơi Này Có Anh", "Sơn Tùng M-TP");
        let bundle = normalize_track_to_bundle(&track, "ytmusic").unwrap();
        store.ingest_bundle(&bundle).unwrap();

        let fetched = store
            .get_song_by_provider_track("ytmusic", "5e7e_KZINA4")
            .unwrap()
            .expect("song should exist");
        assert_eq!(fetched.canonical_title, "Nơi Này Có Anh");
        assert_eq!(fetched.eligibility_status, EligibilityStatus::Eligible);

        // Foreign key integrity check: referencing a non-existent song_id MUST fail
        let bad_fk_event = UserEventRecord {
            event_id: "evt_bad_fk_0001".into(),
            user_id: DEFAULT_LOCAL_USER_ID.into(),
            song_id: Some("sng_does_not_exist".into()),
            session_id: "ses_001".into(),
            event_type: EventType::Play,
            event_version: 1,
            playback_position_sec: 15.0,
            song_duration_sec: 240.0,
            source_platform: SourcePlatform::Windows,
            search_query: None,
            occurred_at: 1_700_000_000,
        };
        assert!(store.record_event_idempotent(&bad_fk_event).is_err());

        // Idempotent event ingestion: first insert returns true, duplicate returns false without double-counting
        let valid_play = UserEventRecord {
            event_id: "evt_play_00001".into(),
            user_id: DEFAULT_LOCAL_USER_ID.into(),
            song_id: Some(fetched.song_id.clone()),
            session_id: "ses_001".into(),
            event_type: EventType::Play,
            event_version: 1,
            playback_position_sec: 0.0,
            song_duration_sec: 240.0,
            source_platform: SourcePlatform::Windows,
            search_query: None,
            occurred_at: 1_700_000_010,
        };
        assert!(store.record_event_idempotent(&valid_play).unwrap());
        assert!(!store.record_event_idempotent(&valid_play).unwrap());

        let like_ev = UserEventRecord {
            event_id: "evt_like_00002".into(),
            song_id: Some(fetched.song_id.clone()),
            event_type: EventType::Like,
            occurred_at: 1_700_000_020,
            ..valid_play.clone()
        };
        assert!(store.record_event_idempotent(&like_ev).unwrap());

        let inter = store
            .get_interaction(DEFAULT_LOCAL_USER_ID, &fetched.song_id)
            .unwrap()
            .unwrap();
        assert_eq!(inter.play_count, 1);
        assert!(inter.liked);
        assert!((inter.implicit_score - 5.0).abs() < 1e-5);

        // SQL injection attempt inside search_query is parameterized safely as literal data
        let sqli_search = UserEventRecord {
            event_id: "evt_search_sqli".into(),
            user_id: DEFAULT_LOCAL_USER_ID.into(),
            song_id: None,
            session_id: "ses_001".into(),
            event_type: EventType::Search,
            event_version: 1,
            playback_position_sec: 0.0,
            song_duration_sec: 0.0,
            source_platform: SourcePlatform::Windows,
            search_query: Some("'; DROP TABLE songs; --".into()),
            occurred_at: 1_700_000_030,
        };
        assert!(store.record_event_idempotent(&sqli_search).unwrap());
        assert_eq!(store.table_counts().unwrap()["songs"], 1);

        // Recommendation log & preference validation check
        store
            .append_recommendation_log(&RecommendationLogRecord {
                request_id: "req_test_001".into(),
                user_id: DEFAULT_LOCAL_USER_ID.into(),
                surface: RecommendationSurface::ForYou,
                seed_song_id: Some(fetched.song_id),
                model_version_id: Some("mdl_hybrid_weighted_1_0_0".into()),
                candidate_count: 25,
                returned_song_ids: vec!["s1".into(), "s2".into()],
                latency_ms: 8,
                fallback_used: false,
                created_at: 1_700_000_040,
            })
            .unwrap();
        assert_eq!(store.table_counts().unwrap()["recommendation_logs"], 1);
    }
}
