use crate::models::{SharedState, TrackMeta};
use crate::{logger, stream, verified_registry, ytmusic};
use futures_util::stream::{self as fut_stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

const CHART_CACHE_TTL: Duration = Duration::from_secs(45 * 60);
const CHART_TARGET_COUNT: usize = 100;
const EAGER_RESOLVE_BATCH: usize = 8;
const VAULT_RESOLUTIONS_KEY: &str = "chart_audio_resolutions_v2";
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const TOP50_VN_PLAYLIST_ID: &str = "37i9dQZEVXbLdGSmz6xilI";
const TOP50_GLOBAL_PLAYLIST_ID: &str = "37i9dQZEVXbMDoHDwVN2tF";
const KWORB_VN_DAILY_URL: &str = "https://kworb.net/spotify/country/vn_daily.html";
const KWORB_GLOBAL_DAILY_URL: &str = "https://kworb.net/spotify/country/global_daily.html";
const PUBLIC_CHARTS_FALLBACK_API: &str =
    "https://charts-spotify-com-service.spotify.com/public/v0/charts";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartRegion {
    Domestic,
    Global,
}

impl ChartRegion {
    pub fn from_param(raw: Option<&str>) -> Self {
        match raw.unwrap_or("vn").trim().to_ascii_lowercase().as_str() {
            "global" | "spotify-global" | "spotify_global" | "intl" | "world" => Self::Global,
            _ => Self::Domestic,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Domestic => "vn",
            Self::Global => "global",
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Domestic => "Bảng xếp hạng · Trong nước",
            Self::Global => "Bảng xếp hạng · Toàn cầu",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartTrackDto {
    #[serde(flatten)]
    pub track: TrackMeta,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chart_rank: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rank_change: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daily_streams: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weekly_streams: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_streams: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSpotifyChartEntry {
    pub rank: u32,
    pub rank_change: Option<String>,
    pub spotify_track_id: Option<String>,
    pub title: String,
    pub artist: String,
    pub primary_artist: String,
    pub duration_sec: Option<u64>,
    pub daily_streams: Option<u64>,
    pub weekly_streams: Option<u64>,
    pub total_streams: Option<u64>,
    pub cover_hint: Option<String>,
}

#[derive(Clone)]
struct ChartCacheItem {
    entries: Vec<RawSpotifyChartEntry>,
    created_at: Instant,
}

fn chart_cache() -> &'static RwLock<HashMap<String, ChartCacheItem>> {
    static CACHE: OnceLock<RwLock<HashMap<String, ChartCacheItem>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn virtual_entry_map() -> &'static RwLock<HashMap<String, RawSpotifyChartEntry>> {
    static VMAP: OnceLock<RwLock<HashMap<String, RawSpotifyChartEntry>>> = OnceLock::new();
    VMAP.get_or_init(|| RwLock::new(HashMap::new()))
}

fn resolved_audio_map() -> &'static RwLock<HashMap<String, TrackMeta>> {
    static RMAP: OnceLock<RwLock<HashMap<String, TrackMeta>>> = OnceLock::new();
    RMAP.get_or_init(|| RwLock::new(HashMap::new()))
}

fn cover_url_cache() -> &'static RwLock<HashMap<String, String>> {
    static CMAP: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();
    CMAP.get_or_init(|| RwLock::new(HashMap::new()))
}

static VAULT_HYDRATED: AtomicBool = AtomicBool::new(false);
static BG_VN_RUNNING: AtomicBool = AtomicBool::new(false);
static BG_GLOBAL_RUNNING: AtomicBool = AtomicBool::new(false);

async fn ensure_vault_hydrated(state: &SharedState) {
    if VAULT_HYDRATED.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(saved) = state
        .vault
        .get_decrypted::<HashMap<String, TrackMeta>>(VAULT_RESOLUTIONS_KEY)
    {
        let mut guard = resolved_audio_map().write().await;
        for (k, v) in saved {
            guard.entry(k).or_insert(v);
        }
    }
}

async fn persist_resolutions_to_vault(state: &SharedState) {
    let snapshot: HashMap<String, TrackMeta> = {
        let guard = resolved_audio_map().read().await;
        if guard.len() > 600 {
            guard
                .iter()
                .take(600)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        } else {
            guard.clone()
        }
    };
    let _ = state.vault.put_encrypted(VAULT_RESOLUTIONS_KEY, &snapshot);
}

/// Generates an exact 11-character `[A-Za-z0-9_]` virtual ID (`sp_xxxxxxxx`) that passes
/// `sanitize_video_id` everywhere and deterministically identifies a chart song before/during background resolution.
pub fn virtual_chart_video_id(entry: &RawSpotifyChartEntry) -> String {
    const BASE62: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let seed = entry
        .spotify_track_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|s| format!("sid:{}", s))
        .unwrap_or_else(|| {
            format!(
                "ta:{}|{}",
                entry.title.to_lowercase(),
                entry.primary_artist.to_lowercase()
            )
        });

    let mut hash: u64 = 0xcbf29ce484222325;
    for b in seed.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }

    let mut out = String::with_capacity(11);
    out.push_str("sp_");
    let mut n = hash;
    for _ in 0..8 {
        let idx = (n % 62) as usize;
        out.push(BASE62[idx] as char);
        n /= 62;
    }
    out
}

pub fn decode_html_entities(raw: &str) -> String {
    let mut s = raw
        .replace('\u{00a0}', " ")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">");

    while let Some(start) = s.find("&#") {
        let rest = &s[start + 2..];
        let Some(semi) = rest.find(';') else {
            break;
        };
        if semi > 8 {
            break;
        }
        let code_str = &rest[..semi];
        let parsed = if let Some(hex) = code_str
            .strip_prefix('x')
            .or_else(|| code_str.strip_prefix('X'))
        {
            u32::from_str_radix(hex, 16).ok()
        } else {
            code_str.parse::<u32>().ok()
        };
        let replacement = parsed
            .and_then(char::from_u32)
            .map(|c| c.to_string())
            .unwrap_or_default();
        s.replace_range(start..=(start + 2 + semi), &replacement);
    }

    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_html_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    decode_html_entities(&out)
}

fn parse_stream_number(raw: &str) -> Option<u64> {
    let cleaned = strip_html_tags(raw)
        .replace(',', "")
        .replace('.', "")
        .trim()
        .to_string();
    if cleaned.is_empty() || cleaned.starts_with('-') {
        return None;
    }
    let digits_only = cleaned.trim_start_matches('+');
    digits_only.parse::<u64>().ok().filter(|v| *v > 0)
}

fn extract_anchor_pairs<'a>(cell_html: &'a str, href_prefix: &str) -> Vec<(&'a str, String)> {
    let mut out = Vec::new();
    let mut cursor = cell_html;
    let needle = format!("href=\"{}", href_prefix);
    while let Some(idx) = cursor.find(&needle) {
        let after_prefix = &cursor[idx + needle.len()..];
        let Some(end_quote) = after_prefix.find('"') else {
            break;
        };
        let href_tail = &after_prefix[..end_quote];
        let after_quote = &after_prefix[end_quote + 1..];
        let Some(gt) = after_quote.find('>') else {
            break;
        };
        let after_gt = &after_quote[gt + 1..];
        let Some(close_a) = after_gt.find("</a>") else {
            break;
        };
        let inner_text = strip_html_tags(&after_gt[..close_a]);
        if !inner_text.is_empty() {
            out.push((href_tail, inner_text));
        }
        cursor = &after_gt[close_a + 4..];
    }
    out
}

/// Parses UTF-8 daily streaming chart HTML table (`vn_daily.html` / `global_daily.html`) up to `max_items` (e.g. 100+).
pub fn parse_kworb_daily_html(html: &str, max_items: usize) -> Vec<RawSpotifyChartEntry> {
    let Some(tbody_start) = html.find("<tbody>") else {
        return Vec::new();
    };
    let tbody_rest = &html[tbody_start + 7..];
    let tbody = match tbody_rest.find("</tbody>") {
        Some(end) => &tbody_rest[..end],
        None => tbody_rest,
    };

    let mut entries = Vec::new();
    let mut row_cursor = tbody;

    while entries.len() < max_items {
        let Some(tr_start) = row_cursor.find("<tr") else {
            break;
        };
        let after_tr = &row_cursor[tr_start..];
        let Some(tr_gt) = after_tr.find('>') else {
            break;
        };
        let row_body_and_rest = &after_tr[tr_gt + 1..];
        let Some(tr_end) = row_body_and_rest.find("</tr>") else {
            break;
        };
        let row_html = &row_body_and_rest[..tr_end];
        row_cursor = &row_body_and_rest[tr_end + 5..];

        let mut cells: Vec<&str> = Vec::with_capacity(12);
        let mut cell_cursor = row_html;
        while let Some(td_start) = cell_cursor.find("<td") {
            let after_td = &cell_cursor[td_start..];
            let Some(td_gt) = after_td.find('>') else {
                break;
            };
            let inner_and_rest = &after_td[td_gt + 1..];
            let Some(td_end) = inner_and_rest.find("</td>") else {
                break;
            };
            cells.push(&inner_and_rest[..td_end]);
            cell_cursor = &inner_and_rest[td_end + 5..];
        }

        if cells.len() < 7 {
            continue;
        }

        let Some(rank) = strip_html_tags(cells[0]).parse::<u32>().ok() else {
            continue;
        };
        let rank_change_raw = strip_html_tags(cells[1]);
        let rank_change = if rank_change_raw.is_empty() {
            None
        } else {
            Some(rank_change_raw)
        };

        let track_links = extract_anchor_pairs(cells[2], "../track/");
        let artist_links = extract_anchor_pairs(cells[2], "../artist/");

        let (spotify_track_id, title) = if let Some((href_tail, t)) = track_links.first() {
            let clean_id = href_tail
                .strip_suffix(".html")
                .unwrap_or(href_tail)
                .trim()
                .to_string();
            (
                if clean_id.is_empty() {
                    None
                } else {
                    Some(clean_id)
                },
                t.clone(),
            )
        } else {
            let plain = strip_html_tags(cells[2]);
            let Some((_a, t)) = plain.split_once(" - ") else {
                continue;
            };
            (None, t.trim().to_string())
        };

        if title.is_empty() {
            continue;
        }

        let artists: Vec<String> = artist_links.into_iter().map(|(_, name)| name).collect();
        let primary_artist = artists
            .first()
            .cloned()
            .unwrap_or_else(|| "Nghệ sĩ".to_string());
        let artist = if artists.is_empty() {
            primary_artist.clone()
        } else {
            artists.join(", ")
        };

        let daily_streams = cells.get(6).and_then(|c| parse_stream_number(c));
        let weekly_streams = cells.get(8).and_then(|c| parse_stream_number(c));
        let total_streams = cells.get(10).and_then(|c| parse_stream_number(c));

        entries.push(RawSpotifyChartEntry {
            rank,
            rank_change,
            spotify_track_id,
            title,
            artist,
            primary_artist,
            duration_sec: None,
            daily_streams,
            weekly_streams,
            total_streams,
            cover_hint: None,
        });
    }

    entries
}

pub fn parse_spotify_embed_html(html: &str, max_items: usize) -> Vec<RawSpotifyChartEntry> {
    let marker = "id=\"__NEXT_DATA__\"";
    let Some(id_pos) = html.find(marker) else {
        return Vec::new();
    };
    let after_id = &html[id_pos..];
    let Some(gt_pos) = after_id.find('>') else {
        return Vec::new();
    };
    let json_and_rest = &after_id[gt_pos + 1..];
    let Some(end_script) = json_and_rest.find("</script>") else {
        return Vec::new();
    };
    let raw_json = &json_and_rest[..end_script];

    let Ok(val) = serde_json::from_str::<Value>(raw_json) else {
        return Vec::new();
    };
    let Some(track_list) = val
        .pointer("/props/pageProps/state/data/entity/trackList")
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for (idx, item) in track_list.iter().take(max_items).enumerate() {
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .map(decode_html_entities)
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let artist = item
            .get("subtitle")
            .and_then(Value::as_str)
            .map(decode_html_entities)
            .unwrap_or_else(|| "Nghệ sĩ".to_string());
        let primary_artist = artist
            .split(',')
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&artist)
            .to_string();
        let spotify_track_id = item
            .get("uri")
            .and_then(Value::as_str)
            .and_then(|u| u.strip_prefix("spotify:track:"))
            .map(|s| s.to_string());
        let duration_sec = item
            .get("duration")
            .and_then(Value::as_u64)
            .map(|ms| ms / 1000)
            .filter(|s| *s > 0);

        out.push(RawSpotifyChartEntry {
            rank: (idx + 1) as u32,
            rank_change: None,
            spotify_track_id,
            title,
            artist,
            primary_artist,
            duration_sec,
            daily_streams: None,
            weekly_streams: None,
            total_streams: None,
            cover_hint: None,
        });
    }
    out
}

pub fn parse_spotify_public_charts_json(val: &Value, max_items: usize) -> Vec<RawSpotifyChartEntry> {
    let Some(responses) = val
        .get("chartEntryViewResponses")
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };

    for chart in responses {
        let alias = chart
            .pointer("/displayChart/chartMetadata/alias")
            .and_then(Value::as_str)
            .unwrap_or("");
        if alias != "REGIONAL_GLOBAL_WEEKLY" {
            continue;
        }
        let Some(entries) = chart.get("entries").and_then(Value::as_array) else {
            continue;
        };
        let mut out = Vec::new();
        for item in entries.iter().take(max_items) {
            let rank = item
                .pointer("/chartEntryData/currentRank")
                .and_then(Value::as_u64)
                .unwrap_or((out.len() + 1) as u64) as u32;
            let prev = item
                .pointer("/chartEntryData/previousRank")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let status = item
                .pointer("/chartEntryData/entryStatus")
                .and_then(Value::as_str)
                .unwrap_or("");
            let rank_change = match status {
                "NEW_ENTRY" => Some("NEW".to_string()),
                "RE_ENTRY" => Some("RE".to_string()),
                _ if prev > 0 => {
                    let delta = prev - (rank as i64);
                    if delta > 0 {
                        Some(format!("+{}", delta))
                    } else if delta < 0 {
                        Some(delta.to_string())
                    } else {
                        Some("=".to_string())
                    }
                }
                _ => None,
            };

            let title = item
                .pointer("/trackMetadata/trackName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if title.is_empty() {
                continue;
            }
            let artists: Vec<String> = item
                .pointer("/trackMetadata/artists")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|a| a.get("name").and_then(Value::as_str))
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let primary_artist = artists
                .first()
                .cloned()
                .unwrap_or_else(|| "Nghệ sĩ".to_string());
            let artist = if artists.is_empty() {
                primary_artist.clone()
            } else {
                artists.join(", ")
            };
            let spotify_track_id = item
                .pointer("/trackMetadata/trackUri")
                .and_then(Value::as_str)
                .and_then(|u| u.strip_prefix("spotify:track:"))
                .map(|s| s.to_string());
            let cover_hint = item
                .pointer("/trackMetadata/displayImageUri")
                .and_then(Value::as_str)
                .filter(|u| u.starts_with("https://"))
                .map(|s| s.to_string());

            out.push(RawSpotifyChartEntry {
                rank,
                rank_change,
                spotify_track_id,
                title,
                artist,
                primary_artist,
                duration_sec: None,
                daily_streams: None,
                weekly_streams: None,
                total_streams: None,
                cover_hint,
            });
        }
        return out;
    }
    Vec::new()
}

pub fn merge_kworb_and_embed(
    kworb: Vec<RawSpotifyChartEntry>,
    embed: Vec<RawSpotifyChartEntry>,
) -> Vec<RawSpotifyChartEntry> {
    if kworb.is_empty() {
        return embed;
    }
    if embed.is_empty() {
        return kworb;
    }

    let mut embed_by_id: HashMap<String, RawSpotifyChartEntry> = HashMap::new();
    for e in embed {
        if let Some(ref sid) = e.spotify_track_id {
            embed_by_id.insert(sid.clone(), e);
        }
    }

    kworb
        .into_iter()
        .map(|mut k| {
            if let Some(ref sid) = k.spotify_track_id {
                if let Some(em) = embed_by_id.get(sid) {
                    if k.duration_sec.is_none() {
                        k.duration_sec = em.duration_sec;
                    }
                    if !em.artist.is_empty() {
                        k.artist = em.artist.clone();
                    }
                }
            }
            k
        })
        .collect()
}

async fn fetch_utf8_html(state: &SharedState, url: &str) -> Option<String> {
    for attempt in 0..2 {
        let res = tokio::time::timeout(
            Duration::from_secs(6),
            state
                .http
                .get(url)
                .header("User-Agent", BROWSER_UA)
                .header("Accept-Language", "vi-VN,vi;q=0.9,en-US;q=0.8,en;q=0.7")
                .send(),
        )
        .await;
        if let Ok(Ok(resp)) = res {
            if resp.status().is_success() {
                if let Ok(Ok(bytes)) =
                    tokio::time::timeout(Duration::from_secs(6), resp.bytes()).await
                {
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    if text.len() > 512 {
                        return Some(text);
                    }
                }
            }
        }
        if attempt == 0 {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
    None
}

async fn fetch_raw_entries(
    state: &SharedState,
    region: ChartRegion,
    max_items: usize,
) -> Vec<RawSpotifyChartEntry> {
    let (kworb_url, playlist_id) = match region {
        ChartRegion::Domestic => (KWORB_VN_DAILY_URL, TOP50_VN_PLAYLIST_ID),
        ChartRegion::Global => (KWORB_GLOBAL_DAILY_URL, TOP50_GLOBAL_PLAYLIST_ID),
    };
    let embed_url = format!("https://open.spotify.com/embed/playlist/{}", playlist_id);

    let (kworb_html, embed_html) = tokio::join!(
        fetch_utf8_html(state, kworb_url),
        fetch_utf8_html(state, &embed_url),
    );

    let kworb_entries = kworb_html
        .as_deref()
        .map(|h| parse_kworb_daily_html(h, max_items))
        .unwrap_or_default();
    let embed_entries = embed_html
        .as_deref()
        .map(|h| parse_spotify_embed_html(h, max_items))
        .unwrap_or_default();

    let merged = merge_kworb_and_embed(kworb_entries, embed_entries);
    if !merged.is_empty() {
        return merged;
    }

    if region == ChartRegion::Global {
        if let Ok(Ok(resp)) = tokio::time::timeout(
            Duration::from_secs(6),
            state
                .http
                .get(PUBLIC_CHARTS_FALLBACK_API)
                .header("User-Agent", BROWSER_UA)
                .send(),
        )
        .await
        {
            if let Ok(val) = resp.json::<Value>().await {
                let fb = parse_spotify_public_charts_json(&val, max_items);
                if !fb.is_empty() {
                    return fb;
                }
            }
        }
    }

    Vec::new()
}

fn norm_match_token(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn pick_best_ytmusic_match(
    entry: &RawSpotifyChartEntry,
    candidates: Vec<TrackMeta>,
) -> Option<TrackMeta> {
    let target_title_norm = norm_match_token(&entry.title);
    let target_primary_norm = norm_match_token(&entry.primary_artist);
    let spotify_is_remix = target_title_norm.contains("remix")
        || target_title_norm.contains("sped up")
        || target_title_norm.contains("slowed");

    candidates.into_iter().max_by_key(|cand| {
        let cand_title_norm = norm_match_token(&cand.title);
        let cand_artist_norm = norm_match_token(&cand.artist);
        let mut score: i64 = 0;

        if cand_title_norm == target_title_norm {
            score += 65;
        } else if !target_title_norm.is_empty()
            && (cand_title_norm.contains(&target_title_norm)
                || target_title_norm.contains(&cand_title_norm))
        {
            score += 40;
        }

        if !target_primary_norm.is_empty()
            && (cand_artist_norm.contains(&target_primary_norm)
                || cand_title_norm.contains(&target_primary_norm))
        {
            score += 45;
        }

        if cand.verified == Some(true) {
            score += 20;
        }

        if !spotify_is_remix
            && (cand_title_norm.contains("remix")
                || cand_title_norm.contains("sped up")
                || cand_title_norm.contains("slowed")
                || cand_title_norm.contains("karaoke")
                || cand_title_norm.contains("cover"))
        {
            score -= 80;
        }

        if let Some(sp_dur) = entry.duration_sec {
            if cand.duration_sec > 0 {
                let diff = cand.duration_sec.abs_diff(sp_dur);
                if diff <= 8 {
                    score += 30;
                } else if diff <= 20 {
                    score += 15;
                } else if diff > 55 {
                    score -= 40;
                }
            }
        }

        score
    })
}

async fn resolve_entry_audio(state: &SharedState, entry: &RawSpotifyChartEntry) -> Option<TrackMeta> {
    let vid_key = virtual_chart_video_id(entry);
    if let Some(hit) = resolved_audio_map().read().await.get(&vid_key) {
        return Some(hit.clone());
    }

    let query = format!("{} {}", entry.title, entry.primary_artist);
    let results = tokio::time::timeout(
        Duration::from_millis(3800),
        ytmusic::search_songs(state, &query),
    )
    .await
    .ok()
    .unwrap_or_default();

    let mut chosen = pick_best_ytmusic_match(entry, results)?;
    chosen.title = entry.title.clone();
    chosen.artist = entry.artist.clone();
    if chosen.cover_url.is_empty() {
        if let Some(ref cover) = entry.cover_hint {
            chosen.cover_url = cover.clone();
        }
    }
    let is_ver = chosen.verified.unwrap_or(false)
        || verified_registry::is_verified_artist_or_label(&chosen.artist, &chosen.album);
    if is_ver {
        chosen.verified = Some(true);
    }

    resolved_audio_map()
        .write()
        .await
        .insert(vid_key, chosen.clone());
    Some(chosen)
}

fn entry_to_placeholder_dto(entry: &RawSpotifyChartEntry, virtual_id: &str) -> ChartTrackDto {
    let dur_sec = entry.duration_sec.unwrap_or(0);
    let dur_txt = if dur_sec > 0 {
        ytmusic::format_duration(dur_sec)
    } else {
        "—".to_string()
    };
    let cover = entry
        .cover_hint
        .clone()
        .unwrap_or_else(|| format!("/api/chart-cover/{}", virtual_id));
    let is_ver = verified_registry::is_verified_artist_or_label(&entry.artist, "");

    ChartTrackDto {
        track: TrackMeta {
            id: virtual_id.to_string(),
            video_id: virtual_id.to_string(),
            title: entry.title.clone(),
            artist: entry.artist.clone(),
            album: "Bảng xếp hạng".to_string(),
            duration_sec: dur_sec,
            duration_text: dur_txt,
            cover_url: cover,
            cached: None,
            source: Some("curated".to_string()),
            reason: None,
            verified: if is_ver { Some(true) } else { None },
        },
        chart_rank: Some(entry.rank),
        rank_change: entry.rank_change.clone(),
        daily_streams: entry.daily_streams,
        weekly_streams: entry.weekly_streams,
        total_streams: entry.total_streams,
    }
}

fn assemble_chart_dtos(
    entries: &[RawSpotifyChartEntry],
    resolved_snapshot: &HashMap<String, TrackMeta>,
) -> Vec<ChartTrackDto> {
    let mut seen_real_vids = HashSet::new();
    let mut out = Vec::with_capacity(entries.len().min(CHART_TARGET_COUNT));

    for ent in entries {
        let virt_id = virtual_chart_video_id(ent);
        if let Some(res_track) = resolved_snapshot.get(&virt_id) {
            if !seen_real_vids.insert(res_track.video_id.clone()) {
                continue;
            }
            let mut tr = res_track.clone();
            tr.title = ent.title.clone();
            tr.artist = ent.artist.clone();
            out.push(ChartTrackDto {
                track: tr,
                chart_rank: Some(ent.rank),
                rank_change: ent.rank_change.clone(),
                daily_streams: ent.daily_streams,
                weekly_streams: ent.weekly_streams,
                total_streams: ent.total_streams,
            });
        } else {
            out.push(entry_to_placeholder_dto(ent, &virt_id));
        }

        if out.len() >= CHART_TARGET_COUNT {
            break;
        }
    }
    out
}

fn spawn_background_full_resolution(
    state: SharedState,
    region: ChartRegion,
    entries: Vec<RawSpotifyChartEntry>,
) {
    let flag = match region {
        ChartRegion::Domestic => &BG_VN_RUNNING,
        ChartRegion::Global => &BG_GLOBAL_RUNNING,
    };
    if flag.swap(true, Ordering::SeqCst) {
        return;
    }

    tokio::spawn(async move {
        // Yield 2.5s so Home & Personalized Recommendations never contend for upstream search quota
        tokio::time::sleep(Duration::from_millis(2500)).await;
        let resolved_tracks: Vec<TrackMeta> = fut_stream::iter(entries.into_iter())
            .map(|ent| {
                let st = state.clone();
                async move {
                    tokio::time::sleep(Duration::from_millis(160)).await;
                    resolve_entry_audio(&st, &ent).await
                }
            })
            .buffered(2)
            .collect::<Vec<Option<TrackMeta>>>()
            .await
            .into_iter()
            .flatten()
            .collect();

        if !resolved_tracks.is_empty() {
            ytmusic::remember_tracks(&state, &resolved_tracks).await;
            persist_resolutions_to_vault(&state).await;
            state
                .are
                .ingest_tracks_with_embeddings(&resolved_tracks, "chart")
                .await;
        }

        match region {
            ChartRegion::Domestic => BG_VN_RUNNING.store(false, Ordering::SeqCst),
            ChartRegion::Global => BG_GLOBAL_RUNNING.store(false, Ordering::SeqCst),
        }
    });
}

/// Transparently resolves a `sp_xxxxxxxx` 11-char virtual chart ID to its real playable YouTube `TrackMeta`
/// on demand (when user plays, downloads, prewarms, or requests lyrics for an item before background warmup finishes).
pub async fn resolve_virtual_video_id(state: &SharedState, video_id: &str) -> Option<TrackMeta> {
    if !video_id.starts_with("sp_") || video_id.len() != 11 {
        return None;
    }
    ensure_vault_hydrated(state).await;
    if let Some(hit) = resolved_audio_map().read().await.get(video_id) {
        return Some(hit.clone());
    }
    let entry = virtual_entry_map().read().await.get(video_id).cloned()?;
    let resolved = resolve_entry_audio(state, &entry).await?;
    ytmusic::remember_tracks(state, std::slice::from_ref(&resolved)).await;
    let st_save = state.clone();
    tokio::spawn(async move {
        persist_resolutions_to_vault(&st_save).await;
    });
    Some(resolved)
}

/// Resolves an official HTTPS album cover URL for a `sp_xxxxxxxx` virtual chart track
/// (using fast `open.spotify.com/oembed` ~180ms or already-resolved audio metadata).
pub async fn resolve_chart_cover_url(state: &SharedState, virtual_id: &str) -> Option<String> {
    if !virtual_id.starts_with("sp_") || virtual_id.len() != 11 {
        return None;
    }
    if let Some(url) = cover_url_cache().read().await.get(virtual_id) {
        return Some(url.clone());
    }
    if let Some(hit) = resolved_audio_map().read().await.get(virtual_id) {
        if hit.cover_url.starts_with("https://") {
            cover_url_cache()
                .write()
                .await
                .insert(virtual_id.to_string(), hit.cover_url.clone());
            return Some(hit.cover_url.clone());
        }
    }

    let entry = virtual_entry_map().read().await.get(virtual_id).cloned()?;
    if let Some(ref hint) = entry.cover_hint {
        if hint.starts_with("https://") {
            return Some(hint.clone());
        }
    }

    if let Some(ref sid) = entry.spotify_track_id {
        let oembed_url = format!("https://open.spotify.com/oembed?url=spotify:track:{}", sid);
        if let Ok(Ok(resp)) = tokio::time::timeout(
            Duration::from_millis(3200),
            state
                .http
                .get(&oembed_url)
                .header("User-Agent", BROWSER_UA)
                .send(),
        )
        .await
        {
            if let Ok(val) = resp.json::<Value>().await {
                if let Some(thumb) = val
                    .get("thumbnail_url")
                    .and_then(Value::as_str)
                    .filter(|u| u.starts_with("https://"))
                {
                    let owned = thumb.to_string();
                    cover_url_cache()
                        .write()
                        .await
                        .insert(virtual_id.to_string(), owned.clone());
                    return Some(owned);
                }
            }
        }
    }

    resolve_entry_audio(state, &entry)
        .await
        .map(|t| t.cover_url)
        .filter(|u| u.starts_with("https://"))
}

pub async fn fetch_chart_tracks(
    state: &SharedState,
    region: ChartRegion,
    force_refresh: bool,
) -> (ChartRegion, Vec<ChartTrackDto>) {
    ensure_vault_hydrated(state).await;
    let cache_key = region.as_str().to_string();

    if !force_refresh {
        if let Some(hit) = chart_cache().read().await.get(&cache_key) {
            if hit.created_at.elapsed() < CHART_CACHE_TTL && !hit.entries.is_empty() {
                let res_snap = resolved_audio_map().read().await.clone();
                let dtos = assemble_chart_dtos(&hit.entries, &res_snap);
                return (region, dtos);
            }
        }
    }

    let raw_entries = fetch_raw_entries(state, region, 108).await;
    if raw_entries.is_empty() {
        logger::warn(
            state,
            format!(
                "Chart region {} upstream unreachable — using regional fallback",
                region.as_str()
            ),
        );
        let fallback = if region == ChartRegion::Domestic {
            ytmusic::regional_chart(state).await
        } else {
            ytmusic::search_songs(state, "Top 100 Global Pop Hits").await
        };
        let dtos: Vec<ChartTrackDto> = fallback
            .into_iter()
            .take(CHART_TARGET_COUNT)
            .enumerate()
            .map(|(i, t)| ChartTrackDto {
                track: t,
                chart_rank: Some((i + 1) as u32),
                rank_change: None,
                daily_streams: None,
                weekly_streams: None,
                total_streams: None,
            })
            .collect();
        return (region, dtos);
    }

    // Register all virtual IDs immediately so any row #1..#100 is playable right away
    {
        let mut vguard = virtual_entry_map().write().await;
        for ent in &raw_entries {
            vguard.insert(virtual_chart_video_id(ent), ent.clone());
        }
    }

    // Eagerly resolve up to the first `EAGER_RESOLVE_BATCH` uncached entries (~600-900ms)
    let uncached_top: Vec<RawSpotifyChartEntry> = {
        let rguard = resolved_audio_map().read().await;
        raw_entries
            .iter()
            .filter(|e| !rguard.contains_key(&virtual_chart_video_id(e)))
            .take(EAGER_RESOLVE_BATCH)
            .cloned()
            .collect()
    };

    if !uncached_top.is_empty() {
        let eager_resolved: Vec<TrackMeta> = fut_stream::iter(uncached_top.into_iter())
            .map(|ent| {
                let st = state.clone();
                async move { resolve_entry_audio(&st, &ent).await }
            })
            .buffered(EAGER_RESOLVE_BATCH)
            .collect::<Vec<Option<TrackMeta>>>()
            .await
            .into_iter()
            .flatten()
            .collect();

        if !eager_resolved.is_empty() {
            ytmusic::remember_tracks(state, &eager_resolved).await;
            for top in eager_resolved.iter().take(2) {
                let st = state.clone();
                let vid = top.video_id.clone();
                let ti = top.title.clone();
                let ar = top.artist.clone();
                tokio::spawn(async move {
                    stream::prewarm_track(st, vid, ti, ar).await;
                });
            }
        }
    }

    chart_cache().write().await.insert(
        cache_key,
        ChartCacheItem {
            entries: raw_entries.clone(),
            created_at: Instant::now(),
        },
    );

    let res_snap = resolved_audio_map().read().await.clone();
    let dtos = assemble_chart_dtos(&raw_entries, &res_snap);

    // Continue resolving remaining ranks #15..#100 in background & save to Vault
    spawn_background_full_resolution(state.clone(), region, raw_entries);

    (region, dtos)
}

/// Non-blocking startup warm-up so both Domestic & Global 100-song charts are ready in RAM & Vault.
pub fn spawn_startup_chart_warmup(state: SharedState) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(7)).await;
        let _ = fetch_chart_tracks(&state, ChartRegion::Domestic, false).await;
        tokio::time::sleep(Duration::from_secs(4)).await;
        let _ = fetch_chart_tracks(&state, ChartRegion::Global, false).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_chart_id_is_deterministic_11_char_alphanumeric() {
        let entry = RawSpotifyChartEntry {
            rank: 1,
            rank_change: Some("=".into()),
            spotify_track_id: Some("6ELX356o21U28T73ZxruUj".into()),
            title: "Tìm Em".into(),
            artist: "Hngle, Bảo Anh".into(),
            primary_artist: "Hngle".into(),
            duration_sec: Some(274),
            daily_streams: Some(160_786),
            weekly_streams: None,
            total_streams: None,
            cover_hint: None,
        };
        let vid = virtual_chart_video_id(&entry);
        assert_eq!(vid.len(), 11);
        assert!(vid.starts_with("sp_"));
        assert!(vid.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        assert_eq!(vid, virtual_chart_video_id(&entry));
    }

    #[test]
    fn parses_kworb_vietnam_utf8_daily_streams_table_accurately() {
        let sample_html = r#"
        <html><head><meta charset="UTF-8"></head><body>
        <table><thead><tr><th>Pos</th></tr></thead><tbody>
        <tr><td class="np">1</td>
        <td class="np">=</td>
        <td class="text mp"><div><a href="../artist/7kBsX15IDun9YxuVmKCMYJ.html">Hngle</a> - <a href="../track/6ELX356o21U28T73ZxruUj.html">Tìm Em</a> (w/ <a href="../artist/4fCHhderLwLacsIOIKgu3J.html">Bảo Anh</a>)</div></td>
        <td>193</td>
        <td>1</td><td class="np mini text">(x86)</td>
        <td>160,786</td>
        <td>-3,240</td>
        <td class="smaller">1,153,677</td>
        <td class="smaller">+1,583</td>
        <td>35,104,351</td></tr>
        <tr><td class="np">2</td>
        <td class="np">+1</td>
        <td class="text mp"><div><a href="../artist/6HaGTQPmzraVmaVxvz6EUc.html">Jung Kook</a> - <a href="../track/2HRgqmZQC0MC7GeNuDIXHN.html">Seven &amp; More</a> (w/ <a href="../artist/3MdXrJWsbVzdn6fe5JYkSQ.html">Latto</a>)</div></td>
        <td>1257</td>
        <td>1</td><td class="np mini text">(x812)</td>
        <td>155,246</td>
        <td>+3,734</td>
        <td class="smaller">1,156,956</td>
        <td class="smaller">-33,022</td>
        <td>375,213,447</td></tr>
        </tbody></table></body></html>
        "#;

        let parsed = parse_kworb_daily_html(sample_html, 100);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].rank, 1);
        assert_eq!(parsed[0].title, "Tìm Em");
        assert_eq!(parsed[0].artist, "Hngle, Bảo Anh");
        assert_eq!(parsed[0].daily_streams, Some(160_786));
        assert_eq!(parsed[0].total_streams, Some(35_104_351));
    }

    #[test]
    fn parses_spotify_embed_next_data_and_merges_duration_with_kworb_streams() {
        let embed_html = r#"<!DOCTYPE html><html><body><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"trackList":[{"uri":"spotify:track:6ELX356o21U28T73ZxruUj","title":"Tìm Em (feat. Bảo Anh)","subtitle":"Hngle,\u00a0Bảo Anh","duration":274589}]}}}}}}</script></body></html>"#;

        let embed = parse_spotify_embed_html(embed_html, 100);
        assert_eq!(embed.len(), 1);
        assert_eq!(embed[0].duration_sec, Some(274));

        let kworb = vec![RawSpotifyChartEntry {
            rank: 1,
            rank_change: Some("+2".into()),
            spotify_track_id: Some("6ELX356o21U28T73ZxruUj".into()),
            title: "Tìm Em".into(),
            artist: "Hngle".into(),
            primary_artist: "Hngle".into(),
            duration_sec: None,
            daily_streams: Some(160_786),
            weekly_streams: Some(1_153_677),
            total_streams: Some(35_104_351),
            cover_hint: None,
        }];

        let merged = merge_kworb_and_embed(kworb, embed);
        assert_eq!(merged[0].duration_sec, Some(274));
        assert_eq!(merged[0].daily_streams, Some(160_786));
        assert_eq!(merged[0].artist, "Hngle, Bảo Anh");
    }

    #[test]
    fn pick_best_ytmusic_match_prefers_original_duration_and_rejects_unrequested_remix() {
        let entry = RawSpotifyChartEntry {
            rank: 1,
            rank_change: Some("=".into()),
            spotify_track_id: Some("abc".into()),
            title: "Tìm Em".into(),
            artist: "Hngle, Bảo Anh".into(),
            primary_artist: "Hngle".into(),
            duration_sec: Some(274),
            daily_streams: Some(160_786),
            weekly_streams: None,
            total_streams: None,
            cover_hint: None,
        };

        let remix = TrackMeta {
            id: "11111111111".into(),
            video_id: "11111111111".into(),
            title: "Tìm Em (Vinahouse Remix)".into(),
            artist: "DJ Test".into(),
            album: String::new(),
            duration_sec: 210,
            duration_text: "3:30".into(),
            cover_url: String::new(),
            cached: None,
            source: Some("ytmusic".into()),
            reason: None,
            verified: None,
        };

        let original = TrackMeta {
            id: "22222222222".into(),
            video_id: "22222222222".into(),
            title: "Tìm Em (feat. Bảo Anh)".into(),
            artist: "Hngle".into(),
            album: "Tìm Em - Single".into(),
            duration_sec: 275,
            duration_text: "4:35".into(),
            cover_url: String::new(),
            cached: None,
            source: Some("ytmusic".into()),
            reason: None,
            verified: Some(true),
        };

        let picked = pick_best_ytmusic_match(&entry, vec![remix, original]).unwrap();
        assert_eq!(picked.video_id, "22222222222");
    }
}
