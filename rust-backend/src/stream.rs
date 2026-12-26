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
use std::time::{Duration, Instant};
use tokio::fs;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::process::Command;
use tokio::sync::watch;

/// YouTube 2026 ANDROID/IOS direct Innertube serves bytes [0 .. 1,048,576) in ~150ms (~65s of audio)
/// before BotGuard enforces a 1 MB ceiling. Meanwhile our concurrent `yt-dlp -4` (VISIONOS) worker
/// downloads 100% of the exact same `itag` file to disk at ~27 MiB/s (~2.5s total), allowing a
/// zero-gap byte-exact handoff at `cursor` and 0ms offline playback thereafter!
const FAST_HEAD_LIMIT: u64 = 1_048_576; // 1.0 MB (~65s of AAC 128k audio)
const UPSTREAM_CHUNK_SIZE: u64 = 524_288; // 512 KB bounded Range chunks
const PREWARM_HEAD_SIZE: u64 = 262_144; // 256 KB instant RAM head buffer
const DISK_READ_CHUNK: usize = 65_536; // 64 KB disk streaming buffer

pub fn read_cache_index(state: &SharedState) -> HashMap<String, CachedTrackEntry> {
    state
        .vault
        .get_decrypted::<HashMap<String, CachedTrackEntry>>("cache_index")
        .unwrap_or_default()
}

pub fn write_cache_entry(state: &SharedState, video_id: &str, meta: &TrackMeta, file_path: &Path) {
    let mut idx = read_cache_index(state);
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
        },
    );
    let _ = state.vault.put_encrypted("cache_index", &idx);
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
    let home = std::env::var("USERPROFILE").ok().filter(|s| !s.trim().is_empty())?;
    let dir = PathBuf::from(home).join("Music").join("AuraWave");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

pub fn export_track_to_user_music_dir(video_id: &str, meta: &TrackMeta, cached_file: &Path) -> Option<PathBuf> {
    let dir = user_music_export_dir()?;
    let ext = cached_file.extension().and_then(|e| e.to_str()).unwrap_or("m4a");
    let title = sanitize_filename_component(&meta.title, 72);
    let artist = sanitize_filename_component(&meta.artist, 48);
    let base = if artist.is_empty() {
        format!("{} [{}].{}", if title.is_empty() { video_id } else { &title }, video_id, ext)
    } else {
        format!("{} - {} [{}].{}", if title.is_empty() { video_id } else { &title }, artist, video_id, ext)
    };
    let dest = dir.join(base);
    let _ = std::fs::copy(cached_file, &dest);
    Some(dest)
}

pub fn delete_cached_track(state: &SharedState, video_id: &str) -> bool {
    let mut removed = false;
    let mut idx = read_cache_index(state);
    if let Some(entry) = idx.remove(video_id) {
        let _ = std::fs::remove_file(&entry.file_path);
        removed = true;
        let _ = state.vault.put_encrypted("cache_index", &idx);
    }
    for ext in ["m4a", "webm", "part"] {
        let p = state.cache_audio_dir.join(format!("{}.{}", video_id, ext));
        if p.exists() && std::fs::remove_file(&p).is_ok() {
            removed = true;
        }
    }
    // Also remove user-visible export copy in %USERPROFILE%\Music\AuraWave\*[<video_id>].*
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

fn get_cached_file(state: &SharedState, video_id: &str) -> Option<(PathBuf, u64)> {
    let idx = read_cache_index(state);
    if let Some(entry) = idx.get(video_id) {
        let p = PathBuf::from(&entry.file_path);
        if let Ok(m) = std::fs::metadata(&p) {
            if m.len() > 64 * 1024 {
                return Some((p, m.len()));
            }
        }
    }
    for ext in ["m4a", "webm"] {
        let p = state.cache_audio_dir.join(format!("{}.{}", video_id, ext));
        if let Ok(m) = std::fs::metadata(&p) {
            if m.len() > 64 * 1024 {
                return Some((p, m.len()));
            }
        }
    }
    None
}

pub async fn ensure_ytdlp(state: &SharedState) -> Option<PathBuf> {
    if state.ytdlp_path.exists() {
        if let Ok(m) = std::fs::metadata(&state.ytdlp_path) {
            if m.len() > 1_000_000 {
                return Some(state.ytdlp_path.clone());
            }
        }
    }
    if state.bundled_ytdlp.exists() {
        if let Ok(m) = std::fs::metadata(&state.bundled_ytdlp) {
            if m.len() > 1_000_000 {
                let _ = std::fs::copy(&state.bundled_ytdlp, &state.ytdlp_path);
                if state.ytdlp_path.exists() {
                    return Some(state.ytdlp_path.clone());
                }
                return Some(state.bundled_ytdlp.clone());
            }
        }
    }
    None
}

async fn call_innertube_player(
    state: &SharedState,
    video_id: &str,
    client_name: &str,
    client_ver: &str,
    client_id: &str,
    ua: &str,
    extra: Value,
) -> Option<ResolvedStream> {
    let mut client_obj = json!({
        "clientName": client_name,
        "clientVersion": client_ver,
        "hl": "en",
        "gl": "VN"
    });
    if let (Some(dst), Some(src)) = (client_obj.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }

    let payload = json!({
        "videoId": video_id,
        "context": { "client": client_obj },
        "contentCheckOk": true,
        "racyCheckOk": true
    });

    let resp = state
        .http
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .header("User-Agent", ua)
        .header("X-YouTube-Client-Name", client_id)
        .header("X-YouTube-Client-Version", client_ver)
        .header("Origin", "https://www.youtube.com")
        .json(&payload)
        .send()
        .await
        .ok()?;

    let val: Value = resp.json().await.ok()?;
    if val
        .pointer("/playabilityStatus/status")
        .and_then(|s| s.as_str())
        != Some("OK")
    {
        return None;
    }

    let adaptive = val.pointer("/streamingData/adaptiveFormats")?.as_array()?;
    let mut candidates: Vec<&Value> = adaptive
        .iter()
        .filter(|f| {
            let mime = f.get("mimeType").and_then(|m| m.as_str()).unwrap_or("");
            let url = f.get("url").and_then(|u| u.as_str()).unwrap_or("");
            mime.starts_with("audio/") && url.starts_with("http") && !url.contains(".m3u8")
        })
        .collect();

    if candidates.is_empty() {
        return None;
    }

    // Strongly prefer itag 140 (audio/mp4 AAC 128k — identical across ANDROID, IOS, and VISIONOS yt-dlp),
    // then itag 251 (audio/webm Opus 160k).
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
    let url = chosen.get("url")?.as_str()?.to_string();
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
        user_agent: ua.to_string(),
        total_size,
        head_buf: None,
        created_at: Instant::now(),
    };

    if stream.total_size == 0 {
        probe_total_size(state, &mut stream).await?;
    }

    Some(stream)
}

async fn probe_total_size(state: &SharedState, stream: &mut ResolvedStream) -> Option<u64> {
    let resp = state
        .http
        .get(&stream.url)
        .header("User-Agent", &stream.user_agent)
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

/// Fast ~150ms pure-Rust Innertube resolver for instant playback start (<1 MB window)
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
            if hit.created_at.elapsed() < Duration::from_secs(25 * 60) && hit.total_size > 0 {
                return Some(hit.clone());
            }
        }
    }

    // 1. Fast ANDROID Innertube (~140ms)
    if let Some(s) = call_innertube_player(
        state,
        &mapped_id,
        "ANDROID",
        "20.10.38",
        "3",
        "com.google.android.youtube/20.10.38 (Linux; U; Android 14) gzip",
        json!({ "androidSdkVersion": 34, "osName": "Android", "osVersion": "14" }),
    )
    .await
    {
        state.stream_cache.write().await.insert(mapped_id, s.clone());
        return Some(s);
    }

    // 2. Fast IOS Innertube (~180ms)
    if let Some(s) = call_innertube_player(
        state,
        &mapped_id,
        "IOS",
        "20.10.4",
        "5",
        "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
        json!({ "deviceMake": "Apple", "deviceModel": "iPhone16,2", "osName": "iPhone", "osVersion": "18.3.2.22D82" }),
    )
    .await
    {
        state.stream_cache.write().await.insert(mapped_id, s.clone());
        return Some(s);
    }

    // 3. If primary videoId is geo-blocked / Music-Premium-only, find playable Official Audio!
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
        for alt in alts.into_iter().filter(|a| a.video_id != video_id).take(3) {
            if let Some(s) = call_innertube_player(
                state,
                &alt.video_id,
                "ANDROID",
                "20.10.38",
                "3",
                "com.google.android.youtube/20.10.38 (Linux; U; Android 14) gzip",
                json!({ "androidSdkVersion": 34, "osName": "Android", "osVersion": "14" }),
            )
            .await
            {
                state
                    .fallback_id_map
                    .write()
                    .await
                    .insert(video_id.to_string(), alt.video_id.clone());
                state
                    .stream_cache
                    .write()
                    .await
                    .insert(alt.video_id, s.clone());
                return Some(s);
            }
        }
    }

    None
}

async fn run_ytdlp_download(
    bin: &Path,
    format_spec: &str,
    target_spec: &str,
    part_path: &Path,
    extra_args: &[&str],
) -> bool {
    let _ = std::fs::remove_file(part_path);
    let mut cmd = Command::new(bin);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    // IMPORTANT: Do NOT pass `--js-runtimes node`; default `yt-dlp -4` selects YouTube's
    // `VISIONOS` client which downloads 100% of full-length tracks at ~27 MiB/s with zero 1 MB cap!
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
    cmd.stdout(Stdio::null()).stderr(Stdio::null());

    if let Ok(status) = cmd.status().await {
        if status.success() {
            if let Ok(m) = std::fs::metadata(part_path) {
                return m.len() > 64 * 1024;
            }
        }
    }
    let _ = std::fs::remove_file(part_path);
    false
}

fn detect_container_ext(path: &Path, default_ext: &str) -> &'static str {
    if let Ok(mut f) = std::fs::File::open(path) {
        use std::io::Read;
        let mut magic = [0u8; 4];
        if f.read_exact(&mut magic).is_ok() && magic == [0x1A, 0x45, 0xDF, 0xA3] {
            return "webm";
        }
    }
    if default_ext == "webm" {
        "webm"
    } else {
        "m4a"
    }
}

/// Shared, deduplicated full-track downloader via `yt-dlp -4` (VISIONOS ~27 MiB/s).
/// Multiple concurrent HTTP Range requests for the same `video_id` await the same `watch` channel.
pub async fn ensure_full_file_cached(
    state: SharedState,
    original_video_id: String,
    meta: TrackMeta,
    fast_hint: Option<ResolvedStream>,
) -> Option<PathBuf> {
    if let Some((existing_path, _)) = get_cached_file(&state, &original_video_id) {
        return Some(existing_path);
    }

    let mut rx = {
        let mut jobs = state.active_downloads.lock().await;
        if let Some(existing_rx) = jobs.get(&original_video_id) {
            existing_rx.clone()
        } else {
            let (tx, rx) = watch::channel(None);
            jobs.insert(original_video_id.clone(), rx.clone());

            let st = state.clone();
            let vid = original_video_id.clone();
            let meta_clone = meta.clone();
            let hint_clone = fast_hint.clone();

            tokio::spawn(async move {
                let result: Result<PathBuf, String> = async {
                    if let Some((p, _)) = get_cached_file(&st, &vid) {
                        return Ok(p);
                    }
                    let bin = ensure_ytdlp(&st)
                        .await
                        .ok_or_else(|| "yt-dlp binary not found".to_string())?;

                    let part_path = st.cache_audio_dir.join(format!("{}.dl.tmp", vid));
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
                    let fmt = if let Some(ref h) = hint_clone {
                        format!(
                            "{}/bestaudio[ext={}]/bestaudio",
                            h.itag, h.ext
                        )
                    } else {
                        "140/bestaudio[ext=m4a]/251/bestaudio".to_string()
                    };

                    let mut downloaded =
                        run_ytdlp_download(&bin, &fmt, &watch_url, &part_path, &[]).await;

                    if !downloaded {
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
                            downloaded = run_ytdlp_download(
                                &bin,
                                "140/bestaudio[ext=m4a]/251/bestaudio",
                                &search_spec,
                                &part_path,
                                &[
                                    "--match-filter",
                                    "duration > 45 & duration < 1200",
                                    "--max-downloads",
                                    "1",
                                ],
                            )
                            .await;
                        }
                    }

                    if !downloaded {
                        let _ = std::fs::remove_file(&part_path);
                        return Err("yt-dlp download failed".into());
                    }

                    let default_ext = hint_clone
                        .as_ref()
                        .map(|h| h.ext.as_str())
                        .unwrap_or("m4a");
                    let ext = detect_container_ext(&part_path, default_ext);
                    let final_path = st.cache_audio_dir.join(format!("{}.{}", vid, ext));

                    let _ = std::fs::remove_file(&final_path);
                    std::fs::rename(&part_path, &final_path)
                        .map_err(|e| format!("rename failed: {}", e))?;

                    write_cache_entry(&st, &vid, &meta_clone, &final_path);
                    Ok(final_path)
                }
                .await;

                st.active_downloads.lock().await.remove(&vid);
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
            return get_cached_file(&state, &original_video_id).map(|(p, _)| p);
        }
    }
}

/// Pre-resolves URL + pre-buffers first 256 KB into RAM for ~2ms instant click-to-play
pub async fn prewarm_track(state: SharedState, video_id: String, title: String, artist: String) {
    if get_cached_file(&state, &video_id).is_some() {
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
                    map.insert(resolved.resolved_video_id.clone(), resolved);
                }
            }
        }
    }
}

fn parse_range_header(headers: &HeaderMap, total_size: u64) -> (u64, u64) {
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

async fn serve_file_range_response(path: PathBuf, total: u64, req_headers: &HeaderMap) -> Option<Response> {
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

/// Hybrid HTTP Range Audio Streamer:
/// - Tier 0: Local Disk Cache -> 0ms instant streaming in 64 KB chunks
/// - Tier 1: Concurrent (~150ms ANDROID fast-start for [0..1MB] = first 65s of audio)
///           + (`yt-dlp -4` VISIONOS background full-track download in ~2.5s)
///           with seamless byte-exact handoff at `cursor` so songs NEVER stop at 11s or 1 MB!
pub async fn serve_audio_stream(
    state: SharedState,
    video_id: String,
    meta: TrackMeta,
    req_headers: HeaderMap,
) -> Response {
    // Tier 0: Already cached on local SSD -> 0ms!
    if let Some((path, total)) = get_cached_file(&state, &video_id) {
        if let Some(resp) = serve_file_range_response(path, total, &req_headers).await {
            return resp;
        }
    }

    // Tier 1: Fast pure-Rust Innertube probe (~150ms) + immediate full-file background download!
    let fast_opt =
        resolve_fast_innertube(&state, &video_id, &meta.title, &meta.artist, false).await;

    // Kick off the shared background `yt-dlp -4` full-track download right away (at t = 0!)
    {
        let st = state.clone();
        let vid = video_id.clone();
        let meta_bg = meta.clone();
        let hint_bg = fast_opt.clone();
        tokio::spawn(async move {
            let _ = ensure_full_file_cached(st, vid, meta_bg, hint_bg).await;
        });
    }

    // If fast Innertube wasn't available (or the browser scrubbed straight past 1 MB before cache finished),
    // await the in-flight `yt-dlp -4` full download (~2.5s) and serve directly from disk!
    let Some(resolved) = fast_opt else {
        if let Some(path) = ensure_full_file_cached(state.clone(), video_id, meta, None).await {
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
            .body(Body::from("Unable to resolve audio stream"))
            .unwrap_or_else(|_| Response::new(Body::from("Unable to resolve audio stream")));
    };

    let total = resolved.total_size;
    let (start, end) = parse_range_header(&req_headers, total);

    if start >= FAST_HEAD_LIMIT {
        if let Some(path) =
            ensure_full_file_cached(state.clone(), video_id, meta, Some(resolved)).await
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
    let fast_ceiling = end.min(FAST_HEAD_LIMIT - 1);

    let body_stream = async_stream::stream! {
        let mut cursor = start;
        let resolved_hint = resolved.clone();

        // 1. Flush prewarmed 256 KB RAM head_buf immediately (~1ms!)
        if let Some(ref hb) = resolved.head_buf {
            let hb_len = hb.len() as u64;
            if cursor < hb_len {
                let slice_end = (end + 1).min(hb_len);
                let chunk = hb.slice((cursor as usize)..(slice_end as usize));
                cursor = slice_end;
                yield Ok::<Bytes, std::io::Error>(chunk);
            }
        }

        // 2. Stream up to FAST_HEAD_LIMIT (first 1 MB = ~65s of audio) immediately via fast Innertube!
        while cursor <= fast_ceiling {
            let chunk_end = (cursor + UPSTREAM_CHUNK_SIZE - 1).min(fast_ceiling);
            let range_hdr = format!("bytes={}-{}", cursor, chunk_end);

            let Ok(resp) = state
                .http
                .get(&resolved.url)
                .header("User-Agent", &resolved.user_agent)
                .header("Range", &range_hdr)
                .send()
                .await
            else {
                break;
            };

            if !resp.status().is_success() && resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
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

        // 3. Seamless Byte-Exact Handoff to the completed `yt-dlp -4` full local file for [cursor ..= end]!
        if cursor <= end {
            if let Some(cached_path) = ensure_full_file_cached(
                state.clone(),
                video_id.clone(),
                meta.clone(),
                Some(resolved_hint),
            )
            .await
            {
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
