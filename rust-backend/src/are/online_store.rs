//! Opus 5.5 — Online Query Layer over `DualModeAreStorage`.
//!
//! Provides the read/write primitives needed by Event Collection (A), Taste Profile (B),
//! Feature Engineering (D), Content-Based Retrieval (E), and the `/v1/*` API (J) in BOTH
//! runtime modes:
//! - Enterprise: PostgreSQL 16 (+ `pgvector` `<=>` cosine search when the extension is enabled).
//! - Desktop Standalone: bundled SQLite WAL.
//!
//! Security: every statement is parameterized (`?N` / `$N`) — zero string-built SQL with user data.

use crate::are::domain::{
    unix_now_sec, AreError, AreResult, CanonicalSong, EligibilityStatus, RecommendationLogRecord,
    UserPreferencesRecord, UserProfileRecord, UserSongInteractionRecord, DEFAULT_EMBEDDING_DIM,
};
use crate::are::storage::DualModeAreStorage;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A canonical song joined with its primary artist, featured artists, genres and best provider source.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SongWithRelations {
    pub song: CanonicalSong,
    pub primary_artist_name: String,
    pub primary_artist_verified: bool,
    pub primary_artist_authority: f64,
    pub featured_artist_ids: Vec<String>,
    pub featured_artist_names: Vec<String>,
    /// `(genre_slug, confidence)`
    pub genres: Vec<(String, f64)>,
    pub provider: String,
    pub provider_track_id: String,
    pub is_available: bool,
}

impl SongWithRelations {
    pub fn genre_slugs(&self) -> Vec<String> {
        self.genres.iter().map(|(s, _)| s.clone()).collect()
    }
}

fn pg_err(e: tokio_postgres::Error) -> AreError {
    AreError::Storage(e.to_string())
}

fn sql_err(e: rusqlite::Error) -> AreError {
    AreError::Storage(e.to_string())
}

pub fn vector_literal(v: &[f32]) -> String {
    let mut s = String::with_capacity(v.len() * 10 + 2);
    s.push('[');
    for (i, x) in v.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!("{:.6}", x));
    }
    s.push(']');
    s
}

// ---------------------------------------------------------------------------------------------
// SQLite helpers
// ---------------------------------------------------------------------------------------------

fn sqlite_load_songs(
    conn: &Connection,
    filter_song_id: Option<&str>,
    limit: i64,
) -> AreResult<Vec<SongWithRelations>> {
    let mut stmt = conn
        .prepare(
            "SELECT s.song_id, s.canonical_title, s.normalized_title, s.primary_artist_id, s.album_title,
                    s.duration_sec, s.language_code, s.release_year, s.tempo_bpm, s.energy, s.valence_mood,
                    s.cover_url, s.eligibility_status, s.eligibility_reason, s.popularity_score, s.embedding_json,
                    a.canonical_name, a.is_verified, a.authority_score,
                    COALESCE((SELECT ss.provider FROM song_sources ss WHERE ss.song_id = s.song_id
                              ORDER BY ss.is_available DESC, ss.last_verified_at DESC LIMIT 1), ''),
                    COALESCE((SELECT ss.provider_track_id FROM song_sources ss WHERE ss.song_id = s.song_id
                              ORDER BY ss.is_available DESC, ss.last_verified_at DESC LIMIT 1), ''),
                    COALESCE((SELECT MAX(ss.is_available) FROM song_sources ss WHERE ss.song_id = s.song_id), 0)
             FROM songs s
             JOIN artists a ON a.artist_id = s.primary_artist_id
             WHERE (?1 IS NULL OR s.song_id = ?1)
             ORDER BY s.updated_at DESC
             LIMIT ?2",
        )
        .map_err(sql_err)?;

    let rows = stmt
        .query_map(params![filter_song_id, limit], |row| {
            let status: String = row.get(12)?;
            let emb: String = row.get(15)?;
            Ok(SongWithRelations {
                song: CanonicalSong {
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
                    eligibility_status: EligibilityStatus::from_db(&status),
                    eligibility_reason: row.get(13)?,
                    popularity_score: row.get(14)?,
                    embedding: serde_json::from_str(&emb).unwrap_or_default(),
                },
                primary_artist_name: row.get(16)?,
                primary_artist_verified: row.get::<_, i32>(17)? != 0,
                primary_artist_authority: row.get(18)?,
                featured_artist_ids: Vec::new(),
                featured_artist_names: Vec::new(),
                genres: Vec::new(),
                provider: row.get(19)?,
                provider_track_id: row.get(20)?,
                is_available: row.get::<_, i64>(21)? != 0,
            })
        })
        .map_err(sql_err)?;

    let mut songs: Vec<SongWithRelations> = Vec::new();
    for r in rows {
        songs.push(r.map_err(sql_err)?);
    }
    if songs.is_empty() {
        return Ok(songs);
    }

    let idx: HashMap<String, usize> = songs
        .iter()
        .enumerate()
        .map(|(i, s)| (s.song.song_id.clone(), i))
        .collect();

    let mut gstmt = conn
        .prepare(
            "SELECT sg.song_id, g.slug, sg.confidence FROM song_genres sg
             JOIN genres g ON g.genre_id = sg.genre_id
             WHERE (?1 IS NULL OR sg.song_id = ?1)",
        )
        .map_err(sql_err)?;
    let grows = gstmt
        .query_map(params![filter_song_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?))
        })
        .map_err(sql_err)?;
    for g in grows {
        let (sid, slug, conf) = g.map_err(sql_err)?;
        if let Some(&i) = idx.get(&sid) {
            songs[i].genres.push((slug, conf));
        }
    }

    let mut fstmt = conn
        .prepare(
            "SELECT sa.song_id, sa.artist_id, a.canonical_name FROM song_artists sa
             JOIN artists a ON a.artist_id = sa.artist_id
             WHERE sa.role = 'featured' AND (?1 IS NULL OR sa.song_id = ?1)
             ORDER BY sa.billing_order ASC",
        )
        .map_err(sql_err)?;
    let frows = fstmt
        .query_map(params![filter_song_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })
        .map_err(sql_err)?;
    for f in frows {
        let (sid, aid, name) = f.map_err(sql_err)?;
        if let Some(&i) = idx.get(&sid) {
            songs[i].featured_artist_ids.push(aid);
            songs[i].featured_artist_names.push(name);
        }
    }

    Ok(songs)
}

fn sqlite_save_profile(conn: &Connection, p: &UserProfileRecord) -> AreResult<()> {
    conn.execute(
        "UPDATE user_profiles SET preferred_languages = ?2, taste_embedding_json = ?3,
                top_artist_weights_json = ?4, top_genre_weights_json = ?5, updated_at = ?6
         WHERE user_id = ?1",
        params![
            p.user_id,
            serde_json::to_string(&p.preferred_languages).unwrap_or_else(|_| "[]".into()),
            serde_json::to_string(&p.taste_embedding).unwrap_or_else(|_| "[]".into()),
            serde_json::to_string(&p.top_artist_weights).unwrap_or_else(|_| "{}".into()),
            serde_json::to_string(&p.top_genre_weights).unwrap_or_else(|_| "{}".into()),
            p.updated_at
        ],
    )
    .map_err(sql_err)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// PostgreSQL helpers
// ---------------------------------------------------------------------------------------------

const PG_SONG_SELECT: &str = "SELECT s.song_id, s.canonical_title, s.normalized_title, s.primary_artist_id, s.album_title,
        s.duration_sec, s.language_code, s.release_year, s.tempo_bpm, s.energy, s.valence_mood,
        s.cover_url, s.eligibility_status, s.eligibility_reason, s.popularity_score, s.embedding_json::text,
        a.canonical_name, a.is_verified, a.authority_score,
        COALESCE(src.provider, ''), COALESCE(src.provider_track_id, ''), COALESCE(src.is_available, FALSE)
 FROM songs s
 JOIN artists a ON a.artist_id = s.primary_artist_id
 LEFT JOIN LATERAL (
     SELECT ss.provider, ss.provider_track_id, ss.is_available FROM song_sources ss
     WHERE ss.song_id = s.song_id ORDER BY ss.is_available DESC, ss.last_verified_at DESC LIMIT 1
 ) src ON TRUE";

fn pg_row_to_song(row: &tokio_postgres::Row) -> SongWithRelations {
    let status: String = row.get(12);
    let emb: String = row.get(15);
    let dur: i32 = row.get(5);
    SongWithRelations {
        song: CanonicalSong {
            song_id: row.get(0),
            canonical_title: row.get(1),
            normalized_title: row.get(2),
            primary_artist_id: row.get(3),
            album_title: row.get(4),
            duration_sec: dur.max(0) as u32,
            language_code: row.get(6),
            release_year: row.get(7),
            tempo_bpm: row.get(8),
            energy: row.get(9),
            valence_mood: row.get(10),
            cover_url: row.get(11),
            eligibility_status: EligibilityStatus::from_db(&status),
            eligibility_reason: row.get(13),
            popularity_score: row.get(14),
            embedding: serde_json::from_str(&emb).unwrap_or_default(),
        },
        primary_artist_name: row.get(16),
        primary_artist_verified: row.get(17),
        primary_artist_authority: row.get(18),
        featured_artist_ids: Vec::new(),
        featured_artist_names: Vec::new(),
        genres: Vec::new(),
        provider: row.get(19),
        provider_track_id: row.get(20),
        is_available: row.get(21),
    }
}

async fn pg_attach_relations(
    pg: &tokio_postgres::Client,
    songs: &mut [SongWithRelations],
) -> AreResult<()> {
    if songs.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = songs.iter().map(|s| s.song.song_id.clone()).collect();
    let idx: HashMap<String, usize> = ids.iter().enumerate().map(|(i, s)| (s.clone(), i)).collect();

    let grows = pg
        .query(
            "SELECT sg.song_id, g.slug, sg.confidence FROM song_genres sg
             JOIN genres g ON g.genre_id = sg.genre_id WHERE sg.song_id = ANY($1)",
            &[&ids],
        )
        .await
        .map_err(pg_err)?;
    for r in grows {
        let sid: String = r.get(0);
        if let Some(&i) = idx.get(&sid) {
            songs[i].genres.push((r.get(1), r.get(2)));
        }
    }

    let frows = pg
        .query(
            "SELECT sa.song_id, sa.artist_id, a.canonical_name FROM song_artists sa
             JOIN artists a ON a.artist_id = sa.artist_id
             WHERE sa.role = 'featured' AND sa.song_id = ANY($1) ORDER BY sa.billing_order ASC",
            &[&ids],
        )
        .await
        .map_err(pg_err)?;
    for r in frows {
        let sid: String = r.get(0);
        if let Some(&i) = idx.get(&sid) {
            songs[i].featured_artist_ids.push(r.get(1));
            songs[i].featured_artist_names.push(r.get(2));
        }
    }
    Ok(())
}

async fn pg_load_profile(
    pg: &tokio_postgres::Client,
    user_id: &str,
) -> AreResult<UserProfileRecord> {
    pg.execute(
        "INSERT INTO user_profiles (user_id) VALUES ($1) ON CONFLICT (user_id) DO NOTHING",
        &[&user_id],
    )
    .await
    .map_err(pg_err)?;
    pg.execute(
        "INSERT INTO user_preferences (user_id) VALUES ($1) ON CONFLICT (user_id) DO NOTHING",
        &[&user_id],
    )
    .await
    .map_err(pg_err)?;
    let row = pg
        .query_one(
            "SELECT user_id, display_name, preferred_languages::text, taste_embedding_json::text,
                    top_artist_weights_json::text, top_genre_weights_json::text, total_events,
                    privacy_opt_out, EXTRACT(EPOCH FROM created_at)::bigint, EXTRACT(EPOCH FROM updated_at)::bigint
             FROM user_profiles WHERE user_id = $1",
            &[&user_id],
        )
        .await
        .map_err(pg_err)?;
    let langs: String = row.get(2);
    let emb: String = row.get(3);
    let art: String = row.get(4);
    let gen: String = row.get(5);
    Ok(UserProfileRecord {
        user_id: row.get(0),
        display_name: row.get(1),
        preferred_languages: serde_json::from_str(&langs).unwrap_or_default(),
        taste_embedding: serde_json::from_str(&emb).unwrap_or_default(),
        top_artist_weights: serde_json::from_str(&art).unwrap_or_default(),
        top_genre_weights: serde_json::from_str(&gen).unwrap_or_default(),
        total_events: row.get(6),
        privacy_opt_out: row.get(7),
        created_at: row.get(8),
        updated_at: row.get(9),
    })
}

// ---------------------------------------------------------------------------------------------
// Public async API (dual-mode)
// ---------------------------------------------------------------------------------------------

impl DualModeAreStorage {
    pub fn pgvector_available(&self) -> bool {
        matches!(
            self,
            Self::Postgres {
                pgvector_enabled: true,
                ..
            }
        )
    }

    pub async fn get_or_create_user_profile(&self, user_id: &str) -> AreResult<UserProfileRecord> {
        match self {
            Self::Sqlite(s) => {
                s.ensure_user(user_id)?;
                s.get_user_profile(user_id)?
                    .ok_or_else(|| AreError::NotFound(format!("profile {}", user_id)))
            }
            Self::Postgres { pg, .. } => pg_load_profile(pg, user_id).await,
        }
    }

    pub async fn save_user_profile_taste(&self, p: &UserProfileRecord) -> AreResult<()> {
        match self {
            Self::Sqlite(s) => s.with_conn(|c| sqlite_save_profile(c, p)),
            Self::Postgres {
                pg,
                pgvector_enabled,
            } => {
                let langs = serde_json::to_string(&p.preferred_languages).unwrap_or_else(|_| "[]".into());
                let emb = serde_json::to_string(&p.taste_embedding).unwrap_or_else(|_| "[]".into());
                let art = serde_json::to_string(&p.top_artist_weights).unwrap_or_else(|_| "{}".into());
                let gen = serde_json::to_string(&p.top_genre_weights).unwrap_or_else(|_| "{}".into());
                pg.execute(
                    "UPDATE user_profiles SET preferred_languages = $2::text::jsonb,
                            taste_embedding_json = $3::text::jsonb, top_artist_weights_json = $4::text::jsonb,
                            top_genre_weights_json = $5::text::jsonb, updated_at = NOW()
                     WHERE user_id = $1",
                    &[&p.user_id, &langs, &emb, &art, &gen],
                )
                .await
                .map_err(pg_err)?;
                if *pgvector_enabled && p.taste_embedding.len() == DEFAULT_EMBEDDING_DIM {
                    let lit = vector_literal(&p.taste_embedding);
                    let _ = pg
                        .execute(
                            "UPDATE user_profiles SET taste_embedding = $2::text::vector WHERE user_id = $1",
                            &[&p.user_id, &lit],
                        )
                        .await;
                }
                Ok(())
            }
        }
    }

    pub async fn get_user_preferences(&self, user_id: &str) -> AreResult<UserPreferencesRecord> {
        match self {
            Self::Sqlite(s) => s.get_user_preferences(user_id),
            Self::Postgres { pg, .. } => {
                pg_load_profile(pg, user_id).await?;
                let row = pg
                    .query_one(
                        "SELECT user_id, allow_explicit, allow_covers, allow_remixes, discovery_ratio,
                                max_same_artist_in_batch, preferred_genres_json::text, excluded_artist_ids_json::text,
                                excluded_song_ids_json::text, EXTRACT(EPOCH FROM updated_at)::bigint
                         FROM user_preferences WHERE user_id = $1",
                        &[&user_id],
                    )
                    .await
                    .map_err(pg_err)?;
                let g: String = row.get(6);
                let ea: String = row.get(7);
                let es: String = row.get(8);
                Ok(UserPreferencesRecord {
                    user_id: row.get(0),
                    allow_explicit: row.get(1),
                    allow_covers: row.get(2),
                    allow_remixes: row.get(3),
                    discovery_ratio: row.get(4),
                    max_same_artist_in_batch: row.get(5),
                    preferred_genres: serde_json::from_str(&g).unwrap_or_default(),
                    excluded_artist_ids: serde_json::from_str(&ea).unwrap_or_default(),
                    excluded_song_ids: serde_json::from_str(&es).unwrap_or_default(),
                    updated_at: row.get(9),
                })
            }
        }
    }

    pub async fn upsert_user_preferences(&self, prefs: &UserPreferencesRecord) -> AreResult<()> {
        prefs.validate()?;
        match self {
            Self::Sqlite(s) => s.upsert_user_preferences(prefs),
            Self::Postgres { pg, .. } => {
                pg_load_profile(pg, &prefs.user_id).await?;
                let g = serde_json::to_string(&prefs.preferred_genres).unwrap_or_else(|_| "[]".into());
                let ea = serde_json::to_string(&prefs.excluded_artist_ids).unwrap_or_else(|_| "[]".into());
                let es = serde_json::to_string(&prefs.excluded_song_ids).unwrap_or_else(|_| "[]".into());
                pg.execute(
                    "UPDATE user_preferences SET allow_explicit = $2, allow_covers = $3, allow_remixes = $4,
                            discovery_ratio = $5, max_same_artist_in_batch = $6,
                            preferred_genres_json = $7::text::jsonb, excluded_artist_ids_json = $8::text::jsonb,
                            excluded_song_ids_json = $9::text::jsonb, updated_at = NOW()
                     WHERE user_id = $1",
                    &[
                        &prefs.user_id,
                        &prefs.allow_explicit,
                        &prefs.allow_covers,
                        &prefs.allow_remixes,
                        &prefs.discovery_ratio,
                        &prefs.max_same_artist_in_batch,
                        &g,
                        &ea,
                        &es,
                    ],
                )
                .await
                .map_err(pg_err)?;
                Ok(())
            }
        }
    }

    /// Sets privacy opt-out. When `purge_history` is true, deletes all behavioral telemetry
    /// (`user_events`, `user_song_interactions`, `recommendation_logs`) and resets learned taste.
    pub async fn set_privacy_opt_out(
        &self,
        user_id: &str,
        opt_out: bool,
        purge_history: bool,
    ) -> AreResult<()> {
        match self {
            Self::Sqlite(s) => {
                s.ensure_user(user_id)?;
                s.with_conn(|c| {
                    let tx = c.transaction().map_err(sql_err)?;
                    tx.execute(
                        "UPDATE user_profiles SET privacy_opt_out = ?2, updated_at = ?3 WHERE user_id = ?1",
                        params![user_id, if opt_out { 1 } else { 0 }, unix_now_sec()],
                    )
                    .map_err(sql_err)?;
                    if purge_history {
                        tx.execute("DELETE FROM user_events WHERE user_id = ?1", params![user_id])
                            .map_err(sql_err)?;
                        tx.execute(
                            "DELETE FROM user_song_interactions WHERE user_id = ?1",
                            params![user_id],
                        )
                        .map_err(sql_err)?;
                        tx.execute(
                            "DELETE FROM recommendation_logs WHERE user_id = ?1",
                            params![user_id],
                        )
                        .map_err(sql_err)?;
                        tx.execute(
                            "UPDATE user_profiles SET taste_embedding_json = '[]', top_artist_weights_json = '{}',
                                    top_genre_weights_json = '{}', total_events = 0 WHERE user_id = ?1",
                            params![user_id],
                        )
                        .map_err(sql_err)?;
                    }
                    tx.commit().map_err(sql_err)
                })
            }
            Self::Postgres { pg, .. } => {
                pg_load_profile(pg, user_id).await?;
                pg.execute(
                    "UPDATE user_profiles SET privacy_opt_out = $2, updated_at = NOW() WHERE user_id = $1",
                    &[&user_id, &opt_out],
                )
                .await
                .map_err(pg_err)?;
                if purge_history {
                    for sql in [
                        "DELETE FROM user_events WHERE user_id = $1",
                        "DELETE FROM user_song_interactions WHERE user_id = $1",
                        "DELETE FROM recommendation_logs WHERE user_id = $1",
                        "UPDATE user_profiles SET taste_embedding_json = '[]'::jsonb, top_artist_weights_json = '{}'::jsonb,
                                top_genre_weights_json = '{}'::jsonb, total_events = 0 WHERE user_id = $1",
                    ] {
                        pg.execute(sql, &[&user_id]).await.map_err(pg_err)?;
                    }
                }
                Ok(())
            }
        }
    }

    /// Loads catalog songs with full relations (most recently updated first).
    pub async fn load_songs_with_relations(&self, limit: i64) -> AreResult<Vec<SongWithRelations>> {
        let limit = limit.clamp(1, 200_000);
        match self {
            Self::Sqlite(s) => s.with_conn(|c| sqlite_load_songs(c, None, limit)),
            Self::Postgres { pg, .. } => {
                let sql = format!("{} ORDER BY s.updated_at DESC LIMIT $1", PG_SONG_SELECT);
                let rows = pg.query(sql.as_str(), &[&limit]).await.map_err(pg_err)?;
                let mut songs: Vec<SongWithRelations> = rows.iter().map(pg_row_to_song).collect();
                pg_attach_relations(pg, &mut songs).await?;
                Ok(songs)
            }
        }
    }

    pub async fn load_song_with_relations(&self, song_id: &str) -> AreResult<Option<SongWithRelations>> {
        match self {
            Self::Sqlite(s) => Ok(s
                .with_conn(|c| sqlite_load_songs(c, Some(song_id), 1))?
                .into_iter()
                .next()),
            Self::Postgres { pg, .. } => {
                let sql = format!("{} WHERE s.song_id = $1", PG_SONG_SELECT);
                let rows = pg.query(sql.as_str(), &[&song_id]).await.map_err(pg_err)?;
                let mut songs: Vec<SongWithRelations> = rows.iter().map(pg_row_to_song).collect();
                pg_attach_relations(pg, &mut songs).await?;
                Ok(songs.into_iter().next())
            }
        }
    }

    pub async fn resolve_song_id_by_provider(
        &self,
        provider: &str,
        provider_track_id: &str,
    ) -> AreResult<Option<String>> {
        match self {
            Self::Sqlite(s) => s.with_conn(|c| {
                c.query_row(
                    "SELECT song_id FROM song_sources WHERE provider = ?1 AND provider_track_id = ?2",
                    params![provider, provider_track_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(sql_err)
            }),
            Self::Postgres { pg, .. } => Ok(pg
                .query_opt(
                    "SELECT song_id FROM song_sources WHERE provider = $1 AND provider_track_id = $2",
                    &[&provider, &provider_track_id],
                )
                .await
                .map_err(pg_err)?
                .map(|r| r.get(0))),
        }
    }

    pub async fn update_song_embedding(&self, song_id: &str, emb: &[f32]) -> AreResult<()> {
        if emb.len() != DEFAULT_EMBEDDING_DIM {
            return Err(AreError::Validation("embedding must be 128-d".into()));
        }
        let json = serde_json::to_string(emb).unwrap_or_else(|_| "[]".into());
        match self {
            Self::Sqlite(s) => s.with_conn(|c| {
                c.execute(
                    "UPDATE songs SET embedding_json = ?2, embedding_dim = ?3 WHERE song_id = ?1",
                    params![song_id, json, DEFAULT_EMBEDDING_DIM as i64],
                )
                .map_err(sql_err)?;
                Ok(())
            }),
            Self::Postgres {
                pg,
                pgvector_enabled,
            } => {
                pg.execute(
                    "UPDATE songs SET embedding_json = $2::text::jsonb, embedding_dim = 128 WHERE song_id = $1",
                    &[&song_id, &json],
                )
                .await
                .map_err(pg_err)?;
                if *pgvector_enabled {
                    let lit = vector_literal(emb);
                    pg.execute(
                        "UPDATE songs SET embedding = $2::text::vector WHERE song_id = $1",
                        &[&song_id, &lit],
                    )
                    .await
                    .map_err(pg_err)?;
                }
                Ok(())
            }
        }
    }

    /// Native `pgvector` HNSW cosine retrieval (Enterprise Mode only). Returns `(song_id, cosine_similarity)`.
    pub async fn pgvector_nearest(&self, query: &[f32], k: i64) -> AreResult<Vec<(String, f32)>> {
        match self {
            Self::Postgres {
                pg,
                pgvector_enabled: true,
            } => {
                let lit = vector_literal(query);
                let rows = pg
                    .query(
                        "SELECT song_id, (1 - (embedding <=> $1::text::vector))::float4 AS sim
                         FROM songs WHERE embedding IS NOT NULL
                         ORDER BY embedding <=> $1::text::vector LIMIT $2",
                        &[&lit, &k.clamp(1, 1000)],
                    )
                    .await
                    .map_err(pg_err)?;
                Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
            }
            _ => Err(AreError::Storage("pgvector not available in this mode".into())),
        }
    }

    pub async fn list_user_interactions(
        &self,
        user_id: &str,
        limit: i64,
    ) -> AreResult<Vec<UserSongInteractionRecord>> {
        let limit = limit.clamp(1, 20_000);
        match self {
            Self::Sqlite(s) => s.with_conn(|c| {
                let mut stmt = c
                    .prepare(
                        "SELECT user_id, song_id, play_count, complete_count, skip_count, replay_count,
                                liked, disliked, playlist_add_count, max_completion_ratio, implicit_score,
                                first_interacted_at, last_interacted_at
                         FROM user_song_interactions WHERE user_id = ?1
                         ORDER BY last_interacted_at DESC LIMIT ?2",
                    )
                    .map_err(sql_err)?;
                let rows = stmt
                    .query_map(params![user_id, limit], |row| {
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
                    })
                    .map_err(sql_err)?;
                let mut out = Vec::new();
                for r in rows {
                    out.push(r.map_err(sql_err)?);
                }
                Ok(out)
            }),
            Self::Postgres { pg, .. } => {
                let rows = pg
                    .query(
                        "SELECT user_id, song_id, play_count, complete_count, skip_count, replay_count,
                                liked, disliked, playlist_add_count, max_completion_ratio, implicit_score,
                                EXTRACT(EPOCH FROM first_interacted_at)::bigint, EXTRACT(EPOCH FROM last_interacted_at)::bigint
                         FROM user_song_interactions WHERE user_id = $1
                         ORDER BY last_interacted_at DESC LIMIT $2",
                        &[&user_id, &limit],
                    )
                    .await
                    .map_err(pg_err)?;
                Ok(rows
                    .iter()
                    .map(|row| UserSongInteractionRecord {
                        user_id: row.get(0),
                        song_id: row.get(1),
                        play_count: row.get(2),
                        complete_count: row.get(3),
                        skip_count: row.get(4),
                        replay_count: row.get(5),
                        liked: row.get(6),
                        disliked: row.get(7),
                        playlist_add_count: row.get(8),
                        max_completion_ratio: row.get(9),
                        implicit_score: row.get(10),
                        first_interacted_at: row.get(11),
                        last_interacted_at: row.get(12),
                    })
                    .collect())
            }
        }
    }

    pub async fn artist_names(&self, ids: &[String]) -> AreResult<HashMap<String, (String, bool)>> {
        let mut out = HashMap::new();
        if ids.is_empty() {
            return Ok(out);
        }
        match self {
            Self::Sqlite(s) => s.with_conn(|c| {
                let mut stmt = c
                    .prepare("SELECT canonical_name, is_verified FROM artists WHERE artist_id = ?1")
                    .map_err(sql_err)?;
                for id in ids.iter().take(200) {
                    if let Some((n, v)) = stmt
                        .query_row(params![id], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, i32>(1)? != 0))
                        })
                        .optional()
                        .map_err(sql_err)?
                    {
                        out.insert(id.clone(), (n, v));
                    }
                }
                Ok(out)
            }),
            Self::Postgres { pg, .. } => {
                let list: Vec<String> = ids.iter().take(200).cloned().collect();
                let rows = pg
                    .query(
                        "SELECT artist_id, canonical_name, is_verified FROM artists WHERE artist_id = ANY($1)",
                        &[&list],
                    )
                    .await
                    .map_err(pg_err)?;
                for r in rows {
                    out.insert(r.get(0), (r.get(1), r.get(2)));
                }
                Ok(out)
            }
        }
    }

    pub async fn genre_display_names(&self) -> AreResult<HashMap<String, String>> {
        match self {
            Self::Sqlite(s) => s.with_conn(|c| {
                let mut stmt = c
                    .prepare("SELECT slug, display_name FROM genres")
                    .map_err(sql_err)?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                    .map_err(sql_err)?;
                let mut out = HashMap::new();
                for r in rows {
                    let (a, b) = r.map_err(sql_err)?;
                    out.insert(a, b);
                }
                Ok(out)
            }),
            Self::Postgres { pg, .. } => {
                let rows = pg
                    .query("SELECT slug, display_name FROM genres", &[])
                    .await
                    .map_err(pg_err)?;
                Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
            }
        }
    }

    pub async fn log_recommendation(&self, log: &RecommendationLogRecord) -> AreResult<()> {
        match self {
            Self::Sqlite(s) => s.append_recommendation_log(log),
            Self::Postgres { pg, .. } => {
                let ids = serde_json::to_string(&log.returned_song_ids).unwrap_or_else(|_| "[]".into());
                pg.execute(
                    "INSERT INTO recommendation_logs
                     (request_id, user_id, surface, seed_song_id, model_version_id, candidate_count,
                      returned_song_ids_json, latency_ms, fallback_used)
                     VALUES ($1, $2, $3, $4, $5, $6, $7::text::jsonb, $8, $9)
                     ON CONFLICT (request_id) DO NOTHING",
                    &[
                        &log.request_id,
                        &log.user_id,
                        &log.surface.as_str(),
                        &log.seed_song_id,
                        &log.model_version_id,
                        &log.candidate_count,
                        &ids,
                        &log.latency_ms,
                        &log.fallback_used,
                    ],
                )
                .await
                .map_err(pg_err)?;
                Ok(())
            }
        }
    }

    pub async fn count_user_events(&self, user_id: &str) -> AreResult<i64> {
        match self {
            Self::Sqlite(s) => s.with_conn(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM user_events WHERE user_id = ?1",
                    params![user_id],
                    |r| r.get(0),
                )
                .map_err(sql_err)
            }),
            Self::Postgres { pg, .. } => Ok(pg
                .query_one("SELECT COUNT(*) FROM user_events WHERE user_id = $1", &[&user_id])
                .await
                .map_err(pg_err)?
                .get(0)),
        }
    }

    /// Loads global aggregated interaction rows across users for online `CollabIndex` (`collab.rs`).
    pub async fn list_all_interactions(
        &self,
        limit: i64,
    ) -> AreResult<Vec<UserSongInteractionRecord>> {
        let limit = limit.clamp(1, 50_000);
        match self {
            Self::Sqlite(s) => s.with_conn(|c| {
                let mut stmt = c
                    .prepare(
                        "SELECT user_id, song_id, play_count, complete_count, skip_count, replay_count,
                                liked, disliked, playlist_add_count, max_completion_ratio, implicit_score,
                                first_interacted_at, last_interacted_at
                         FROM user_song_interactions
                         ORDER BY last_interacted_at DESC LIMIT ?1",
                    )
                    .map_err(sql_err)?;
                let rows = stmt
                    .query_map(params![limit], |row| {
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
                    })
                    .map_err(sql_err)?;
                let mut out = Vec::new();
                for r in rows {
                    out.push(r.map_err(sql_err)?);
                }
                Ok(out)
            }),
            Self::Postgres { pg, .. } => {
                let rows = pg
                    .query(
                        "SELECT user_id, song_id, play_count, complete_count, skip_count, replay_count,
                                liked, disliked, playlist_add_count, max_completion_ratio, implicit_score,
                                EXTRACT(EPOCH FROM first_interacted_at)::bigint, EXTRACT(EPOCH FROM last_interacted_at)::bigint
                         FROM user_song_interactions
                         ORDER BY last_interacted_at DESC LIMIT $1",
                        &[&limit],
                    )
                    .await
                    .map_err(pg_err)?;
                Ok(rows
                    .iter()
                    .map(|row| UserSongInteractionRecord {
                        user_id: row.get(0),
                        song_id: row.get(1),
                        play_count: row.get(2),
                        complete_count: row.get(3),
                        skip_count: row.get(4),
                        replay_count: row.get(5),
                        liked: row.get(6),
                        disliked: row.get(7),
                        playlist_add_count: row.get(8),
                        max_completion_ratio: row.get(9),
                        implicit_score: row.get(10),
                        first_interacted_at: row.get(11),
                        last_interacted_at: row.get(12),
                    })
                    .collect())
            }
        }
    }

    /// Loads recent `recommendation_logs` across both SQLite and Postgres for `monitoring::summarize_logs`.
    pub async fn list_recent_recommendation_logs(
        &self,
        limit: i64,
    ) -> AreResult<Vec<RecommendationLogRecord>> {
        use crate::are::domain::RecommendationSurface;
        let parse_surf = |s: &str| match s {
            "similar" => RecommendationSurface::Similar,
            "daily_mix" => RecommendationSurface::DailyMix,
            "discover" => RecommendationSurface::Discover,
            "radio" => RecommendationSurface::Radio,
            _ => RecommendationSurface::ForYou,
        };
        let limit = limit.clamp(1, 10_000);
        match self {
            Self::Sqlite(s) => s.with_conn(|c| {
                let mut stmt = c
                    .prepare(
                        "SELECT request_id, user_id, surface, seed_song_id, model_version_id,
                                candidate_count, returned_song_ids_json, latency_ms, fallback_used, created_at
                         FROM recommendation_logs
                         ORDER BY created_at DESC LIMIT ?1",
                    )
                    .map_err(sql_err)?;
                let rows = stmt
                    .query_map(params![limit], |row| {
                        let surf_raw: String = row.get(2)?;
                        let ids_raw: String = row.get(6)?;
                        Ok(RecommendationLogRecord {
                            request_id: row.get(0)?,
                            user_id: row.get(1)?,
                            surface: parse_surf(&surf_raw),
                            seed_song_id: row.get(3)?,
                            model_version_id: row.get(4)?,
                            candidate_count: row.get(5)?,
                            returned_song_ids: serde_json::from_str(&ids_raw).unwrap_or_default(),
                            latency_ms: row.get(7)?,
                            fallback_used: row.get::<_, i32>(8)? != 0,
                            created_at: row.get(9)?,
                        })
                    })
                    .map_err(sql_err)?;
                let mut out = Vec::new();
                for r in rows {
                    out.push(r.map_err(sql_err)?);
                }
                Ok(out)
            }),
            Self::Postgres { pg, .. } => {
                let rows = pg
                    .query(
                        "SELECT request_id, user_id, surface, seed_song_id, model_version_id,
                                candidate_count, returned_song_ids_json::text, latency_ms, fallback_used,
                                EXTRACT(EPOCH FROM created_at)::bigint
                         FROM recommendation_logs
                         ORDER BY created_at DESC LIMIT $1",
                        &[&limit],
                    )
                    .await
                    .map_err(pg_err)?;
                Ok(rows
                    .iter()
                    .map(|row| {
                        let surf_raw: String = row.get(2);
                        let ids_raw: String = row.get(6);
                        RecommendationLogRecord {
                            request_id: row.get(0),
                            user_id: row.get(1),
                            surface: parse_surf(&surf_raw),
                            seed_song_id: row.get(3),
                            model_version_id: row.get(4),
                            candidate_count: row.get(5),
                            returned_song_ids: serde_json::from_str(&ids_raw).unwrap_or_default(),
                            latency_ms: row.get(7),
                            fallback_used: row.get(8),
                            created_at: row.get(9),
                        }
                    })
                    .collect())
            }
        }
    }
}
