//! Search result classifier & filter for original-track priority.
//!
//! Detects and removes/deprioritizes:
//! - AI covers ("bìa bài hát AI", "AI cover", "giọng AI", "Suno/Udio", ...)
//! - AI-generated tracks ("AI music", "[AI]", "voice clone", ...)
//! - Medleys / liên khúc ("liên khúc", "medley", "mashup", "DJ mix", ...)
//! - Human covers / hát lại (soft penalty, optionally hidden)
//!
//! Vietnamese accent folding is dependency-free so the backend stays buildable offline.

use crate::models::TrackMeta;
use crate::verified_registry;
use serde::Serialize;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchFilterMode {
    /// Drop AI covers, AI tracks and medleys; keep human covers ranked after originals.
    Strict,
    /// Drop AI/medley only when at least 3 clean results remain, otherwise just demote.
    Balanced,
    /// Return original relevance order unchanged.
    Off,
}

impl FromStr for SearchFilterMode {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "strict" | "1" | "true" | "on" => Ok(Self::Strict),
            "balanced" | "soft" => Ok(Self::Balanced),
            "off" | "0" | "false" | "none" => Ok(Self::Off),
            _ => Err(()),
        }
    }
}

impl SearchFilterMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Balanced => "balanced",
            Self::Off => "off",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackSignals {
    pub is_ai_cover: bool,
    pub is_ai: bool,
    pub is_medley: bool,
    pub is_remix: bool,
    pub is_cover: bool,
    pub is_verified: bool,
    pub score: i32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterReport {
    pub mode: &'static str,
    pub input_count: usize,
    pub output_count: usize,
    pub removed_count: usize,
    pub fallback_used: bool,
    pub ai_covers: usize,
    pub ai_tracks: usize,
    pub medleys: usize,
    pub remixes: usize,
    pub covers: usize,
}

/// Fold Vietnamese diacritics and punctuation into comparable lowercase words.
pub fn fold_words(input: &str) -> Vec<String> {
    input
        .chars()
        .map(|c| match c {
            'à' | 'á' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ấ' | 'ầ'
            | 'ẩ' | 'ẫ' | 'ậ' | 'À' | 'Á' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ắ' | 'Ằ' | 'Ẳ' | 'Ẵ' | 'Ặ'
            | 'Â' | 'Ấ' | 'Ầ' | 'Ẩ' | 'Ẫ' | 'Ậ' => 'a',
            'è' | 'é' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' | 'È' | 'É' | 'Ẻ'
            | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ế' | 'Ề' | 'Ể' | 'Ễ' | 'Ệ' => 'e',
            'ì' | 'í' | 'ỉ' | 'ĩ' | 'ị' | 'Ì' | 'Í' | 'Ỉ' | 'Ĩ' | 'Ị' => 'i',
            'ò' | 'ó' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ớ' | 'ờ'
            | 'ở' | 'ỡ' | 'ợ' | 'Ò' | 'Ó' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ố' | 'Ồ' | 'Ổ' | 'Ỗ'
            | 'Ộ' | 'Ơ' | 'Ớ' | 'Ờ' | 'Ở' | 'Ỡ' | 'Ợ' => 'o',
            'ù' | 'ú' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự' | 'Ù' | 'Ú' | 'Ủ'
            | 'Ũ' | 'Ụ' | 'Ư' | 'Ứ' | 'Ừ' | 'Ử' | 'Ữ' | 'Ự' => 'u',
            'ỳ' | 'ý' | 'ỷ' | 'ỹ' | 'ỵ' | 'Ỳ' | 'Ý' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'y',
            'đ' | 'Đ' => 'd',
            c if c.is_ascii_alphanumeric() => c.to_ascii_lowercase(),
            _ => ' ',
        })
        .collect::<String>()
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

fn padded_phrase(words: &[String]) -> String {
    format!(" {} ", words.join(" "))
}

fn contains_phrase(padded: &str, phrase: &str) -> bool {
    padded.contains(&format!(" {} ", phrase))
}

fn contains_any_phrase(padded: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| contains_phrase(padded, p))
}

fn has_bracketed_ai_tag(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    let brackets = [
        ('[', ']'),
        ('(', ')'),
        ('【', '】'),
        ('（', '）'),
        ('{', '}'),
    ];
    brackets.iter().any(|(open, close)| {
        lower.split(*open).skip(1).any(|segment| {
            segment
                .split(*close)
                .next()
                .map(|inside| {
                    // Strip dots before folding so "[A.I.]" / "(A.I)" fold to "ai",
                    // and folding absorbs emoji/symbols ("(AI✓)" -> "ai").
                    let folded = fold_words(&inside.replace('.', "")).join(" ");
                    folded == "ai"
                        || folded.starts_with("ai ")
                        || folded.ends_with(" ai")
                        || folded.contains(" ai ")
                })
                .unwrap_or(false)
        })
    })
}

/// Detects dotted "A.I." / "A.I" tags in raw text. Accent folding splits them
/// into the words "a i", which no phrase list can match, so check the raw form.
fn has_dotted_ai_tag(raw: &str) -> bool {
    let lower = raw.to_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    for i in 0..chars.len() {
        if chars[i] != 'a' || chars.get(i + 1) != Some(&'.') {
            continue;
        }
        if i > 0 && chars[i - 1].is_ascii_alphanumeric() {
            continue;
        }
        let mut j = i + 2;
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        if chars.get(j) == Some(&'i') {
            match chars.get(j + 1) {
                None => return true,
                Some('.') => return true,
                Some(c) if !c.is_ascii_alphanumeric() => return true,
                _ => {}
            }
        }
    }
    false
}

fn has_ai_near_generation_word(words: &[String]) -> bool {
    // Only AI-specific cues here: generic words like "cover"/"remake" can appear
    // next to the Vietnamese pronoun "ai" in legitimate titles ("Ai Là Ai (Cover)").
    const GENERATION_WORDS: &[&str] = &[
        "bia",
        "voice",
        "suno",
        "udio",
        "generated",
        "tao",
        "clone",
        "deepfake",
        "giong",
    ];
    // Require "ai" plus a generation/cover cue within a tight window to avoid
    // false positives on legitimate Vietnamese titles like "Ai Là Người Ta".
    words.iter().enumerate().any(|(i, w)| {
        w == "ai"
            && words
                .iter()
                .enumerate()
                .skip(i.saturating_sub(4))
                .take(9)
                .any(|(j, other)| j != i && GENERATION_WORDS.contains(&other.as_str()))
    })
}

const AI_COVER_PHRASES: &[&str] = &[
    "ai bia",
    "bia ai",
    "bia bang ai",
    "bia do ai",
    "ai voice",
    "voice ai",
    "giong ai",
    "ai giong",
    "ai remake",
    "ai version",
    "ai phien ban",
    "nhan ban ai",
    "suno cover",
    "udio cover",
    "cover by ai",
    "ai hat cover",
    "ai sing cover",
    "bai hat ai",
    "bia bai hat ai",
];

const AI_GENERIC_PHRASES: &[&str] = &[
    "suno",
    "udio",
    "sunov",
    "mureka",
    "riffusion",
    "so vits",
    "sovits",
    "rvc",
    "ai generated",
    "generated by ai",
    "created by ai",
    "made with ai",
    "made by ai",
    "ai music",
    "ai song",
    "ai beat",
    "ai vocal",
    "ai remix",
    "ai studio",
    "ai official",
    "ai artist",
    "ai singer",
    "ca si ai",
    "giong hat ai",
    "ai hat",
    "hat bang ai",
    "che bang ai",
    "ban ai",
    "ai am nhac",
    "ai bai hat",
    "nhac ai",
    "ai tao",
    "tao boi ai",
    "voice clone",
    "clone giong",
    "deepfake",
    "do ai tao",
    "ai sang tac",
    "sang tac boi ai",
    "bot hat",
    "robot hat",
    // Synced with Android TrackClassifier.aiPhrases
    "elevenlabs",
    "kits ai",
    "weights gg",
    "covers ai",
    "musicfy",
    "lalals",
    "boomy",
    "aiva",
    "soundraw",
    "mubert",
    "beatoven",
    "chatgpt",
    "openai",
    "ai channel",
    "ai tracks",
    "ai playlist",
    "nghe si ai",
    "phien ban ai",
    "nhac che ai",
    // Newer generation tools & voice-model ecosystems
    "stable audio",
    "musicgen",
    "music gen",
    "audiocraft",
    "audio craft",
    "soundful",
    "voicify",
    "jammable",
    "voicemod",
    "voice mod",
    "ace studio",
    "synthesizer v",
    "synth v",
    "diffsinger",
    "diff singer",
    "voice conversion",
    "voice model",
    "rvc model",
    "sovits model",
    "ai vocals",
    "ai produced",
    "produced by ai",
    "ai production",
    "composed by ai",
    "ai composition",
    "lyrics by ai",
    "ai lyrics",
    "written by ai",
    "ai songwriter",
    "generated with ai",
    "created with ai",
    "made using ai",
    "powered by ai",
    "ai mv",
    "giong ca ai",
    "ca khuc ai",
    "hat lai bang ai",
    "ai hat lai",
    "viet bang ai",
    "lam bang ai",
    "nhac lam bang ai",
    "ai lam nhac",
    "cong nghe ai",
];

const MEDLEY_PHRASES: &[&str] = &[
    "lien khuc",
    "lk",
    "medley",
    "mashup",
    "mash up",
    "megamix",
    "mega mix",
    "nonstop",
    "non stop",
    "tong hop",
    "tuyen tap",
    "chuoi bai",
    "chuoi hit",
    "hit mix",
    "dj mix",
    "mix dj",
    "mixset",
    "set nhac",
    "remix total",
    "total remix",
    "gan nhac",
    "ghep bai",
    "phantasia",
    "full album",
    "1 hour",
    "1 gio",
    "suite",
];

const REMIX_PHRASES: &[&str] = &[
    "remix",
    "re mix",
    "rmx",
    "vinahouse",
    "vina house",
    "vinahey",
    "house lak",
    "nhac san",
    "nhac quay",
    "club mix",
    "edm mix",
    "tiktok mix",
    "tik tok mix",
    "bass boosted",
    "sped up",
    "speed up",
    "nightcore",
    "slowed reverb",
    "slowed and reverb",
    "8d audio",
    "cuc cang",
    "cuc manh",
    "bootleg",
    "dj",
    "spedup",
    "speedup",
    "daycore",
    "tiktok version",
    "tik tok version",
    "vietmix",
    "viet mix",
    "bay phong",
];

const COVER_PHRASES: &[&str] = &[
    "cover",
    "hat lai",
    "remake",
    "bai bia",
    "bia bai",
    "bia hat",
    "bia do",
    "bia bang",
    "acoustic version",
    "piano cover",
    "guitar cover",
    "karaoke",
    "instrumental",
    "backing track",
];

fn has_valid_cover_art(track: &TrackMeta) -> bool {
    let url = track.cover_url.trim();
    !url.is_empty()
        && (url.starts_with("https://") || url.starts_with("http://"))
        && !url.contains("no-cover")
        && !url.contains("placeholder")
}

/// Classify a track and assign an original-priority score (higher = more likely original).
pub fn analyze(track: &TrackMeta) -> TrackSignals {
    let padded = padded_phrase(&fold_words(&format!(
        "{} | {} | {}",
        track.title, track.artist, track.album
    )));
    let title_words = fold_words(&track.title);

    let combined_raw = format!("{} {} {}", track.title, track.artist, track.album);
    let raw_ai_generic = contains_any_phrase(&padded, AI_GENERIC_PHRASES)
        || has_bracketed_ai_tag(&combined_raw)
        || has_dotted_ai_tag(&combined_raw)
        || has_ai_near_generation_word(&title_words);

    // "AI Cover" / "Bìa AI" at the start of a title is an explicit AI tag,
    // whereas "Ai Là Ai (Cover)" is a Vietnamese pronoun + human cover.
    let starts_ai_cover = matches!(
        (
            title_words.first().map(String::as_str),
            title_words.get(1).map(String::as_str)
        ),
        (Some("ai"), Some("cover"))
            | (Some("cover"), Some("ai"))
            | (Some("ai"), Some("bia"))
            | (Some("bia"), Some("ai"))
    );

    let explicit_ai_cover = starts_ai_cover
        || contains_any_phrase(&padded, AI_COVER_PHRASES)
        || (has_bracketed_ai_tag(&track.title)
            && (contains_any_phrase(&padded, COVER_PHRASES)
                || track.album.to_lowercase().contains("cover")))
        || (raw_ai_generic
            && contains_any_phrase(&padded, COVER_PHRASES)
            && title_words.iter().any(|w| w == "ai"));

    let is_ai = explicit_ai_cover || raw_ai_generic;

    let is_verified = !is_ai
        && verified_registry::is_verified_artist_or_label(&track.artist, &track.album);
    let is_suspicious_ai_channel =
        !is_verified && verified_registry::is_suspicious_unverified_channel(&track.artist, &track.album);
    let is_ai = is_ai || is_suspicious_ai_channel;

    let is_medley = contains_any_phrase(&padded, MEDLEY_PHRASES)
        || track.duration_sec > 600;
    let is_remix = contains_any_phrase(&padded, REMIX_PHRASES);
    let is_cover = contains_any_phrase(&padded, COVER_PHRASES);

    let mut score = if has_valid_cover_art(track) { 6 } else { -8 };
    if is_verified {
        score += 45;
    }
    if track.duration_sec > 0 && track.duration_sec < 45 {
        score -= 20;
    }
    if is_ai {
        score -= 160;
    }
    if explicit_ai_cover {
        score -= 60;
    }
    if is_medley {
        score -= 140;
    }
    if is_remix {
        score -= 110;
    }
    if is_cover && !is_ai {
        score -= 45;
    }

    TrackSignals {
        is_ai_cover: explicit_ai_cover,
        is_ai,
        is_medley,
        is_remix,
        is_cover,
        is_verified,
        score,
    }
}

fn flag_label(signals: &TrackSignals) -> Option<&'static str> {
    if signals.is_ai_cover {
        Some("AI Cover")
    } else if signals.is_medley && signals.is_ai {
        Some("AI Liên Khúc")
    } else if signals.is_ai {
        Some("AI Generated")
    } else if signals.is_medley {
        Some("Liên Khúc")
    } else if signals.is_remix {
        Some("Remix")
    } else if signals.is_cover {
        Some("Bài Bìa / Cover")
    } else {
        None
    }
}

/// Strict filter for charts & curated playlists: removes ALL AI tracks, medleys/liên khúc, and remixes,
/// and stamps `verified = Some(true)` on tracks from verified artists & major labels.
pub fn filter_chart_tracks(tracks: Vec<TrackMeta>) -> Vec<TrackMeta> {
    tracks
        .into_iter()
        .filter_map(|mut t| {
            let s = analyze(&t);
            if s.is_ai || s.is_medley || s.is_remix {
                return None;
            }
            if s.is_verified {
                t.verified = Some(true);
            }
            Some(t)
        })
        .collect()
}

/// Filter and rank raw search results, prioritizing original full tracks.
/// Returns the processed tracks plus a report for API diagnostics.
pub fn filter_tracks(
    tracks: Vec<TrackMeta>,
    mode: SearchFilterMode,
    hide_covers: bool,
) -> (Vec<TrackMeta>, FilterReport) {
    let input_count = tracks.len();
    if mode == SearchFilterMode::Off || tracks.is_empty() {
        return (
            tracks,
            FilterReport {
                mode: mode.as_str(),
                input_count,
                output_count: input_count,
                removed_count: 0,
                fallback_used: false,
                ai_covers: 0,
                ai_tracks: 0,
                medleys: 0,
                remixes: 0,
                covers: 0,
            },
        );
    }

    let analyzed: Vec<(TrackMeta, TrackSignals)> = tracks
        .into_iter()
        .map(|t| {
            let s = analyze(&t);
            (t, s)
        })
        .collect();

    let report_counts = (
        analyzed.iter().filter(|(_, s)| s.is_ai_cover).count(),
        analyzed.iter().filter(|(_, s)| s.is_ai && !s.is_ai_cover).count(),
        analyzed.iter().filter(|(_, s)| s.is_medley).count(),
        analyzed.iter().filter(|(_, s)| s.is_remix && !s.is_medley).count(),
        analyzed.iter().filter(|(_, s)| s.is_cover && !s.is_ai && !s.is_medley).count(),
    );

    let clean_count = analyzed
        .iter()
        .filter(|(_, s)| !s.is_ai && !s.is_medley && !s.is_remix && !(hide_covers && s.is_cover))
        .count();

    let drop_flagged = match mode {
        SearchFilterMode::Strict => true,
        SearchFilterMode::Balanced => clean_count >= 3,
        SearchFilterMode::Off => false,
    };

    let mut kept: Vec<(TrackMeta, TrackSignals)> = analyzed
        .iter()
        .filter(|(_, s)| {
            if !drop_flagged {
                return true;
            }
            let flagged = s.is_ai || s.is_medley || s.is_remix || (hide_covers && s.is_cover);
            !flagged
        })
        .cloned()
        .collect();

    let fallback_used = kept.is_empty();
    if fallback_used {
        // Query itself may target AI covers / medleys / remixes: return best-ranked matches
        // instead of an empty screen, with a reason badge for transparency.
        kept = analyzed;
    }

    // Stable sort by original-priority score, preserving upstream relevance on ties.
    kept.sort_by_key(|(_, s)| -s.score);

    let mut out = Vec::with_capacity(kept.len());
    for (mut track, signals) in kept {
        if signals.is_verified {
            track.verified = Some(true);
        }
        if track.reason.is_none() {
            track.reason = flag_label(&signals).map(str::to_owned);
        }
        out.push(track);
    }

    let output_count = out.len();
    (
        out,
        FilterReport {
            mode: mode.as_str(),
            input_count,
            output_count,
            removed_count: input_count.saturating_sub(output_count),
            fallback_used,
            ai_covers: report_counts.0,
            ai_tracks: report_counts.1,
            medleys: report_counts.2,
            remixes: report_counts.3,
            covers: report_counts.4,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_track(title: &str, artist: &str) -> TrackMeta {
        TrackMeta {
            id: "vid1".into(),
            video_id: "vid1".into(),
            title: title.into(),
            artist: artist.into(),
            album: "Single".into(),
            duration_sec: 200,
            duration_text: "3:20".into(),
            cover_url: "https://i.ytimg.com/vi/vid1/hqdefault.jpg".into(),
            cached: None,
            source: Some("ytmusic".into()),
            reason: None,
            verified: None,
        }
    }

    #[test]
    fn detects_ai_covers_and_medleys_without_false_positives() {
        let ai_cover = analyze(&make_track("Để Em Rời Đi (AI Cover) [Suno]", "AI Music"));
        assert!(ai_cover.is_ai_cover);
        assert!(ai_cover.is_ai);

        let bia_ai = analyze(&make_track("Bìa Bài Hát AI - Em Đã Quên Anh", "Cover AI"));
        assert!(bia_ai.is_ai_cover);

        let medley = analyze(&make_track("Liên Khúc Nhạc Trẻ Hay Nhất - DJ Mix", "DJ A"));
        assert!(medley.is_medley);
        assert!(!medley.is_ai);

        let legit = analyze(&make_track("Ai Là Người Ta", "Hà Anh Tuấn"));
        assert!(!legit.is_ai);
        assert!(!legit.is_ai_cover);
        assert!(!legit.is_medley);
        assert!(!legit.is_cover);

        let human_cover = analyze(&make_track("Bình Yên (Cover)", "Ca Sĩ B"));
        assert!(human_cover.is_cover);
        assert!(!human_cover.is_ai);

        let vn_cover = analyze(&make_track("Ai Là Ai (Cover)", "Ca Sĩ C"));
        assert!(vn_cover.is_cover);
        assert!(!vn_cover.is_ai);
        assert!(!vn_cover.is_ai_cover);
    }

    #[test]
    fn strict_filter_removes_ai_and_medley_keeps_originals_first() {
        let original = make_track("Chúng Ta Của Hiện Tại", "Wren Evans");
        let ai = make_track("Chúng Ta Của Hiện Tại (AI Cover)", "AI Studio");
        let medley = make_track("Liên Khúc Hits 2025", "DJ X");
        let cover = make_track("Chúng Ta Của Hiện Tại (Cover)", "Người Hát Lại");

        let (out, report) = filter_tracks(vec![ai, medley, cover, original], SearchFilterMode::Strict, false);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].title, "Chúng Ta Của Hiện Tại");
        assert_eq!(out[1].title, "Chúng Ta Của Hiện Tại (Cover)");
        assert_eq!(report.ai_covers, 1);
        assert_eq!(report.medleys, 1);
        assert_eq!(report.covers, 1);
        assert!(!report.fallback_used);
    }

    #[test]
    fn fallback_keeps_best_matches_when_all_results_are_flagged() {
        let ai = make_track("Song (AI Cover)", "AI");
        let (out, report) = filter_tracks(vec![ai], SearchFilterMode::Strict, false);
        assert_eq!(out.len(), 1);
        assert!(report.fallback_used);
        assert_eq!(out[0].reason.as_deref(), Some("AI Cover"));
    }

    #[test]
    fn balanced_keeps_flagged_when_too_few_clean_results() {
        let clean = make_track("Bản Gốc", "Ca Sĩ A");
        let ai = make_track("Bản Gốc (AI Cover)", "AI Studio");
        let (out, report) = filter_tracks(vec![ai, clean], SearchFilterMode::Balanced, false);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].title, "Bản Gốc");
        assert!(!report.fallback_used);
        assert_eq!(report.removed_count, 0);
    }

    #[test]
    fn hide_covers_drops_human_covers_in_strict_mode() {
        let clean = make_track("Đừng Để Anh Biết", "Vũ Cát Tường");
        let cover = make_track("Đừng Để Anh Biết (Cover)", "Ca Sĩ B");
        let (out, report) = filter_tracks(vec![cover, clean], SearchFilterMode::Strict, true);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].title, "Đừng Để Anh Biết");
        assert_eq!(report.covers, 1);
    }

    #[test]
    fn folds_vietnamese_accents_in_keywords() {
        let medley = analyze(&make_track("Liên Khúc Tình Ca Đẹp Nhất", "DJ ABC"));
        assert!(medley.is_medley);
        let cover = analyze(&make_track("Bìa Bài Hát AI: Anh Đã Quên Em", "Studio AI"));
        assert!(cover.is_ai_cover);
        let off = filter_tracks(
            vec![make_track("Liên Khúc (AI Cover)", "X")],
            SearchFilterMode::Off,
            true,
        );
        assert_eq!(off.0.len(), 1);
    }

    #[test]
    fn chart_filter_removes_ai_medley_and_remix_while_keeping_originals() {
        let mut long_medley = make_track("Tuyển Tập Nhạc Trẻ", "V-Pop Channel");
        long_medley.duration_sec = 1800;
        let tracks = vec![
            make_track("Ai Chung Tình Được Mãi", "Đinh Tùng Huy"),
            make_track("Cắt Đôi Nỗi Sầu (Vinahouse Remix)", "DJ Thái Hoàng"),
            make_track("Nơi Này Có Anh Remix", "Orinn"),
            make_track("LK Nhạc Trẻ Hay Nhất 2026", "Nonstop Channel"),
            make_track("Mùa Đông Không Lạnh", "Ca Sĩ AI Official"),
            make_track("Đêm Mưa (Suno AI)", "Suno Studio"),
            long_medley,
            make_track("Chúng Ta Của Tương Lai", "Sơn Tùng M-TP"),
        ];
        let clean = filter_chart_tracks(tracks);
        let titles: Vec<&str> = clean.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["Ai Chung Tình Được Mãi", "Chúng Ta Của Tương Lai"]
        );
    }

    #[test]
    fn detects_dotted_ai_tags_and_symbol_brackets() {
        let dotted = analyze(&make_track("Em Gì Ơi (A.I. Cover)", "Channel X"));
        assert!(dotted.is_ai);
        let bracket_dotted = analyze(&make_track("Nơi Này Có Anh [A.I.]", "Some Channel"));
        assert!(bracket_dotted.is_ai);
        let trailing_dotted = analyze(&make_track("Bài Ca Hay - A.I", "Channel"));
        assert!(trailing_dotted.is_ai);
        let symbol_tag = analyze(&make_track("Bài Ca (AI✓)", "Channel"));
        assert!(symbol_tag.is_ai);
        let spaced_dots = analyze(&make_track("Song (A. I. Version)", "Channel"));
        assert!(spaced_dots.is_ai);
    }

    #[test]
    fn detects_new_generation_tools_and_vietnamese_ai_phrases() {
        for (title, artist) in [
            ("Chill Song (MusicGen)", "Studio"),
            ("Beat Stable Audio Demo", "X"),
            ("Song (Jammable Cover)", "X"),
            ("Song (Voicify AI)", "X"),
            ("DiffSinger Test Track", "X"),
            ("Synthesizer V Demo", "X"),
            ("Giọng Ca AI - Em Đã Quên Anh", "X"),
            ("Bài Hát Làm Bằng AI", "X"),
            ("Hát Lại Bằng AI - Nơi Này Có Anh", "X"),
            ("Nhạc Viết Bằng AI 2026", "X"),
        ] {
            let s = analyze(&make_track(title, artist));
            assert!(s.is_ai, "expected AI flag for {title}");
        }
    }

    #[test]
    fn detects_new_remix_variants_without_false_positives() {
        assert!(analyze(&make_track("Song (SpedUp)", "X")).is_remix);
        assert!(analyze(&make_track("Song Daycore", "X")).is_remix);
        assert!(analyze(&make_track("Song TikTok Version", "X")).is_remix);
        assert!(analyze(&make_track("Việt Mix 2026", "DJ X")).is_remix);
        assert!(analyze(&make_track("Bay Phòng Cực Căng", "DJ X")).is_remix);

        // Legit Vietnamese titles must stay clean (pronoun "ai", "mai", dotted initials).
        let legit = analyze(&make_track("Ai Là Người Ta", "Hà Anh Tuấn"));
        assert!(!legit.is_ai && !legit.is_remix && !legit.is_medley);
        let mai = analyze(&make_track("Mãi Yêu Em", "Ca Sĩ A"));
        assert!(!mai.is_ai);
        let dotted_name = analyze(&make_track("Bài Ca Mùa Hè", "M. A. Ivan"));
        assert!(!dotted_name.is_ai);
    }
}
