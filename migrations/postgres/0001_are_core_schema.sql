-- =============================================================================
-- AuraWave Recommendation Engine (ARE) — PostgreSQL 16 Core Relational Schema
-- Migration: 0001_are_core_schema.sql
-- Enforces Primary Keys, Foreign Keys, Unique Constraints, Check Constraints,
-- Timestamps (TIMESTAMPTZ), and B-Tree/GIN Indexes across all 14 ARE tables.
-- =============================================================================

CREATE TABLE IF NOT EXISTS are_schema_migrations (
    version         VARCHAR(64) PRIMARY KEY,
    checksum_sha256 CHAR(64) NOT NULL,
    applied_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- 1. user_profiles
CREATE TABLE IF NOT EXISTS user_profiles (
    user_id                 VARCHAR(64) PRIMARY KEY,
    display_name            VARCHAR(120) NOT NULL DEFAULT 'AuraWave Listener',
    preferred_languages     JSONB NOT NULL DEFAULT '["vi", "en"]'::jsonb,
    taste_embedding_json    JSONB NOT NULL DEFAULT '[]'::jsonb,
    top_artist_weights_json JSONB NOT NULL DEFAULT '{}'::jsonb,
    top_genre_weights_json  JSONB NOT NULL DEFAULT '{}'::jsonb,
    total_events            BIGINT NOT NULL DEFAULT 0 CHECK (total_events >= 0),
    privacy_opt_out         BOOLEAN NOT NULL DEFAULT FALSE,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- 2. user_preferences
CREATE TABLE IF NOT EXISTS user_preferences (
    user_id                 VARCHAR(64) PRIMARY KEY REFERENCES user_profiles(user_id) ON DELETE CASCADE,
    allow_explicit          BOOLEAN NOT NULL DEFAULT TRUE,
    allow_covers            BOOLEAN NOT NULL DEFAULT FALSE,
    allow_remixes           BOOLEAN NOT NULL DEFAULT FALSE,
    discovery_ratio         DOUBLE PRECISION NOT NULL DEFAULT 0.35 CHECK (discovery_ratio >= 0.0 AND discovery_ratio <= 1.0),
    max_same_artist_in_batch INTEGER NOT NULL DEFAULT 2 CHECK (max_same_artist_in_batch >= 1 AND max_same_artist_in_batch <= 10),
    preferred_genres_json   JSONB NOT NULL DEFAULT '[]'::jsonb,
    excluded_artist_ids_json JSONB NOT NULL DEFAULT '[]'::jsonb,
    excluded_song_ids_json  JSONB NOT NULL DEFAULT '[]'::jsonb,
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- 3. artists
CREATE TABLE IF NOT EXISTS artists (
    artist_id               VARCHAR(64) PRIMARY KEY,
    canonical_name          VARCHAR(180) NOT NULL,
    normalized_name         VARCHAR(180) NOT NULL UNIQUE,
    is_verified             BOOLEAN NOT NULL DEFAULT FALSE,
    verified_label          VARCHAR(180),
    authority_score         DOUBLE PRECISION NOT NULL DEFAULT 0.0 CHECK (authority_score >= 0.0 AND authority_score <= 1.0),
    country_code            VARCHAR(8),
    created_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_artists_verified ON artists(is_verified);

-- 4. genres
CREATE TABLE IF NOT EXISTS genres (
    genre_id                VARCHAR(64) PRIMARY KEY,
    slug                    VARCHAR(64) NOT NULL UNIQUE,
    display_name            VARCHAR(100) NOT NULL,
    parent_slug             VARCHAR(64),
    created_at              TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- 5. songs (Canonical Song Catalog — stores licensed metadata & embeddings only, NEVER third-party audio binaries)
CREATE TABLE IF NOT EXISTS songs (
    song_id                 VARCHAR(64) PRIMARY KEY,
    canonical_title         VARCHAR(220) NOT NULL,
    normalized_title        VARCHAR(220) NOT NULL,
    primary_artist_id       VARCHAR(64) NOT NULL REFERENCES artists(artist_id) ON DELETE RESTRICT,
    album_title             VARCHAR(220) NOT NULL DEFAULT '',
    duration_sec            INTEGER NOT NULL DEFAULT 0 CHECK (duration_sec >= 0 AND duration_sec <= 14400),
    language_code           VARCHAR(12) NOT NULL DEFAULT 'und',
    release_year            INTEGER CHECK (release_year IS NULL OR (release_year >= 1900 AND release_year <= 2100)),
    tempo_bpm               DOUBLE PRECISION CHECK (tempo_bpm IS NULL OR (tempo_bpm > 0.0 AND tempo_bpm <= 320.0)),
    energy                  DOUBLE PRECISION NOT NULL DEFAULT 0.5 CHECK (energy >= 0.0 AND energy <= 1.0),
    valence_mood            VARCHAR(32) NOT NULL DEFAULT 'balanced',
    cover_url               VARCHAR(512) NOT NULL DEFAULT '',
    eligibility_status      VARCHAR(16) NOT NULL DEFAULT 'unknown'
                            CHECK (eligibility_status IN ('eligible', 'restricted', 'hidden', 'unknown')),
    eligibility_reason      VARCHAR(180),
    popularity_score        DOUBLE PRECISION NOT NULL DEFAULT 0.0 CHECK (popularity_score >= 0.0),
    embedding_dim           INTEGER NOT NULL DEFAULT 128 CHECK (embedding_dim > 0),
    embedding_json          JSONB NOT NULL DEFAULT '[]'::jsonb,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (normalized_title, primary_artist_id)
);

CREATE INDEX IF NOT EXISTS idx_songs_primary_artist ON songs(primary_artist_id);
CREATE INDEX IF NOT EXISTS idx_songs_eligibility ON songs(eligibility_status);
CREATE INDEX IF NOT EXISTS idx_songs_language ON songs(language_code);

-- 6. song_artists
CREATE TABLE IF NOT EXISTS song_artists (
    song_id                 VARCHAR(64) NOT NULL REFERENCES songs(song_id) ON DELETE CASCADE,
    artist_id               VARCHAR(64) NOT NULL REFERENCES artists(artist_id) ON DELETE CASCADE,
    role                    VARCHAR(24) NOT NULL DEFAULT 'primary'
                            CHECK (role IN ('primary', 'featured', 'composer', 'producer')),
    billing_order           SMALLINT NOT NULL DEFAULT 0 CHECK (billing_order >= 0),
    PRIMARY KEY (song_id, artist_id, role)
);

CREATE INDEX IF NOT EXISTS idx_song_artists_artist ON song_artists(artist_id);

-- 7. song_genres
CREATE TABLE IF NOT EXISTS song_genres (
    song_id                 VARCHAR(64) NOT NULL REFERENCES songs(song_id) ON DELETE CASCADE,
    genre_id                VARCHAR(64) NOT NULL REFERENCES genres(genre_id) ON DELETE CASCADE,
    confidence              DOUBLE PRECISION NOT NULL DEFAULT 1.0 CHECK (confidence >= 0.0 AND confidence <= 1.0),
    PRIMARY KEY (song_id, genre_id)
);

CREATE INDEX IF NOT EXISTS idx_song_genres_genre ON song_genres(genre_id);

-- 8. song_sources (Provider ID mapping -> Canonical Song ID)
CREATE TABLE IF NOT EXISTS song_sources (
    source_id               VARCHAR(64) PRIMARY KEY,
    song_id                 VARCHAR(64) NOT NULL REFERENCES songs(song_id) ON DELETE CASCADE,
    provider                VARCHAR(32) NOT NULL
                            CHECK (provider IN ('ytmusic', 'musicbrainz', 'jamendo', 'local')),
    provider_track_id       VARCHAR(128) NOT NULL,
    territory_codes_json    JSONB NOT NULL DEFAULT '["GLOBAL", "VN"]'::jsonb,
    is_available            BOOLEAN NOT NULL DEFAULT TRUE,
    license_status          VARCHAR(32) NOT NULL DEFAULT 'provider_stream',
    last_verified_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (provider, provider_track_id)
);

CREATE INDEX IF NOT EXISTS idx_song_sources_song ON song_sources(song_id);

-- 9. user_events (Immutable, idempotent behavioral event stream)
CREATE TABLE IF NOT EXISTS user_events (
    event_id                VARCHAR(64) PRIMARY KEY,
    user_id                 VARCHAR(64) NOT NULL REFERENCES user_profiles(user_id) ON DELETE CASCADE,
    song_id                 VARCHAR(64) REFERENCES songs(song_id) ON DELETE SET NULL,
    session_id              VARCHAR(64) NOT NULL,
    event_type              VARCHAR(32) NOT NULL
                            CHECK (event_type IN (
                                'play', 'playback_progress', 'complete', 'skip', 'replay',
                                'like', 'dislike', 'add_to_playlist', 'remove_from_playlist', 'search'
                            )),
    event_version           SMALLINT NOT NULL DEFAULT 1 CHECK (event_version >= 1),
    playback_position_sec   DOUBLE PRECISION NOT NULL DEFAULT 0.0 CHECK (playback_position_sec >= 0.0),
    song_duration_sec       DOUBLE PRECISION NOT NULL DEFAULT 0.0 CHECK (song_duration_sec >= 0.0),
    source_platform         VARCHAR(24) NOT NULL
                            CHECK (source_platform IN ('windows', 'android', 'ios_pwa', 'web', 'api')),
    search_query            VARCHAR(200),
    context_json            JSONB NOT NULL DEFAULT '{}'::jsonb,
    occurred_at             TIMESTAMPTZ NOT NULL,
    ingested_at             TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_user_events_user_time ON user_events(user_id, occurred_at DESC);
CREATE INDEX IF NOT EXISTS idx_user_events_session ON user_events(session_id, occurred_at ASC);
CREATE INDEX IF NOT EXISTS idx_user_events_song ON user_events(song_id);

-- 10. user_song_interactions (Aggregated implicit/explicit feedback matrix)
CREATE TABLE IF NOT EXISTS user_song_interactions (
    user_id                 VARCHAR(64) NOT NULL REFERENCES user_profiles(user_id) ON DELETE CASCADE,
    song_id                 VARCHAR(64) NOT NULL REFERENCES songs(song_id) ON DELETE CASCADE,
    play_count              INTEGER NOT NULL DEFAULT 0 CHECK (play_count >= 0),
    complete_count          INTEGER NOT NULL DEFAULT 0 CHECK (complete_count >= 0),
    skip_count              INTEGER NOT NULL DEFAULT 0 CHECK (skip_count >= 0),
    replay_count            INTEGER NOT NULL DEFAULT 0 CHECK (replay_count >= 0),
    liked                   BOOLEAN NOT NULL DEFAULT FALSE,
    disliked                BOOLEAN NOT NULL DEFAULT FALSE,
    playlist_add_count      INTEGER NOT NULL DEFAULT 0 CHECK (playlist_add_count >= 0),
    max_completion_ratio    DOUBLE PRECISION NOT NULL DEFAULT 0.0 CHECK (max_completion_ratio >= 0.0 AND max_completion_ratio <= 1.0),
    implicit_score          DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    first_interacted_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_interacted_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, song_id)
);

CREATE INDEX IF NOT EXISTS idx_interactions_user_score ON user_song_interactions(user_id, implicit_score DESC);
CREATE INDEX IF NOT EXISTS idx_interactions_song ON user_song_interactions(song_id);

-- 11. playlists
CREATE TABLE IF NOT EXISTS playlists (
    playlist_id             VARCHAR(64) PRIMARY KEY,
    owner_user_id           VARCHAR(64) NOT NULL REFERENCES user_profiles(user_id) ON DELETE CASCADE,
    playlist_kind           VARCHAR(32) NOT NULL DEFAULT 'user'
                            CHECK (playlist_kind IN ('user', 'for_you', 'daily_mix', 'discover_weekly', 'radio', 'similar')),
    title                   VARCHAR(180) NOT NULL,
    description             VARCHAR(400) NOT NULL DEFAULT '',
    is_system_generated     BOOLEAN NOT NULL DEFAULT FALSE,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_playlists_owner ON playlists(owner_user_id, playlist_kind);

-- 12. playlist_songs
CREATE TABLE IF NOT EXISTS playlist_songs (
    playlist_id             VARCHAR(64) NOT NULL REFERENCES playlists(playlist_id) ON DELETE CASCADE,
    song_id                 VARCHAR(64) NOT NULL REFERENCES songs(song_id) ON DELETE CASCADE,
    position                INTEGER NOT NULL DEFAULT 0 CHECK (position >= 0),
    explanation             VARCHAR(240),
    added_at                TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (playlist_id, song_id)
);

CREATE INDEX IF NOT EXISTS idx_playlist_songs_order ON playlist_songs(playlist_id, position ASC);

-- 13. model_versions (Model Registry)
CREATE TABLE IF NOT EXISTS model_versions (
    model_version_id        VARCHAR(64) PRIMARY KEY,
    model_family            VARCHAR(32) NOT NULL
                            CHECK (model_family IN (
                                'content_cosine', 'item_knn', 'implicit_als', 'bpr_mf',
                                'two_tower', 'lightgbm_ltr', 'hybrid_weighted'
                            )),
    semver                  VARCHAR(32) NOT NULL,
    stage                   VARCHAR(16) NOT NULL DEFAULT 'staging'
                            CHECK (stage IN ('staging', 'canary', 'production', 'archived')),
    metrics_json            JSONB NOT NULL DEFAULT '{}'::jsonb,
    artifact_uri            VARCHAR(512) NOT NULL DEFAULT '',
    min_interactions_gate   INTEGER NOT NULL DEFAULT 0 CHECK (min_interactions_gate >= 0),
    trained_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    promoted_at             TIMESTAMPTZ,
    UNIQUE (model_family, semver)
);

CREATE INDEX IF NOT EXISTS idx_model_versions_stage ON model_versions(model_family, stage);

-- 14. recommendation_logs (Audit & Offline Evaluation Exposure Logs)
CREATE TABLE IF NOT EXISTS recommendation_logs (
    request_id              VARCHAR(64) PRIMARY KEY,
    user_id                 VARCHAR(64) NOT NULL REFERENCES user_profiles(user_id) ON DELETE CASCADE,
    surface                 VARCHAR(32) NOT NULL
                            CHECK (surface IN ('for_you', 'similar', 'daily_mix', 'discover', 'radio')),
    seed_song_id            VARCHAR(64) REFERENCES songs(song_id) ON DELETE SET NULL,
    model_version_id        VARCHAR(64) REFERENCES model_versions(model_version_id) ON DELETE SET NULL,
    candidate_count         INTEGER NOT NULL DEFAULT 0 CHECK (candidate_count >= 0),
    returned_song_ids_json  JSONB NOT NULL DEFAULT '[]'::jsonb,
    latency_ms              INTEGER NOT NULL DEFAULT 0 CHECK (latency_ms >= 0),
    fallback_used           BOOLEAN NOT NULL DEFAULT FALSE,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_rec_logs_user_time ON recommendation_logs(user_id, created_at DESC);
