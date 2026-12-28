-- =============================================================================
-- AuraWave Recommendation Engine (ARE) — Embedded SQLite Relational Schema
-- Migration: 0001_are_core_schema.sql
-- 1:1 relational mirror of PostgreSQL 16 schema for zero-daemon Desktop Standalone
-- mode (`AuraWave.exe`) and fast local relational & constraint integration tests.
-- =============================================================================

CREATE TABLE IF NOT EXISTS are_schema_migrations (
    version         TEXT PRIMARY KEY,
    checksum_sha256 TEXT NOT NULL,
    applied_at      INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS user_profiles (
    user_id                 TEXT PRIMARY KEY,
    display_name            TEXT NOT NULL DEFAULT 'AuraWave Listener',
    preferred_languages     TEXT NOT NULL DEFAULT '["vi","en"]',
    taste_embedding_json    TEXT NOT NULL DEFAULT '[]',
    top_artist_weights_json TEXT NOT NULL DEFAULT '{}',
    top_genre_weights_json  TEXT NOT NULL DEFAULT '{}',
    total_events            INTEGER NOT NULL DEFAULT 0 CHECK (total_events >= 0),
    privacy_opt_out         INTEGER NOT NULL DEFAULT 0 CHECK (privacy_opt_out IN (0, 1)),
    created_at              INTEGER NOT NULL,
    updated_at              INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS user_preferences (
    user_id                  TEXT PRIMARY KEY REFERENCES user_profiles(user_id) ON DELETE CASCADE,
    allow_explicit           INTEGER NOT NULL DEFAULT 1 CHECK (allow_explicit IN (0, 1)),
    allow_covers             INTEGER NOT NULL DEFAULT 0 CHECK (allow_covers IN (0, 1)),
    allow_remixes            INTEGER NOT NULL DEFAULT 0 CHECK (allow_remixes IN (0, 1)),
    discovery_ratio          REAL NOT NULL DEFAULT 0.35 CHECK (discovery_ratio >= 0.0 AND discovery_ratio <= 1.0),
    max_same_artist_in_batch INTEGER NOT NULL DEFAULT 2 CHECK (max_same_artist_in_batch >= 1 AND max_same_artist_in_batch <= 10),
    preferred_genres_json    TEXT NOT NULL DEFAULT '[]',
    excluded_artist_ids_json TEXT NOT NULL DEFAULT '[]',
    excluded_song_ids_json   TEXT NOT NULL DEFAULT '[]',
    updated_at               INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS artists (
    artist_id               TEXT PRIMARY KEY,
    canonical_name          TEXT NOT NULL,
    normalized_name         TEXT NOT NULL UNIQUE,
    is_verified             INTEGER NOT NULL DEFAULT 0 CHECK (is_verified IN (0, 1)),
    verified_label          TEXT,
    authority_score         REAL NOT NULL DEFAULT 0.0 CHECK (authority_score >= 0.0 AND authority_score <= 1.0),
    country_code            TEXT,
    created_at              INTEGER NOT NULL,
    updated_at              INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_artists_verified ON artists(is_verified);

CREATE TABLE IF NOT EXISTS genres (
    genre_id                TEXT PRIMARY KEY,
    slug                    TEXT NOT NULL UNIQUE,
    display_name            TEXT NOT NULL,
    parent_slug             TEXT,
    created_at              INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS songs (
    song_id                 TEXT PRIMARY KEY,
    canonical_title         TEXT NOT NULL,
    normalized_title        TEXT NOT NULL,
    primary_artist_id       TEXT NOT NULL REFERENCES artists(artist_id) ON DELETE RESTRICT,
    album_title             TEXT NOT NULL DEFAULT '',
    duration_sec            INTEGER NOT NULL DEFAULT 0 CHECK (duration_sec >= 0 AND duration_sec <= 14400),
    language_code           TEXT NOT NULL DEFAULT 'und',
    release_year            INTEGER CHECK (release_year IS NULL OR (release_year >= 1900 AND release_year <= 2100)),
    tempo_bpm               REAL CHECK (tempo_bpm IS NULL OR (tempo_bpm > 0.0 AND tempo_bpm <= 320.0)),
    energy                  REAL NOT NULL DEFAULT 0.5 CHECK (energy >= 0.0 AND energy <= 1.0),
    valence_mood            TEXT NOT NULL DEFAULT 'balanced',
    cover_url               TEXT NOT NULL DEFAULT '',
    eligibility_status      TEXT NOT NULL DEFAULT 'unknown'
                            CHECK (eligibility_status IN ('eligible', 'restricted', 'hidden', 'unknown')),
    eligibility_reason      TEXT,
    popularity_score        REAL NOT NULL DEFAULT 0.0 CHECK (popularity_score >= 0.0),
    embedding_dim           INTEGER NOT NULL DEFAULT 128 CHECK (embedding_dim > 0),
    embedding_json          TEXT NOT NULL DEFAULT '[]',
    created_at              INTEGER NOT NULL,
    updated_at              INTEGER NOT NULL,
    UNIQUE (normalized_title, primary_artist_id)
);

CREATE INDEX IF NOT EXISTS idx_songs_primary_artist ON songs(primary_artist_id);
CREATE INDEX IF NOT EXISTS idx_songs_eligibility ON songs(eligibility_status);
CREATE INDEX IF NOT EXISTS idx_songs_language ON songs(language_code);

CREATE TABLE IF NOT EXISTS song_artists (
    song_id                 TEXT NOT NULL REFERENCES songs(song_id) ON DELETE CASCADE,
    artist_id               TEXT NOT NULL REFERENCES artists(artist_id) ON DELETE CASCADE,
    role                    TEXT NOT NULL DEFAULT 'primary'
                            CHECK (role IN ('primary', 'featured', 'composer', 'producer')),
    billing_order           INTEGER NOT NULL DEFAULT 0 CHECK (billing_order >= 0),
    PRIMARY KEY (song_id, artist_id, role)
);

CREATE INDEX IF NOT EXISTS idx_song_artists_artist ON song_artists(artist_id);

CREATE TABLE IF NOT EXISTS song_genres (
    song_id                 TEXT NOT NULL REFERENCES songs(song_id) ON DELETE CASCADE,
    genre_id                TEXT NOT NULL REFERENCES genres(genre_id) ON DELETE CASCADE,
    confidence              REAL NOT NULL DEFAULT 1.0 CHECK (confidence >= 0.0 AND confidence <= 1.0),
    PRIMARY KEY (song_id, genre_id)
);

CREATE INDEX IF NOT EXISTS idx_song_genres_genre ON song_genres(genre_id);

CREATE TABLE IF NOT EXISTS song_sources (
    source_id               TEXT PRIMARY KEY,
    song_id                 TEXT NOT NULL REFERENCES songs(song_id) ON DELETE CASCADE,
    provider                TEXT NOT NULL
                            CHECK (provider IN ('ytmusic', 'musicbrainz', 'jamendo', 'local')),
    provider_track_id       TEXT NOT NULL,
    territory_codes_json    TEXT NOT NULL DEFAULT '["GLOBAL","VN"]',
    is_available            INTEGER NOT NULL DEFAULT 1 CHECK (is_available IN (0, 1)),
    license_status          TEXT NOT NULL DEFAULT 'provider_stream',
    last_verified_at        INTEGER NOT NULL,
    UNIQUE (provider, provider_track_id)
);

CREATE INDEX IF NOT EXISTS idx_song_sources_song ON song_sources(song_id);

CREATE TABLE IF NOT EXISTS user_events (
    event_id                TEXT PRIMARY KEY,
    user_id                 TEXT NOT NULL REFERENCES user_profiles(user_id) ON DELETE CASCADE,
    song_id                 TEXT REFERENCES songs(song_id) ON DELETE SET NULL,
    session_id              TEXT NOT NULL,
    event_type              TEXT NOT NULL
                            CHECK (event_type IN (
                                'play', 'playback_progress', 'complete', 'skip', 'replay',
                                'like', 'dislike', 'add_to_playlist', 'remove_from_playlist', 'search'
                            )),
    event_version           INTEGER NOT NULL DEFAULT 1 CHECK (event_version >= 1),
    playback_position_sec   REAL NOT NULL DEFAULT 0.0 CHECK (playback_position_sec >= 0.0),
    song_duration_sec       REAL NOT NULL DEFAULT 0.0 CHECK (song_duration_sec >= 0.0),
    source_platform         TEXT NOT NULL
                            CHECK (source_platform IN ('windows', 'android', 'ios_pwa', 'web', 'api')),
    search_query            TEXT,
    context_json            TEXT NOT NULL DEFAULT '{}',
    occurred_at             INTEGER NOT NULL,
    ingested_at             INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_user_events_user_time ON user_events(user_id, occurred_at DESC);
CREATE INDEX IF NOT EXISTS idx_user_events_session ON user_events(session_id, occurred_at ASC);
CREATE INDEX IF NOT EXISTS idx_user_events_song ON user_events(song_id);

CREATE TABLE IF NOT EXISTS user_song_interactions (
    user_id                 TEXT NOT NULL REFERENCES user_profiles(user_id) ON DELETE CASCADE,
    song_id                 TEXT NOT NULL REFERENCES songs(song_id) ON DELETE CASCADE,
    play_count              INTEGER NOT NULL DEFAULT 0 CHECK (play_count >= 0),
    complete_count          INTEGER NOT NULL DEFAULT 0 CHECK (complete_count >= 0),
    skip_count              INTEGER NOT NULL DEFAULT 0 CHECK (skip_count >= 0),
    replay_count            INTEGER NOT NULL DEFAULT 0 CHECK (replay_count >= 0),
    liked                   INTEGER NOT NULL DEFAULT 0 CHECK (liked IN (0, 1)),
    disliked                INTEGER NOT NULL DEFAULT 0 CHECK (disliked IN (0, 1)),
    playlist_add_count      INTEGER NOT NULL DEFAULT 0 CHECK (playlist_add_count >= 0),
    max_completion_ratio    REAL NOT NULL DEFAULT 0.0 CHECK (max_completion_ratio >= 0.0 AND max_completion_ratio <= 1.0),
    implicit_score          REAL NOT NULL DEFAULT 0.0,
    first_interacted_at     INTEGER NOT NULL,
    last_interacted_at      INTEGER NOT NULL,
    PRIMARY KEY (user_id, song_id)
);

CREATE INDEX IF NOT EXISTS idx_interactions_user_score ON user_song_interactions(user_id, implicit_score DESC);
CREATE INDEX IF NOT EXISTS idx_interactions_song ON user_song_interactions(song_id);

CREATE TABLE IF NOT EXISTS playlists (
    playlist_id             TEXT PRIMARY KEY,
    owner_user_id           TEXT NOT NULL REFERENCES user_profiles(user_id) ON DELETE CASCADE,
    playlist_kind           TEXT NOT NULL DEFAULT 'user'
                            CHECK (playlist_kind IN ('user', 'for_you', 'daily_mix', 'discover_weekly', 'radio', 'similar')),
    title                   TEXT NOT NULL,
    description             TEXT NOT NULL DEFAULT '',
    is_system_generated     INTEGER NOT NULL DEFAULT 0 CHECK (is_system_generated IN (0, 1)),
    created_at              INTEGER NOT NULL,
    updated_at              INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_playlists_owner ON playlists(owner_user_id, playlist_kind);

CREATE TABLE IF NOT EXISTS playlist_songs (
    playlist_id             TEXT NOT NULL REFERENCES playlists(playlist_id) ON DELETE CASCADE,
    song_id                 TEXT NOT NULL REFERENCES songs(song_id) ON DELETE CASCADE,
    position                INTEGER NOT NULL DEFAULT 0 CHECK (position >= 0),
    explanation             TEXT,
    added_at                INTEGER NOT NULL,
    PRIMARY KEY (playlist_id, song_id)
);

CREATE INDEX IF NOT EXISTS idx_playlist_songs_order ON playlist_songs(playlist_id, position ASC);

CREATE TABLE IF NOT EXISTS model_versions (
    model_version_id        TEXT PRIMARY KEY,
    model_family            TEXT NOT NULL
                            CHECK (model_family IN (
                                'content_cosine', 'item_knn', 'implicit_als', 'bpr_mf',
                                'two_tower', 'lightgbm_ltr', 'hybrid_weighted'
                            )),
    semver                  TEXT NOT NULL,
    stage                   TEXT NOT NULL DEFAULT 'staging'
                            CHECK (stage IN ('staging', 'canary', 'production', 'archived')),
    metrics_json            TEXT NOT NULL DEFAULT '{}',
    artifact_uri            TEXT NOT NULL DEFAULT '',
    min_interactions_gate   INTEGER NOT NULL DEFAULT 0 CHECK (min_interactions_gate >= 0),
    trained_at              INTEGER NOT NULL,
    promoted_at             INTEGER,
    UNIQUE (model_family, semver)
);

CREATE INDEX IF NOT EXISTS idx_model_versions_stage ON model_versions(model_family, stage);

CREATE TABLE IF NOT EXISTS recommendation_logs (
    request_id              TEXT PRIMARY KEY,
    user_id                 TEXT NOT NULL REFERENCES user_profiles(user_id) ON DELETE CASCADE,
    surface                 TEXT NOT NULL
                            CHECK (surface IN ('for_you', 'similar', 'daily_mix', 'discover', 'radio')),
    seed_song_id            TEXT REFERENCES songs(song_id) ON DELETE SET NULL,
    model_version_id        TEXT REFERENCES model_versions(model_version_id) ON DELETE SET NULL,
    candidate_count         INTEGER NOT NULL DEFAULT 0 CHECK (candidate_count >= 0),
    returned_song_ids_json  TEXT NOT NULL DEFAULT '[]',
    latency_ms              INTEGER NOT NULL DEFAULT 0 CHECK (latency_ms >= 0),
    fallback_used           INTEGER NOT NULL DEFAULT 0 CHECK (fallback_used IN (0, 1)),
    created_at              INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_rec_logs_user_time ON recommendation_logs(user_id, created_at DESC);
