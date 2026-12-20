use crate::models::{LyricLine, LyricsResponse, SharedState};
use crate::ytmusic;
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrclibItem {
    track_name: Option<String>,
    artist_name: Option<String>,
    duration: Option<f64>,
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
}

/// Remove Vietnamese diacritics so "Kẻ Say Tình" and "Ke Say Tinh" compare identically
pub fn fold_vietnamese(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let lower = ch.to_lowercase().next().unwrap_or(ch);
        let mapped = match lower {
            'à' | 'á' | 'ạ' | 'ả' | 'ã' | 'â' | 'ầ' | 'ấ' | 'ậ' | 'ẩ' | 'ẫ' | 'ă' | 'ằ'
            | 'ắ' | 'ặ' | 'ẳ' | 'ẵ' => 'a',
            'è' | 'é' | 'ẹ' | 'ẻ' | 'ẽ' | 'ê' | 'ề' | 'ế' | 'ệ' | 'ể' | 'ễ' => 'e',
            'ì' | 'í' | 'ị' | 'ỉ' | 'ĩ' => 'i',
            'ò' | 'ó' | 'ọ' | 'ỏ' | 'õ' | 'ô' | 'ồ' | 'ố' | 'ộ' | 'ổ' | 'ỗ' | 'ơ' | 'ờ'
            | 'ớ' | 'ợ' | 'ở' | 'ỡ' => 'o',
            'ù' | 'ú' | 'ụ' | 'ủ' | 'ũ' | 'ư' | 'ừ' | 'ứ' | 'ự' | 'ử' | 'ữ' => 'u',
            'ỳ' | 'ý' | 'ỵ' | 'ỷ' | 'ỹ' => 'y',
            'đ' => 'd',
            c if c.is_ascii_alphanumeric() => c,
            _ => ' ',
        };
        out.push(mapped);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Normalize common Vietnamese colloquial / typo song queries (e.g. "đi chốn" -> "đi trốn")
pub fn normalize_vn_music_spelling(raw: &str) -> String {
    let mut s = raw.to_string();
    let replacements = [
        ("đi chốn", "đi trốn"),
        ("Đi Chốn", "Đi Trốn"),
        ("Đi chốn", "Đi trốn"),
        ("DI CHON", "ĐI TRỐN"),
        ("đi trốn với anh", "Đưa Nhau Đi Trốn"),
        ("Đi trốn với anh", "Đưa Nhau Đi Trốn"),
        ("Đi Trốn Với Anh", "Đưa Nhau Đi Trốn"),
        ("đi chốn với anh", "Đưa Nhau Đi Trốn"),
        ("Đi chốn với anh", "Đưa Nhau Đi Trốn"),
        ("Đi Chốn Với Anh", "Đưa Nhau Đi Trốn"),
    ];
    for (from, to) in replacements {
        if s.to_lowercase().contains(&from.to_lowercase()) {
            // Case-insensitive replace
            let low = s.to_lowercase();
            let pat = from.to_lowercase();
            if let Some(idx) = low.find(&pat) {
                let end = idx + pat.len();
                // Ensure char boundaries
                if s.is_char_boundary(idx) && s.is_char_boundary(end) {
                    s.replace_range(idx..end, to);
                }
            }
        }
    }
    s
}

/// Extract clean core song title & detect version tags (remix/chill/lofi/live)
pub fn extract_core_title_and_tags(raw_title: &str, raw_artist: &str) -> (String, VersionFlags) {
    let flags = VersionFlags::from_text(raw_title);
    let mut s = normalize_vn_music_spelling(raw_title);

    // Strip everything after '|' or '//' (common in V-Pop YouTube titles: "KẺ SAY TÌNH | QUỐC THIÊN | LIVE")
    for sep in [" | ", "|", " // ", " • "] {
        if let Some(pos) = s.find(sep) {
            let left = s[..pos].trim();
            if left.chars().count() >= 3 {
                s = left.to_string();
            }
        }
    }

    // Strip parenthesized / bracketed metadata like (Official MV), [M/V], (Lyrics), (Remix), etc.
    s = strip_brackets(&s);

    // Strip "ft.", "feat.", "cùng với", "prod."
    let lower = s.to_lowercase();
    for marker in [" ft.", " ft ", " feat.", " feat ", " (cùng với", " cùng với ", " prod."] {
        if let Some(pos) = lower.find(marker) {
            if s.is_char_boundary(pos) && pos >= 3 {
                s = s[..pos].trim().to_string();
                break;
            }
        }
    }

    // If title has "Artist - Song" or "Song - Artist", strip the artist segment!
    let artist_fold = fold_vietnamese(raw_artist.split(',').next().unwrap_or(""));
    if !artist_fold.is_empty() && s.contains(" - ") {
        let parts: Vec<&str> = s.split(" - ").map(|p| p.trim()).collect();
        if parts.len() >= 2 {
            let p0_fold = fold_vietnamese(parts[0]);
            let p1_fold = fold_vietnamese(parts[parts.len() - 1]);
            if p0_fold == artist_fold || artist_fold.contains(&p0_fold) && p0_fold.len() >= 3 {
                s = parts[1..].join(" - ");
            } else if p1_fold == artist_fold || artist_fold.contains(&p1_fold) && p1_fold.len() >= 3 {
                s = parts[..parts.len() - 1].join(" - ");
            }
        }
    }

    let cleaned = s
        .replace("Official Music Video", "")
        .replace("Official Audio", "")
        .replace("Official Lyric Video", "")
        .replace("MV", "")
        .trim()
        .trim_matches(|c: char| c == '-' || c == '–' || c.is_whitespace())
        .to_string();

    (if cleaned.is_empty() { raw_title.to_string() } else { cleaned }, flags)
}

fn strip_brackets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut depth_round = 0i32;
    let mut depth_square = 0i32;
    for ch in input.chars() {
        match ch {
            '(' => depth_round += 1,
            ')' => {
                if depth_round > 0 {
                    depth_round -= 1;
                }
            }
            '[' => depth_square += 1,
            ']' => {
                if depth_square > 0 {
                    depth_square -= 1;
                }
            }
            _ => {
                if depth_round == 0 && depth_square == 0 {
                    out.push(ch);
                }
            }
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Debug, Clone, Copy, Default)]
pub struct VersionFlags {
    pub is_chill: bool,
    pub is_remix: bool,
    pub is_lofi: bool,
    pub is_live: bool,
}

impl VersionFlags {
    pub fn from_text(t: &str) -> Self {
        let f = fold_vietnamese(t);
        let words: Vec<&str> = f.split_whitespace().collect();
        Self {
            is_chill: words.contains(&"chill"),
            is_remix: words.contains(&"remix") || words.contains(&"edm") || words.contains(&"vinahouse"),
            is_lofi: words.contains(&"lofi"),
            is_live: words.contains(&"live") || words.contains(&"concert"),
        }
    }
}

/// Strict title match: prevents "Ke Say Tinh" from matching "Ke Say Tinh 2" or "Say Tinh"!
fn titles_strictly_compatible(query_core: &str, candidate_raw: &str) -> bool {
    let (cand_core, _) = extract_core_title_and_tags(candidate_raw, "");
    let q_fold = fold_vietnamese(query_core);
    let c_fold = fold_vietnamese(&cand_core);
    if q_fold.is_empty() || c_fold.is_empty() {
        return false;
    }

    // Extract numeric tokens (e.g. "2", "3", "part 2"): must match exactly!
    let q_nums: Vec<&str> = q_fold
        .split_whitespace()
        .filter(|w| w.chars().all(|c| c.is_ascii_digit()))
        .collect();
    let c_nums: Vec<&str> = c_fold
        .split_whitespace()
        .filter(|w| w.chars().all(|c| c.is_ascii_digit()))
        .collect();
    if q_nums != c_nums {
        return false;
    }

    if q_fold == c_fold {
        return true;
    }

    // Token Jaccard / containment check
    let q_words: Vec<&str> = q_fold.split_whitespace().collect();
    let c_words: Vec<&str> = c_fold.split_whitespace().collect();
    let common = q_words.iter().filter(|w| c_words.contains(w)).count();
    let max_len = q_words.len().max(c_words.len());
    if max_len == 0 {
        return false;
    }
    // Require >= 75% word overlap so "Say Tinh" (2/3 = 66%) NEVER matches "Ke Say Tinh"!
    (common as f64) / (max_len as f64) >= 0.75
}

fn artist_similarity(query_artist: &str, cand_artist: &str) -> f64 {
    let qa = fold_vietnamese(query_artist);
    let ca = fold_vietnamese(cand_artist);
    if qa.is_empty() || ca.is_empty() {
        return 0.3;
    }
    if qa == ca || qa.contains(&ca) || ca.contains(&qa) {
        return 1.0;
    }
    // Check primary artist before comma/feat
    let q_first = fold_vietnamese(query_artist.split([',', ';', '&']).next().unwrap_or(""));
    if !q_first.is_empty() && (ca.contains(&q_first) || q_first.contains(&ca)) {
        return 0.9;
    }
    let qw: Vec<&str> = qa.split_whitespace().collect();
    let cw: Vec<&str> = ca.split_whitespace().collect();
    let overlap = qw.iter().filter(|w| cw.contains(w)).count();
    (overlap as f64) / (qw.len().max(1) as f64)
}

pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    for raw_line in lrc.lines() {
        let mut rest = raw_line.trim();
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            if let Some(end_idx) = rest.find(']') {
                let tag = &rest[1..end_idx];
                if let Some(sec) = parse_lrc_tag(tag) {
                    timestamps.push(sec);
                    rest = &rest[end_idx + 1..];
                    continue;
                }
            }
            break;
        }
        let text = rest.trim().to_string();
        for t in timestamps {
            lines.push(LyricLine {
                time_sec: t,
                text: text.clone(),
            });
        }
    }
    lines.sort_by(|a, b| a.time_sec.partial_cmp(&b.time_sec).unwrap_or(std::cmp::Ordering::Equal));
    lines
}

fn parse_lrc_tag(tag: &str) -> Option<f64> {
    let (min_str, sec_part) = tag.split_once(':')?;
    let mins: f64 = min_str.trim().parse().ok()?;
    let secs: f64 = sec_part.trim().replace(',', ".").parse().ok()?;
    Some(mins * 60.0 + secs)
}

/// Source 1: Scored LRCLIB search (matches exact song, penalizes Chill/Remix mismatch & duration drift)
async fn fetch_lrclib_scored(
    state: &SharedState,
    core_title: &str,
    artist: &str,
    target_dur: f64,
    req_flags: VersionFlags,
) -> Option<LyricsResponse> {
    let primary_artist = artist.split(',').next().unwrap_or(artist).trim();
    let queries = vec![
        format!(
            "https://lrclib.net/api/search?track_name={}&artist_name={}",
            urlencoding::encode(core_title),
            urlencoding::encode(primary_artist)
        ),
        format!(
            "https://lrclib.net/api/search?q={}",
            urlencoding::encode(&format!("{} {}", core_title, primary_artist))
        ),
        format!(
            "https://lrclib.net/api/search?track_name={}",
            urlencoding::encode(core_title)
        ),
    ];

    let mut all_candidates: Vec<LrclibItem> = Vec::new();
    for url in queries {
        if let Ok(resp) = state
            .http
            .get(&url)
            .header("User-Agent", "AuraWave-Rust/2.1")
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(mut items) = resp.json::<Vec<LrclibItem>>().await {
                    all_candidates.append(&mut items);
                }
            }
        }
        if all_candidates.len() >= 10 {
            break;
        }
    }

    if all_candidates.is_empty() {
        return None;
    }

    let mut best_synced: Option<(f64, LyricsResponse)> = None;
    let mut best_plain: Option<(f64, LyricsResponse)> = None;

    for item in all_candidates {
        let cand_title = item.track_name.clone().unwrap_or_default();
        let cand_artist = item.artist_name.clone().unwrap_or_default();

        // Hard gate 1: Title must represent the SAME song (blocks "Kẻ Say Tình 2" for "Kẻ Say Tình"!)
        if !titles_strictly_compatible(core_title, &cand_title) {
            continue;
        }

        // Hard gate 2: Artist similarity must be reasonable if query had a real artist
        let art_sim = artist_similarity(primary_artist, &cand_artist);
        if !primary_artist.is_empty()
            && primary_artist != "YouTube Music"
            && primary_artist != "Unknown Artist"
            && art_sim < 0.45
        {
            continue;
        }

        let cand_flags = VersionFlags::from_text(&cand_title);
        let mut score = art_sim * 40.0;

        // Version compatibility penalty (fixes "Đưa Nhau Đi Trốn (Chill Version)" +6.3s delay!)
        if req_flags.is_chill != cand_flags.is_chill {
            score -= 28.0;
        }
        if req_flags.is_remix != cand_flags.is_remix {
            score -= 25.0;
        }
        if req_flags.is_lofi != cand_flags.is_lofi {
            score -= 22.0;
        }
        if req_flags.is_live != cand_flags.is_live {
            score -= 18.0;
        }

        // Duration proximity bonus / drift penalty!
        let dur_diff = if target_dur > 20.0 {
            if let Some(cd) = item.duration {
                if cd > 20.0 {
                    (target_dur - cd).abs()
                } else {
                    15.0
                }
            } else {
                15.0
            }
        } else {
            0.0
        };

        if target_dur > 20.0 {
            if dur_diff <= 3.0 {
                score += 45.0; // Exact audio edition match!
            } else if dur_diff <= 8.0 {
                score += 25.0;
            } else {
                score -= (dur_diff * 0.9).min(45.0);
            }
        }

        if let Some(ref lrc) = item.synced_lyrics {
            let lines = parse_lrc(lrc);
            // If duration differs by >35s (e.g. a 5:40 EDM remix vs 3:20 ballad), synced timestamps would be completely misaligned!
            if !lines.is_empty() && (target_dur <= 20.0 || dur_diff <= 35.0) {
                let candidate_resp = LyricsResponse {
                    synced: true,
                    plain_text: item.plain_lyrics.clone(),
                    lines,
                    source: "LRCLIB".to_string(),
                    matched_title: Some(format!("{} — {}", cand_title, cand_artist)),
                };
                if best_synced.as_ref().map_or(true, |(bs, _)| score > *bs) {
                    best_synced = Some((score, candidate_resp));
                }
            }
        }

        if let Some(ref plain) = item.plain_lyrics {
            let trimmed = plain.trim();
            if !trimmed.is_empty() {
                let candidate_resp = LyricsResponse {
                    synced: false,
                    plain_text: Some(trimmed.to_string()),
                    lines: Vec::new(),
                    source: "LRCLIB".to_string(),
                    matched_title: Some(format!("{} — {}", cand_title, cand_artist)),
                };
                if best_plain.as_ref().map_or(true, |(bp, _)| score > *bp) {
                    best_plain = Some((score, candidate_resp));
                }
            }
        }
    }

    if let Some((_, synced_resp)) = best_synced {
        return Some(synced_resp);
    }
    best_plain.map(|(_, plain_resp)| plain_resp)
}

/// Source 2: YouTube Native Timed Captions (synced to the EXACT YouTube videoId, including MV intros & Live performances!)
async fn fetch_youtube_timed_captions(
    state: &SharedState,
    video_id: &str,
) -> Option<LyricsResponse> {
    if video_id.is_empty() {
        return None;
    }
    let ua = "com.google.android.youtube/20.10.38 (Linux; U; Android 14) gzip";
    let body = json!({
        "videoId": video_id,
        "context": {
            "client": {
                "clientName": "ANDROID",
                "clientVersion": "20.10.38",
                "androidSdkVersion": 34,
                "osName": "Android",
                "osVersion": "14",
                "hl": "vi",
                "gl": "VN"
            }
        }
    });

    let resp = state
        .http
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .header("User-Agent", ua)
        .header("X-YouTube-Client-Name", "3")
        .header("X-YouTube-Client-Version", "20.10.38")
        .json(&body)
        .send()
        .await
        .ok()?;

    let val: serde_json::Value = resp.json().await.ok()?;
    let tracks = val
        .pointer("/captions/playerCaptionsTracklistRenderer/captionTracks")?
        .as_array()?;
    if tracks.is_empty() {
        return None;
    }

    // Prefer manual human captions (not "asr" auto-generated) in Vietnamese or English
    let chosen = tracks
        .iter()
        .find(|t| {
            t.get("kind").and_then(|k| k.as_str()) != Some("asr")
                && t.get("languageCode")
                    .and_then(|l| l.as_str())
                    .map_or(false, |l| l.starts_with("vi"))
        })
        .or_else(|| {
            tracks
                .iter()
                .find(|t| t.get("kind").and_then(|k| k.as_str()) != Some("asr"))
        })?;

    let base_url = chosen.get("baseUrl")?.as_str()?;
    let json3_url = if base_url.contains("fmt=") {
        base_url.to_string()
    } else {
        format!("{}&fmt=json3", base_url)
    };

    let cap_json: serde_json::Value = state
        .http
        .get(&json3_url)
        .header("User-Agent", ua)
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;

    let events = cap_json.get("events")?.as_array()?;
    let mut lines = Vec::new();
    for ev in events {
        let start_ms = ev.get("tStartMs").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if let Some(segs) = ev.get("segs").and_then(|s| s.as_array()) {
            let text: String = segs
                .iter()
                .filter_map(|s| s.get("utf8").and_then(|u| u.as_str()))
                .collect::<Vec<_>>()
                .join("")
                .replace('\n', " ")
                .trim()
                .to_string();
            if !text.is_empty() && text.len() > 1 {
                lines.push(LyricLine {
                    time_sec: (start_ms / 1000.0 * 100.0).round() / 100.0,
                    text,
                });
            }
        }
    }

    if lines.len() >= 5 {
        let plain = lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        Some(LyricsResponse {
            synced: true,
            plain_text: Some(plain),
            lines,
            source: "YouTube Timed Subtitles".to_string(),
            matched_title: None,
        })
    } else {
        None
    }
}

/// Source 3: YouTube Music Built-in Official Lyrics Tab (MPLYt_... via WEB_REMIX next + browse)
async fn fetch_ytmusic_official_lyrics(
    state: &SharedState,
    video_id: &str,
) -> Option<LyricsResponse> {
    if video_id.is_empty() {
        return None;
    }
    let next_body = json!({
        "videoId": video_id,
        "context": ytmusic::web_remix_context()
    });
    let next_val: serde_json::Value = state
        .http
        .post("https://music.youtube.com/youtubei/v1/next?prettyPrint=false")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .json(&next_body)
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;

    // Walk JSON looking for browseId starting with "MPLYt"
    let browse_id = find_mplyt_browse_id(&next_val)?;

    let browse_body = json!({
        "browseId": browse_id,
        "context": ytmusic::web_remix_context()
    });
    let browse_val: serde_json::Value = state
        .http
        .post("https://music.youtube.com/youtubei/v1/browse?prettyPrint=false")
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .json(&browse_body)
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;

    let plain = browse_val
        .pointer("/contents/sectionListRenderer/contents/0/musicDescriptionShelfRenderer/description/runs/0/text")
        .and_then(|v| v.as_str())?
        .trim()
        .to_string();

    if plain.is_empty() {
        None
    } else {
        Some(LyricsResponse {
            synced: false,
            plain_text: Some(plain),
            lines: Vec::new(),
            source: "YouTube Music Lyrics".to_string(),
            matched_title: None,
        })
    }
}

fn find_mplyt_browse_id(val: &serde_json::Value) -> Option<String> {
    match val {
        serde_json::Value::Object(map) => {
            if let Some(serde_json::Value::String(bid)) = map.get("browseId") {
                if bid.starts_with("MPLYt") {
                    return Some(bid.clone());
                }
            }
            for v in map.values() {
                if let Some(found) = find_mplyt_browse_id(v) {
                    return Some(found);
                }
            }
            None
        }
        serde_json::Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_mplyt_browse_id(v) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

/// Master Multi-Source Lyrics Resolver
pub async fn resolve_lyrics(
    state: &SharedState,
    video_id: &str,
    raw_title: &str,
    raw_artist: &str,
    duration_sec: f64,
) -> LyricsResponse {
    let cache_key = format!(
        "{}|{}|{}|{}",
        video_id,
        raw_title.to_lowercase(),
        raw_artist.to_lowercase(),
        duration_sec as u64
    );
    if let Some(hit) = state.lyrics_cache.read().await.get(&cache_key) {
        return hit.clone();
    }

    let (core_title, flags) = extract_core_title_and_tags(raw_title, raw_artist);

    // 1. Try scored LRCLIB on cleaned title
    let lrc_res = fetch_lrclib_scored(state, &core_title, raw_artist, duration_sec, flags).await;
    if let Some(ref res) = lrc_res {
        if res.synced {
            state
                .lyrics_cache
                .write()
                .await
                .insert(cache_key, res.clone());
            return res.clone();
        }
    }

    // 2. If LRCLIB lacked synced lyrics (e.g. "Kẻ Say Tình" or Live MV), check YouTube manual timed captions for this exact videoId!
    if let Some(yt_caps) = fetch_youtube_timed_captions(state, video_id).await {
        state
            .lyrics_cache
            .write()
            .await
            .insert(cache_key, yt_caps.clone());
        return yt_caps;
    }

    // 3. If user searched colloquial title (e.g. "đi chốn với anh"), resolve canonical YouTube Music song title and re-check LRCLIB!
    if lrc_res.is_none() {
        let canonical_search = ytmusic::search_songs(
            state,
            &format!("{} {}", normalize_vn_music_spelling(raw_title), raw_artist),
        )
        .await;
        if let Some(first) = canonical_search.first() {
            let (canon_core, canon_flags) =
                extract_core_title_and_tags(&first.title, &first.artist);
            if fold_vietnamese(&canon_core) != fold_vietnamese(&core_title) {
                let target_d = if duration_sec > 20.0 {
                    duration_sec
                } else {
                    first.duration_sec as f64
                };
                if let Some(canon_lrc) =
                    fetch_lrclib_scored(state, &canon_core, &first.artist, target_d, canon_flags)
                        .await
                {
                    state
                        .lyrics_cache
                        .write()
                        .await
                        .insert(cache_key, canon_lrc.clone());
                    return canon_lrc;
                }
            }
        }
    }

    // 4. Return LRCLIB verified plain lyrics (e.g. true "Kẻ Say Tình" lyrics — NOT wrong "Kẻ Say Tình 2"!)
    if let Some(plain_res) = lrc_res {
        state
            .lyrics_cache
            .write()
            .await
            .insert(cache_key, plain_res.clone());
        return plain_res;
    }

    // 5. Fallback to YouTube Music official lyrics tab (MPLYt_...)
    if let Some(ytm_plain) = fetch_ytmusic_official_lyrics(state, video_id).await {
        state
            .lyrics_cache
            .write()
            .await
            .insert(cache_key, ytm_plain.clone());
        return ytm_plain;
    }

    LyricsResponse {
        synced: false,
        plain_text: None,
        lines: Vec::new(),
        source: "none".to_string(),
        matched_title: None,
    }
}
