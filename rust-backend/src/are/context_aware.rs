//! Module H — Context-Aware Scoring (session momentum, skip fatigue, time-of-day).
//!
//! Uses ONLY listening behaviour inside the current session and the client's local hour.
//! It never infers or stores sensitive personal attributes (age, gender, location, health…).

use crate::are::online_store::SongWithRelations;
use crate::are::profile::SessionContextSnapshot;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeBucket {
    Morning,
    Focus,
    Evening,
    LateNight,
}

impl TimeBucket {
    pub fn from_hour(hour: u32) -> Self {
        match hour % 24 {
            5..=11 => Self::Morning,
            12..=17 => Self::Focus,
            18..=21 => Self::Evening,
            _ => Self::LateNight,
        }
    }

    pub fn vietnamese_label(self) -> &'static str {
        match self {
            Self::Morning => "buổi sáng",
            Self::Focus => "làm việc buổi chiều",
            Self::Evening => "buổi tối",
            Self::LateNight => "đêm khuya",
        }
    }

    /// Preferred moods and the target energy for each part of the day.
    fn mood_profile(self) -> (&'static [&'static str], f64) {
        match self {
            Self::Morning => (&["upbeat", "energetic", "balanced"], 0.68),
            Self::Focus => (&["focus", "chill", "smooth"], 0.42),
            Self::Evening => (&["smooth", "melancholic", "balanced", "chill"], 0.48),
            Self::LateNight => (&["chill", "melancholic", "focus"], 0.34),
        }
    }
}

/// Returns a context relevance score in `[0, 1]`.
pub fn context_score(
    rel: &SongWithRelations,
    session: Option<&SessionContextSnapshot>,
    local_hour: u32,
) -> f64 {
    let bucket = TimeBucket::from_hour(local_hour);
    let (moods, target_energy) = bucket.mood_profile();

    let mood_fit = if moods.iter().any(|m| *m == rel.song.valence_mood) {
        1.0
    } else {
        0.35
    };
    let energy_fit = 1.0 - (rel.song.energy - target_energy).abs().min(1.0);

    let mut session_fit = 0.5; // neutral when there is no live session
    if let Some(sess) = session {
        let genres = rel.genre_slugs();
        let genre_overlap = if genres.is_empty() || sess.recent_genre_slugs.is_empty() {
            0.0
        } else {
            let hits = genres
                .iter()
                .filter(|g| sess.recent_genre_slugs.iter().take(10).any(|r| r == *g))
                .count();
            hits as f64 / genres.len() as f64
        };
        let artist_recent_count = sess
            .recent_artist_ids
            .iter()
            .take(8)
            .filter(|a| **a == rel.song.primary_artist_id)
            .count();
        // Momentum for 1–2 recent plays of the artist, saturation penalty beyond that (anti-repetition)
        let artist_momentum = match artist_recent_count {
            0 => 0.4,
            1 | 2 => 0.8,
            _ => 0.1,
        };
        let mood_momentum = match sess.dominant_mood.as_deref() {
            Some(m) if m == rel.song.valence_mood => 1.0,
            Some(_) => 0.3,
            None => 0.5,
        };

        session_fit = if sess.consecutive_skips >= 3 {
            // Skip fatigue: the listener is rejecting the current vibe → favour a change of genre/mood
            (1.0 - genre_overlap) * 0.6 + (1.0 - mood_momentum) * 0.4
        } else {
            genre_overlap * 0.45 + artist_momentum * 0.25 + mood_momentum * 0.30
        };
    }

    (mood_fit * 0.30 + energy_fit * 0.20 + session_fit * 0.50).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::are::features::tests::rel;

    #[test]
    fn time_buckets_cover_the_whole_day() {
        assert_eq!(TimeBucket::from_hour(7), TimeBucket::Morning);
        assert_eq!(TimeBucket::from_hour(14), TimeBucket::Focus);
        assert_eq!(TimeBucket::from_hour(20), TimeBucket::Evening);
        assert_eq!(TimeBucket::from_hour(2), TimeBucket::LateNight);
        assert_eq!(TimeBucket::from_hour(23), TimeBucket::LateNight);
    }

    #[test]
    fn late_night_prefers_chill_low_energy_tracks() {
        let chill = rel("a", "Chill", "Vũ.", "indie-alternative", "vi", "chill", 0.35);
        let hype = rel("b", "Hype", "Binz", "hip-hop-rap", "vi", "energetic", 0.85);
        assert!(context_score(&chill, None, 1) > context_score(&hype, None, 1));
    }

    #[test]
    fn session_momentum_rewards_genre_and_skip_fatigue_flips_preference() {
        let rap = rel("a", "Rap", "Đen Vâu", "hip-hop-rap", "vi", "energetic", 0.7);
        let ballad = rel("b", "Ballad", "Mỹ Tâm", "acoustic-ballad", "vi", "melancholic", 0.36);
        let mut sess = SessionContextSnapshot {
            session_id: "ses_1".into(),
            recent_genre_slugs: vec!["hip-hop-rap".into()],
            dominant_mood: Some("energetic".into()),
            ..Default::default()
        };
        assert!(context_score(&rap, Some(&sess), 15) > context_score(&ballad, Some(&sess), 15));
        sess.consecutive_skips = 4;
        assert!(context_score(&ballad, Some(&sess), 15) > context_score(&rap, Some(&sess), 15));
    }
}
