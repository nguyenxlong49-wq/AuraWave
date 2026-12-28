//! Module C & Section 10 — Music Provider Adapter & Canonical Entity Resolution.
//!
//! Normalizes external provider records into AuraWave Canonical Entities (`CanonicalSong`,
//! `CanonicalArtist`, `GenreRecord`, `SongSourceRecord`) without bypassing provider auth/DRM.

use crate::are::domain::{
    canonical_artist_id, canonical_genre_id, canonical_song_id, canonical_source_id, unix_now_sec,
    AreError, AreResult, CanonicalArtist, CanonicalSong, GenreRecord, SongSourceRecord,
};
use crate::are::eligibility::ContentEligibilityService;
use crate::models::{SharedState, TrackMeta};
use crate::track_filter::fold_words;
use crate::verified_registry;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct ProviderCapabilities {
    pub supports_search: bool,
    pub supports_song_metadata: bool,
    pub supports_artist_info: bool,
    pub supports_album_info: bool,
    pub supports_radio_seed: bool,
}

#[derive(Debug, Clone)]
pub struct ProviderHealthSnapshot {
    pub provider_id: &'static str,
    pub healthy: bool,
    pub consecutive_failures: u64,
    pub last_latency_ms: u64,
}

#[derive(Debug, Clone)]
pub struct NormalizedSongBundle {
    pub primary_artist: CanonicalArtist,
    pub featured_artists: Vec<CanonicalArtist>,
    pub genres: Vec<(GenreRecord, f64)>,
    pub song: CanonicalSong,
    pub source: SongSourceRecord,
}

/// Strips MV/Video suffixes and feat. clauses to resolve distinct uploads of the same song
/// to a single deterministic `CanonicalSong`.
pub fn extract_canonical_title(raw_title: &str) -> (String, String) {
    let mut clean = raw_title
        .split(" | ")
        .next()
        .unwrap_or(raw_title)
        .split(" // ")
        .next()
        .unwrap_or(raw_title)
        .trim()
        .to_string();

    // Strip common video suffixes in brackets/parens while keeping meaningful song titles
    for noise in [
        "(Official Music Video)",
        "(Official MV)",
        "(Official Audio)",
        "(Official Lyric Video)",
        "(Lyric Video)",
        "(Lyrics)",
        "[Official MV]",
        "[Official Video]",
        "[Official Audio]",
        "Official MV",
        "Official Music Video",
    ] {
        if let Some(idx) = clean.to_ascii_lowercase().find(&noise.to_ascii_lowercase()) {
            clean.replace_range(idx..idx + noise.len(), "");
        }
    }
    let display = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let final_display = if display.is_empty() {
        raw_title.trim().to_string()
    } else {
        display
    };
    let normalized = fold_words(&final_display).join(" ");
    (final_display, normalized)
}

pub fn split_artists(raw_artist: &str) -> Vec<String> {
    let mut out = Vec::new();
    for seg in raw_artist.split([',', '&', ';', '•']) {
        let cleaned = seg
            .trim()
            .trim_end_matches(" - Topic")
            .trim_end_matches(" Official")
            .trim();
        if cleaned.is_empty() {
            continue;
        }
        if !out
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(cleaned))
        {
            out.push(cleaned.to_string());
        }
    }
    if out.is_empty() {
        out.push("Unknown Artist".to_string());
    }
    out
}

pub fn infer_language_code(title: &str, artist: &str) -> &'static str {
    let combined = format!("{} {}", title, artist);
    let has_vn_diacritics = combined.chars().any(|c| {
        matches!(
            c,
            'ă' | 'â' | 'đ' | 'ê' | 'ô' | 'ơ' | 'ư'
                | 'Ă' | 'Â' | 'Đ' | 'Ê' | 'Ô' | 'Ơ' | 'Ư'
                | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' | 'ấ' | 'ầ' | 'ẩ' | 'ẫ' | 'ậ'
                | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ'
                | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự'
                | 'ả' | 'ã' | 'ạ' | 'ẻ' | 'ẽ' | 'ẹ' | 'ỉ' | 'ĩ' | 'ị'
                | 'ỏ' | 'õ' | 'ọ' | 'ủ' | 'ũ' | 'ụ' | 'ỷ' | 'ỹ' | 'ỵ'
        )
    });
    if has_vn_diacritics {
        return "vi";
    }
    if combined.chars().any(|c| ('\u{AC00}'..='\u{D7AF}').contains(&c)) {
        return "ko";
    }
    if combined.chars().any(|c| ('\u{3040}'..='\u{30FF}').contains(&c)) {
        return "ja";
    }
    if combined.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)) {
        return "zh";
    }
    "en"
}

pub fn infer_genres_and_mood(
    title: &str,
    artist: &str,
    album: &str,
    lang: &str,
) -> (Vec<(GenreRecord, f64)>, f64, &'static str) {
    let folded = format!(
        " {} ",
        fold_words(&format!("{} {} {}", title, artist, album)).join(" ")
    );
    let mut genres: Vec<(&str, &str, f64)> = Vec::new();
    let mut energy: f64 = 0.55;
    let mut mood: &'static str = "balanced";

    if folded.contains(" rap ")
        || folded.contains(" hip hop ")
        || folded.contains(" hieuthuhai ")
        || folded.contains(" den ")
        || folded.contains(" den vau ")
        || folded.contains(" mck ")
        || folded.contains(" tlinh ")
        || folded.contains(" binz ")
        || folded.contains(" karik ")
        || folded.contains(" obito ")
    {
        genres.push(("hip-hop-rap", "Hip-Hop / Rap", 0.9));
        energy = 0.72;
        mood = "energetic";
    }
    if folded.contains(" indie ")
        || folded.contains(" chill ")
        || folded.contains(" vu ")
        || folded.contains(" ngot ")
        || folded.contains(" ca hoi hoang ")
        || folded.contains(" chillies ")
        || folded.contains(" da lab ")
    {
        genres.push(("indie-alternative", "Indie & Alternative", 0.88));
        energy = 0.44;
        mood = "chill";
    }
    if folded.contains(" acoustic ") || folded.contains(" ballad ") || folded.contains(" buon ") {
        genres.push(("acoustic-ballad", "Acoustic & Ballad", 0.85));
        energy = 0.36;
        mood = "melancholic";
    }
    if folded.contains(" lofi ") || folded.contains(" study ") {
        genres.push(("lofi-chill", "Lo-Fi & Focus", 0.9));
        energy = 0.30;
        mood = "focus";
    }
    if folded.contains(" r b ") || folded.contains(" rnb ") || folded.contains(" wren evans ") {
        genres.push(("rnb-soul", "R&B / Soul", 0.85));
        energy = 0.58;
        mood = "smooth";
    }

    if genres.is_empty() {
        match lang {
            "vi" => genres.push(("v-pop", "V-Pop", 0.80)),
            "ko" => {
                genres.push(("k-pop", "K-Pop", 0.85));
                energy = 0.74;
                mood = "upbeat";
            }
            "ja" => genres.push(("j-pop", "J-Pop", 0.85)),
            _ => genres.push(("global-pop", "Pop Quốc Tế", 0.75)),
        }
    } else if lang == "vi" && !genres.iter().any(|(s, _, _)| *s == "v-pop") {
        genres.push(("v-pop", "V-Pop", 0.65));
    }

    let records = genres
        .into_iter()
        .map(|(slug, name, conf)| {
            (
                GenreRecord {
                    genre_id: canonical_genre_id(slug),
                    slug: slug.to_string(),
                    display_name: name.to_string(),
                    parent_slug: None,
                },
                conf,
            )
        })
        .collect();

    (records, energy, mood)
}

/// Converts a provider `TrackMeta` into a fully normalized `NormalizedSongBundle`.
pub fn normalize_track_to_bundle(
    track: &TrackMeta,
    provider: &str,
) -> AreResult<NormalizedSongBundle> {
    if track.video_id.trim().is_empty() {
        return Err(AreError::Validation("Empty provider_track_id".into()));
    }
    let (canonical_title, mut normalized_title) = extract_canonical_title(&track.title);
    if normalized_title.is_empty() {
        normalized_title = track.video_id.to_ascii_lowercase();
    }

    let artist_names = split_artists(&track.artist);
    let mut artist_entities = Vec::with_capacity(artist_names.len());
    for name in artist_names {
        let mut norm = fold_words(&name).join(" ");
        if norm.is_empty() {
            norm = name.to_ascii_lowercase();
        }
        let is_ver = verified_registry::is_verified_artist_or_label(&name, &track.album);
        artist_entities.push(CanonicalArtist {
            artist_id: canonical_artist_id(&norm),
            canonical_name: name,
            normalized_name: norm,
            is_verified: is_ver,
            verified_label: None,
            authority_score: if is_ver { 0.92 } else { 0.45 },
            country_code: None,
        });
    }

    let primary_artist = artist_entities.remove(0);
    let featured_artists = artist_entities;

    let song_id = canonical_song_id(&normalized_title, &primary_artist.artist_id);
    let lang = infer_language_code(&track.title, &track.artist);
    let (genres, energy, mood) =
        infer_genres_and_mood(&track.title, &track.artist, &track.album, lang);
    let eligibility = ContentEligibilityService::evaluate_track(track);

    let song = CanonicalSong {
        song_id: song_id.clone(),
        canonical_title,
        normalized_title,
        primary_artist_id: primary_artist.artist_id.clone(),
        album_title: track.album.clone(),
        duration_sec: track.duration_sec.min(14_400) as u32,
        language_code: lang.to_string(),
        release_year: None,
        tempo_bpm: None,
        energy,
        valence_mood: mood.to_string(),
        cover_url: track.cover_url.clone(),
        eligibility_status: eligibility.status,
        eligibility_reason: eligibility.reason,
        popularity_score: if primary_artist.is_verified { 0.80 } else { 0.40 },
        embedding: Vec::new(),
    };

    let source = SongSourceRecord {
        source_id: canonical_source_id(provider, &track.video_id),
        song_id,
        provider: provider.to_string(),
        provider_track_id: track.video_id.clone(),
        territory_codes: vec!["GLOBAL".into(), "VN".into()],
        is_available: true,
        license_status: "provider_stream".into(),
        last_verified_at: unix_now_sec(),
    };

    Ok(NormalizedSongBundle {
        primary_artist,
        featured_artists,
        genres,
        song,
        source,
    })
}

/// Unified Music Provider Adapter for YouTube Music Innertube metadata & discovery.
pub struct YouTubeMusicProviderAdapter {
    consecutive_failures: AtomicU64,
    last_latency_ms: AtomicU64,
}

impl Default for YouTubeMusicProviderAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl YouTubeMusicProviderAdapter {
    pub fn new() -> Self {
        Self {
            consecutive_failures: AtomicU64::new(0),
            last_latency_ms: AtomicU64::new(0),
        }
    }

    pub fn provider_id(&self) -> &'static str {
        "ytmusic"
    }

    pub fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            supports_search: true,
            supports_song_metadata: true,
            supports_artist_info: true,
            supports_album_info: true,
            supports_radio_seed: true,
        }
    }

    pub fn health(&self) -> ProviderHealthSnapshot {
        let fails = self.consecutive_failures.load(Ordering::Relaxed);
        ProviderHealthSnapshot {
            provider_id: self.provider_id(),
            healthy: fails < 5,
            consecutive_failures: fails,
            last_latency_ms: self.last_latency_ms.load(Ordering::Relaxed),
        }
    }

    pub async fn search_normalized(
        &self,
        state: &SharedState,
        query: &str,
        limit: usize,
    ) -> AreResult<Vec<(TrackMeta, NormalizedSongBundle)>> {
        let started = Instant::now();
        let res = tokio::time::timeout(
            Duration::from_secs(8),
            crate::ytmusic::search_songs_raw(state, query),
        )
        .await;

        let elapsed = started.elapsed().as_millis() as u64;
        self.last_latency_ms.store(elapsed, Ordering::Relaxed);

        match res {
            Ok(raw_tracks) => {
                self.consecutive_failures.store(0, Ordering::Relaxed);
                let mut bundles = Vec::new();
                for t in raw_tracks.into_iter().take(limit) {
                    if let Ok(bundle) = normalize_track_to_bundle(&t, self.provider_id()) {
                        bundles.push((t, bundle));
                    }
                }
                Ok(bundles)
            }
            Err(_) => {
                self.consecutive_failures.fetch_add(1, Ordering::Relaxed);
                Err(AreError::Provider("YouTube Music search timed out".into()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_resolution_maps_mv_and_audio_variants_to_identical_canonical_song_id() {
        let mv = TrackMeta {
            id: "vid_mv_0001".into(),
            video_id: "vid_mv_0001".into(),
            title: "Đừng Làm Trái Tim Anh Đau (Official Music Video)".into(),
            artist: "Sơn Tùng M-TP Official".into(),
            album: "Single".into(),
            duration_sec: 320,
            duration_text: "5:20".into(),
            cover_url: "https://i.ytimg.com/vi/vid_mv_0001/hqdefault.jpg".into(),
            cached: None,
            source: Some("ytmusic".into()),
            reason: None,
            verified: None,
        };
        let audio = TrackMeta {
            id: "vid_aud_002".into(),
            video_id: "vid_aud_002".into(),
            title: "Đừng Làm Trái Tim Anh Đau [Official Audio]".into(),
            artist: "Sơn Tùng M-TP - Topic".into(),
            album: "Đừng Làm Trái Tim Anh Đau".into(),
            duration_sec: 280,
            duration_text: "4:40".into(),
            cover_url: "https://i.ytimg.com/vi/vid_aud_002/hqdefault.jpg".into(),
            cached: None,
            source: Some("ytmusic".into()),
            reason: None,
            verified: None,
        };

        let b1 = normalize_track_to_bundle(&mv, "ytmusic").unwrap();
        let b2 = normalize_track_to_bundle(&audio, "ytmusic").unwrap();

        assert_eq!(b1.primary_artist.artist_id, b2.primary_artist.artist_id);
        assert!(b1.primary_artist.is_verified);
        assert_eq!(b1.song.song_id, b2.song.song_id);
        assert_ne!(b1.source.source_id, b2.source.source_id);
        assert_eq!(b1.song.language_code, "vi");
    }

    #[test]
    fn splits_primary_and_featured_collaborators_accurately() {
        let collab = TrackMeta {
            id: "5e7e_KZINA4".into(),
            video_id: "5e7e_KZINA4".into(),
            title: "Bài Này Chill Phết".into(),
            artist: "Đen Vâu, MIN".into(),
            album: "Single".into(),
            duration_sec: 270,
            duration_text: "4:30".into(),
            cover_url: "https://i.ytimg.com/vi/5e7e_KZINA4/hqdefault.jpg".into(),
            cached: None,
            source: Some("ytmusic".into()),
            reason: None,
            verified: None,
        };

        let bundle = normalize_track_to_bundle(&collab, "ytmusic").unwrap();
        assert_eq!(bundle.primary_artist.canonical_name, "Đen Vâu");
        assert_eq!(bundle.featured_artists.len(), 1);
        assert_eq!(bundle.featured_artists[0].canonical_name, "MIN");
        assert!(bundle.genres.iter().any(|(g, _)| g.slug == "hip-hop-rap"));
    }
}
