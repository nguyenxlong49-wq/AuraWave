use crate::models::{LyricLine, LyricsResponse, SharedState};
use crate::ytmusic;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const ANDROID_MUSIC_UA: &str =
    "com.google.android.apps.youtube.music/7.27.52 (Linux; U; Android 14) gzip";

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
        ("kẻ say tình 1", "Kẻ Say Tình"),
        ("Kẻ Say Tình 1", "Kẻ Say Tình"),
        ("Kẻ say tình 1", "Kẻ Say Tình"),
    ];
    for (from, to) in replacements {
        let low = s.to_lowercase();
        let pat = from.to_lowercase();
        if let Some(idx) = low.find(&pat) {
            let end = idx + pat.len();
            // Do not turn "Kẻ Say Tình 10" into "Kẻ Say Tình0"
            let next_is_digit = s[end..].chars().next().map_or(false, |c| c.is_ascii_digit());
            if !next_is_digit && s.is_char_boundary(idx) && s.is_char_boundary(end) {
                s.replace_range(idx..end, to);
            }
        }
    }
    s
}

/// Extract clean primary artist from multi-artist strings like "Erik và Kai Đinh", "Hngle, Bảo Anh", "A x B"
pub fn extract_primary_artist(raw_artist: &str) -> String {
    let mut s = raw_artist.trim().to_string();
    for sep in [",", ";", "&", " • "] {
        if let Some((left, _)) = s.split_once(sep) {
            if !left.trim().is_empty() {
                s = left.trim().to_string();
            }
        }
    }
    let lower = s.to_lowercase();
    for word_sep in [" và ", " ft.", " ft ", " feat.", " feat ", " x ", " cùng "] {
        if let Some(pos) = lower.find(word_sep) {
            if s.is_char_boundary(pos) && pos >= 2 {
                s = s[..pos].trim().to_string();
                break;
            }
        }
    }
    s.trim_end_matches(" - Topic")
        .trim_end_matches(" Official")
        .trim()
        .to_string()
}

/// Extract clean core song title & detect version tags (remix/chill/lofi/live)
pub fn extract_core_title_and_tags(raw_title: &str, raw_artist: &str) -> (String, VersionFlags) {
    let flags = VersionFlags::from_text(raw_title);
    let mut s = normalize_vn_music_spelling(raw_title);

    for sep in [" | ", "|", " // ", " • "] {
        if let Some(pos) = s.find(sep) {
            let left = s[..pos].trim();
            if left.chars().count() >= 3 {
                s = left.to_string();
            }
        }
    }

    s = strip_brackets(&s);

    let lower = s.to_lowercase();
    for marker in [
        " ft.",
        " ft ",
        " feat.",
        " feat ",
        " (cùng với",
        " cùng với ",
        " prod.",
        " - skynote",
        " skynote",
    ] {
        if let Some(pos) = lower.find(marker) {
            if s.is_char_boundary(pos) && pos >= 3 {
                s = s[..pos].trim().to_string();
                break;
            }
        }
    }

    let artist_fold = fold_vietnamese(&extract_primary_artist(raw_artist));
    if !artist_fold.is_empty() && s.contains(" - ") {
        let parts: Vec<&str> = s.split(" - ").map(|p| p.trim()).collect();
        if parts.len() >= 2 {
            let p0_fold = fold_vietnamese(parts[0]);
            let p1_fold = fold_vietnamese(parts[parts.len() - 1]);
            if p0_fold == artist_fold || (artist_fold.contains(&p0_fold) && p0_fold.len() >= 3) {
                s = parts[1..].join(" - ");
            } else if p1_fold == artist_fold
                || (artist_fold.contains(&p1_fold) && p1_fold.len() >= 3)
            {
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

    (
        if cleaned.is_empty() {
            raw_title.to_string()
        } else {
            cleaned
        },
        flags,
    )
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
            is_remix: words.contains(&"remix")
                || words.contains(&"edm")
                || words.contains(&"vinahouse"),
            is_lofi: words.contains(&"lofi"),
            is_live: words.contains(&"live")
                || words.contains(&"concert")
                || words.contains(&"skynote"),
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

    let q_words: Vec<&str> = q_fold.split_whitespace().collect();
    let c_words: Vec<&str> = c_fold.split_whitespace().collect();
    let common = q_words.iter().filter(|w| c_words.contains(w)).count();
    let max_len = q_words.len().max(c_words.len());
    if max_len == 0 {
        return false;
    }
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
    let q_first = fold_vietnamese(&extract_primary_artist(query_artist));
    let c_first = fold_vietnamese(&extract_primary_artist(cand_artist));
    if !q_first.is_empty() && (ca.contains(&q_first) || q_first.contains(&ca) || q_first == c_first)
    {
        return 0.92;
    }
    let qw: Vec<&str> = qa.split_whitespace().collect();
    let cw: Vec<&str> = ca.split_whitespace().collect();
    let overlap = qw.iter().filter(|w| cw.contains(w)).count();
    (overlap as f64) / (qw.len().max(1) as f64)
}

fn is_credit_metadata_line(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    const CREDIT_PREFIXES: &[&str] = &[
        "作词",
        "作曲",
        "编曲",
        "制作人",
        "混音",
        "母带",
        "录音",
        "监制",
        "出品",
        "和声",
        "吉他",
        "弦乐",
        "词：",
        "曲：",
        "词 :",
        "曲 :",
        "OP:",
        "OP :",
        "SP:",
        "SP :",
    ];
    CREDIT_PREFIXES.iter().any(|p| trimmed.starts_with(p))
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
        if is_credit_metadata_line(&text) {
            continue;
        }
        for t in timestamps {
            lines.push(LyricLine {
                time_sec: t,
                text: text.clone(),
            });
        }
    }
    lines.sort_by(|a, b| {
        a.time_sec
            .partial_cmp(&b.time_sec)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    lines
}

fn parse_lrc_tag(tag: &str) -> Option<f64> {
    let (min_str, sec_part) = tag.split_once(':')?;
    let mins: f64 = min_str.trim().parse().ok()?;
    let secs: f64 = sec_part.trim().replace(',', ".").parse().ok()?;
    Some(mins * 60.0 + secs)
}

/// Parses `timedLyricsData` array from `ANDROID_MUSIC` `MPLYt_...` browse response.
pub fn parse_ytmusic_timed_lyrics(val: &Value) -> Option<Vec<LyricLine>> {
    let arr = find_timed_lyrics_array(val)?;
    let mut lines = Vec::with_capacity(arr.len());
    for item in arr {
        let text = item
            .get("lyricLine")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let start_ms_opt = item
            .pointer("/cueRange/startTimeMilliseconds")
            .and_then(|v| {
                v.as_str()
                    .and_then(|s| s.parse::<f64>().ok())
                    .or_else(|| v.as_f64())
            });
        let Some(start_ms) = start_ms_opt else {
            continue;
        };
        // Skip empty 0ms placeholder headers while keeping musical interludes later in the song
        if text.is_empty() && start_ms < 500.0 {
            continue;
        }
        lines.push(LyricLine {
            time_sec: ((start_ms / 1000.0) * 1000.0).round() / 1000.0,
            text,
        });
    }
    if lines.len() >= 3 {
        Some(lines)
    } else {
        None
    }
}

fn find_timed_lyrics_array(val: &Value) -> Option<&Vec<Value>> {
    match val {
        Value::Object(map) => {
            if let Some(Value::Array(arr)) = map.get("timedLyricsData") {
                if !arr.is_empty() {
                    return Some(arr);
                }
            }
            for v in map.values() {
                if let Some(found) = find_timed_lyrics_array(v) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_timed_lyrics_array(v) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn find_mplyt_browse_id(val: &Value) -> Option<String> {
    match val {
        Value::Object(map) => {
            if let Some(Value::String(bid)) = map.get("browseId") {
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
        Value::Array(arr) => {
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

/// Source 1 (HIGHEST ACCURACY): Exact `videoId`-bound `MPLYt_...` via `ANDROID_MUSIC` (`timedLyricsData`)!
/// Millisecond-locked to the exact audio stream (studio, live SKYNote, acoustic, or chill).
async fn fetch_ytmusic_exact_lyrics(
    state: &SharedState,
    video_id: &str,
) -> (Option<LyricsResponse>, Option<LyricsResponse>) {
    if video_id.is_empty() || video_id.starts_with("sp_") {
        return (None, None);
    }

    let next_body = json!({
        "videoId": video_id,
        "context": ytmusic::web_remix_context()
    });
    let Ok(Ok(next_resp)) = tokio::time::timeout(
        Duration::from_millis(4500),
        state
            .http
            .post("https://music.youtube.com/youtubei/v1/next?prettyPrint=false")
            .header("Origin", "https://music.youtube.com")
            .header("Referer", "https://music.youtube.com/")
            .json(&next_body)
            .send(),
    )
    .await
    else {
        return (None, None);
    };
    let Ok(next_val) = next_resp.json::<Value>().await else {
        return (None, None);
    };
    let Some(browse_id) = find_mplyt_browse_id(&next_val) else {
        return (None, None);
    };

    // Query with ANDROID_MUSIC first to unlock millisecond-synced `timedLyricsData`!
    let android_browse_body = json!({
        "browseId": browse_id,
        "context": {
            "client": {
                "clientName": "ANDROID_MUSIC",
                "clientVersion": "7.27.52",
                "androidSdkVersion": 34,
                "osName": "Android",
                "osVersion": "14",
                "hl": "vi",
                "gl": "VN"
            }
        }
    });

    if let Ok(Ok(b_resp)) = tokio::time::timeout(
        Duration::from_millis(5000),
        state
            .http
            .post("https://music.youtube.com/youtubei/v1/browse?prettyPrint=false")
            .header("User-Agent", ANDROID_MUSIC_UA)
            .json(&android_browse_body)
            .send(),
    )
    .await
    {
        if let Ok(b_val) = b_resp.json::<Value>().await {
            if let Some(lines) = parse_ytmusic_timed_lyrics(&b_val) {
                let plain = lines
                    .iter()
                    .filter(|l| !l.text.is_empty() && l.text != "♪")
                    .map(|l| l.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let synced = LyricsResponse {
                    synced: true,
                    plain_text: if plain.is_empty() { None } else { Some(plain) },
                    lines,
                    source: "Timed Lyrics".to_string(),
                    matched_title: None,
                };
                return (Some(synced), None);
            }
        }
    }

    // Fallback: WEB_REMIX plain text from MPLYt
    let web_browse_body = json!({
        "browseId": browse_id,
        "context": ytmusic::web_remix_context()
    });
    if let Ok(Ok(w_resp)) = tokio::time::timeout(
        Duration::from_millis(4000),
        state
            .http
            .post("https://music.youtube.com/youtubei/v1/browse?prettyPrint=false")
            .header("Origin", "https://music.youtube.com")
            .header("Referer", "https://music.youtube.com/")
            .json(&web_browse_body)
            .send(),
    )
    .await
    {
        if let Ok(w_val) = w_resp.json::<Value>().await {
            if let Some(plain) = w_val
                .pointer("/contents/sectionListRenderer/contents/0/musicDescriptionShelfRenderer/description/runs/0/text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return (
                    None,
                    Some(LyricsResponse {
                        synced: false,
                        plain_text: Some(plain.to_string()),
                        lines: Vec::new(),
                        source: "Official Lyrics".to_string(),
                        matched_title: None,
                    }),
                );
            }
        }
    }

    (None, None)
}

/// Source 2: NetEase Cloud Music Synced LRC (huge V-Pop & Asian synced LRC coverage, e.g. Váy Cưới, Kẻ Say Tình 2 & 3)
async fn fetch_netease_synced(
    state: &SharedState,
    core_title: &str,
    artist: &str,
    target_dur: f64,
    req_flags: VersionFlags,
) -> Option<LyricsResponse> {
    let primary_artist = extract_primary_artist(artist);
    let q = if primary_artist.is_empty() {
        core_title.to_string()
    } else {
        format!("{} {}", core_title, primary_artist)
    };
    let form_body = format!(
        "s={}&type=1&offset=0&total=true&limit=6",
        urlencoding::encode(&q)
    );

    let search_resp = tokio::time::timeout(
        Duration::from_millis(4500),
        state
            .http
            .post("https://music.163.com/api/search/get")
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            )
            .header("Referer", "https://music.163.com/")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form_body)
            .send(),
    )
    .await
    .ok()?
    .ok()?;

    let search_val: Value = search_resp.json().await.ok()?;
    let songs = search_val.pointer("/result/songs")?.as_array()?;

    let mut ranked_candidates: Vec<(f64, u64, String, String)> = Vec::new();
    for sg in songs {
        let id = sg.get("id").and_then(Value::as_u64)?;
        let name = sg.get("name").and_then(Value::as_str).unwrap_or("").trim();
        if name.is_empty() || !titles_strictly_compatible(core_title, name) {
            continue;
        }
        let cand_artists: String = sg
            .get("artists")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| a.get("name").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();

        let art_sim = artist_similarity(&primary_artist, &cand_artists);
        if !primary_artist.is_empty() && art_sim < 0.45 {
            continue;
        }

        let cand_dur = sg
            .get("duration")
            .and_then(Value::as_f64)
            .map(|ms| ms / 1000.0)
            .unwrap_or(0.0);
        let dur_diff = if target_dur > 20.0 && cand_dur > 20.0 {
            (target_dur - cand_dur).abs()
        } else {
            0.0
        };
        if target_dur > 20.0 && cand_dur > 20.0 && dur_diff > 15.0 {
            continue;
        }

        let cand_flags = VersionFlags::from_text(name);
        let mut score = art_sim * 40.0 - dur_diff * 2.2;
        if req_flags.is_remix != cand_flags.is_remix {
            score -= 30.0;
        }
        if req_flags.is_lofi != cand_flags.is_lofi {
            score -= 22.0;
        }
        if req_flags.is_live != cand_flags.is_live {
            score -= 14.0;
        }
        ranked_candidates.push((score, id, name.to_string(), cand_artists));
    }

    ranked_candidates.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

    for (_, song_id, cand_name, cand_artists) in ranked_candidates.into_iter().take(2) {
        let lrc_url = format!(
            "https://music.163.com/api/song/lyric?id={}&lv=1&kv=1&tv=-1",
            song_id
        );
        let Ok(Ok(lr_resp)) = tokio::time::timeout(
            Duration::from_millis(4000),
            state
                .http
                .get(&lrc_url)
                .header("Referer", "https://music.163.com/")
                .send(),
        )
        .await
        else {
            continue;
        };
        let Ok(lr_val) = lr_resp.json::<Value>().await else {
            continue;
        };
        if let Some(raw_lrc) = lr_val.pointer("/lrc/lyric").and_then(Value::as_str) {
            let lines = parse_lrc(raw_lrc);
            if lines.len() >= 4 {
                let plain = lines
                    .iter()
                    .filter(|l| !l.text.is_empty())
                    .map(|l| l.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                return Some(LyricsResponse {
                    synced: true,
                    plain_text: Some(plain),
                    lines,
                    source: "Synced LRC".to_string(),
                    matched_title: Some(format!("{} — {}", cand_name, cand_artists)),
                });
            }
        }
    }
    None
}

/// Source 3: Scored LRCLIB search (tightened duration drift gate `<= 12s` so Live intros never lag Studio tracks!)
async fn fetch_lrclib_scored(
    state: &SharedState,
    core_title: &str,
    artist: &str,
    target_dur: f64,
    req_flags: VersionFlags,
) -> Option<LyricsResponse> {
    let primary_artist = extract_primary_artist(artist);
    let queries = vec![
        format!(
            "https://lrclib.net/api/search?track_name={}&artist_name={}",
            urlencoding::encode(core_title),
            urlencoding::encode(&primary_artist)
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
        if let Ok(Ok(resp)) = tokio::time::timeout(
            Duration::from_millis(4500),
            state
                .http
                .get(&url)
                .header("User-Agent", "AuraWave-Rust/2.4")
                .send(),
        )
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

        if !titles_strictly_compatible(core_title, &cand_title) {
            continue;
        }

        let art_sim = artist_similarity(&primary_artist, &cand_artist);
        if !primary_artist.is_empty()
            && primary_artist != "YouTube Music"
            && primary_artist != "Unknown Artist"
            && art_sim < 0.45
        {
            continue;
        }

        let cand_flags = VersionFlags::from_text(&cand_title);
        let mut score = art_sim * 40.0;

        if req_flags.is_chill != cand_flags.is_chill {
            score -= 28.0;
        }
        if req_flags.is_remix != cand_flags.is_remix {
            score -= 28.0;
        }
        if req_flags.is_lofi != cand_flags.is_lofi {
            score -= 22.0;
        }
        if req_flags.is_live != cand_flags.is_live {
            score -= 24.0;
        }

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
            if dur_diff <= 2.5 {
                score += 48.0;
            } else if dur_diff <= 7.0 {
                score += 24.0;
            } else {
                score -= (dur_diff * 1.6).min(55.0);
            }
        }

        if let Some(ref lrc) = item.synced_lyrics {
            let lines = parse_lrc(lrc);
            // Tightened from 35s -> 12s so misaligned live/extended editions don't cause 2-5s lyric delay
            if !lines.is_empty() && (target_dur <= 20.0 || dur_diff <= 12.0) {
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

/// Source 4: Manual Timed Captions on the exact `videoId` via `WEB_REMIX` player
async fn fetch_youtube_timed_captions(
    state: &SharedState,
    video_id: &str,
) -> Option<LyricsResponse> {
    if video_id.is_empty() || video_id.starts_with("sp_") {
        return None;
    }
    let body = json!({
        "videoId": video_id,
        "context": ytmusic::web_remix_context()
    });

    let resp = tokio::time::timeout(
        Duration::from_millis(4500),
        state
            .http
            .post("https://music.youtube.com/youtubei/v1/player?prettyPrint=false")
            .header("Origin", "https://music.youtube.com")
            .header("Referer", "https://music.youtube.com/")
            .json(&body)
            .send(),
    )
    .await
    .ok()?
    .ok()?;

    let val: Value = resp.json().await.ok()?;
    let tracks = val
        .pointer("/captions/playerCaptionsTracklistRenderer/captionTracks")?
        .as_array()?;
    if tracks.is_empty() {
        return None;
    }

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

    let cap_json: Value = state
        .http
        .get(&json3_url)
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
            source: "Timed Subtitles".to_string(),
            matched_title: None,
        })
    } else {
        None
    }
}

/// Master Multi-Source Millisecond-Synced Lyrics Resolver
pub async fn resolve_lyrics(
    state: &SharedState,
    video_id: &str,
    raw_title: &str,
    raw_artist: &str,
    duration_sec: f64,
) -> LyricsResponse {
    // If `video_id` is a `sp_xxxxxxxx` chart virtual ID, resolve to real `videoId` first so MPLYt timed lyrics hit!
    let mut eff_vid = video_id.to_string();
    let mut eff_dur = duration_sec;
    if video_id.starts_with("sp_") {
        if let Some(real) = crate::spotify_charts::resolve_virtual_video_id(state, video_id).await {
            eff_vid = real.video_id;
            if eff_dur <= 1.0 && real.duration_sec > 0 {
                eff_dur = real.duration_sec as f64;
            }
        }
    }

    let cache_key = format!(
        "{}|{}|{}|{}",
        eff_vid,
        raw_title.to_lowercase(),
        raw_artist.to_lowercase(),
        eff_dur as u64
    );
    if let Some(hit) = state.lyrics_cache.read().await.get(&cache_key) {
        return hit.clone();
    }

    let (core_title, flags) = extract_core_title_and_tags(raw_title, raw_artist);

    // 1. Race exact `videoId`-bound `ANDROID_MUSIC` Timed Lyrics against NetEase + LRCLIB!
    let ((ytm_timed, ytm_plain), netease_res, lrc_res) = tokio::join!(
        fetch_ytmusic_exact_lyrics(state, &eff_vid),
        fetch_netease_synced(state, &core_title, raw_artist, eff_dur, flags),
        fetch_lrclib_scored(state, &core_title, raw_artist, eff_dur, flags),
    );

    // Priority 1: Exact `videoId`-locked `MPLYt` `timedLyricsData` (0.00s intro offset drift!)
    if let Some(timed) = ytm_timed {
        state
            .lyrics_cache
            .write()
            .await
            .insert(cache_key, timed.clone());
        return timed;
    }

    // Priority 2: NetEase duration-matched synced LRC
    if let Some(ne) = netease_res {
        state
            .lyrics_cache
            .write()
            .await
            .insert(cache_key, ne.clone());
        return ne;
    }

    // Priority 3: Tight-duration LRCLIB synced LRC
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

    // Priority 4: Manual timed subtitles on the video
    if let Some(yt_caps) = fetch_youtube_timed_captions(state, &eff_vid).await {
        state
            .lyrics_cache
            .write()
            .await
            .insert(cache_key, yt_caps.clone());
        return yt_caps;
    }

    // Priority 5: Canonical YouTube Music search if `eff_vid` was missing or colloquial query was used
    let canonical_search = ytmusic::search_songs(
        state,
        &format!(
            "{} {}",
            normalize_vn_music_spelling(raw_title),
            extract_primary_artist(raw_artist)
        ),
    )
    .await;
    if let Some(first) = canonical_search.first() {
        if first.video_id != eff_vid {
            if let (Some(canon_timed), _) = fetch_ytmusic_exact_lyrics(state, &first.video_id).await
            {
                state
                    .lyrics_cache
                    .write()
                    .await
                    .insert(cache_key, canon_timed.clone());
                return canon_timed;
            }
        }
    }

    // Priority 6: Verified plain text lyrics
    if let Some(plain_ytm) = ytm_plain {
        state
            .lyrics_cache
            .write()
            .await
            .insert(cache_key, plain_ytm.clone());
        return plain_ytm;
    }
    if let Some(plain_lrc) = lrc_res {
        state
            .lyrics_cache
            .write()
            .await
            .insert(cache_key, plain_lrc.clone());
        return plain_lrc;
    }

    LyricsResponse {
        synced: false,
        plain_text: None,
        lines: Vec::new(),
        source: "none".to_string(),
        matched_title: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ytmusic_android_timed_lyrics_data_in_milliseconds() {
        let payload = json!({
            "contents": {
                "elementRenderer": {
                    "newElement": {
                        "type": {
                            "componentType": {
                                "model": {
                                    "timedLyricsModel": {
                                        "lyricsData": {
                                            "timedLyricsData": [
                                                {
                                                    "lyricLine": "Phút giây nhìn em trong váy trắng",
                                                    "cueRange": { "startTimeMilliseconds": "1710", "endTimeMilliseconds": "5510" }
                                                },
                                                {
                                                    "lyricLine": "Nói những lời hẹn ước chân thành",
                                                    "cueRange": { "startTimeMilliseconds": "5510", "endTimeMilliseconds": "9150" }
                                                },
                                                {
                                                    "lyricLine": "Phút giây này anh đã chờ đợi rất lâu",
                                                    "cueRange": { "startTimeMilliseconds": "9150", "endTimeMilliseconds": "13470" }
                                                }
                                            ]
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });

        let parsed = parse_ytmusic_timed_lyrics(&payload).expect("should parse timedLyricsData");
        assert_eq!(parsed.len(), 3);
        assert!((parsed[0].time_sec - 1.71).abs() < 0.001);
        assert_eq!(parsed[0].text, "Phút giây nhìn em trong váy trắng");
        assert!((parsed[1].time_sec - 5.51).abs() < 0.001);
    }

    #[test]
    fn strips_chinese_credit_headers_from_lrc_and_splits_vietnamese_va_artists() {
        let raw_lrc = "[00:00.000] 作词 : Lê Cương\n[00:01.000] 作曲 : Lê Cương\n[00:21.100] Tim vẫn còn muốn giữ\n[00:24.020] Nhưng lý trí anh lại muốn chối từ";
        let lines = parse_lrc(raw_lrc);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Tim vẫn còn muốn giữ");
        assert!((lines[0].time_sec - 21.10).abs() < 0.001);

        assert_eq!(extract_primary_artist("Erik và Kai Đinh"), "Erik");
        assert!(artist_similarity("Erik và Kai Đinh", "Erik, Kai Đinh") > 0.9);
    }
}
