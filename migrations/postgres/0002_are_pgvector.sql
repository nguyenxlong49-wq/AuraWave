-- =============================================================================
-- AuraWave Recommendation Engine (ARE) — PostgreSQL pgvector Extension & Indexes
-- Migration: 0002_are_pgvector.sql
-- Adds native 128-dimensional vector columns and HNSW cosine similarity indexes.
-- =============================================================================

CREATE EXTENSION IF NOT EXISTS vector;

ALTER TABLE songs
    ADD COLUMN IF NOT EXISTS embedding vector(128);

ALTER TABLE user_profiles
    ADD COLUMN IF NOT EXISTS taste_embedding vector(128);

CREATE INDEX IF NOT EXISTS idx_songs_embedding_hnsw
    ON songs USING hnsw (embedding vector_cosine_ops)
    WITH (m = 16, ef_construction = 64);
