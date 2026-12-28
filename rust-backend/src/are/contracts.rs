//! Shared Inter-Module & Inter-Agent Contracts for ARE.
//!
//! Defines the strict boundary between:
//! - **Opus 5.5 (`feat/opus55-are-backend-api-ui`)**: Event Collection (A), User Taste Profile (B),
//!   Feature Engineering (D), Content-Based (E), Context-Aware (H), `/v1/*` REST API (J), and Frontend UI.
//! - **Qwen 4.0-Max (`feat/qwen40max-are-ml-ranking-ops`)**: Collaborative Filtering (F),
//!   Two-Tower Deep Retrieval (G), Hybrid LightGBM + MMR Re-Ranking (I), MLOps Pipeline (K-M),
//!   Monitoring (N), and Docker/CI Infrastructure.

use crate::are::domain::{
    CanonicalSong, EligibilityStatus, RecommendationSurface, UserPreferencesRecord,
    UserProfileRecord,
};
use serde::{Deserialize, Serialize};

/// Per-candidate multi-source score vector passed into Module I (`HybridRankingEngine`).
/// Internal numeric scores are NEVER serialized to end-user UI payloads (Section 12).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateSignals {
    pub content_similarity: f64,
    pub collaborative_score: f64,
    pub deep_two_tower_score: f64,
    pub context_score: f64,
    pub trending_popularity: f64,
    pub verified_authority: f64,
    pub freshness_bonus: f64,
    pub novelty_bonus: f64,
}

/// Candidate item flowing from Retrieval (Modules E, F, G, H) into Hybrid Ranking & MMR Re-ranking (Module I).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetrievalCandidate {
    pub song: CanonicalSong,
    pub primary_artist_name: String,
    pub primary_artist_verified: bool,
    pub provider: String,
    pub provider_track_id: String,
    pub genre_slugs: Vec<String>,
    pub signals: CandidateSignals,
    pub primary_reason_code: ReasonCode,
    pub seed_title: Option<String>,
}

/// Structured reason taxonomy translated into natural, user-friendly Vietnamese explanations
/// on the frontend/API response without exposing raw ML model scores (Section 12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonCode {
    SimilarVibeAndGenre,
    BecauseYouListenedToSong,
    FavoriteArtistAffinity,
    TimeOfDayMoodMatch,
    CollaborativeListenersAlsoLiked,
    FreshUnplayedDiscovery,
    TrendingVerifiedOriginal,
}

impl ReasonCode {
    pub fn to_vietnamese_explanation(
        self,
        artist_name: &str,
        seed_title: Option<&str>,
        mood_label: Option<&str>,
    ) -> String {
        match self {
            Self::BecauseYouListenedToSong => match seed_title {
                Some(t) if !t.is_empty() => format!("Vì bạn đã nghe \"{}\"", t),
                _ => format!("Đồng điệu với phong cách của {}", artist_name),
            },
            Self::FavoriteArtistAffinity => format!("Hợp gu nghệ sĩ bạn yêu thích • {}", artist_name),
            Self::SimilarVibeAndGenre => format!("Giai điệu và âm sắc tương đồng với {}", artist_name),
            Self::TimeOfDayMoodMatch => mood_label
                .filter(|m| !m.is_empty())
                .map(|m| format!("Phù hợp cho khung giờ {}", m))
                .unwrap_or_else(|| "Hợp tâm trạng nghe nhạc hiện tại của bạn".to_string()),
            Self::CollaborativeListenersAlsoLiked => {
                "Được yêu thích bởi những người có cùng gu âm nhạc".to_string()
            }
            Self::FreshUnplayedDiscovery => {
                format!("Khám phá mới từ {} bạn chưa từng nghe", artist_name)
            }
            Self::TrendingVerifiedOriginal => {
                format!("Bản gốc chính thức đang thịnh hành • {}", artist_name)
            }
        }
    }
}

/// Public client-facing DTO for `/v1/recommendations/*` (zero internal ML score leakage).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicRecommendedTrack {
    pub song_id: String,
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_sec: u32,
    pub cover_url: String,
    pub verified: bool,
    pub eligibility_status: EligibilityStatus,
    pub explanation: String,
}

/// Context bundle supplied to the Hybrid Ranker & Re-Ranker for a single recommendation request.
#[derive(Debug, Clone)]
pub struct RankingRequestContext {
    pub request_id: String,
    pub surface: RecommendationSurface,
    pub profile: UserProfileRecord,
    pub preferences: UserPreferencesRecord,
    pub local_hour: u32,
    pub limit: usize,
    pub offset: usize,
}

/// Explicit readiness status for data-gated ML/DL families (Mandatory Rules #6, #14, #16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelReadinessState {
    /// Active in production after passing offline evaluation gates.
    ActiveProduction,
    /// Active in canary shadow/traffic split.
    CanaryEvaluation,
    /// Pipeline & architecture verified, awaiting sufficient real interaction volume.
    PipelineReadyAwaitingVolume,
    /// Circuit-breaker tripped; serving deterministic fallback ranker.
    FallbackDegraded,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reason_codes_render_human_friendly_vietnamese_without_raw_scores() {
        let msg = ReasonCode::BecauseYouListenedToSong.to_vietnamese_explanation(
            "Đen Vâu",
            Some("Đi Về Nhà"),
            None,
        );
        assert_eq!(msg, "Vì bạn đã nghe \"Đi Về Nhà\"");
        assert!(!msg.contains("0."));
    }
}
