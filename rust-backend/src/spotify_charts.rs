use crate::models::{SharedState, TrackMeta};
use crate::{logger, stream, verified_registry, ytmusic};
use futures_util::stream::{self as fut_stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

const CHART_CACHE_TTL: Duration = Duration::from_secs(45 * 60);
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const SPOTIFY_TOP50_VN_PLAYLIST_ID: &str = "37i9dQZEVXbLdGSmz6xilI";
const SPOTIFY_TOP50_GLOBAL_PLAYLIST_ID: &str = "37i9dQZEVXbMDoHDwVN2tF";
const KWORB_VN_DAILY_URL: &str = "https://kworb.net/spotify/country/vn_daily.html";
const KWORB_GLOBAL_DAILY_URL: &str = "https://kworb.net/spotify/country/global_daily.html";
const SPOTIFY_PUBLIC_CHARTS_API: &str =
    "https://charts-spotify-com-service.spotify.com/public/v0/charts";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartSource {
    SpotifyVn,
    SpotifyGlobal,
    YtMusicVn,
}

impl ChartSource {
    pub fn from_param(raw: Option<&str>) -> Self {
        match raw.unwrap_or("spotify-vn").trim().to_ascii_lowercase().as_str() {
            "spotify-global" | "global" | "spotify_global" => Self::SpotifyGlobal,
            "ytmusic-vn" | "ytmusic" | "youtube" | "chart-vn" => Self::YtMusicVn,
            _ => Self::SpotifyVn,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SpotifyVn => "spotify-vn",
            Self::SpotifyGlobal => "spotify-global",
            Self::YtMusicVn => "ytmusic-vn",
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::SpotifyVn => "BXH Lượt Nghe Spotify Việt Nam",
            Self::SpotifyGlobal => "BXH Lượt Nghe Spotify Toàn Cầu",
            Self::YtMusicVn => "BXH Thịnh Hành YouTube Music VN",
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spotify_track_id: Option<String>,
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
    tracks: Vec<ChartTrackDto>,
    created_at: Instant,
}

fn chart_cache() -> &'static RwLock<HashMap<String, ChartCacheItem>> {
    static CACHE: OnceLock<RwLock<HashMap<String, ChartCacheItem>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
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

    // Decode numeric decimal entities like &#225; or &#8217;
    while let Some(start) = s.find("&#") {
        let rest = &s[start + 2..];
        let Some(semi) = rest.find(';') else {
            break;
        };
        if semi > 8 {
            break;
        }
        let code_str = &rest[..semi];
        let parsed = if let Some(hex) = code_str.strip_prefix('x').or_else(|| code_str.strip_prefix('X')) {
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

/// Parses Kworb's UTF-8 daily Spotify chart HTML table (`vn_daily.html` / `global_daily.html`).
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

        // Split `<td>...</td>` cells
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
            .unwrap_or_else(|| "Spotify Charts".to_string());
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

/// Parses Official Spotify Public Embed HTML (`__NEXT_DATA__`) for Top 50 playlists.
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
            .unwrap_or_else(|| "Spotify".to_string());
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

/// Parses `charts-spotify-com-service.spotify.com/public/v0/charts` JSON fallback for Global Top 50.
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
                .unwrap_or_else(|| "Spotify".to_string());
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
                    // Prefer official Spotify subtitle formatting when it preserves clean credits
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
    let resp = tokio::time::timeout(
        Duration::from_secs(7),
        state
            .http
            .get(url)
            .header("User-Agent", BROWSER_UA)
            .header("Accept-Language", "vi-VN,vi;q=0.9,en-US;q=0.8,en;q=0.7")
            .send(),
    )
    .await
    .ok()?
    .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = tokio::time::timeout(Duration::from_secs(7), resp.bytes())
        .await
        .ok()?
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

async fn fetch_raw_spotify_entries(
    state: &SharedState,
    source: ChartSource,
    max_items: usize,
) -> Vec<RawSpotifyChartEntry> {
    let (kworb_url, playlist_id) = match source {
        ChartSource::SpotifyVn => (KWORB_VN_DAILY_URL, SPOTIFY_TOP50_VN_PLAYLIST_ID),
        ChartSource::SpotifyGlobal => (KWORB_GLOBAL_DAILY_URL, SPOTIFY_TOP50_GLOBAL_PLAYLIST_ID),
        ChartSource::YtMusicVn => return Vec::new(),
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

    // Tier-3 Official Spotify Charts Public Service fallback for Global
    if source == ChartSource::SpotifyGlobal {
        if let Ok(Ok(resp)) = tokio::time::timeout(
            Duration::from_secs(6),
            state
                .http
                .get(SPOTIFY_PUBLIC_CHARTS_API)
                .header("User-Agent", BROWSER_UA)
                .send(),
        )
        .await
        {
            if let Ok(val) = resp.json::<Value>().await {
                return parse_spotify_public_charts_json(&val, max_items);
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

/// Selects the highest-fidelity official playable YouTube Music track matching a Spotify chart entry.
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

async fn resolve_entry_to_chart_dto(
    state: SharedState,
    entry: RawSpotifyChartEntry,
) -> Option<ChartTrackDto> {
    let query = format!("{} {}", entry.title, entry.primary_artist);
    let results = tokio::time::timeout(
        Duration::from_millis(5500),
        ytmusic::search_songs(&state, &query),
    )
    .await
    .ok()
    .unwrap_or_default();

    let mut chosen = pick_best_ytmusic_match(&entry, results)?;

    // Keep Spotify's clean canonical song title & artist display while preserving playable YouTube Music videoId & duration!
    chosen.title = entry.title.clone();
    chosen.artist = entry.artist.clone();
    chosen.source = Some("spotify".to_string());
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

    Some(ChartTrackDto {
        track: chosen,
        chart_rank: Some(entry.rank),
        rank_change: entry.rank_change,
        daily_streams: entry.daily_streams,
        weekly_streams: entry.weekly_streams,
        total_streams: entry.total_streams,
        spotify_track_id: entry.spotify_track_id,
    })
}

pub async fn fetch_chart_tracks(
    state: &SharedState,
    source: ChartSource,
    force_refresh: bool,
) -> (ChartSource, Vec<ChartTrackDto>) {
    let cache_key = source.as_str().to_string();
    if !force_refresh {
        if let Some(hit) = chart_cache().read().await.get(&cache_key) {
            if hit.created_at.elapsed() < CHART_CACHE_TTL && !hit.tracks.is_empty() {
                return (source, hit.tracks.clone());
            }
        }
    }

    if source == ChartSource::YtMusicVn {
        let yt = ytmusic::regional_chart(state).await;
        let dtos: Vec<ChartTrackDto> = yt
            .into_iter()
            .enumerate()
            .map(|(i, t)| ChartTrackDto {
                track: t,
                chart_rank: Some((i + 1) as u32),
                rank_change: None,
                daily_streams: None,
                weekly_streams: None,
                total_streams: None,
                spotify_track_id: None,
            })
            .collect();
        if !dtos.is_empty() {
            chart_cache().write().await.insert(
                cache_key,
                ChartCacheItem {
                    tracks: dtos.clone(),
                    created_at: Instant::now(),
                },
            );
        }
        return (ChartSource::YtMusicVn, dtos);
    }

    // Fetch top 28 raw Spotify entries so after deduplication we comfortably return Top 25 playable hits
    let raw_entries = fetch_raw_spotify_entries(state, source, 28).await;
    if raw_entries.is_empty() {
        logger::warn(
            state,
            format!(
                "Spotify chart {} upstream empty — falling back to YouTube Music regional chart",
                source.as_str()
            ),
        );
        return Box::pin(fetch_chart_tracks(state, ChartSource::YtMusicVn, false)).await;
    }

    // Resolve concurrently in exact rank order (buffered = 8 keeps latency ~450-750ms!)
    let resolved_opt: Vec<Option<ChartTrackDto>> = fut_stream::iter(raw_entries.into_iter())
        .map(|ent| resolve_entry_to_chart_dto(state.clone(), ent))
        .buffered(8)
        .collect()
        .await;

    let mut seen_vids = HashSet::new();
    let mut final_dtos = Vec::new();
    for item in resolved_opt.into_iter().flatten() {
        if seen_vids.insert(item.track.video_id.clone()) {
            final_dtos.push(item);
            if final_dtos.len() >= 25 {
                break;
            }
        }
    }

    if final_dtos.is_empty() {
        return Box::pin(fetch_chart_tracks(state, ChartSource::YtMusicVn, false)).await;
    }

    let plain_tracks: Vec<TrackMeta> = final_dtos.iter().map(|d| d.track.clone()).collect();
    ytmusic::remember_tracks(state, &plain_tracks).await;

    // Prewarm #1 and #2 Spotify chart tracks for instant ~2ms playback
    for top in plain_tracks.iter().take(2) {
        let st = state.clone();
        let vid = top.video_id.clone();
        let ti = top.title.clone();
        let ar = top.artist.clone();
        tokio::spawn(async move {
            stream::prewarm_track(st, vid, ti, ar).await;
        });
    }

    // Non-blocking ARE catalog ingestion so Recommendation Engine learns current Spotify hits
    {
        let st_are = state.clone();
        tokio::spawn(async move {
            st_are
                .are
                .ingest_tracks_with_embeddings(&plain_tracks, "spotify_chart")
                .await;
        });
    }

    chart_cache().write().await.insert(
        cache_key,
        ChartCacheItem {
            tracks: final_dtos.clone(),
            created_at: Instant::now(),
        },
    );

    (source, final_dtos)
}

#[cfg(test)]
mod tests {
    use super::*;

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

        let parsed = parse_kworb_daily_html(sample_html, 10);
        assert_eq!(parsed.len(), 2);

        assert_eq!(parsed[0].rank, 1);
        assert_eq!(parsed[0].rank_change.as_deref(), Some("="));
        assert_eq!(
            parsed[0].spotify_track_id.as_deref(),
            Some("6ELX356o21U28T73ZxruUj")
        );
        assert_eq!(parsed[0].title, "Tìm Em");
        assert_eq!(parsed[0].primary_artist, "Hngle");
        assert_eq!(parsed[0].artist, "Hngle, Bảo Anh");
        assert_eq!(parsed[0].daily_streams, Some(160_786));
        assert_eq!(parsed[0].weekly_streams, Some(1_153_677));
        assert_eq!(parsed[0].total_streams, Some(35_104_351));

        assert_eq!(parsed[1].rank, 2);
        assert_eq!(parsed[1].rank_change.as_deref(), Some("+1"));
        assert_eq!(parsed[1].title, "Seven & More");
        assert_eq!(parsed[1].artist, "Jung Kook, Latto");
        assert_eq!(parsed[1].daily_streams, Some(155_246));
    }

    #[test]
    fn parses_spotify_embed_next_data_and_merges_duration_with_kworb_streams() {
        let embed_html = r#"<!DOCTYPE html><html><body><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"trackList":[{"uri":"spotify:track:6ELX356o21U28T73ZxruUj","title":"Tìm Em (feat. Bảo Anh)","subtitle":"Hngle,\u00a0Bảo Anh","duration":274589}]}}}}}}</script></body></html>"#;

        let embed = parse_spotify_embed_html(embed_html, 10);
        assert_eq!(embed.len(), 1);
        assert_eq!(embed[0].duration_sec, Some(274));
        assert_eq!(embed[0].artist, "Hngle, Bảo Anh");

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
        assert_eq!(merged.len(), 1);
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
