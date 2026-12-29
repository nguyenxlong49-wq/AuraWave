//! OpenAPI 3.1.0 Specification Generator for ARE `/v1/*` Endpoints (Section 7).

use serde_json::{json, Value};

pub fn build_openapi_v1_spec() -> Value {
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "AuraWave Recommendation Engine (ARE) REST API",
            "version": "1.0.0",
            "description": "Enterprise personalized music recommendation, behavioral event tracking, and real-time taste profile API for AuraWave. Internal ML numeric scores are strictly redacted from public payloads."
        },
        "servers": [
            { "url": "http://127.0.0.1:47831", "description": "AuraWave Local Hardened Loopback Engine" }
        ],
        "components": {
            "securitySchemes": {
                "AuraWaveSessionToken": {
                    "type": "apiKey",
                    "in": "header",
                    "name": "X-AuraWave-Token",
                    "description": "256-bit constant-time ephemeral client session token (OWASP MASVS-AUTH-1)."
                },
                "AreServiceToken": {
                    "type": "apiKey",
                    "in": "header",
                    "name": "X-ARE-Service-Token",
                    "description": "Constant-time service-to-service token (`ARE_SERVICE_TOKEN` env var) for internal ML/registry endpoints."
                }
            },
            "schemas": {
                "PublicRecommendedTrack": {
                    "type": "object",
                    "required": ["songId", "videoId", "title", "artist", "album", "durationSec", "coverUrl", "verified", "eligibilityStatus", "explanation"],
                    "properties": {
                        "songId": { "type": "string" },
                        "videoId": { "type": "string" },
                        "title": { "type": "string" },
                        "artist": { "type": "string" },
                        "album": { "type": "string" },
                        "durationSec": { "type": "integer", "minimum": 0 },
                        "coverUrl": { "type": "string" },
                        "verified": { "type": "boolean" },
                        "eligibilityStatus": { "type": "string", "enum": ["eligible", "restricted", "unknown"] },
                        "explanation": { "type": "string", "description": "Human-friendly Vietnamese explanation (never contains raw internal model scores)." }
                    }
                },
                "IncomingEventPayload": {
                    "type": "object",
                    "required": ["eventId", "sessionId", "eventType"],
                    "properties": {
                        "eventId": { "type": "string", "minLength": 6, "maxLength": 64 },
                        "userId": { "type": "string", "maxLength": 64 },
                        "songId": { "type": "string" },
                        "videoId": { "type": "string" },
                        "sessionId": { "type": "string", "minLength": 1, "maxLength": 64 },
                        "eventType": {
                            "type": "string",
                            "enum": ["play", "playback_progress", "complete", "skip", "replay", "like", "dislike", "add_to_playlist", "remove_from_playlist", "search"]
                        },
                        "eventVersion": { "type": "integer", "const": 1 },
                        "timestamp": { "type": "integer" },
                        "playbackPosition": { "type": "number", "minimum": 0 },
                        "songDuration": { "type": "number", "minimum": 0 },
                        "sourcePlatform": { "type": "string", "enum": ["windows", "android", "ios_pwa", "web", "api"] },
                        "searchQuery": { "type": "string", "maxLength": 160 }
                    }
                },
                "PreferencesUpdatePayload": {
                    "type": "object",
                    "properties": {
                        "allowExplicit": { "type": "boolean" },
                        "allowCovers": { "type": "boolean" },
                        "allowRemixes": { "type": "boolean" },
                        "discoveryRatio": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                        "maxSameArtistInBatch": { "type": "integer", "minimum": 1, "maximum": 10 },
                        "preferredGenres": { "type": "array", "items": { "type": "string" } },
                        "excludedArtistIds": { "type": "array", "items": { "type": "string" } },
                        "excludedSongIds": { "type": "array", "items": { "type": "string" } },
                        "privacyOptOut": { "type": "boolean" },
                        "purgeHistory": { "type": "boolean" }
                    }
                }
            }
        },
        "security": [{ "AuraWaveSessionToken": [] }],
        "paths": {
            "/v1/recommendations/for-you": {
                "get": {
                    "summary": "Personalized For You feed + Because You Listened + Recommended Artists",
                    "parameters": [
                        { "name": "limit", "in": "query", "schema": { "type": "integer", "default": 18, "minimum": 1, "maximum": 50 } },
                        { "name": "offset", "in": "query", "schema": { "type": "integer", "default": 0, "minimum": 0 } },
                        { "name": "hour", "in": "query", "schema": { "type": "integer", "minimum": 0, "maximum": 23 } }
                    ],
                    "responses": { "200": { "description": "Personalized For You recommendations" }, "401": { "description": "Unauthorized" }, "429": { "description": "Rate limit exceeded" } }
                }
            },
            "/v1/recommendations/similar/{song_id}": {
                "get": {
                    "summary": "128-d Content & Context Similar Songs for a canonical song_id or provider video_id",
                    "parameters": [
                        { "name": "song_id", "in": "path", "required": true, "schema": { "type": "string" } },
                        { "name": "limit", "in": "query", "schema": { "type": "integer", "default": 12, "minimum": 1, "maximum": 50 } },
                        { "name": "offset", "in": "query", "schema": { "type": "integer", "default": 0, "minimum": 0 } }
                    ],
                    "responses": { "200": { "description": "Similar songs list" }, "404": { "description": "Seed song not found" } }
                }
            },
            "/v1/recommendations/daily-mix": {
                "get": {
                    "summary": "Personalized Daily Mix balanced across top taste clusters & current time-of-day",
                    "responses": { "200": { "description": "Daily Mix songs" } }
                }
            },
            "/v1/recommendations/discover": {
                "get": {
                    "summary": "Discover Weekly — fresh unplayed songs aligned with listener taste & novelty ratio",
                    "responses": { "200": { "description": "Discover Weekly songs" } }
                }
            },
            "/v1/recommendations/radio/{song_id}": {
                "get": {
                    "summary": "Continuous Music Radio station seeded from song_id / video_id",
                    "parameters": [
                        { "name": "song_id", "in": "path", "required": true, "schema": { "type": "string" } }
                    ],
                    "responses": { "200": { "description": "Radio station track batch" } }
                }
            },
            "/v1/events": {
                "post": {
                    "summary": "Idempotent behavioral event ingestion (10 event types)",
                    "requestBody": {
                        "required": true,
                        "content": { "application/json": { "schema": { "$ref": "#/components/schemas/IncomingEventPayload" } } }
                    },
                    "responses": { "200": { "description": "Event accepted or duplicate ignored" }, "400": { "description": "Validation error" }, "403": { "description": "Cross-user write forbidden" } }
                }
            },
            "/v1/profile/taste": {
                "get": {
                    "summary": "Retrieve real-time User Taste Profile summary & active preferences",
                    "responses": { "200": { "description": "Sanitized user taste summary" } }
                }
            },
            "/v1/profile/preferences": {
                "put": {
                    "summary": "Update recommendation preferences, exclusions, and privacy opt-out",
                    "requestBody": {
                        "required": true,
                        "content": { "application/json": { "schema": { "$ref": "#/components/schemas/PreferencesUpdatePayload" } } }
                    },
                    "responses": { "200": { "description": "Updated preferences" }, "400": { "description": "Invalid preference values" } }
                }
            },
            "/v1/internal/catalog-status": {
                "get": {
                    "summary": "Service-authenticated internal ML & catalog readiness snapshot",
                    "security": [{ "AreServiceToken": [] }],
                    "responses": { "200": { "description": "Catalog & event pipeline diagnostics" }, "401": { "description": "Missing or invalid X-ARE-Service-Token" } }
                }
            },
            "/v1/internal/metrics": {
                "get": {
                    "summary": "Service-authenticated MLOps monitoring snapshot (P50/P95/P99 latencies, fallback rates, alerts, CF data gate)",
                    "security": [{ "AreServiceToken": [] }],
                    "responses": { "200": { "description": "Monitoring & breaker metrics" }, "401": { "description": "Missing or invalid X-ARE-Service-Token" } }
                }
            }
        }
    })
}
