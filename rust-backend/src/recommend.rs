use crate::lyrics::fold_vietnamese;
use crate::models::{
    RecommendationsResponse, SharedState, TasteEventPayload, TasteProfile, TrackMeta,
};
use crate::vault::{secure_wipe_file, EncryptedMongoVault};
use crate::ytmusic;
use futures_util::future::join_all;
use std::collections::HashSet;
use std::path::Path;

pub fn load_or_migrate_taste_profile(
    vault: &EncryptedMongoVault,
    legacy_path: &Path,
) -> TasteProfile {
    if let Some(existing) = vault.get_decrypted::<TasteProfile>("taste_profile") {
        if legacy_path.exists() {
            secure_wipe_file(legacy_path);
        }
        return existing;
    }
    if legacy_path.exists() {
        if let Some(migrated) = std::fs::read_to_string(legacy_path)
            .ok()
            .and_then(|s| serde_json::from_str::<TasteProfile>(&s).ok())
        {
            let _ = vault.put_encrypted("taste_profile", &migrated);
            secure_wipe_file(legacy_path);
            return migrated;
        }
        secure_wipe_file(legacy_path);
    }
    TasteProfile::default()
}

pub fn save_taste_profile(vault: &EncryptedMongoVault, profile: &TasteProfile) {
    let _ = vault.put_encrypted("taste_profile", profile);
}

fn add_artist_weight(profile: &mut TasteProfile, raw_artist: &str, delta: f64) {
    for part in raw_artist.split([',', ';', '&']) {
        let clean = part.trim();
        if clean.is_empty()
            || clean.eq_ignore_ascii_case("YouTube Music")
            || clean.eq_ignore_ascii_case("Unknown Artist")
        {
            continue;
        }
        let key = fold_vietnamese(clean);
        if key.len() < 2 {
            continue;
        }
        let entry = profile.artist_scores.entry(key.clone()).or_insert(0.0);
        *entry = (*entry + delta).max(0.0);
        profile
            .artist_display
            .entry(key)
            .or_insert_with(|| clean.to_string());
    }
}

fn push_seed_track(profile: &mut TasteProfile, track: TrackMeta) {
    profile.seed_tracks.retain(|t| t.video_id != track.video_id);
    profile.seed_tracks.insert(0, track);
    profile.seed_tracks.truncate(18);
}

pub async fn record_taste_event(state: &SharedState, payload: TasteEventPayload) {
    let mut taste = state.taste.write().await;

    match payload.event_type.as_str() {
        "play" => {
            if let Some(t) = payload.track {
                add_artist_weight(&mut taste, &t.artist, 1.8);
                if !taste.played_ids.contains(&t.video_id) {
                    taste.played_ids.insert(0, t.video_id.clone());
                    taste.played_ids.truncate(80);
                }
                push_seed_track(&mut taste, t);
            }
        }
        "like" => {
            if let Some(t) = payload.track {
                add_artist_weight(&mut taste, &t.artist, 3.8);
                push_seed_track(&mut taste, t);
            }
        }
        "unlike" => {
            if let Some(t) = payload.track {
                add_artist_weight(&mut taste, &t.artist, -2.0);
                taste.seed_tracks.retain(|s| s.video_id != t.video_id);
            }
        }
        "search" => {
            if let Some(q) = payload.query {
                let clean = q.trim().to_string();
                if clean.len() >= 2 {
                    taste.recent_queries.retain(|x| !x.eq_ignore_ascii_case(&clean));
                    taste.recent_queries.insert(0, clean);
                    taste.recent_queries.truncate(12);
                }
            }
        }
        "sync" => {
            // Sync initial favorites + recent tracks from frontend localStorage
            if let Some(favs) = payload.favorites {
                for t in favs.into_iter().take(12).rev() {
                    add_artist_weight(&mut taste, &t.artist, 2.5);
                    push_seed_track(&mut taste, t);
                }
            }
            if let Some(recents) = payload.recent_tracks {
                for t in recents.into_iter().take(12).rev() {
                    add_artist_weight(&mut taste, &t.artist, 1.2);
                    if !taste.played_ids.contains(&t.video_id) {
                        taste.played_ids.push(t.video_id.clone());
                    }
                    if taste.seed_tracks.len() < 12 {
                        push_seed_track(&mut taste, t);
                    }
                }
            }
        }
        _ => {}
    }

    save_taste_profile(&state.vault, &taste);
}

/// Generates Personalized "Hợp Gu Của Bạn" Recommendations via YouTube Music Collaborative Radio + Top-Artist Affinity
pub async fn build_recommendations(state: &SharedState) -> RecommendationsResponse {
    // Also incorporate offline cached tracks into taste if profile is fresh!
    let cached_entries = crate::stream::read_cache_index(state);
    {
        let mut taste = state.taste.write().await;
        if taste.seed_tracks.is_empty() && !cached_entries.is_empty() {
            for entry in cached_entries.values().take(6) {
                let tm = TrackMeta {
                    id: entry.id.clone(),
                    video_id: entry.video_id.clone(),
                    title: entry.title.clone(),
                    artist: entry.artist.clone(),
                    album: entry.album.clone(),
                    duration_sec: entry.duration_sec,
                    duration_text: entry.duration_text.clone(),
                    cover_url: entry.cover_url.clone(),
                    cached: Some(true),
                    source: Some("ytmusic".into()),
                    reason: None,
                };
                add_artist_weight(&mut taste, &tm.artist, 2.0);
                push_seed_track(&mut taste, tm);
            }
            save_taste_profile(&state.vault, &taste);
        }
    }

    let (top_artists, seeds, played_set) = {
        let taste = state.taste.read().await;
        let mut ranked: Vec<(&String, &f64)> = taste.artist_scores.iter().collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(a.1).unwrap_or(std::cmp::Ordering::Equal));

        let top_artists: Vec<String> = ranked
            .into_iter()
            .filter(|(_, sc)| **sc > 0.5)
            .take(5)
            .filter_map(|(k, _)| taste.artist_display.get(k).cloned())
            .collect();

        // Pick up to 3 diverse seed tracks (preferring distinct artists!)
        let mut chosen_seeds: Vec<TrackMeta> = Vec::new();
        let mut used_artists = HashSet::new();
        for s in &taste.seed_tracks {
            let a_key = fold_vietnamese(s.artist.split(',').next().unwrap_or(&s.artist));
            if !used_artists.contains(&a_key) {
                used_artists.insert(a_key);
                chosen_seeds.push(s.clone());
            }
            if chosen_seeds.len() >= 3 {
                break;
            }
        }
        for s in &taste.seed_tracks {
            if chosen_seeds.len() >= 3 {
                break;
            }
            if !chosen_seeds.iter().any(|c| c.video_id == s.video_id) {
                chosen_seeds.push(s.clone());
            }
        }

        let played: HashSet<String> = taste.played_ids.iter().cloned().collect();
        (top_artists, chosen_seeds, played)
    };

    // If completely brand-new user with zero history, seed with top V-Pop & Global hits
    if seeds.is_empty() && top_artists.is_empty() {
        let fallback = ytmusic::search_songs(state, "V-Pop Indie hits tuyển chọn").await;
        let tagged: Vec<TrackMeta> = fallback
            .into_iter()
            .take(14)
            .map(|mut t| {
                t.reason = Some("Khám phá gu âm nhạc mới".into());
                t
            })
            .collect();
        return RecommendationsResponse {
            top_artists: vec!["V-Pop".into(), "Indie Việt".into(), "Acoustic".into()],
            seed_titles: Vec::new(),
            tracks: tagged,
        };
    }

    let seed_titles: Vec<String> = seeds.iter().map(|s| s.title.clone()).collect();

    // Fan out concurrent YouTube Music RDAMVM Radio Mixes + Top-Artist discovery!
    let radio_futures = seeds.iter().map(|seed| {
        let primary_art = seed
            .artist
            .split(',')
            .next()
            .unwrap_or(&seed.artist)
            .trim()
            .to_string();
        let label = format!("Hợp gu {} • {}", primary_art, seed.title);
        let vid = seed.video_id.clone();
        async move { ytmusic::fetch_radio_mix(state, &vid, &label).await }
    });

    let artist_futures = top_artists.iter().take(2).map(|art| {
        let artist_name = art.clone();
        async move {
            let res = ytmusic::search_songs(state, &format!("{} bài hát hay nhất", artist_name)).await;
            res.into_iter()
                .take(6)
                .map(|mut t| {
                    t.reason = Some(format!("Vì bạn hay nghe {}", artist_name));
                    t
                })
                .collect::<Vec<TrackMeta>>()
        }
    });

    let (radio_batches, artist_batches) =
        tokio::join!(join_all(radio_futures), join_all(artist_futures));

    // Round-robin interleave across batches so recommendations feel diverse & fresh!
    let mut all_batches: Vec<Vec<TrackMeta>> = Vec::new();
    all_batches.extend(radio_batches);
    all_batches.extend(artist_batches);

    let seed_ids: HashSet<String> = seeds.iter().map(|s| s.video_id.clone()).collect();
    let mut seen = HashSet::new();
    let mut fresh_tracks = Vec::new();
    let mut familiar_tracks = Vec::new();

    let max_len = all_batches.iter().map(|b| b.len()).max().unwrap_or(0);
    for idx in 0..max_len {
        for batch in &all_batches {
            if let Some(track) = batch.get(idx) {
                if seed_ids.contains(&track.video_id) || !seen.insert(track.video_id.clone()) {
                    continue;
                }
                if played_set.contains(&track.video_id) {
                    familiar_tracks.push(track.clone());
                } else {
                    fresh_tracks.push(track.clone());
                }
            }
        }
    }

    // Prioritize unplayed fresh discoveries first, topped up with familiar favorites if needed
    fresh_tracks.extend(familiar_tracks);
    fresh_tracks.truncate(18);

    // Pre-warm top 2 recommended tracks in background for instant play!
    for t in fresh_tracks.iter().take(2) {
        let st = state.clone();
        let vid = t.video_id.clone();
        let ti = t.title.clone();
        let ar = t.artist.clone();
        tokio::spawn(async move {
            crate::stream::prewarm_track(st, vid, ti, ar).await;
        });
    }

    RecommendationsResponse {
        top_artists,
        seed_titles,
        tracks: fresh_tracks,
    }
}
