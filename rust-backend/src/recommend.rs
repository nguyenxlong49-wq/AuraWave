use crate::lyrics::fold_vietnamese;
use crate::models::{
    RecommendationsResponse, SharedState, SmartPlaylist, TasteEventPayload, TasteProfile, TrackMeta,
};
use crate::vault::{secure_wipe_file, EncryptedMongoVault};
use crate::ytmusic;
use futures_util::future::join_all;
use std::collections::HashSet;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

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
    // Forward legacy UI events asynchronously into ARE EventCollectionService (Phase 2 Bridge)
    state.are.events.bridge_legacy_taste_event(&payload);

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
        "skip" => {
            if let Some(t) = payload.track {
                add_artist_weight(&mut taste, &t.artist, -0.6);
            }
        }
        "search" => {
            if let Some(q) = payload.query {
                let clean = q.trim().to_string();
                if clean.len() >= 2 {
                    taste
                        .recent_queries
                        .retain(|x| !x.eq_ignore_ascii_case(&clean));
                    taste.recent_queries.insert(0, clean);
                    taste.recent_queries.truncate(12);
                }
            }
        }
        "sync" => {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeMoodSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub query: &'static str,
    pub gradient: [&'static str; 2],
}

pub fn mood_for_hour(hour: u32) -> TimeMoodSpec {
    match hour % 24 {
        5..=11 => TimeMoodSpec {
            id: "time-morning",
            title: "Năng lượng buổi sáng",
            subtitle: "Khởi đầu ngày mới hứng khởi & giai điệu tươi sáng",
            query: "nhạc trẻ V-Pop vui tươi acoustic buổi sáng",
            gradient: ["#F59E0B", "#EC4899"],
        },
        12..=17 => TimeMoodSpec {
            id: "time-focus",
            title: "Tập trung & Làm việc",
            subtitle: "Nhịp điệu nhẹ nhàng giúp học tập và làm việc hiệu quả",
            query: "lofi chill indie Việt tập trung làm việc",
            gradient: ["#0EA5E9", "#10B981"],
        },
        18..=21 => TimeMoodSpec {
            id: "time-evening",
            title: "Thư giãn buổi tối",
            subtitle: "Ballad, R&B và giai điệu sâu lắng sau một ngày dài",
            query: "nhạc V-Pop ballad R&B thư giãn buổi tối",
            gradient: ["#8B5CF6", "#EC4899"],
        },
        _ => TimeMoodSpec {
            id: "time-night",
            title: "Đêm khuya tự sự",
            subtitle: "Indie & Acoustic êm dịu cho những phút tĩnh lặng",
            query: "nhạc Indie Việt acoustic đêm khuya chill",
            gradient: ["#312E81", "#0F766E"],
        },
    }
}

fn resolve_local_hour(client_hour: Option<u32>) -> u32 {
    if let Some(h) = client_hour {
        return h % 24;
    }
    // Fallback to UTC+7 (Asia/Ho_Chi_Minh)
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (((secs / 3600) + 7) % 24) as u32
}

fn dedupe_tracks(
    primary: Vec<TrackMeta>,
    exclude_ids: &HashSet<String>,
    limit: usize,
) -> Vec<TrackMeta> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for t in primary {
        if exclude_ids.contains(&t.video_id) || !seen.insert(t.video_id.clone()) {
            continue;
        }
        out.push(t);
        if out.len() >= limit {
            break;
        }
    }
    out
}

/// Generates Personalized "Hợp Gu Của Bạn" tracks + 4 Smart Playlists
/// (Daily Mix, Time-of-Day Mood Mix, Top Artist Spotlight, Fresh Unplayed Discovery)
pub async fn build_recommendations(
    state: &SharedState,
    client_hour: Option<u32>,
) -> RecommendationsResponse {
    let hour = resolve_local_hour(client_hour);
    let mood = mood_for_hour(hour);

    // Incorporate offline cached tracks into taste if profile is fresh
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
                    verified: None,
                };
                add_artist_weight(&mut taste, &tm.artist, 2.0);
                push_seed_track(&mut taste, tm);
            }
            save_taste_profile(&state.vault, &taste);
        }
    }

    let (top_artists, seeds, played_set, recent_queries) = {
        let taste = state.taste.read().await;
        let mut ranked: Vec<(&String, &f64)> = taste.artist_scores.iter().collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(a.1).unwrap_or(std::cmp::Ordering::Equal));

        let top_artists: Vec<String> = ranked
            .into_iter()
            .filter(|(_, sc)| **sc > 0.5)
            .take(5)
            .filter_map(|(k, _)| taste.artist_display.get(k).cloned())
            .collect();

        // Pick up to 3 diverse seed tracks (preferring distinct artists)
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
        let queries = taste.recent_queries.clone();
        (top_artists, chosen_seeds, played, queries)
    };

    // Cold-start user: generate ~100 rich recommended songs + 4 smart playlists
    if seeds.is_empty() && top_artists.is_empty() {
        let (daily_raw, mood_raw, vpop_raw, indie_raw, ballad_raw, rnb_raw) = tokio::join!(
            ytmusic::search_songs(state, "V-Pop Indie hits tuyển chọn"),
            ytmusic::search_songs(state, mood.query),
            ytmusic::search_songs(state, "nhạc trẻ V-Pop thịnh hành mới nhất"),
            ytmusic::search_songs(state, "nhạc Indie Acoustic Việt hay nhất"),
            ytmusic::search_songs(state, "nhạc Ballad Việt sâu lắng hay nhất"),
            ytmusic::search_songs(state, "Global Pop R&B chill hits"),
        );

        let tag = |list: Vec<TrackMeta>, reason: &str, cap: usize| -> Vec<TrackMeta> {
            list.into_iter()
                .take(cap)
                .map(|mut t| {
                    t.reason = Some(reason.to_string());
                    t
                })
                .collect()
        };

        let daily_tracks = tag(daily_raw, "Daily Mix khởi đầu", 28);
        let mood_tracks = tag(mood_raw, mood.title, 26);
        let vpop_tracks = tag(vpop_raw, "Thịnh hành V-Pop", 26);
        let indie_tracks = tag(indie_raw, "Khám phá Indie Việt", 26);
        let ballad_tracks = tag(ballad_raw, "Ballad Việt tuyển chọn", 24);
        let rnb_tracks = tag(rnb_raw, "Pop & R&B quốc tế", 24);

        let mut combined_pool = Vec::new();
        combined_pool.extend(daily_tracks.iter().cloned());
        combined_pool.extend(vpop_tracks.iter().cloned());
        combined_pool.extend(mood_tracks.iter().cloned());
        combined_pool.extend(indie_tracks.iter().cloned());
        combined_pool.extend(ballad_tracks);
        combined_pool.extend(rnb_tracks);
        {
            let known_guard = state.known_tracks.read().await;
            combined_pool.extend(
                known_guard
                    .values()
                    .filter(|t| !t.video_id.starts_with("sp_"))
                    .cloned(),
            );
        }
        let hundred_tracks = dedupe_tracks(combined_pool, &HashSet::new(), 100);

        if !hundred_tracks.is_empty() {
            let st_are = state.clone();
            let to_ingest = hundred_tracks.clone();
            tokio::spawn(async move {
                st_are
                    .are
                    .ingest_tracks_with_embeddings(&to_ingest, "ytmusic")
                    .await;
            });
        }

        let mut smart_playlists = Vec::new();
        if !daily_tracks.is_empty() {
            smart_playlists.push(SmartPlaylist {
                id: "daily-mix".into(),
                title: "Daily Mix Hợp Gu".into(),
                subtitle: "Tuyển chọn thông minh để bạn bắt đầu nghe ngay".into(),
                badge: "Dành cho bạn".into(),
                gradient: ["#1DB954".into(), "#0F4C81".into()],
                tracks: daily_tracks,
            });
        }
        if !mood_tracks.is_empty() {
            smart_playlists.push(SmartPlaylist {
                id: mood.id.into(),
                title: mood.title.into(),
                subtitle: mood.subtitle.into(),
                badge: "Theo khung giờ".into(),
                gradient: [mood.gradient[0].into(), mood.gradient[1].into()],
                tracks: mood_tracks,
            });
        }
        if !vpop_tracks.is_empty() {
            smart_playlists.push(SmartPlaylist {
                id: "artist-spotlight".into(),
                title: "V-Pop Đang Thịnh Hành".into(),
                subtitle: "Những ca khúc Việt được yêu thích nhất hiện tại".into(),
                badge: "Nổi bật".into(),
                gradient: ["#E11D48".into(), "#F97316".into()],
                tracks: vpop_tracks,
            });
        }
        if !indie_tracks.is_empty() {
            smart_playlists.push(SmartPlaylist {
                id: "discovery-fresh".into(),
                title: "Khám Phá Gu Mới".into(),
                subtitle: "Indie & Acoustic tuyển chọn giúp mở rộng gu nghe".into(),
                badge: "Khám phá mới".into(),
                gradient: ["#6366F1".into(), "#14B8A6".into()],
                tracks: indie_tracks,
            });
        }

        return RecommendationsResponse {
            top_artists: vec!["V-Pop".into(), "Indie Việt".into(), "Acoustic".into()],
            seed_titles: Vec::new(),
            tracks: hundred_tracks,
            smart_playlists,
        };
    }

    let seed_titles: Vec<String> = seeds.iter().map(|s| s.title.clone()).collect();
    let lead_artist = top_artists.first().cloned().unwrap_or_default();
    let mood_query = if !lead_artist.is_empty() && (hour >= 18 || hour < 5) {
        format!("{} {}", mood.query, lead_artist)
    } else {
        mood.query.to_string()
    };
    let discovery_query = if let Some(q) = recent_queries.first() {
        format!("{} nhạc hay tương tự", q)
    } else if let Some(second_art) = top_artists.get(1) {
        format!("{} nhạc chill hay nhất", second_art)
    } else {
        "nhạc V-Pop Indie mới phát hành hay nhất".to_string()
    };

    // Fan out concurrent YouTube Music RDAMVM Radio Mixes + Top-Artist + Time-Mood + Fresh Discovery!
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

    let artist_futures = top_artists.iter().take(3).map(|art| {
        let artist_name = art.clone();
        async move {
            let res =
                ytmusic::search_songs(state, &format!("{} bài hát hay nhất", artist_name)).await;
            res.into_iter()
                .take(24)
                .map(|mut t| {
                    t.reason = Some(format!("Vì bạn hay nghe {}", artist_name));
                    t
                })
                .collect::<Vec<TrackMeta>>()
        }
    });

    let mood_future = async {
        let res = ytmusic::search_songs(state, &mood_query).await;
        res.into_iter()
            .take(28)
            .map(|mut t| {
                t.reason = Some(mood.title.to_string());
                t
            })
            .collect::<Vec<TrackMeta>>()
    };

    let discovery_future = async {
        let res = ytmusic::search_songs(state, &discovery_query).await;
        res.into_iter()
            .take(28)
            .map(|mut t| {
                t.reason = Some("Khám phá bài mới hợp gu".to_string());
                t
            })
            .collect::<Vec<TrackMeta>>()
    };

    let extra_vpop_future = async {
        let res = ytmusic::search_songs(state, "V-Pop Indie Ballad tuyển chọn mới nhất").await;
        res.into_iter()
            .take(28)
            .map(|mut t| {
                t.reason = Some("Đề xuất mở rộng hợp gu".to_string());
                t
            })
            .collect::<Vec<TrackMeta>>()
    };

    let (radio_batches, artist_batches, mood_tracks_raw, discovery_tracks_raw, extra_vpop_raw) =
        tokio::join!(
            join_all(radio_futures),
            join_all(artist_futures),
            mood_future,
            discovery_future,
            extra_vpop_future
        );

    // Round-robin interleave across radio + artist + mood + discovery batches for ~100 For You tracks
    let mut all_batches: Vec<Vec<TrackMeta>> = Vec::new();
    all_batches.extend(radio_batches.clone());
    all_batches.extend(artist_batches.clone());
    all_batches.push(mood_tracks_raw.clone());
    all_batches.push(discovery_tracks_raw.clone());
    all_batches.push(extra_vpop_raw);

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

    fresh_tracks.extend(familiar_tracks);
    if fresh_tracks.len() < 100 {
        let known_guard = state.known_tracks.read().await;
        for kt in known_guard.values() {
            if !kt.video_id.starts_with("sp_")
                && !seed_ids.contains(&kt.video_id)
                && seen.insert(kt.video_id.clone())
            {
                fresh_tracks.push(kt.clone());
                if fresh_tracks.len() >= 100 {
                    break;
                }
            }
        }
    }
    fresh_tracks.truncate(100);

    if !fresh_tracks.is_empty() {
        let st_are = state.clone();
        let to_ingest = fresh_tracks.clone();
        tokio::spawn(async move {
            st_are
                .are
                .ingest_tracks_with_embeddings(&to_ingest, "ytmusic")
                .await;
        });
    }

    // Build 4 distinct Smart Playlists
    let mut smart_playlists: Vec<SmartPlaylist> = Vec::new();

    // 1. Daily Mix Hợp Gu
    let daily_tracks: Vec<TrackMeta> = fresh_tracks.iter().take(30).cloned().collect();
    let daily_ids: HashSet<String> = daily_tracks.iter().map(|t| t.video_id.clone()).collect();
    if !daily_tracks.is_empty() {
        let artists_preview = if top_artists.is_empty() {
            "Giai điệu tuyển chọn riêng cho bạn".to_string()
        } else {
            format!("{} và nhiều nghệ sĩ tương tự", top_artists.iter().take(3).cloned().collect::<Vec<_>>().join(", "))
        };
        smart_playlists.push(SmartPlaylist {
            id: "daily-mix".into(),
            title: "Daily Mix Hợp Gu".into(),
            subtitle: artists_preview,
            badge: "Hợp gu #1".into(),
            gradient: ["#1DB954".into(), "#0F4C81".into()],
            tracks: daily_tracks,
        });
    }

    // 2. Time-of-Day Smart Mood Mix
    let mood_tracks = dedupe_tracks(mood_tracks_raw, &HashSet::new(), 25);
    if !mood_tracks.is_empty() {
        smart_playlists.push(SmartPlaylist {
            id: mood.id.into(),
            title: mood.title.into(),
            subtitle: mood.subtitle.into(),
            badge: "Theo khung giờ".into(),
            gradient: [mood.gradient[0].into(), mood.gradient[1].into()],
            tracks: mood_tracks,
        });
    }

    // 3. Top Artist Spotlight ("Tương tự <Top Artist>")
    if !lead_artist.is_empty() {
        let mut spotlight_pool: Vec<TrackMeta> = Vec::new();
        if let Some(first_artist_batch) = artist_batches.first() {
            spotlight_pool.extend(first_artist_batch.clone());
        }
        if let Some(first_radio) = radio_batches.first() {
            spotlight_pool.extend(first_radio.clone());
        }
        let spotlight_tracks = dedupe_tracks(spotlight_pool, &HashSet::new(), 25);
        if !spotlight_tracks.is_empty() {
            smart_playlists.push(SmartPlaylist {
                id: "artist-spotlight".into(),
                title: format!("Tương tự {}", lead_artist),
                subtitle: format!("Tuyển tập những giai điệu đồng điệu với {}", lead_artist),
                badge: "Nghệ sĩ yêu thích".into(),
                gradient: ["#E11D48".into(), "#F97316".into()],
                tracks: spotlight_tracks,
            });
        }
    }

    // 4. Fresh Unplayed Discovery ("Khám phá bài mới")
    let mut discovery_pool: Vec<TrackMeta> = discovery_tracks_raw;
    for batch in &radio_batches {
        discovery_pool.extend(batch.iter().cloned());
    }
    let mut exclude_for_discovery = played_set.clone();
    exclude_for_discovery.extend(seed_ids.iter().cloned());
    let mut discovery_tracks = dedupe_tracks(discovery_pool.clone(), &exclude_for_discovery, 25);
    if discovery_tracks.len() < 6 {
        // Top up from non-daily tracks if user has heard most of the pool
        discovery_tracks = dedupe_tracks(discovery_pool, &daily_ids, 25);
    }
    if !discovery_tracks.is_empty() {
        smart_playlists.push(SmartPlaylist {
            id: "discovery-fresh".into(),
            title: "Khám Phá Bài Mới".into(),
            subtitle: "Những ca khúc bạn chưa từng nghe nhưng rất hợp gu".into(),
            badge: "Chưa từng nghe".into(),
            gradient: ["#6366F1".into(), "#14B8A6".into()],
            tracks: discovery_tracks,
        });
    }

    // Pre-warm top 2 recommended tracks in background for instant play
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
        smart_playlists,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track(id: &str, artist: &str) -> TrackMeta {
        TrackMeta {
            id: id.into(),
            video_id: id.into(),
            title: format!("Song {}", id),
            artist: artist.into(),
            album: "Single".into(),
            duration_sec: 210,
            duration_text: "3:30".into(),
            cover_url: String::new(),
            cached: None,
            source: None,
            reason: None,
            verified: None,
        }
    }

    #[test]
    fn mood_for_hour_covers_all_four_time_buckets() {
        assert_eq!(mood_for_hour(7).id, "time-morning");
        assert_eq!(mood_for_hour(14).id, "time-focus");
        assert_eq!(mood_for_hour(20).id, "time-evening");
        assert_eq!(mood_for_hour(23).id, "time-night");
        assert_eq!(mood_for_hour(2).id, "time-night");
    }

    #[test]
    fn artist_weight_rewards_likes_and_decays_skips_without_going_negative() {
        let mut p = TasteProfile::default();
        add_artist_weight(&mut p, "Đen Vâu, Min", 3.8);
        assert!(p.artist_scores.get("den vau").copied().unwrap_or(0.0) > 3.5);
        add_artist_weight(&mut p, "Đen Vâu", -0.6);
        assert!((p.artist_scores.get("den vau").copied().unwrap_or(0.0) - 3.2).abs() < 0.01);
        add_artist_weight(&mut p, "Đen Vâu", -10.0);
        assert_eq!(p.artist_scores.get("den vau").copied().unwrap_or(-1.0), 0.0);
    }

    #[test]
    fn dedupe_tracks_excludes_played_and_duplicates() {
        let input = vec![
            sample_track("a", "A"),
            sample_track("b", "B"),
            sample_track("b", "B"),
            sample_track("c", "C"),
        ];
        let mut excl = HashSet::new();
        excl.insert("a".to_string());
        let out = dedupe_tracks(input, &excl, 10);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].video_id, "b");
        assert_eq!(out[1].video_id, "c");
    }
}
