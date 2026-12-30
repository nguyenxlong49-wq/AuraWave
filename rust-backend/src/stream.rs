use crate::logger;
use crate::models::{CachedTrackEntry, ResolvedStream, SharedState, TrackMeta};
use axum::body::Body;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::fs;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::process::Command;
use tokio::sync::watch;

const FAST_HEAD_LIMIT: u64 = 1_048_576; // 1.0 MB ceiling for throttled clients
const UPSTREAM_CHUNK_SIZE: u64 = 524_288; // 512 KB bounded Range chunks
const PREWARM_HEAD_SIZE: u64 = 262_144; // 256 KB instant RAM head buffer
const DISK_READ_CHUNK: usize = 65_536; // 64 KB disk streaming buffer
const STREAM_CACHE_TTL: Duration = Duration::from_secs(25 * 60);
const STREAM_CACHE_MAX_ENTRIES: usize = 128;
const MAX_EPHEMERAL_STREAM_TMP_FILES: usize = 6;
const CLIENT_COOLDOWN_DURATION: Duration = Duration::from_secs(10 * 60);
const VISION_SAFARI_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15";

static YTDLP_UPDATE_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

/// Distinguishes an explicit user action ("Tải về ổ cứng nghe Offline") from an internal
/// temporary fallback stream buffer when a 1MB-throttled client needs >1MB handoff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchPurpose {
    ExplicitOfflineDownload,
    EphemeralStreamFallback,
}

pub fn read_cache_index(state: &SharedState) -> HashMap<String, CachedTrackEntry> {
    let _guard = state
        .cache_index_lock
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    state
        .vault
        .get_decrypted::<HashMap<String, CachedTrackEntry>>("cache_index")
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, e)| e.user_downloaded)
        .collect()
}

pub fn write_cache_entry(state: &SharedState, video_id: &str, meta: &TrackMeta, file_path: &Path) {
    let _guard = state
        .cache_index_lock
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut idx = state
        .vault
        .get_decrypted::<HashMap<String, CachedTrackEntry>>("cache_index")
        .unwrap_or_default();
    idx.insert(
        video_id.to_string(),
        CachedTrackEntry {
            id: video_id.to_string(),
            video_id: video_id.to_string(),
            title: meta.title.clone(),
            artist: meta.artist.clone(),
            album: meta.album.clone(),
            duration_sec: meta.duration_sec,
            duration_text: meta.duration_text.clone(),
            cover_url: meta.cover_url.clone(),
            cached: true,
            file_path: file_path.to_string_lossy().to_string(),
            user_downloaded: true,
        },
    );
    let _ = state.vault.put_encrypted("cache_index", &idx);
}

/// One-time startup hygiene: promotes legacy entries that genuinely have an exported file in
/// `Music\AuraWave` (`[<video_id>]`) to `user_downloaded = true`, and removes ghost entries
/// that were auto-cached purely from playing music under the old behavior.
pub fn reconcile_ghost_stream_entries(state: &SharedState) {
    let exported_names: Vec<String> = user_music_export_dir()
        .and_then(|d| std::fs::read_dir(d).ok())
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();

    let _guard = state
        .cache_index_lock
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let Some(mut idx) = state
        .vault
        .get_decrypted::<HashMap<String, CachedTrackEntry>>("cache_index")
    else {
        return;
    };

    let mut changed = false;
    let mut to_remove = Vec::new();
    for (vid, entry) in idx.iter_mut() {
        if entry.user_downloaded {
            continue;
        }
        let marker = format!("[{}]", vid);
        let has_user_export = exported_names.iter().any(|name| name.contains(&marker));
        if has_user_export {
            entry.user_downloaded = true;
            changed = true;
        } else {
            let _ = std::fs::remove_file(&entry.file_path);
            to_remove.push(vid.clone());
            changed = true;
        }
    }
    for vid in to_remove {
        idx.remove(&vid);
    }
    if changed {
        let _ = state.vault.put_encrypted("cache_index", &idx);
    }
}

pub fn prune_ephemeral_stream_tmp(dir: &Path, max_files: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, std::time::SystemTime)> = rd
        .flatten()
        .filter_map(|ent| {
            let p = ent.path();
            let name = p.file_name()?.to_str()?;
            if name.ends_with(".dl.tmp") {
                return None;
            }
            let meta = ent.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            Some((p, mtime))
        })
        .collect();

    if files.len() <= max_files {
        return;
    }
    files.sort_by_key(|(_, mtime)| *mtime);
    let excess = files.len() - max_files;
    for (victim, _) in files.into_iter().take(excess) {
        let _ = std::fs::remove_file(victim);
    }
}

pub async fn record_stream_error(state: &SharedState, video_id: &str, reason: impl Into<String>) {
    let msg = reason.into();
    logger::warn(state, format!("stream[{}]: {}", video_id, msg));
    let mut errs = state.last_stream_errors.write().await;
    if errs.len() > 200 {
        errs.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(30 * 60));
    }
    errs.insert(video_id.to_string(), (msg, Instant::now()));
}

pub async fn clear_stream_error(state: &SharedState, video_id: &str) {
    state.last_stream_errors.write().await.remove(video_id);
}

pub async fn get_last_stream_error(state: &SharedState, video_id: &str) -> Option<String> {
    state
        .last_stream_errors
        .read()
        .await
        .get(video_id)
        .filter(|(_, at)| at.elapsed() < Duration::from_secs(10 * 60))
        .map(|(msg, _)| msg.clone())
}

pub fn insert_stream_cache_bounded(
    map: &mut HashMap<String, ResolvedStream>,
    key: String,
    value: ResolvedStream,
    max_entries: usize,
    ttl: Duration,
) {
    map.retain(|_, v| v.created_at.elapsed() < ttl);
    while map.len() >= max_entries && !map.contains_key(&key) {
        if let Some(oldest_key) = map
            .iter()
            .min_by_key(|(_, v)| v.created_at)
            .map(|(k, _)| k.clone())
        {
            map.remove(&oldest_key);
        } else {
            break;
        }
    }
    map.insert(key, value);
}

fn sanitize_filename_component(raw: &str, max_len: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            _ => c,
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(max_len).collect()
}

pub fn user_music_export_dir() -> Option<PathBuf> {
    let home = std::env::var("USERPROFILE")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let dir = PathBuf::from(home).join("Music").join("AuraWave");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

pub async fn export_track_to_user_music_dir(
    video_id: String,
    meta: TrackMeta,
    cached_file: PathBuf,
) -> Option<PathBuf> {
    tokio::task::spawn_blocking(move || {
        let dir = user_music_export_dir()?;
        let ext = cached_file
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("m4a");
        let title = sanitize_filename_component(&meta.title, 72);
        let artist = sanitize_filename_component(&meta.artist, 48);
        let base = if artist.is_empty() {
            format!(
                "{} [{}].{}",
                if title.is_empty() { &video_id } else { &title },
                video_id,
                ext
            )
        } else {
            format!(
                "{} - {} [{}].{}",
                if title.is_empty() { &video_id } else { &title },
                artist,
                video_id,
                ext
            )
        };
        let dest = dir.join(base);
        std::fs::copy(&cached_file, &dest).ok()?;
        Some(dest)
    })
    .await
    .ok()
    .flatten()
}

pub fn delete_cached_track(state: &SharedState, video_id: &str) -> bool {
    let mut removed = false;
    {
        let _guard = state
            .cache_index_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut idx = state
            .vault
            .get_decrypted::<HashMap<String, CachedTrackEntry>>("cache_index")
            .unwrap_or_default();
        if let Some(entry) = idx.remove(video_id) {
            let _ = std::fs::remove_file(&entry.file_path);
            removed = true;
            let _ = state.vault.put_encrypted("cache_index", &idx);
        }
    }
    for ext in ["m4a", "webm", "part", "tmp"] {
        let p = state.cache_audio_dir.join(format!("{}.{}", video_id, ext));
        if p.exists() && std::fs::remove_file(&p).is_ok() {
            removed = true;
        }
        let tmp_p = state.stream_tmp_dir.join(format!("{}.{}", video_id, ext));
        if tmp_p.exists() && std::fs::remove_file(&tmp_p).is_ok() {
            removed = true;
        }
    }
    if let Some(music_dir) = user_music_export_dir() {
        let marker = format!("[{}]", video_id);
        if let Ok(entries) = std::fs::read_dir(&music_dir) {
            for ent in entries.flatten() {
                let name = ent.file_name().to_string_lossy().to_string();
                if name.contains(&marker) && std::fs::remove_file(ent.path()).is_ok() {
                    removed = true;
                }
            }
        }
    }
    removed
}

async fn get_offline_downloaded_file_async(
    state: &SharedState,
    video_id: &str,
) -> Option<(PathBuf, u64)> {
    let indexed_path = {
        let idx = read_cache_index(state);
        idx.get(video_id).map(|e| PathBuf::from(&e.file_path))
    };
    if let Some(p) = indexed_path {
        if let Ok(m) = fs::metadata(&p).await {
            if m.len() > 64 * 1024 {
                return Some((p, m.len()));
            }
        }
    }
    None
}

async fn get_any_local_audio_async(state: &SharedState, video_id: &str) -> Option<(PathBuf, u64)> {
    if let Some(found) = get_offline_downloaded_file_async(state, video_id).await {
        return Some(found);
    }
    for ext in ["m4a", "webm"] {
        let p = state.stream_tmp_dir.join(format!("{}.{}", video_id, ext));
        if let Ok(m) = fs::metadata(&p).await {
            if m.len() > 64 * 1024 {
                return Some((p, m.len()));
            }
        }
    }
    None
}

pub async fn ensure_ytdlp(state: &SharedState) -> Option<PathBuf> {
    if let Ok(m) = fs::metadata(&state.ytdlp_path).await {
        if m.len() > 1_000_000 {
            return Some(state.ytdlp_path.clone());
        }
    }
    if let Ok(m) = fs::metadata(&state.bundled_ytdlp).await {
        if m.len() > 1_000_000 {
            let _ = fs::copy(&state.bundled_ytdlp, &state.ytdlp_path).await;
            if fs::metadata(&state.ytdlp_path).await.is_ok() {
                return Some(state.ytdlp_path.clone());
            }
            return Some(state.bundled_ytdlp.clone());
        }
    }
    None
}

/// Self-updates the writable `%APPDATA%\AuraWave\bin\yt-dlp.exe` copy (`yt-dlp -U`)
/// so YouTube extractor rotations never brick a packaged installation.
pub async fn update_ytdlp_binary(state: &SharedState) -> Result<String, String> {
    let bin = ensure_ytdlp(state)
        .await
        .ok_or_else(|| "yt-dlp.exe not found".to_string())?;
    // Ensure we update the writable data_dir copy, never Program Files / resources
    if bin != state.ytdlp_path && fs::metadata(&state.bundled_ytdlp).await.is_ok() {
        let _ = fs::copy(&state.bundled_ytdlp, &state.ytdlp_path).await;
    }
    let target = if fs::metadata(&state.ytdlp_path).await.is_ok() {
        state.ytdlp_path.clone()
    } else {
        bin
    };

    if YTDLP_UPDATE_IN_FLIGHT.swap(true, Ordering::SeqCst) {
        return Ok("yt-dlp update already in progress".into());
    }

    let res = async {
        let mut cmd = Command::new(&target);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.arg("-U");
        let output = tokio::time::timeout(Duration::from_secs(45), cmd.output())
            .await
            .map_err(|_| "yt-dlp -U timed out".to_string())?
            .map_err(|e| format!("yt-dlp -U spawn error: {}", e))?;
        let combined = format!(
            "{} {}",
            String::from_utf8_lossy(&output.stdout).trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .trim()
        .to_string();
        logger::info(state, format!("yt-dlp update finished: {}", combined));
        Ok(combined)
    }
    .await;

    YTDLP_UPDATE_IN_FLIGHT.store(false, Ordering::SeqCst);
    res
}

async fn fetch_fresh_visitor_data(state: &SharedState) -> String {
    if let Some((ref tok, at)) = *state.visitor_data_cache.read().await {
        if !tok.is_empty() && at.elapsed() < Duration::from_secs(25 * 60) {
            return tok.clone();
        }
    }
    let payload = json!({
        "context": {
            "client": {
                "clientName": "ANDROID_VR",
                "clientVersion": "1.65.10",
                "deviceMake": "Oculus",
                "deviceModel": "Quest 3",
                "androidSdkVersion": 32,
                "osName": "Android",
                "osVersion": "12L",
                "hl": "en",
                "gl": "VN"
            }
        }
    });
    let fetched = match state
        .http
        .post("https://www.youtube.com/youtubei/v1/visitor_id?prettyPrint=false")
        .header(
            "User-Agent",
            "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
        )
        .json(&payload)
        .send()
        .await
    {
        Ok(r) => r
            .json::<Value>()
            .await
            .ok()
            .and_then(|v| {
                v.pointer("/responseContext/visitorData")
                    .and_then(|s| s.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_default(),
        Err(_) => String::new(),
    };
    if !fetched.is_empty() {
        *state.visitor_data_cache.write().await = Some((fetched.clone(), Instant::now()));
    }
    fetched
}

struct ClientSpec {
    tag: &'static str,
    name: &'static str,
    ver: &'static str,
    id: &'static str,
    ua: &'static str,
    needs_visitor: bool,
    probe_full_range: bool,
    extra: Value,
}

fn innertube_client_pool() -> Vec<ClientSpec> {
    vec![
        ClientSpec {
            tag: "VISIONOS_0.1",
            name: "VISIONOS",
            ver: "0.1",
            id: "101",
            ua: VISION_SAFARI_UA,
            needs_visitor: true,
            probe_full_range: true,
            extra: json!({
                "osName": "visionOS",
                "osVersion": "1.0",
                "deviceMake": "Apple",
                "deviceModel": "RealityDevice14,1"
            }),
        },
        ClientSpec {
            tag: "IOS_20.10.4",
            name: "IOS",
            ver: "20.10.4",
            id: "5",
            ua: "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
            needs_visitor: true,
            probe_full_range: false,
            extra: json!({
                "deviceMake": "Apple",
                "deviceModel": "iPhone16,2",
                "osName": "iPhone",
                "osVersion": "18.3.2.22D82"
            }),
        },
        ClientSpec {
            tag: "ANDROID_20.10.38",
            name: "ANDROID",
            ver: "20.10.38",
            id: "3",
            ua: "com.google.android.youtube/20.10.38 (Linux; U; Android 14) gzip",
            needs_visitor: false,
            probe_full_range: false,
            extra: json!({
                "androidSdkVersion": 34,
                "osName": "Android",
                "osVersion": "14"
            }),
        },
        ClientSpec {
            tag: "ANDROID_TESTSUITE_1.9",
            name: "ANDROID_TESTSUITE",
            ver: "1.9",
            id: "30",
            ua: "com.google.android.youtube/1.9 (Linux; U; Android 14) gzip",
            needs_visitor: false,
            probe_full_range: false,
            extra: json!({
                "androidSdkVersion": 34,
                "osName": "Android",
                "osVersion": "14"
            }),
        },
    ]
}

async fn mark_client_cooldown(state: &SharedState, client_tag: &str, reason: &str) {
    logger::warn(
        state,
        format!("Putting Innertube client {} on cooldown ({})", client_tag, reason),
    );
    state
        .client_cooldowns
        .write()
        .await
        .insert(client_tag.to_string(), Instant::now());
}

async fn is_client_on_cooldown(state: &SharedState, client_tag: &str) -> bool {
    state
        .client_cooldowns
        .read()
        .await
        .get(client_tag)
        .map(|at| at.elapsed() < CLIENT_COOLDOWN_DURATION)
        .unwrap_or(false)
}

async fn call_innertube_player(
    state: &SharedState,
    video_id: &str,
    spec: &ClientSpec,
    visitor_data: &str,
) -> Result<ResolvedStream, String> {
    let mut client_obj = json!({
        "clientName": spec.name,
        "clientVersion": spec.ver,
        "hl": "en",
        "gl": "VN"
    });
    if let (Some(dst), Some(src)) = (client_obj.as_object_mut(), spec.extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    if spec.needs_visitor && !visitor_data.is_empty() {
        if let Some(dst) = client_obj.as_object_mut() {
            dst.insert("visitorData".into(), Value::String(visitor_data.to_string()));
        }
    }

    let payload = json!({
        "videoId": video_id,
        "context": { "client": client_obj },
        "contentCheckOk": true,
        "racyCheckOk": true
    });

    let mut req = state
        .http
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .header("User-Agent", spec.ua)
        .header("X-YouTube-Client-Name", spec.id)
        .header("X-YouTube-Client-Version", spec.ver)
        .header("Origin", "https://www.youtube.com");
    if spec.needs_visitor && !visitor_data.is_empty() {
        req = req.header("X-Goog-Visitor-Id", visitor_data);
    }

    let resp = req
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("{}: network error ({})", spec.tag, e))?;

    if !resp.status().is_success() {
        let code = resp.status().as_u16();
        if code == 403 || code == 429 {
            mark_client_cooldown(state, spec.tag, &format!("HTTP {}", code)).await;
        }
        return Err(format!("{}: player HTTP {}", spec.tag, code));
    }

    let val: Value = resp
        .json()
        .await
        .map_err(|_| format!("{}: invalid JSON", spec.tag))?;

    let play_status = val
        .pointer("/playabilityStatus/status")
        .and_then(|s| s.as_str())
        .unwrap_or("UNKNOWN");
    if play_status != "OK" {
        let reason = val
            .pointer("/playabilityStatus/reason")
            .and_then(|s| s.as_str())
            .unwrap_or(play_status);
        if play_status == "LOGIN_REQUIRED" {
            mark_client_cooldown(state, spec.tag, "LOGIN_REQUIRED").await;
        }
        return Err(format!("{}: {} ({})", spec.tag, play_status, reason));
    }

    let adaptive = val
        .pointer("/streamingData/adaptiveFormats")
        .and_then(|a| a.as_array())
        .ok_or_else(|| format!("{}: missing adaptiveFormats", spec.tag))?;

    let mut candidates: Vec<&Value> = adaptive
        .iter()
        .filter(|f| {
            let mime = f.get("mimeType").and_then(|m| m.as_str()).unwrap_or("");
            let url = f.get("url").and_then(|u| u.as_str()).unwrap_or("");
            mime.starts_with("audio/") && url.starts_with("http") && !url.contains(".m3u8")
        })
        .collect();

    if candidates.is_empty() {
        return Err(format!("{}: no direct audio URLs (signatureCipher)", spec.tag));
    }

    let chosen = candidates
        .iter()
        .copied()
        .find(|f| f.get("itag").and_then(|i| i.as_u64()) == Some(140))
        .or_else(|| {
            candidates
                .iter()
                .copied()
                .find(|f| f.get("itag").and_then(|i| i.as_u64()) == Some(251))
        })
        .unwrap_or_else(|| {
            candidates.sort_by_key(|f| {
                std::cmp::Reverse(f.get("bitrate").and_then(|b| b.as_u64()).unwrap_or(0))
            });
            candidates[0]
        });

    let itag = chosen.get("itag").and_then(|i| i.as_u64()).unwrap_or(140);
    let url = chosen
        .get("url")
        .and_then(|u| u.as_str())
        .ok_or_else(|| format!("{}: empty URL", spec.tag))?
        .to_string();
    let mime_raw = chosen
        .get("mimeType")
        .and_then(|m| m.as_str())
        .unwrap_or("audio/mp4");
    let is_webm = mime_raw.contains("webm");
    let total_size = chosen
        .get("contentLength")
        .and_then(|c| c.as_str())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);

    let mut stream = ResolvedStream {
        resolved_video_id: video_id.to_string(),
        itag,
        url,
        mime: if is_webm {
            "audio/webm".into()
        } else {
            "audio/mp4".into()
        },
        ext: if is_webm { "webm".into() } else { "m4a".into() },
        user_agent: spec.ua.to_string(),
        client_tag: spec.tag.to_string(),
        full_range_ok: false,
        total_size,
        head_buf: None,
        created_at: Instant::now(),
    };

    // Probe head Range (and verify CDN doesn't return 403)
    if stream.total_size == 0 && probe_total_size(state, &mut stream).await.is_none() {
        mark_client_cooldown(state, spec.tag, "CDN range 0-1023 rejected").await;
        return Err(format!("{}: CDN range probe failed", spec.tag));
    }

    // For VISIONOS (or unthrottled clients), verify bytes past 1 MB are directly readable!
    if spec.probe_full_range {
        if stream.total_size <= FAST_HEAD_LIMIT {
            stream.full_range_ok = true;
        } else if let Ok(r) = state
            .http
            .get(&stream.url)
            .header("User-Agent", &stream.user_agent)
            .header("Origin", "https://www.youtube.com")
            .header(
                "Range",
                format!(
                    "bytes={}-{}",
                    FAST_HEAD_LIMIT + 65536,
                    (FAST_HEAD_LIMIT + 65599).min(stream.total_size - 1)
                ),
            )
            .send()
            .await
        {
            if r.status() == reqwest::StatusCode::PARTIAL_CONTENT || r.status().is_success() {
                stream.url = r.url().to_string();
                stream.full_range_ok = true;
            }
        }
    }

    logger::info(
        state,
        format!(
            "Resolved {} via {} (itag={}, size={}, full_range={})",
            video_id, stream.client_tag, stream.itag, stream.total_size, stream.full_range_ok
        ),
    );
    Ok(stream)
}

async fn probe_total_size(state: &SharedState, stream: &mut ResolvedStream) -> Option<u64> {
    let resp = state
        .http
        .get(&stream.url)
        .header("User-Agent", &stream.user_agent)
        .header("Origin", "https://www.youtube.com")
        .header("Range", "bytes=0-1023")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() && resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        return None;
    }
    stream.url = resp.url().to_string();
    if let Some(cr) = resp.headers().get(reqwest::header::CONTENT_RANGE) {
        if let Ok(cr_str) = cr.to_str() {
            if let Some(slash) = cr_str.rfind('/') {
                if let Ok(tot) = cr_str[slash + 1..].trim().parse::<u64>() {
                    if tot > 1024 {
                        stream.total_size = tot;
                        return Some(tot);
                    }
                }
            }
        }
    }
    None
}

/// Multi-client rotating Innertube resolver with cooldown awareness & honest error capture
pub async fn resolve_fast_innertube(
    state: &SharedState,
    video_id: &str,
    title: &str,
    artist: &str,
    force_refresh: bool,
) -> Option<ResolvedStream> {
    let mapped_id = state
        .fallback_id_map
        .read()
        .await
        .get(video_id)
        .cloned()
        .unwrap_or_else(|| video_id.to_string());

    if !force_refresh {
        if let Some(hit) = state.stream_cache.read().await.get(&mapped_id) {
            if hit.created_at.elapsed() < STREAM_CACHE_TTL && hit.total_size > 0 {
                return Some(hit.clone());
            }
        }
    }

    let pool = innertube_client_pool();
    let visitor = fetch_fresh_visitor_data(state).await;
    let mut errors = Vec::new();

    // Pass 1: Active clients NOT on cooldown
    for spec in &pool {
        if is_client_on_cooldown(state, spec.tag).await {
            continue;
        }
        match call_innertube_player(state, &mapped_id, spec, &visitor).await {
            Ok(s) => {
                clear_stream_error(state, video_id).await;
                let mut cache = state.stream_cache.write().await;
                insert_stream_cache_bounded(
                    &mut cache,
                    mapped_id,
                    s.clone(),
                    STREAM_CACHE_MAX_ENTRIES,
                    STREAM_CACHE_TTL,
                );
                return Some(s);
            }
            Err(e) => errors.push(e),
        }
    }

    // Pass 2: If every non-cooldown client failed, try cooled-down clients once as emergency fallback
    if errors.is_empty() {
        for spec in &pool {
            match call_innertube_player(state, &mapped_id, spec, &visitor).await {
                Ok(s) => {
                    clear_stream_error(state, video_id).await;
                    let mut cache = state.stream_cache.write().await;
                    insert_stream_cache_bounded(
                        &mut cache,
                        mapped_id,
                        s.clone(),
                        STREAM_CACHE_MAX_ENTRIES,
                        STREAM_CACHE_TTL,
                    );
                    return Some(s);
                }
                Err(e) => errors.push(e),
            }
        }
    }

    // Pass 3: Search Official Audio alternate videoId if primary video is unplayable
    let (clean_title, _) = crate::lyrics::extract_core_title_and_tags(title, artist);
    if !clean_title.is_empty() && clean_title != video_id {
        let clean_artist = if artist == "Unknown Artist" || artist == "YouTube Music" {
            ""
        } else {
            artist
        };
        let alts = crate::ytmusic::search_songs(
            state,
            &format!("{} {} official audio", clean_title, clean_artist),
        )
        .await;
        for alt in alts.into_iter().filter(|a| a.video_id != video_id).take(2) {
            if let Some(first_spec) = pool.first() {
                if let Ok(s) =
                    call_innertube_player(state, &alt.video_id, first_spec, &visitor).await
                {
                    clear_stream_error(state, video_id).await;
                    state
                        .fallback_id_map
                        .write()
                        .await
                        .insert(video_id.to_string(), alt.video_id.clone());
                    let mut cache = state.stream_cache.write().await;
                    insert_stream_cache_bounded(
                        &mut cache,
                        alt.video_id,
                        s.clone(),
                        STREAM_CACHE_MAX_ENTRIES,
                        STREAM_CACHE_TTL,
                    );
                    return Some(s);
                }
            }
        }
    }

    if !errors.is_empty() {
        record_stream_error(state, video_id, errors.join(" | ")).await;
    }
    None
}

async fn run_ytdlp_download(
    bin: &Path,
    format_spec: &str,
    target_spec: &str,
    part_path: &Path,
    extra_args: &[&str],
) -> Result<(), String> {
    let _ = fs::remove_file(part_path).await;
    let mut cmd = Command::new(bin);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.args([
        "-4",
        "-f",
        format_spec,
        "--no-part",
        "--no-playlist",
        "--no-warnings",
        "--geo-bypass",
        "--force-overwrites",
    ]);
    cmd.args(extra_args);
    cmd.arg("-o");
    cmd.arg(part_path);
    cmd.arg(target_spec);
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());

    let output = cmd
        .output()
        .await
        .map_err(|e| format!("yt-dlp spawn error: {}", e))?;

    if output.status.success() {
        if let Ok(m) = fs::metadata(part_path).await {
            if m.len() > 64 * 1024 {
                return Ok(());
            }
        }
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let _ = fs::remove_file(part_path).await;
    Err(if stderr.is_empty() {
        format!("yt-dlp exited with {}", output.status)
    } else {
        stderr
    })
}

/// Inspects actual container magic bytes so we NEVER splice WebM/Opus into an M4A/AAC stream!
pub fn detect_container_from_bytes(header_bytes: &[u8]) -> Option<&'static str> {
    if header_bytes.len() >= 4 && header_bytes[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return Some("webm");
    }
    if header_bytes.len() >= 8 && &header_bytes[4..8] == b"ftyp" {
        return Some("m4a");
    }
    None
}

async fn detect_container_ext_async(path: &Path) -> Option<&'static str> {
    let mut f = fs::File::open(path).await.ok()?;
    let mut magic = [0u8; 12];
    let n = f.read(&mut magic).await.ok()?;
    detect_container_from_bytes(&magic[..n])
}

/// Direct pure-Rust full-file download when `ResolvedStream.full_range_ok == true` (e.g. VISIONOS 0.1).
/// Avoids spawning `yt-dlp` completely when direct CDN HTTP streaming is unthrottled!
async fn download_direct_unthrottled(
    state: &SharedState,
    resolved: &ResolvedStream,
    part_path: &Path,
) -> Result<(), String> {
    if !resolved.full_range_ok || resolved.total_size == 0 {
        return Err("Stream is not unthrottled".into());
    }
    let _ = fs::remove_file(part_path).await;
    let resp = state
        .http
        .get(&resolved.url)
        .header("User-Agent", &resolved.user_agent)
        .header("Origin", "https://www.youtube.com")
        .send()
        .await
        .map_err(|e| format!("Direct download request error: {}", e))?;

    if !resp.status().is_success() && resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        return Err(format!("Direct download HTTP {}", resp.status()));
    }

    let mut out = fs::File::create(part_path)
        .await
        .map_err(|e| format!("Create temp file failed: {}", e))?;
    let mut stream = resp.bytes_stream();
    let mut written = 0u64;
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| format!("Direct chunk read error: {}", e))?;
        tokio::io::AsyncWriteExt::write_all(&mut out, &bytes)
            .await
            .map_err(|e| format!("Direct disk write error: {}", e))?;
        written += bytes.len() as u64;
    }
    if written < 64 * 1024 {
        let _ = fs::remove_file(part_path).await;
        return Err("Direct download truncated (<64KB)".into());
    }
    Ok(())
}

/// Shared, deduplicated full-track downloader:
/// 1. Uses fast pure-Rust direct download when `VISIONOS` unthrottled URL is available.
/// 2. Falls back to `yt-dlp -4` with strict container verification + 1 automatic retry + background `yt-dlp -U` on extractor failure.
pub async fn ensure_full_file_cached(
    state: SharedState,
    original_video_id: String,
    meta: TrackMeta,
    fast_hint: Option<ResolvedStream>,
    purpose: FetchPurpose,
) -> Option<PathBuf> {
    if purpose == FetchPurpose::ExplicitOfflineDownload {
        if let Some((existing_path, _)) =
            get_offline_downloaded_file_async(&state, &original_video_id).await
        {
            return Some(existing_path);
        }
    } else if let Some((existing_path, _)) =
        get_any_local_audio_async(&state, &original_video_id).await
    {
        return Some(existing_path);
    }

    let job_key = match purpose {
        FetchPurpose::ExplicitOfflineDownload => format!("dl:{}", original_video_id),
        FetchPurpose::EphemeralStreamFallback => format!("tmp:{}", original_video_id),
    };

    let mut rx = {
        let mut jobs = state.active_downloads.lock().await;
        if let Some(existing_rx) = jobs.get(&job_key) {
            existing_rx.clone()
        } else {
            let (tx, rx) = watch::channel(None);
            jobs.insert(job_key.clone(), rx.clone());

            let st = state.clone();
            let vid = original_video_id.clone();
            let jkey = job_key.clone();
            let meta_clone = meta.clone();
            let hint_clone = fast_hint.clone();

            tokio::spawn(async move {
                let result: Result<PathBuf, String> = async {
                    if purpose == FetchPurpose::ExplicitOfflineDownload {
                        if let Some((p, _)) = get_offline_downloaded_file_async(&st, &vid).await {
                            return Ok(p);
                        }
                    } else if let Some((p, _)) = get_any_local_audio_async(&st, &vid).await {
                        return Ok(p);
                    }

                    let target_dir = match purpose {
                        FetchPurpose::ExplicitOfflineDownload => &st.cache_audio_dir,
                        FetchPurpose::EphemeralStreamFallback => &st.stream_tmp_dir,
                    };
                    let _ = fs::create_dir_all(target_dir).await;
                    let part_path = target_dir.join(format!("{}.dl.tmp", vid));

                    // If user explicitly clicked Download and an ephemeral stream buffer already exists, promote by copying!
                    let mut downloaded_ok = false;
                    if purpose == FetchPurpose::ExplicitOfflineDownload {
                        for ext in ["m4a", "webm"] {
                            let existing_tmp = st.stream_tmp_dir.join(format!("{}.{}", vid, ext));
                            if let Ok(m) = fs::metadata(&existing_tmp).await {
                                if m.len() > 64 * 1024
                                    && fs::copy(&existing_tmp, &part_path).await.is_ok()
                                {
                                    downloaded_ok = true;
                                    break;
                                }
                            }
                        }
                    }

                    // Strategy A: Direct pure-Rust download if VISIONOS full-range URL is ready!
                    if !downloaded_ok {
                        let resolved_for_dl = match hint_clone {
                            Some(ref h) => Some(h.clone()),
                            None => {
                                resolve_fast_innertube(
                                    &st,
                                    &vid,
                                    &meta_clone.title,
                                    &meta_clone.artist,
                                    false,
                                )
                                .await
                            }
                        };
                        if let Some(ref h) = resolved_for_dl {
                            if h.full_range_ok
                                && download_direct_unthrottled(&st, h, &part_path).await.is_ok()
                            {
                                downloaded_ok = true;
                            }
                        }
                    }

                    // Strategy B: yt-dlp -4 with strict container locking when hint_clone is active
                    if !downloaded_ok {
                        let bin = ensure_ytdlp(&st)
                            .await
                            .ok_or_else(|| "Không tìm thấy yt-dlp.exe".to_string())?;

                        let target_vid = if let Some(ref h) = hint_clone {
                            h.resolved_video_id.clone()
                        } else {
                            st.fallback_id_map
                                .read()
                                .await
                                .get(&vid)
                                .cloned()
                                .unwrap_or_else(|| vid.clone())
                        };

                        let watch_url = format!("https://www.youtube.com/watch?v={}", target_vid);
                        // CRITICAL FIX (Item 2): If a stream hint is active, NEVER fall back to
                        // un-constrained `bestaudio` (which could download WebM when M4A header was sent)!
                        let fmt = if let Some(ref h) = hint_clone {
                            format!("{}/bestaudio[ext={}]", h.itag, h.ext)
                        } else {
                            "140/bestaudio[ext=m4a]/251/bestaudio[ext=webm]".to_string()
                        };

                        let mut last_err = String::new();
                        for attempt in 0..2 {
                            match run_ytdlp_download(&bin, &fmt, &watch_url, &part_path, &[]).await
                            {
                                Ok(()) => {
                                    downloaded_ok = true;
                                    break;
                                }
                                Err(e) => {
                                    last_err = e;
                                    if attempt == 0 {
                                        tokio::time::sleep(Duration::from_millis(350)).await;
                                    }
                                }
                            }
                        }

                        // Trigger background self-update of yt-dlp if extractor failed with 403 / Sign in
                        if !downloaded_ok
                            && (last_err.contains("403")
                                || last_err.contains("Sign in")
                                || last_err.contains("nsig"))
                        {
                            let st_upd = st.clone();
                            tokio::spawn(async move {
                                let _ = update_ytdlp_binary(&st_upd).await;
                            });
                        }

                        // Only try title search fallback if NO strict stream header was already locked
                        if !downloaded_ok && hint_clone.is_none() {
                            let (clean_title, _) = crate::lyrics::extract_core_title_and_tags(
                                &meta_clone.title,
                                &meta_clone.artist,
                            );
                            if !clean_title.is_empty() && clean_title != vid {
                                let clean_artist = if meta_clone.artist == "Unknown Artist"
                                    || meta_clone.artist == "YouTube Music"
                                {
                                    ""
                                } else {
                                    meta_clone.artist.as_str()
                                };
                                let search_spec = format!(
                                    "ytsearch2:{} {} official audio",
                                    clean_title, clean_artist
                                );
                                if run_ytdlp_download(
                                    &bin,
                                    "140/bestaudio[ext=m4a]/251/bestaudio[ext=webm]",
                                    &search_spec,
                                    &part_path,
                                    &[
                                        "--match-filter",
                                        "duration > 45 & duration < 600",
                                        "--max-downloads",
                                        "1",
                                    ],
                                )
                                .await
                                .is_ok()
                                {
                                    downloaded_ok = true;
                                }
                            }
                        }

                        if !downloaded_ok {
                            let _ = fs::remove_file(&part_path).await;
                            record_stream_error(&st, &vid, &last_err).await;
                            return Err(last_err);
                        }
                    }

                    // Verify actual container magic bytes on disk!
                    let detected_ext = detect_container_ext_async(&part_path).await;
                    if let Some(ref h) = hint_clone {
                        if let Some(actual) = detected_ext {
                            if actual != h.ext {
                                let _ = fs::remove_file(&part_path).await;
                                let msg = format!(
                                    "Container mismatch blocked (expected {}, got {})",
                                    h.ext, actual
                                );
                                record_stream_error(&st, &vid, &msg).await;
                                return Err(msg);
                            }
                        }
                    }

                    let ext = detected_ext
                        .or_else(|| hint_clone.as_ref().map(|h| h.ext.as_str()))
                        .unwrap_or("m4a");
                    let final_path = target_dir.join(format!("{}.{}", vid, ext));

                    let _ = fs::remove_file(&final_path).await;
                    fs::rename(&part_path, &final_path)
                        .await
                        .map_err(|e| format!("rename failed: {}", e))?;

                    match purpose {
                        FetchPurpose::ExplicitOfflineDownload => {
                            write_cache_entry(&st, &vid, &meta_clone, &final_path);
                            logger::info(
                                &st,
                                format!("Saved explicit user offline track: {}", final_path.display()),
                            );
                        }
                        FetchPurpose::EphemeralStreamFallback => {
                            prune_ephemeral_stream_tmp(
                                &st.stream_tmp_dir,
                                MAX_EPHEMERAL_STREAM_TMP_FILES,
                            );
                            logger::info(
                                &st,
                                format!("Buffered ephemeral fallback stream: {}", final_path.display()),
                            );
                        }
                    }
                    clear_stream_error(&st, &vid).await;
                    Ok(final_path)
                }
                .await;

                st.active_downloads.lock().await.remove(&jkey);
                let _ = tx.send(Some(result));
            });

            rx
        }
    };

    loop {
        if let Some(ref outcome) = *rx.borrow_and_update() {
            return outcome.clone().ok();
        }
        if rx.changed().await.is_err() {
            return match purpose {
                FetchPurpose::ExplicitOfflineDownload => {
                    get_offline_downloaded_file_async(&state, &original_video_id)
                        .await
                        .map(|(p, _)| p)
                }
                FetchPurpose::EphemeralStreamFallback => {
                    get_any_local_audio_async(&state, &original_video_id)
                        .await
                        .map(|(p, _)| p)
                }
            };
        }
    }
}

/// Pre-resolves URL + pre-buffers first 256 KB into RAM for ~2ms instant click-to-play
pub async fn prewarm_track(state: SharedState, video_id: String, title: String, artist: String) {
    if get_any_local_audio_async(&state, &video_id).await.is_some() {
        return;
    }

    let Some(mut resolved) =
        resolve_fast_innertube(&state, &video_id, &title, &artist, false).await
    else {
        return;
    };
    if resolved.head_buf.is_some() || resolved.total_size == 0 {
        return;
    }

    let end = (PREWARM_HEAD_SIZE - 1).min(resolved.total_size - 1);
    if let Ok(resp) = state
        .http
        .get(&resolved.url)
        .header("User-Agent", &resolved.user_agent)
        .header("Origin", "https://www.youtube.com")
        .header("Range", format!("bytes=0-{}", end))
        .send()
        .await
    {
        if resp.status() == reqwest::StatusCode::PARTIAL_CONTENT || resp.status().is_success() {
            resolved.url = resp.url().to_string();
            if let Ok(bytes) = resp.bytes().await {
                if !bytes.is_empty() {
                    resolved.head_buf = Some(bytes);
                    let mut map = state.stream_cache.write().await;
                    let with_buf_count = map.values().filter(|v| v.head_buf.is_some()).count();
                    if with_buf_count >= 24 {
                        if let Some(oldest_key) = map
                            .iter()
                            .filter(|(_, v)| v.head_buf.is_some())
                            .min_by_key(|(_, v)| v.created_at)
                            .map(|(k, _)| k.clone())
                        {
                            if let Some(old_entry) = map.get_mut(&oldest_key) {
                                old_entry.head_buf = None;
                            }
                        }
                    }
                    insert_stream_cache_bounded(
                        &mut map,
                        resolved.resolved_video_id.clone(),
                        resolved,
                        STREAM_CACHE_MAX_ENTRIES,
                        STREAM_CACHE_TTL,
                    );
                }
            }
        }
    }
}

pub fn parse_range_header(headers: &HeaderMap, total_size: u64) -> (u64, u64) {
    if total_size == 0 {
        return (0, 0);
    }
    if let Some(val) = headers.get(header::RANGE).and_then(|h| h.to_str().ok()) {
        if let Some(spec) = val.strip_prefix("bytes=") {
            let parts: Vec<&str> = spec.split('-').collect();
            let start = parts
                .first()
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(0)
                .min(total_size - 1);
            let end = parts
                .get(1)
                .and_then(|s| {
                    let t = s.trim();
                    if t.is_empty() {
                        None
                    } else {
                        t.parse::<u64>().ok()
                    }
                })
                .unwrap_or(total_size - 1)
                .min(total_size - 1);
            if start <= end {
                return (start, end);
            }
        }
    }
    (0, total_size - 1)
}

async fn serve_file_range_response(
    path: PathBuf,
    total: u64,
    req_headers: &HeaderMap,
) -> Option<Response> {
    let (start, end) = parse_range_header(req_headers, total);
    let content_len = end - start + 1;
    let mime = if path.extension().and_then(|e| e.to_str()) == Some("webm") {
        "audio/webm"
    } else {
        "audio/mp4"
    };

    let mut file = fs::File::open(&path).await.ok()?;
    file.seek(std::io::SeekFrom::Start(start)).await.ok()?;

    let stream = async_stream::stream! {
        let mut remaining = content_len;
        let mut buf = vec![0u8; DISK_READ_CHUNK];
        while remaining > 0 {
            let to_read = (remaining as usize).min(DISK_READ_CHUNK);
            match file.read(&mut buf[..to_read]).await {
                Ok(0) => break,
                Ok(n) => {
                    remaining -= n as u64;
                    yield Ok::<Bytes, std::io::Error>(Bytes::copy_from_slice(&buf[..n]));
                }
                Err(e) => {
                    yield Err(e);
                    break;
                }
            }
        }
    };

    Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, content_len.to_string())
        .header(
            header::CONTENT_RANGE,
            format!("bytes {}-{}/{}", start, end, total),
        )
        .body(Body::from_stream(stream))
        .ok()
}

/// Hardened Multi-Tier Audio Streamer:
/// - Tier 0: Local SSD Cache -> 0ms instant streaming
/// - Tier 1A (`full_range_ok == true`, e.g. VISIONOS 0.1): Streams the ENTIRE track `[start..=end]`
///   directly from the single verified CDN URL with ZERO 1 MB handoff risk, while caching to disk in background!
/// - Tier 1B (`full_range_ok == false`, 1 MB throttled fallback): Streams `[start..1MB)` and only
///   splices from local disk after verifying exact `itag` + container magic bytes (`ftyp` / `EBML`)!
pub async fn serve_audio_stream(
    state: SharedState,
    video_id: String,
    meta: TrackMeta,
    req_headers: HeaderMap,
) -> Response {
    if let Some((path, total)) = get_any_local_audio_async(&state, &video_id).await {
        if let Some(resp) = serve_file_range_response(path, total, &req_headers).await {
            return resp;
        }
    }

    let fast_opt =
        resolve_fast_innertube(&state, &video_id, &meta.title, &meta.artist, false).await;

    // IMPORTANT: Never auto-download tracks during normal playback when `full_range_ok == true`!
    // Only pre-buffer into `stream_tmp_dir` (ephemeral, never indexed in "Đã tải Offline")
    // when a 1MB-throttled client (`!full_range_ok`) will actually need a >1MB handoff!
    if let Some(ref res_stream) = fast_opt {
        if !res_stream.full_range_ok && res_stream.total_size > FAST_HEAD_LIMIT {
            let st = state.clone();
            let vid = video_id.clone();
            let meta_bg = meta.clone();
            let hint_bg = Some(res_stream.clone());
            tokio::spawn(async move {
                let _ = ensure_full_file_cached(
                    st,
                    vid,
                    meta_bg,
                    hint_bg,
                    FetchPurpose::EphemeralStreamFallback,
                )
                .await;
            });
        }
    }

    let Some(resolved) = fast_opt else {
        if let Some(path) = ensure_full_file_cached(
            state.clone(),
            video_id.clone(),
            meta,
            None,
            FetchPurpose::EphemeralStreamFallback,
        )
        .await
        {
            if let Ok(m) = fs::metadata(&path).await {
                if m.len() > 64 * 1024 {
                    if let Some(resp) = serve_file_range_response(path, m.len(), &req_headers).await
                    {
                        return resp;
                    }
                }
            }
        }
        let reason = get_last_stream_error(&state, &video_id)
            .await
            .unwrap_or_else(|| "Unable to resolve audio stream from YouTube".into());
        return Response::builder()
            .status(StatusCode::BAD_GATEWAY)
            .body(Body::from(reason))
            .unwrap_or_else(|_| Response::new(Body::from("Unable to resolve audio stream")));
    };

    let total = resolved.total_size;
    let (start, end) = parse_range_header(&req_headers, total);

    // If client is 1MB-throttled and browser seeks past 1MB, wait for verified ephemeral buffer first
    if !resolved.full_range_ok && start >= FAST_HEAD_LIMIT {
        if let Some(path) = ensure_full_file_cached(
            state.clone(),
            video_id.clone(),
            meta,
            Some(resolved),
            FetchPurpose::EphemeralStreamFallback,
        )
        .await
        {
            if let Ok(m) = fs::metadata(&path).await {
                if m.len() > 64 * 1024 {
                    if let Some(resp) = serve_file_range_response(path, m.len(), &req_headers).await
                    {
                        return resp;
                    }
                }
            }
        }
        return Response::builder()
            .status(StatusCode::BAD_GATEWAY)
            .body(Body::from("Unable to seek uncached range"))
            .unwrap_or_else(|_| Response::new(Body::from("Unable to seek uncached range")));
    }

    let content_len = end - start + 1;
    let mime = resolved.mime.clone();
    // If VISIONOS / unthrottled (`full_range_ok`), stream ALL the way to `end` directly from HTTP!
    let direct_http_ceiling = if resolved.full_range_ok {
        end
    } else {
        end.min(FAST_HEAD_LIMIT - 1)
    };

    let body_stream = async_stream::stream! {
        let mut cursor = start;
        let resolved_hint = resolved.clone();

        // 1. Flush prewarmed 256 KB RAM head_buf immediately (~1ms)
        if let Some(ref hb) = resolved.head_buf {
            let hb_len = hb.len() as u64;
            if cursor < hb_len {
                let slice_end = (end + 1).min(hb_len);
                let chunk = hb.slice((cursor as usize)..(slice_end as usize));
                cursor = slice_end;
                yield Ok::<Bytes, std::io::Error>(chunk);
            }
        }

        // 2. Direct HTTP Range streaming up to `direct_http_ceiling`
        while cursor <= direct_http_ceiling {
            let chunk_end = (cursor + UPSTREAM_CHUNK_SIZE - 1).min(direct_http_ceiling);
            let range_hdr = format!("bytes={}-{}", cursor, chunk_end);

            let Ok(resp) = state
                .http
                .get(&resolved.url)
                .header("User-Agent", &resolved.user_agent)
                .header("Origin", "https://www.youtube.com")
                .header("Range", &range_hdr)
                .send()
                .await
            else {
                break;
            };

            if !resp.status().is_success() && resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
                record_stream_error(
                    &state,
                    &video_id,
                    format!("CDN HTTP {} at byte {}", resp.status().as_u16(), cursor),
                )
                .await;
                break;
            }

            let mut byte_stream = resp.bytes_stream();
            let mut got = 0u64;
            while let Some(item) = byte_stream.next().await {
                match item {
                    Ok(bytes) if !bytes.is_empty() => {
                        got += bytes.len() as u64;
                        cursor += bytes.len() as u64;
                        yield Ok(bytes);
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            if got == 0 {
                break;
            }
        }

        // 3. Verified container-matched local file handoff ONLY if bytes remain (`cursor <= end`)
        if cursor <= end {
            if let Some(cached_path) = ensure_full_file_cached(
                state.clone(),
                video_id.clone(),
                meta.clone(),
                Some(resolved_hint.clone()),
                FetchPurpose::EphemeralStreamFallback,
            )
            .await
            {
                let ext_matches = cached_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e == resolved_hint.ext)
                    .unwrap_or(false);
                if ext_matches {
                    if let Ok(mut file) = fs::File::open(&cached_path).await {
                        if file.seek(std::io::SeekFrom::Start(cursor)).await.is_ok() {
                            let mut buf = vec![0u8; DISK_READ_CHUNK];
                            while cursor <= end {
                                let remaining = (end - cursor + 1) as usize;
                                let to_read = remaining.min(DISK_READ_CHUNK);
                                match file.read(&mut buf[..to_read]).await {
                                    Ok(0) => break,
                                    Ok(n) => {
                                        cursor += n as u64;
                                        yield Ok(Bytes::copy_from_slice(&buf[..n]));
                                    }
                                    Err(e) => {
                                        yield Err(e);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                } else {
                    let msg = format!("Aborted handoff due to container mismatch for {}", video_id);
                    record_stream_error(&state, &video_id, &msg).await;
                    yield Err(std::io::Error::new(std::io::ErrorKind::InvalidData, msg));
                }
            } else {
                let msg = format!("Full-track download failed before handoff at byte {} for {}", cursor, video_id);
                record_stream_error(&state, &video_id, &msg).await;
                yield Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, msg));
            }
        }
    };

    Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, content_len.to_string())
        .header(
            header::CONTENT_RANGE,
            format!("bytes {}-{}/{}", start, end, total),
        )
        .body(Body::from_stream(body_stream))
        .unwrap_or_else(|_| Response::new(Body::from("Unable to build stream response")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_resolved(id: &str, age_secs: u64) -> ResolvedStream {
        ResolvedStream {
            resolved_video_id: id.into(),
            itag: 140,
            url: "https://example.com/audio.m4a".into(),
            mime: "audio/mp4".into(),
            ext: "m4a".into(),
            user_agent: "UA".into(),
            client_tag: "VISIONOS_0.1".into(),
            full_range_ok: true,
            total_size: 3_500_000,
            head_buf: None,
            created_at: Instant::now() - Duration::from_secs(age_secs),
        }
    }

    #[test]
    fn detects_m4a_and_webm_magic_bytes_strictly() {
        let m4a_header = [0x00, 0x00, 0x00, 0x18, b'f', b't', b'y', b'p', b'd', b'a', b's', b'h'];
        let webm_header = [0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x86, 0x81];
        let garbage = [0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07];

        assert_eq!(detect_container_from_bytes(&m4a_header), Some("m4a"));
        assert_eq!(detect_container_from_bytes(&webm_header), Some("webm"));
        assert_eq!(detect_container_from_bytes(&garbage), None);
    }

    #[test]
    fn stream_cache_evicts_expired_and_caps_max_entries() {
        let mut map = HashMap::new();
        let ttl = Duration::from_secs(60);
        insert_stream_cache_bounded(&mut map, "expired".into(), dummy_resolved("expired", 120), 3, ttl);
        insert_stream_cache_bounded(&mut map, "k1".into(), dummy_resolved("k1", 30), 3, ttl);
        insert_stream_cache_bounded(&mut map, "k2".into(), dummy_resolved("k2", 20), 3, ttl);
        insert_stream_cache_bounded(&mut map, "k3".into(), dummy_resolved("k3", 10), 3, ttl);
        // "expired" should already be gone; inserting "k4" should evict oldest ("k1")
        insert_stream_cache_bounded(&mut map, "k4".into(), dummy_resolved("k4", 1), 3, ttl);

        assert!(!map.contains_key("expired"));
        assert!(!map.contains_key("k1"));
        assert_eq!(map.len(), 3);
        assert!(map.contains_key("k2") && map.contains_key("k3") && map.contains_key("k4"));
    }

    #[test]
    fn parses_http_range_headers_safely() {
        let mut headers = HeaderMap::new();
        assert_eq!(parse_range_header(&headers, 1000), (0, 999));

        headers.insert(header::RANGE, "bytes=100-499".parse().unwrap());
        assert_eq!(parse_range_header(&headers, 1000), (100, 499));

        headers.insert(header::RANGE, "bytes=500-".parse().unwrap());
        assert_eq!(parse_range_header(&headers, 1000), (500, 999));

        // Clamps out-of-bounds end
        headers.insert(header::RANGE, "bytes=0-99999".parse().unwrap());
        assert_eq!(parse_range_header(&headers, 1000), (0, 999));
    }

    #[test]
    fn prune_ephemeral_stream_tmp_evicts_oldest_files_beyond_cap() {
        let dir = std::env::temp_dir().join(format!(
            "aw_stream_tmp_test_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        for i in 0..5 {
            let p = dir.join(format!("vid_000000{}.m4a", i));
            std::fs::write(&p, vec![1u8; 128]).unwrap();
            std::thread::sleep(Duration::from_millis(12));
        }
        // In-progress `.dl.tmp` files must not be touched
        let in_flight = dir.join("inflight.dl.tmp");
        std::fs::write(&in_flight, vec![2u8; 64]).unwrap();

        prune_ephemeral_stream_tmp(&dir, 3);

        assert!(!dir.join("vid_0000000.m4a").exists());
        assert!(!dir.join("vid_0000001.m4a").exists());
        assert!(dir.join("vid_0000002.m4a").exists());
        assert!(dir.join("vid_0000003.m4a").exists());
        assert!(dir.join("vid_0000004.m4a").exists());
        assert!(in_flight.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
