use crate::models::{SearchEntry, SharedState, SuggestEntry, TrackMeta};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub fn web_remix_context() -> Value {
    json!({
        "client": {
            "clientName": "WEB_REMIX",
            "clientVersion": "1.20250212.01.00",
            "hl": "vi",
            "gl": "VN"
        }
    })
}

pub fn starter_tracks() -> Vec<TrackMeta> {
    vec![
        TrackMeta {
            id: "7u4g483WTzw".into(),
            video_id: "7u4g483WTzw".into(),
            title: "Đừng Làm Trái Tim Anh Đau".into(),
            artist: "Sơn Tùng M-TP".into(),
            album: "Đừng Làm Trái Tim Anh Đau".into(),
            duration_sec: 280,
            duration_text: "4:40".into(),
            cover_url: "https://i.ytimg.com/vi/7u4g483WTzw/hqdefault.jpg".into(),
            cached: None,
            source: Some("curated".into()),
            reason: None,
            verified: Some(true),
        },
        TrackMeta {
            id: "4NRXx6U8ABQ".into(),
            video_id: "4NRXx6U8ABQ".into(),
            title: "Blinding Lights".into(),
            artist: "The Weeknd".into(),
            album: "After Hours".into(),
            duration_sec: 200,
            duration_text: "3:20".into(),
            cover_url: "https://i.ytimg.com/vi/4NRXx6U8ABQ/hqdefault.jpg".into(),
            cached: None,
            source: Some("curated".into()),
            reason: None,
            verified: Some(true),
        },
        TrackMeta {
            id: "JGwWNGJdvx8".into(),
            video_id: "JGwWNGJdvx8".into(),
            title: "Shape of You".into(),
            artist: "Ed Sheeran".into(),
            album: "÷ (Divide)".into(),
            duration_sec: 233,
            duration_text: "3:53".into(),
            cover_url: "https://i.ytimg.com/vi/JGwWNGJdvx8/hqdefault.jpg".into(),
            cached: None,
            source: Some("curated".into()),
            reason: None,
            verified: Some(true),
        },
        TrackMeta {
            id: "fHI8X4OXluQ".into(),
            video_id: "fHI8X4OXluQ".into(),
            title: "Save Your Tears".into(),
            artist: "The Weeknd".into(),
            album: "After Hours".into(),
            duration_sec: 215,
            duration_text: "3:35".into(),
            cover_url: "https://i.ytimg.com/vi/fHI8X4OXluQ/hqdefault.jpg".into(),
            cached: None,
            source: Some("curated".into()),
            reason: None,
            verified: Some(true),
        },
    ]
}

pub fn parse_duration_text(txt: &str) -> u64 {
    let parts: Vec<u64> = txt
        .trim()
        .split(':')
        .filter_map(|p| p.trim().parse::<u64>().ok())
        .collect();
    match parts.as_slice() {
        [m, s] => m * 60 + s,
        [h, m, s] => h * 3600 + m * 60 + s,
        _ => 0,
    }
}

pub fn format_duration(sec: u64) -> String {
    if sec == 0 {
        return "Full".to_string();
    }
    let m = sec / 60;
    let s = sec % 60;
    format!("{}:{:02}", m, s)
}

fn upgrade_thumb_url(raw: &str, video_id: &str) -> String {
    if raw.is_empty() {
        return format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", video_id);
    }
    // Upgrade w60-h60 / w120-h120 to w512-h512 on googleusercontent thumbnails
    if let Some(eq_idx) = raw.rfind("=w") {
        let prefix = &raw[..eq_idx];
        return format!("{}=w512-h512-l90-rj", prefix);
    }
    raw.to_string()
}

fn runs_to_string(runs_parent: &Value) -> String {
    if let Some(arr) = runs_parent.get("runs").and_then(|r| r.as_array()) {
        arr.iter()
            .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join("")
    } else {
        String::new()
    }
}

fn parse_responsive_item(renderer: &Value) -> Option<TrackMeta> {
    // 1. Extract videoId from playlistItemData or overlay watchEndpoint
    let video_id = renderer
        .pointer("/playlistItemData/videoId")
        .and_then(|v| v.as_str())
        .or_else(|| {
            renderer
                .pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
                .and_then(|v| v.as_str())
        })
        .or_else(|| {
            renderer
                .pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint/watchEndpoint/videoId")
                .and_then(|v| v.as_str())
        })?
        .to_string();

    if video_id.len() < 6 {
        return None;
    }

    let flex = renderer.get("flexColumns")?.as_array()?;
    let col0_text = flex
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))?;
    let title = runs_to_string(col0_text).trim().to_string();
    if title.is_empty() {
        return None;
    }

    // Parse artist, album, and duration from remaining flexColumns runs
    let mut artists: Vec<String> = Vec::new();
    let mut album = String::from("Single");
    let mut duration_sec = 0u64;
    let mut duration_text = String::new();

    for col in flex.iter().skip(1) {
        if let Some(runs) = col
            .pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
            .and_then(|r| r.as_array())
        {
            for run in runs {
                let txt = run.get("text").and_then(|t| t.as_str()).unwrap_or("").trim();
                if txt.is_empty() || txt == "•" || txt == "&" || txt == "," || txt == "Bài hát" || txt == "Song" || txt == "Video" {
                    continue;
                }
                if txt.contains(':') && parse_duration_text(txt) > 0 {
                    duration_sec = parse_duration_text(txt);
                    duration_text = txt.to_string();
                    continue;
                }
                let page_type = run
                    .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
                    .and_then(|p| p.as_str())
                    .unwrap_or("");
                if page_type.contains("ALBUM") {
                    album = txt.to_string();
                } else if page_type.contains("ARTIST") || page_type.contains("USER_CHANNEL") {
                    artists.push(txt.to_string());
                } else if artists.is_empty() && !txt.contains("lượt phát") && !txt.contains("views") {
                    artists.push(txt.to_string());
                }
            }
        }
    }

    // Also check fixedColumns for duration
    if duration_sec == 0 {
        if let Some(fixed) = renderer.get("fixedColumns").and_then(|f| f.as_array()) {
            for col in fixed {
                if let Some(text_obj) =
                    col.pointer("/musicResponsiveListItemFixedColumnRenderer/text")
                {
                    let t = runs_to_string(text_obj);
                    let d = parse_duration_text(&t);
                    if d > 0 {
                        duration_sec = d;
                        duration_text = t.trim().to_string();
                    }
                }
            }
        }
    }

    // Filter out <45s previews / shorts when duration is known
    if duration_sec > 0 && duration_sec < 45 {
        return None;
    }

    let thumb_raw = renderer
        .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
        .and_then(|t| t.as_array())
        .and_then(|arr| arr.last())
        .and_then(|t| t.get("url"))
        .and_then(|u| u.as_str())
        .unwrap_or("");

    let artist_str = if artists.is_empty() {
        "YouTube Music".to_string()
    } else {
        artists.join(", ")
    };

    Some(TrackMeta {
        id: video_id.clone(),
        video_id: video_id.clone(),
        title,
        artist: artist_str,
        album,
        duration_sec,
        duration_text: if duration_text.is_empty() {
            format_duration(duration_sec)
        } else {
            duration_text
        },
        cover_url: upgrade_thumb_url(thumb_raw, &video_id),
        cached: None,
        source: Some("ytmusic".into()),
        reason: None,
        verified: None,
    })
}

fn collect_responsive_items(val: &Value, out: &mut Vec<TrackMeta>, cap: usize) {
    if out.len() >= cap {
        return;
    }
    match val {
        Value::Object(map) => {
            if let Some(r) = map.get("musicResponsiveListItemRenderer") {
                if let Some(track) = parse_responsive_item(r) {
                    if !out.iter().any(|t| t.video_id == track.video_id) {
                        out.push(track);
                    }
                }
                return;
            }
            for v in map.values() {
                collect_responsive_items(v, out, cap);
                if out.len() >= cap {
                    break;
                }
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_responsive_items(v, out, cap);
                if out.len() >= cap {
                    break;
                }
            }
        }
        _ => {}
    }
}

// Chart playlists are returned as two-row items. Keep their upstream order.
fn chart_playlist_id(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => {
            if let Some(item) = map.get("musicTwoRowItemRenderer") {
                let id = item.pointer("/navigationEndpoint/browseEndpoint/browseId")
                    .and_then(Value::as_str)
                    .or_else(|| item.pointer("/title/runs/0/navigationEndpoint/browseEndpoint/browseId").and_then(Value::as_str));
                if let Some(id) = id.filter(|id| id.starts_with("VL")) {
                    return Some(id.to_string());
                }
            }
            map.values().find_map(chart_playlist_id)
        }
        Value::Array(items) => items.iter().find_map(chart_playlist_id),
        _ => None,
    }
}

async fn browse(state: &SharedState, body: Value) -> Option<Value> {
    state.http.post("https://music.youtube.com/youtubei/v1/browse?prettyPrint=false")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .json(&body).send().await.ok()?
        .error_for_status().ok()?.json().await.ok()
}

/// YouTube Music's first regional chart playlist, in provider order.
pub async fn regional_chart(state: &SharedState) -> Vec<TrackMeta> {
    let Some(charts) = browse(state, json!({
        "browseId": "FEmusic_charts",
        "formData": { "selectedValues": ["VN"] },
        "context": web_remix_context()
    })).await else { return Vec::new() };
    let Some(id) = chart_playlist_id(&charts) else { return Vec::new() };
    let Some(playlist) = browse(state, json!({
        "browseId": id,
        "context": web_remix_context()
    })).await else { return Vec::new() };
    let mut tracks = Vec::new();
    collect_responsive_items(&playlist, &mut tracks, 105);
    // Strictly remove AI tracks, medleys/liên khúc, and remixes from regional charts
    let clean = crate::track_filter::filter_chart_tracks(tracks);
    remember_tracks(state, &clean).await;
    clean
}

#[cfg(test)]
mod chart_tests {
    use super::*;

    #[test]
    fn finds_playlist_browse_id_and_ignores_video_ids() {
        let response = json!({
            "contents": [
                {"musicTwoRowItemRenderer": {"navigationEndpoint": {"watchEndpoint": {"videoId": "abcdefghijk"}}}},
                {"musicTwoRowItemRenderer": {"navigationEndpoint": {"browseEndpoint": {"browseId": "VLPLchart"}}}}
            ]
        });
        assert_eq!(chart_playlist_id(&response).as_deref(), Some("VLPLchart"));
    }

    #[test]
    fn missing_playlist_returns_none() {
        assert!(chart_playlist_id(&json!({"contents": []})).is_none());
    }
}

pub async fn remember_tracks(state: &SharedState, tracks: &[TrackMeta]) {
    let mut map = state.known_tracks.write().await;
    for t in tracks {
        let replace = map
            .get(&t.video_id)
            .map_or(true, |prev| prev.duration_sec == 0 && t.duration_sec > 0);
        if replace {
            map.insert(t.video_id.clone(), t.clone());
        }
    }
}

/// Fast Pure-Rust YouTube Music Song Search (~140-220ms), raw upstream results.
pub async fn search_songs_raw(state: &SharedState, query: &str) -> Vec<TrackMeta> {
    let norm = crate::lyrics::normalize_vn_music_spelling(query.trim());
    let key = norm.to_lowercase();
    if key.is_empty() {
        return Vec::new();
    }

    if let Some(hit) = state.search_cache.read().await.get(&key) {
        if hit.created_at.elapsed() < Duration::from_secs(15 * 60) {
            return hit.tracks.clone();
        }
    }

    // Protobuf filter "EgWKAQIIAWoKEAkQBRAKEAMQBA==" = YouTube Music Songs filter
    let body = json!({
        "query": norm,
        "params": "EgWKAQIIAWoKEAkQBRAKEAMQBA==",
        "context": web_remix_context()
    });

    let mut tracks = Vec::new();
    if let Ok(resp) = state
        .http
        .post("https://music.youtube.com/youtubei/v1/search?prettyPrint=false")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .json(&body)
        .send()
        .await
    {
        if let Ok(val) = resp.json::<Value>().await {
            collect_responsive_items(&val, &mut tracks, 30);
        }
    }

    // Fallback without song filter if specialized remix/indie cover had 0 ATV songs
    if tracks.is_empty() {
        let fallback_body = json!({
            "query": norm,
            "context": web_remix_context()
        });
        if let Ok(resp) = state
            .http
            .post("https://music.youtube.com/youtubei/v1/search?prettyPrint=false")
            .header("Origin", "https://music.youtube.com")
            .header("Referer", "https://music.youtube.com/")
            .json(&fallback_body)
            .send()
            .await
        {
            if let Ok(val) = resp.json::<Value>().await {
                collect_responsive_items(&val, &mut tracks, 25);
            }
        }
    }

    if !tracks.is_empty() {
        remember_tracks(state, &tracks).await;
        state.search_cache.write().await.insert(
            key,
            SearchEntry {
                tracks: tracks.clone(),
                created_at: Instant::now(),
            },
        );
    }

    tracks
}

/// Search with original-track priority: drops AI covers / AI tracks / medleys.
pub async fn search_songs(state: &SharedState, query: &str) -> Vec<TrackMeta> {
    let raw = search_songs_raw(state, query).await;
    crate::track_filter::filter_tracks(raw, crate::track_filter::SearchFilterMode::Strict, false).0
}

/// 1-Character Instant Autocomplete + Song Suggestions (~120ms)
pub async fn fetch_music_suggestions(
    state: &SharedState,
    query: &str,
) -> (Vec<String>, Vec<TrackMeta>) {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let key = trimmed.to_lowercase();

    if let Some(hit) = state.suggest_cache.read().await.get(&key) {
        if hit.created_at.elapsed() < Duration::from_secs(15 * 60) {
            return (hit.keywords.clone(), hit.songs.clone());
        }
    }

    let body = json!({
        "input": trimmed,
        "context": web_remix_context()
    });

    let mut keywords = Vec::new();
    let mut songs = Vec::new();

    if let Ok(resp) = state
        .http
        .post("https://music.youtube.com/youtubei/v1/music/get_search_suggestions?prettyPrint=false")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .json(&body)
        .send()
        .await
    {
        if let Ok(val) = resp.json::<Value>().await {
            collect_suggestion_keywords(&val, &mut keywords);
            collect_responsive_items(&val, &mut songs, 6);
        }
    }

    keywords.truncate(6);
    if !songs.is_empty() {
        remember_tracks(state, &songs).await;
    }

    state.suggest_cache.write().await.insert(
        key,
        SuggestEntry {
            keywords: keywords.clone(),
            songs: songs.clone(),
            created_at: Instant::now(),
        },
    );

    (keywords, songs)
}

fn collect_suggestion_keywords(val: &Value, out: &mut Vec<String>) {
    match val {
        Value::Object(map) => {
            if let Some(sr) = map.get("searchSuggestionRenderer") {
                if let Some(q) = sr
                    .pointer("/navigationEndpoint/searchEndpoint/query")
                    .and_then(|v| v.as_str())
                {
                    let clean = q.trim().to_string();
                    if !clean.is_empty() && !out.contains(&clean) {
                        out.push(clean);
                    }
                } else if let Some(sug) = sr.get("suggestion") {
                    let clean = runs_to_string(sug).trim().to_string();
                    if !clean.is_empty() && !out.contains(&clean) {
                        out.push(clean);
                    }
                }
                return;
            }
            for v in map.values() {
                collect_suggestion_keywords(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_suggestion_keywords(v, out);
            }
        }
        _ => {}
    }
}

/// YouTube Music Collaborative Radio Mix (RDAMVM<seedVideoId>) for Personalized Taste Recommendations!
pub async fn fetch_radio_mix(
    state: &SharedState,
    seed_video_id: &str,
    reason_tag: &str,
) -> Vec<TrackMeta> {
    if seed_video_id.is_empty() {
        return Vec::new();
    }

    let body = json!({
        "videoId": seed_video_id,
        "playlistId": format!("RDAMVM{}", seed_video_id),
        "isAudioOnly": true,
        "context": web_remix_context()
    });

    let mut out = Vec::new();
    if let Ok(resp) = state
        .http
        .post("https://music.youtube.com/youtubei/v1/next?prettyPrint=false")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .json(&body)
        .send()
        .await
    {
        if let Ok(val) = resp.json::<Value>().await {
            collect_playlist_panel_tracks(&val, seed_video_id, reason_tag, &mut out, 35);
        }
    }

    let clean = crate::track_filter::filter_chart_tracks(out);
    if !clean.is_empty() {
        remember_tracks(state, &clean).await;
    }
    clean
}

fn collect_playlist_panel_tracks(
    val: &Value,
    skip_seed_id: &str,
    reason_tag: &str,
    out: &mut Vec<TrackMeta>,
    cap: usize,
) {
    if out.len() >= cap {
        return;
    }
    match val {
        Value::Object(map) => {
            if let Some(p) = map.get("playlistPanelVideoRenderer") {
                if let Some(vid) = p.get("videoId").and_then(|v| v.as_str()) {
                    if vid != skip_seed_id && !out.iter().any(|t| t.video_id == vid) {
                        let title = p
                            .get("title")
                            .map(runs_to_string)
                            .unwrap_or_default()
                            .trim()
                            .to_string();
                        let artist_line = p
                            .get("longBylineText")
                            .or_else(|| p.get("shortBylineText"))
                            .map(runs_to_string)
                            .unwrap_or_else(|| "YouTube Music".into());
                        let parts: Vec<&str> = artist_line.split('•').map(|s| s.trim()).collect();
                        let artist = parts.first().copied().unwrap_or("YouTube Music").to_string();
                        let album = parts.get(1).copied().unwrap_or("Radio Hợp Gu").to_string();

                        let dur_txt = p
                            .get("lengthText")
                            .map(runs_to_string)
                            .unwrap_or_else(|| "3:30".into());
                        let dur_sec = parse_duration_text(&dur_txt);

                        let thumb_raw = p
                            .pointer("/thumbnail/thumbnails")
                            .and_then(|t| t.as_array())
                            .and_then(|arr| arr.last())
                            .and_then(|t| t.get("url"))
                            .and_then(|u| u.as_str())
                            .unwrap_or("");

                        if !title.is_empty() && (dur_sec == 0 || dur_sec >= 45) {
                            out.push(TrackMeta {
                                id: vid.to_string(),
                                video_id: vid.to_string(),
                                title,
                                artist,
                                album,
                                duration_sec: dur_sec,
                                duration_text: dur_txt,
                                cover_url: upgrade_thumb_url(thumb_raw, vid),
                                cached: None,
                                source: Some("ytmusic".into()),
                                reason: Some(reason_tag.to_string()),
                                verified: None,
                            });
                        }
                    }
                }
                return;
            }
            for v in map.values() {
                collect_playlist_panel_tracks(v, skip_seed_id, reason_tag, out, cap);
                if out.len() >= cap {
                    break;
                }
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_playlist_panel_tracks(v, skip_seed_id, reason_tag, out, cap);
                if out.len() >= cap {
                    break;
                }
            }
        }
        _ => {}
    }
}
