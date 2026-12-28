//! Module O — Content Eligibility Integration.
//!
//! Wraps AuraWave's existing, battle-tested `track_filter::analyze` and `verified_registry`
//! without re-implementing AI music detection (Mandatory Rule Section 11).
//! Maps signals into 4 canonical ARE eligibility states:
//! - `Eligible`: Confirmed clean original song (verified artist/label).
//! - `Restricted`: Human cover, karaoke, or remix variant (gated by user preferences / surface).
//! - `Hidden`: Evidence-backed AI-generated track, AI cover, or multi-song medley.
//! - `Unknown`: Unverified artist without any AI/medley/remix indicators (never falsely accused as AI!).

use crate::are::domain::{EligibilityStatus, RecommendationSurface, UserPreferencesRecord};
use crate::models::TrackMeta;
use crate::track_filter::{self, TrackSignals};

#[derive(Debug, Clone)]
pub struct EligibilityDecision {
    pub status: EligibilityStatus,
    pub reason: Option<String>,
    pub signals: TrackSignals,
}

pub struct ContentEligibilityService;

impl ContentEligibilityService {
    /// Evaluates a track using AuraWave's existing `track_filter` + `verified_registry`.
    pub fn evaluate_track(track: &TrackMeta) -> EligibilityDecision {
        let signals = track_filter::analyze(track);

        if signals.is_ai_cover {
            return EligibilityDecision {
                status: EligibilityStatus::Hidden,
                reason: Some("AI voice cover signal detected by track_filter".into()),
                signals,
            };
        }

        if signals.is_ai {
            return EligibilityDecision {
                status: EligibilityStatus::Hidden,
                reason: Some("AI-generated music or AI-farm channel signal detected".into()),
                signals,
            };
        }

        if signals.is_medley {
            return EligibilityDecision {
                status: EligibilityStatus::Hidden,
                reason: Some("Multi-track medley / nonstop compilation excluded".into()),
                signals,
            };
        }

        if signals.is_remix {
            return EligibilityDecision {
                status: EligibilityStatus::Restricted,
                reason: Some("Remix / DJ variant — restricted unless user opts in".into()),
                signals,
            };
        }

        if signals.is_cover {
            return EligibilityDecision {
                status: EligibilityStatus::Restricted,
                reason: Some("Cover / instrumental rendition — restricted unless user opts in".into()),
                signals,
            };
        }

        if signals.is_verified {
            return EligibilityDecision {
                status: EligibilityStatus::Eligible,
                reason: Some("Verified artist or major music label".into()),
                signals,
            };
        }

        // Critical invariant (Section 11): Never falsely declare an unverified indie/emerging
        // artist's song as AI-generated when there is zero AI evidence. Mark as `Unknown`.
        EligibilityDecision {
            status: EligibilityStatus::Unknown,
            reason: None,
            signals,
        }
    }

    /// Applies pre-response policy filtering for a target recommendation surface and user preferences.
    pub fn is_allowed(
        status: EligibilityStatus,
        reason: Option<&str>,
        _surface: RecommendationSurface,
        prefs: &UserPreferencesRecord,
    ) -> bool {
        match status {
            EligibilityStatus::Hidden => false,
            EligibilityStatus::Eligible => true,
            EligibilityStatus::Unknown => true,
            EligibilityStatus::Restricted => {
                let r = reason.unwrap_or("").to_ascii_lowercase();
                if r.contains("remix") {
                    prefs.allow_remixes
                } else if r.contains("cover") {
                    prefs.allow_covers
                } else {
                    prefs.allow_covers || prefs.allow_remixes
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_meta(title: &str, artist: &str, duration_sec: u64) -> TrackMeta {
        TrackMeta {
            id: "5e7e_KZINA4".into(),
            video_id: "5e7e_KZINA4".into(),
            title: title.into(),
            artist: artist.into(),
            album: "Single".into(),
            duration_sec,
            duration_text: "4:00".into(),
            cover_url: "https://i.ytimg.com/vi/5e7e_KZINA4/hqdefault.jpg".into(),
            cached: None,
            source: Some("ytmusic".into()),
            reason: None,
            verified: None,
        }
    }

    #[test]
    fn maps_existing_track_filter_signals_to_four_are_eligibility_states() {
        let verified = ContentEligibilityService::evaluate_track(&sample_meta(
            "Nơi Này Có Anh",
            "Sơn Tùng M-TP",
            260,
        ));
        assert_eq!(verified.status, EligibilityStatus::Eligible);

        let ai_track = ContentEligibilityService::evaluate_track(&sample_meta(
            "Mưa Đêm [A.I. Cover]",
            "Suno Studio",
            210,
        ));
        assert_eq!(ai_track.status, EligibilityStatus::Hidden);

        let medley = ContentEligibilityService::evaluate_track(&sample_meta(
            "Liên Khúc Nhạc Trẻ",
            "Sơn Tùng M-TP",
            1400,
        ));
        assert_eq!(medley.status, EligibilityStatus::Hidden);

        let remix = ContentEligibilityService::evaluate_track(&sample_meta(
            "Cắt Đôi Nỗi Sầu (Vinahouse Remix)",
            "Tăng Duy Tân",
            230,
        ));
        assert_eq!(remix.status, EligibilityStatus::Restricted);

        // Emerging indie artist with zero AI cues -> Unknown (never falsely flagged as AI!)
        let emerging_indie = ContentEligibilityService::evaluate_track(&sample_meta(
            "Chiều Thu Hà Nội",
            "Ban Nhạc Độc Lập Mới",
            245,
        ));
        assert_eq!(emerging_indie.status, EligibilityStatus::Unknown);
    }

    #[test]
    fn enforces_user_preference_policy_on_restricted_content() {
        let mut prefs = UserPreferencesRecord::default();
        assert!(!ContentEligibilityService::is_allowed(
            EligibilityStatus::Hidden,
            Some("AI"),
            RecommendationSurface::ForYou,
            &prefs
        ));
        assert!(ContentEligibilityService::is_allowed(
            EligibilityStatus::Eligible,
            None,
            RecommendationSurface::ForYou,
            &prefs
        ));
        assert!(ContentEligibilityService::is_allowed(
            EligibilityStatus::Unknown,
            None,
            RecommendationSurface::Discover,
            &prefs
        ));
        assert!(!ContentEligibilityService::is_allowed(
            EligibilityStatus::Restricted,
            Some("Remix variant"),
            RecommendationSurface::ForYou,
            &prefs
        ));

        prefs.allow_remixes = true;
        assert!(ContentEligibilityService::is_allowed(
            EligibilityStatus::Restricted,
            Some("Remix variant"),
            RecommendationSurface::ForYou,
            &prefs
        ));
    }
}
