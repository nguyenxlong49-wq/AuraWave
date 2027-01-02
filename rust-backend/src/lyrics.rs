use crate::models::{LyricLine, LyricsResponse, SharedState};
use crate::ytmusic;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{watch, Mutex};

const ANDROID_MUSIC_UA: &str =
    "com.google.android.apps.youtube.music/7.27.52 (Linux; U; Android 14) gzip";

const MEM_LRU_CAPACITY: usize = 512;
const SQLITE_MAX_ROWS: usize = 5_000;
const POSITIVE_TTL_SECS: i64 = 30 * 24 * 3600; // 30 days
const INSTRUMENTAL_TTL_SECS: i64 = 7 * 24 * 3600; // 7 days
const NEGATIVE_TTL_SECS: i64 = 15 * 60; // 15 minutes
/// Maximum tolerated overflow (seconds) of synced lyrics beyond known audio duration before
/// rejecting mismatched Content-ID studio sheets attached to abridged covers/cuts.
const MAX_DURATION_OVERFLOW_SEC: f64 = 8.5;
/// Intro duration threshold (seconds) above which a `0.0s -> "♪"` cue is prepended so vocal
/// line 1 does not highlight prematurely during instrumental intros.
const INTRO_SENTINEL_THRESHOLD_SEC: f64 = 4.5;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrclibItem {
    track_name: Option<String>,
    artist_name: Option<String>,
    duration: Option<f64>,
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
}

#[derive(Clone)]
struct MemLyricsEntry {
    response: LyricsResponse,
    expires_at: Instant,
}

struct BoundedMemCache {
    capacity: usize,
    order: VecDeque<String>,
    entries: HashMap<String, MemLyricsEntry>,
}

impl BoundedMemCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(16),
            order: VecDeque::with_capacity(capacity.max(16)),
            entries: HashMap::with_capacity(capacity.max(16)),
        }
    }

    fn get(&mut self, key: &str) -> Option<LyricsResponse> {
        let now = Instant::now();
        if let Some(entry) = self.entries.get(key) {
            if entry.expires_at <= now {
                self.entries.remove(key);
                self.order.retain(|k| k != key);
                return None;
            }
            let resp = entry.response.clone();
            self.touch(key);
            return Some(resp);
        }
        None
    }

    fn insert(&mut self, key: String, response: LyricsResponse, ttl: Duration) {
        let expires_at = Instant::now() + ttl;
        if self.entries.contains_key(&key) {
            self.entries.insert(
                key.clone(),
                MemLyricsEntry {
                    response,
                    expires_at,
                },
            );
            self.touch(&key);
            return;
        }
        while self.entries.len() >= self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(
            key,
            MemLyricsEntry {
                response,
                expires_at,
            },
        );
    }

    fn remove(&mut self, key: &str) {
        self.entries.remove(key);
        self.order.retain(|k| k != key);
    }

    fn touch(&mut self, key: &str) {
        if self.order.back().map_or(false, |b| b == key) {
            return;
        }
        self.order.retain(|k| k != key);
        self.order.push_back(key.to_string());
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

type InFlightRx = watch::Receiver<Option<LyricsResponse>>;

/// Persistent SQLite + Bounded In-Memory LRU + Singleflight Lyrics Cache Store.
pub struct LyricsStore {
    mem: std::sync::Mutex<BoundedMemCache>,
    db: std::sync::Mutex<Option<Connection>>,
    in_flight: Mutex<HashMap<String, InFlightRx>>,
    write_ops: AtomicU64,
}

impl LyricsStore {
    pub fn open(data_dir: &Path) -> Self {
        let vault_dir = data_dir.join("vault");
        let _ = std::fs::create_dir_all(&vault_dir);
        let db_path = vault_dir.join("lyrics_cache.sqlite");
        let conn = Self::init_sqlite(&db_path).ok();
        Self {
            mem: std::sync::Mutex::new(BoundedMemCache::new(MEM_LRU_CAPACITY)),
            db: std::sync::Mutex::new(conn),
            in_flight: Mutex::new(HashMap::new()),
            write_ops: AtomicU64::new(0),
        }
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Self {
        let conn = Connection::open_in_memory()
            .ok()
            .and_then(|c| Self::apply_migrations(c).ok());
        Self {
            mem: std::sync::Mutex::new(BoundedMemCache::new(MEM_LRU_CAPACITY)),
            db: std::sync::Mutex::new(conn),
            in_flight: Mutex::new(HashMap::new()),
            write_ops: AtomicU64::new(0),
        }
    }

    fn init_sqlite(db_path: &Path) -> rusqlite::Result<Connection> {
        let conn = Connection::open(db_path)?;
        let _ = conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA busy_timeout = 3000;",
        );
        Self::apply_migrations(conn)
    }

    fn apply_migrations(conn: Connection) -> rusqlite::Result<Connection> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS lyrics_schema_migrations (
                 version INTEGER PRIMARY KEY,
                 applied_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS lyrics_cache_v1 (
                 cache_key TEXT PRIMARY KEY,
                 video_id TEXT NOT NULL,
                 meta_key TEXT NOT NULL,
                 synced INTEGER NOT NULL DEFAULT 0,
                 is_negative INTEGER NOT NULL DEFAULT 0,
                 response_json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL,
                 expires_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_lyrics_cache_v1_video_id
                 ON lyrics_cache_v1(video_id);
             CREATE INDEX IF NOT EXISTS idx_lyrics_cache_v1_meta_key
                 ON lyrics_cache_v1(meta_key);
             CREATE INDEX IF NOT EXISTS idx_lyrics_cache_v1_expires_at
                 ON lyrics_cache_v1(expires_at);
             CREATE INDEX IF NOT EXISTS idx_lyrics_cache_v1_updated_at
                 ON lyrics_cache_v1(updated_at);",
        )?;
        let now = unix_now_secs();
        let _ = conn.execute(
            "INSERT OR IGNORE INTO lyrics_schema_migrations (version, applied_at) VALUES (1, ?1)",
            params![now],
        );
        Ok(conn)
    }

    fn ttl_for_response(resp: &LyricsResponse) -> (Duration, i64, bool) {
        if resp.synced || resp.plain_text.as_ref().map_or(false, |p| !p.is_empty()) {
            (
                Duration::from_secs(POSITIVE_TTL_SECS as u64),
                POSITIVE_TTL_SECS,
                false,
            )
        } else if resp.source == "instrumental" {
            (
                Duration::from_secs(INSTRUMENTAL_TTL_SECS as u64),
                INSTRUMENTAL_TTL_SECS,
                true,
            )
        } else {
            (
                Duration::from_secs(NEGATIVE_TTL_SECS as u64),
                NEGATIVE_TTL_SECS,
                true,
            )
        }
    }

    pub fn get_cached(&self, primary_key: &str, meta_key: &str, eff_dur: f64) -> Option<LyricsResponse> {
        // 1. Fast bounded in-memory LRU check
        if let Ok(mut guard) = self.mem.lock() {
            if let Some(hit) = guard.get(primary_key) {
                if is_cached_response_compatible(&hit, eff_dur) {
                    return Some(hit);
                } else {
                    guard.remove(primary_key);
                }
            }
            if !meta_key.is_empty() && meta_key != primary_key {
                if let Some(hit) = guard.get(meta_key) {
                    if is_cached_response_compatible(&hit, eff_dur) {
                        return Some(hit);
                    }
                }
            }
        }

        // 2. Indexed SQLite WAL lookup
        let now = unix_now_secs();
        let raw_json: Option<(String, i64)> = if let Ok(db_guard) = self.db.lock() {
            if let Some(ref conn) = *db_guard {
                let by_primary: Option<(String, i64)> = conn
                    .query_row(
                        "SELECT response_json, expires_at
                         FROM lyrics_cache_v1
                         WHERE cache_key = ?1 AND expires_at > ?2",
                        params![primary_key, now],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()
                    .ok()
                    .flatten();

                if by_primary.is_some() {
                    by_primary
                } else if !meta_key.is_empty() && meta_key != primary_key {
                    conn.query_row(
                        "SELECT response_json, expires_at
                         FROM lyrics_cache_v1
                         WHERE meta_key = ?1 AND synced = 1 AND expires_at > ?2
                         ORDER BY updated_at DESC
                         LIMIT 1",
                        params![meta_key, now],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()
                    .ok()
                    .flatten()
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        if let Some((json_str, expires_at)) = raw_json {
            if let Ok(resp) = serde_json::from_str::<LyricsResponse>(&json_str) {
                if is_cached_response_compatible(&resp, eff_dur) {
                    let rem_secs = (expires_at - now).max(5) as u64;
                    if let Ok(mut guard) = self.mem.lock() {
                        guard.insert(
                            primary_key.to_string(),
                            resp.clone(),
                            Duration::from_secs(rem_secs),
                        );
                    }
                    return Some(resp);
                } else if let Ok(db_guard) = self.db.lock() {
                    if let Some(ref conn) = *db_guard {
                        let _ = conn.execute(
                            "DELETE FROM lyrics_cache_v1 WHERE cache_key = ?1",
                            params![primary_key],
                        );
                    }
                }
            }
        }
        None
    }

    pub fn put_cached(
        &self,
        primary_key: &str,
        video_id: &str,
        meta_key: &str,
        resp: &LyricsResponse,
    ) {
        let (mem_ttl, ttl_secs, is_neg) = Self::ttl_for_response(resp);
        if let Ok(mut guard) = self.mem.lock() {
            guard.insert(primary_key.to_string(), resp.clone(), mem_ttl);
            if !meta_key.is_empty() && meta_key != primary_key && resp.synced {
                guard.insert(meta_key.to_string(), resp.clone(), mem_ttl);
            }
        }

        let Ok(json_str) = serde_json::to_string(resp) else {
            return;
        };
        let now = unix_now_secs();
        let expires_at = now + ttl_secs;
        let synced_int = if resp.synced { 1i64 } else { 0i64 };
        let neg_int = if is_neg { 1i64 } else { 0i64 };

        if let Ok(db_guard) = self.db.lock() {
            if let Some(ref conn) = *db_guard {
                let _ = conn.execute(
                    "INSERT INTO lyrics_cache_v1
                        (cache_key, video_id, meta_key, synced, is_negative, response_json, updated_at, expires_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(cache_key) DO UPDATE SET
                        video_id = excluded.video_id,
                        meta_key = excluded.meta_key,
                        synced = excluded.synced,
                        is_negative = excluded.is_negative,
                        response_json = excluded.response_json,
                        updated_at = excluded.updated_at,
                        expires_at = excluded.expires_at",
                    params![
                        primary_key,
                        video_id,
                        meta_key,
                        synced_int,
                        neg_int,
                        json_str,
                        now,
                        expires_at
                    ],
                );

                let op = self.write_ops.fetch_add(1, AtomicOrdering::Relaxed) + 1;
                if op % 64 == 0 {
                    let _ = conn.execute(
                        "DELETE FROM lyrics_cache_v1 WHERE expires_at <= ?1",
                        params![now],
                    );
                    let _ = conn.execute(
                        "DELETE FROM lyrics_cache_v1
                         WHERE cache_key IN (
                             SELECT cache_key FROM lyrics_cache_v1
                             ORDER BY updated_at DESC
                             LIMIT -1 OFFSET ?1
                         )",
                        params![SQLITE_MAX_ROWS as i64],
                    );
                }
            }
        }
    }

    /// Singleflight execution: coalesces concurrent identical resolutions into a single upstream pipeline.
    pub async fn get_or_resolve<F, Fut>(
        &self,
        primary_key: String,
        video_id: String,
        meta_key: String,
        eff_dur: f64,
        resolver: F,
    ) -> LyricsResponse
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = LyricsResponse>,
    {
        if let Some(hit) = self.get_cached(&primary_key, &meta_key, eff_dur) {
            return hit;
        }

        let existing_rx = {
            let flight = self.in_flight.lock().await;
            if let Some(hit) = self.get_cached(&primary_key, &meta_key, eff_dur) {
                return hit;
            }
            if let Some(rx) = flight.get(&primary_key) {
                Some(rx.clone())
            } else {
                None
            }
        };

        if let Some(mut rx) = existing_rx {
            loop {
                if let Some(val) = rx.borrow().clone() {
                    return val;
                }
                if rx.changed().await.is_err() {
                    break;
                }
            }
            if let Some(hit) = self.get_cached(&primary_key, &meta_key, eff_dur) {
                return hit;
            }
        }

        let (tx, rx) = watch::channel::<Option<LyricsResponse>>(None);
        {
            let mut flight = self.in_flight.lock().await;
            if let Some(other_rx) = flight.get(&primary_key) {
                let mut wait_rx = other_rx.clone();
                drop(flight);
                loop {
                    if let Some(val) = wait_rx.borrow().clone() {
                        return val;
                    }
                    if wait_rx.changed().await.is_err() {
                        break;
                    }
                }
            } else {
                flight.insert(primary_key.clone(), rx);
            }
        }

        struct FlightCleanup<'a> {
            store: &'a LyricsStore,
            key: String,
        }
        impl<'a> Drop for FlightCleanup<'a> {
            fn drop(&mut self) {
                if let Ok(mut guard) = self.store.in_flight.try_lock() {
                    guard.remove(&self.key);
                }
            }
        }
        let guard_cleanup = FlightCleanup {
            store: self,
            key: primary_key.clone(),
        };

        let resolved = resolver().await;
        self.put_cached(&primary_key, &video_id, &meta_key, &resolved);
        let _ = tx.send(Some(resolved.clone()));
        drop(guard_cleanup);
        self.in_flight.lock().await.remove(&primary_key);
        resolved
    }
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn max_lyric_timestamp(lines: &[LyricLine]) -> f64 {
    lines
        .iter()
        .map(|l| l.time_sec)
        .fold(0.0_f64, |acc, v| if v > acc { v } else { acc })
}

fn synced_lines_fit_duration(lines: &[LyricLine], eff_dur: f64) -> bool {
    if eff_dur <= 35.0 || lines.is_empty() {
        return true;
    }
    let max_ts = max_lyric_timestamp(lines);
    if max_ts > eff_dur + MAX_DURATION_OVERFLOW_SEC {
        return false;
    }
    if eff_dur > 100.0 && lines.len() >= 6 && max_ts < eff_dur * 0.38 {
        return false;
    }
    true
}

fn is_cached_response_compatible(resp: &LyricsResponse, eff_dur: f64) -> bool {
    if !resp.synced {
        return true;
    }
    synced_lines_fit_duration(&resp.lines, eff_dur)
}

/// Decode HTML entities (`&amp;`, `&#39;`, `&quot;`, numeric `&#...;`) and scrub replacement chars.
pub fn decode_lyric_text(raw: &str) -> String {
    let cleaned_fffd = raw.replace('\u{FFFD}', "");
    if !cleaned_fffd.contains('&') {
        return cleaned_fffd.trim().to_string();
    }
    let mut out = String::with_capacity(cleaned_fffd.len());
    let bytes = cleaned_fffd.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'&' {
            if let Some(rel_semi) = cleaned_fffd[idx..].find(';') {
                if rel_semi <= 12 {
                    let entity = &cleaned_fffd[idx + 1..idx + rel_semi];
                    let decoded = match entity {
                        "amp" => Some('&'),
                        "quot" => Some('"'),
                        "apos" | "#39" | "#039" => Some('\''),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "nbsp" => Some(' '),
                        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                            u32::from_str_radix(&entity[2..], 16)
                                .ok()
                                .and_then(char::from_u32)
                        }
                        _ if entity.starts_with('#') => entity[1..]
                            .parse::<u32>()
                            .ok()
                            .and_then(char::from_u32),
                        _ => None,
                    };
                    if let Some(ch) = decoded {
                        out.push(ch);
                        idx += rel_semi + 1;
                        continue;
                    }
                }
            }
        }
        if let Some(ch) = cleaned_fffd[idx..].chars().next() {
            out.push(ch);
            idx += ch.len_utf8();
        } else {
            break;
        }
    }
    out.trim().to_string()
}

/// Normalizes synced karaoke lines:
/// 1. Decodes HTML entities and strips publisher/composer credit headers.
/// 2. Enforces non-negative, monotonically sorted timestamps and deduplicates identical lines.
/// 3. Injects `0.0s -> "♪"` intro sentinel whenever vocal line 1 starts at `>= 4.5s`,
///    eliminating premature vocal highlighting during instrumental intros.
pub fn finalize_synced_lines(raw_lines: Vec<LyricLine>) -> Vec<LyricLine> {
    let mut cleaned: Vec<LyricLine> = Vec::with_capacity(raw_lines.len() + 1);
    for line in raw_lines {
        if !line.time_sec.is_finite() {
            continue;
        }
        let ts = (line.time_sec.max(0.0) * 1000.0).round() / 1000.0;
        let text = decode_lyric_text(&line.text);
        if is_credit_metadata_line(&text) {
            continue;
        }
        if text.is_empty() && ts < 0.5 {
            continue;
        }
        cleaned.push(LyricLine {
            time_sec: ts,
            text,
        });
    }

    cleaned.sort_by(|a, b| {
        a.time_sec
            .partial_cmp(&b.time_sec)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    cleaned.dedup_by(|a, b| (a.time_sec - b.time_sec).abs() < 0.005 && a.text == b.text);

    if let Some(first) = cleaned.first() {
        if first.time_sec >= INTRO_SENTINEL_THRESHOLD_SEC
            && first.text != "♪"
            && first.text != "•••"
        {
            cleaned.insert(
                0,
                LyricLine {
                    time_sec: 0.0,
                    text: "♪".to_string(),
                },
            );
        }
    }

    cleaned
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

/// Detect pure instrumental / karaoke beat tracks so we never match unrelated vocal lyrics
/// or waste multi-provider network waterfalls on non-vocal recordings.
pub fn is_likely_instrumental_track(raw_title: &str, raw_artist: &str) -> bool {
    let tf = format!(" {} ", fold_vietnamese(raw_title));
    let af = format!(" {} ", fold_vietnamese(raw_artist));
    let lower_title = raw_title.to_lowercase();

    if lower_title.contains("(beat)")
        || lower_title.contains("[beat]")
        || lower_title.contains("(instrumental)")
        || lower_title.contains("[instrumental]")
        || lower_title.contains("karaoke beat")
    {
        return true;
    }

    for phrase in [
        " nhac khong loi ",
        " guitar khong loi ",
        " piano khong loi ",
        " hoa tau ",
        " instrumental ",
        " backing track ",
        " lofi beats ",
        " chillhop guitar ",
    ] {
        if tf.contains(phrase) || af.contains(phrase) {
            return true;
        }
    }
    false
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
    let mut s = strip_brackets(raw_artist.trim());
    if s.is_empty() {
        s = raw_artist.trim().to_string();
    }
    for sep in [",", ";", "&", " • ", " / "] {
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

fn is_promo_dash_suffix(segment: &str) -> bool {
    let f = format!(" {} ", fold_vietnamese(segment));
    [
        " nhac tre ",
        " moi nhat ",
        " bai hat ",
        " gay nghien ",
        " gay xuc dong ",
        " hot tiktok ",
        " nhac hay ",
        " nhac buon ",
        " official ",
        " lyric ",
        " audio ",
        " music video ",
        " skynote ",
        " live ",
        " cover ",
        " acoustic ",
        " lofi ",
        " remix ",
    ]
    .iter()
    .any(|kw| f.contains(kw))
}

/// Extract clean core song title & detect version tags (remix/chill/lofi/live)
pub fn extract_core_title_and_tags(raw_title: &str, raw_artist: &str) -> (String, VersionFlags) {
    let flags = VersionFlags::from_text(raw_title);
    let mut s = normalize_vn_music_spelling(raw_title)
        .replace('\u{2013}', "-") // Unicode en-dash `–`
        .replace('\u{2014}', "-") // Unicode em-dash `—`
        .replace('“', "\"")
        .replace('”', "\"");

    for sep in [" | ", "|", " // ", " • "] {
        if let Some(pos) = s.find(sep) {
            let left = s[..pos].trim();
            if left.chars().count() >= 2 {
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
            if s.is_char_boundary(pos) && pos >= 2 {
                s = s[..pos].trim().to_string();
                break;
            }
        }
    }

    let artist_fold = fold_vietnamese(&extract_primary_artist(raw_artist));
    if s.contains(" - ") {
        let parts: Vec<&str> = s.split(" - ").map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
        if parts.len() >= 2 {
            let p0_fold = fold_vietnamese(parts[0]);
            let p_last = parts[parts.len() - 1];
            let p_last_fold = fold_vietnamese(p_last);
            if !artist_fold.is_empty()
                && (p0_fold == artist_fold
                    || (artist_fold.contains(&p0_fold) && p0_fold.len() >= 3))
            {
                s = parts[1..].join(" - ");
            } else if (!artist_fold.is_empty()
                && (p_last_fold == artist_fold
                    || (artist_fold.contains(&p_last_fold) && p_last_fold.len() >= 3)))
                || is_promo_dash_suffix(p_last)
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
        .trim_matches(|c: char| {
            c == '-' || c == '–' || c == '\'' || c == '"' || c.is_whitespace()
        })
        .to_string();

    (
        if cleaned.is_empty() {
            raw_title.trim().to_string()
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

    fn cache_tag(self) -> u8 {
        (self.is_chill as u8)
            | ((self.is_remix as u8) << 1)
            | ((self.is_lofi as u8) << 2)
            | ((self.is_live as u8) << 3)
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
    if !q_first.is_empty()
        && (ca.contains(&q_first) || q_first.contains(&ca) || q_first == c_first)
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
    if CREDIT_PREFIXES.iter().any(|p| trimmed.starts_with(p)) {
        return true;
    }
    let lower = trimmed.to_lowercase();
    for en_prefix in ["lyrics by:", "lyrics by :", "composed by:", "produced by:"] {
        if lower.starts_with(en_prefix) {
            return true;
        }
    }
    false
}

pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    let mut global_offset_sec = 0.0_f64;

    for raw_line in lrc.lines() {
        let mut rest = raw_line.trim();
        if let Some(off_rest) = rest.strip_prefix("[offset:").or_else(|| rest.strip_prefix("[OFFSET:")) {
            if let Some(end_idx) = off_rest.find(']') {
                if let Ok(ms) = off_rest[..end_idx].trim().parse::<f64>() {
                    if ms.is_finite() {
                        global_offset_sec = (ms / 1000.0).clamp(-30.0, 30.0);
                    }
                }
            }
            continue;
        }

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
        if timestamps.is_empty() {
            continue;
        }
        let text = decode_lyric_text(rest);
        if is_credit_metadata_line(&text) {
            continue;
        }
        for t in timestamps {
            let adjusted = ((t - global_offset_sec).max(0.0) * 1000.0).round() / 1000.0;
            lines.push(LyricLine {
                time_sec: adjusted,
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
    if !mins.is_finite() || !secs.is_finite() || mins < 0.0 || secs < 0.0 {
        return None;
    }
    Some(mins * 60.0 + secs)
}

/// Parses `timedLyricsData` array from `ANDROID_MUSIC` `MPLYt_...` browse response.
pub fn parse_ytmusic_timed_lyrics(val: &Value) -> Option<Vec<LyricLine>> {
    let arr = find_timed_lyrics_array(val)?;
    let mut lines = Vec::with_capacity(arr.len());
    for item in arr {
        let text = decode_lyric_text(
            item.get("lyricLine")
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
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
        if !start_ms.is_finite() {
            continue;
        }
        // Skip empty 0ms placeholder headers while keeping musical interludes later in the song
        if text.is_empty() && start_ms < 500.0 {
            continue;
        }
        if is_credit_metadata_line(&text) {
            continue;
        }
        lines.push(LyricLine {
            time_sec: ((start_ms.max(0.0) / 1000.0) * 1000.0).round() / 1000.0,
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

fn plain_text_from_lines(lines: &[LyricLine]) -> Option<String> {
    let plain = lines
        .iter()
        .filter(|l| !l.text.is_empty() && l.text != "♪" && l.text != "•••")
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if plain.is_empty() {
        None
    } else {
        Some(plain)
    }
}

/// Source 1 (HIGHEST ACCURACY): Exact `videoId`-bound `MPLYt_...` via `ANDROID_MUSIC` (`timedLyricsData`)!
/// Validates `max_ts <= eff_dur + 8.5s` so YouTube Content-ID studio sheets attached to short
/// covers/cuts are automatically downgraded to plain text instead of drifting past audio end.
async fn fetch_ytmusic_exact_lyrics(
    state: &SharedState,
    video_id: &str,
    eff_dur: f64,
) -> (Option<LyricsResponse>, Option<LyricsResponse>) {
    if video_id.is_empty() || video_id.starts_with("sp_") {
        return (None, None);
    }

    let next_body = json!({
        "videoId": video_id,
        "context": ytmusic::web_remix_context()
    });
    let Ok(Ok(next_resp)) = tokio::time::timeout(
        Duration::from_millis(1500),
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
        Duration::from_millis(1500),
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
            if let Some(raw_lines) = parse_ytmusic_timed_lyrics(&b_val) {
                let normalized = finalize_synced_lines(raw_lines);
                let plain = plain_text_from_lines(&normalized);
                if normalized.len() >= 4 && synced_lines_fit_duration(&normalized, eff_dur) {
                    return (
                        Some(LyricsResponse {
                            synced: true,
                            plain_text: plain,
                            lines: normalized,
                            source: "Timed Lyrics".to_string(),
                            matched_title: None,
                        }),
                        None,
                    );
                }
                // Duration mismatch (e.g. Content-ID linked a 4-minute studio lyric sheet to a
                // 2-minute cover/cut): keep verified plain text without making a 3rd HTTP request!
                if let Some(p) = plain {
                    return (
                        None,
                        Some(LyricsResponse {
                            synced: false,
                            plain_text: Some(p),
                            lines: Vec::new(),
                            source: "Official Lyrics".to_string(),
                            matched_title: None,
                        }),
                    );
                }
            }
        }
    }

    // Fallback: WEB_REMIX plain text from MPLYt
    let web_browse_body = json!({
        "browseId": browse_id,
        "context": ytmusic::web_remix_context()
    });
    if let Ok(Ok(w_resp)) = tokio::time::timeout(
        Duration::from_millis(1100),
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
                .map(decode_lyric_text)
                .filter(|s| !s.is_empty())
            {
                return (
                    None,
                    Some(LyricsResponse {
                        synced: false,
                        plain_text: Some(plain),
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

async fn fetch_netease_lyric_by_id(
    state: &SharedState,
    song_id: u64,
    cand_name: String,
    cand_artists: String,
    eff_dur: f64,
) -> Option<LyricsResponse> {
    let lrc_url = format!(
        "https://music.163.com/api/song/lyric?id={}&lv=1&kv=1&tv=-1",
        song_id
    );
    let lr_resp = tokio::time::timeout(
        Duration::from_millis(1000),
        state
            .http
            .get(&lrc_url)
            .header("Referer", "https://music.163.com/")
            .send(),
    )
    .await
    .ok()?
    .ok()?;
    let lr_val: Value = lr_resp.json().await.ok()?;
    let raw_lrc = lr_val.pointer("/lrc/lyric").and_then(Value::as_str)?;
    let parsed = parse_lrc(raw_lrc);
    let normalized = finalize_synced_lines(parsed);
    if normalized.len() >= 4 && synced_lines_fit_duration(&normalized, eff_dur) {
        let plain = plain_text_from_lines(&normalized);
        Some(LyricsResponse {
            synced: true,
            plain_text: plain,
            lines: normalized,
            source: "Synced LRC".to_string(),
            matched_title: Some(format!("{} — {}", cand_name, cand_artists)),
        })
    } else {
        None
    }
}

/// Source 2: NetEase Cloud Music Synced LRC (parallel candidate lyric fetch + duration overflow validation)
async fn fetch_netease_synced(
    state: &SharedState,
    core_title: &str,
    artist: &str,
    target_dur: f64,
    req_flags: VersionFlags,
) -> Option<LyricsResponse> {
    if core_title.trim().is_empty() {
        return None;
    }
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
        Duration::from_millis(1300),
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
        let Some(id) = sg.get("id").and_then(Value::as_u64) else {
            continue;
        };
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
        if !primary_artist.is_empty()
            && primary_artist != "YouTube Music"
            && primary_artist != "Unknown Artist"
            && art_sim < 0.42
        {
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
        if target_dur > 20.0 && cand_dur > 20.0 && dur_diff > 13.5 {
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
    let mut top = ranked_candidates.into_iter().take(2);
    match (top.next(), top.next()) {
        (Some((_, id1, n1, a1)), Some((_, id2, n2, a2))) => {
            let (r1, r2) = tokio::join!(
                fetch_netease_lyric_by_id(state, id1, n1, a1, target_dur),
                fetch_netease_lyric_by_id(state, id2, n2, a2, target_dur),
            );
            r1.or(r2)
        }
        (Some((_, id1, n1, a1)), None) => {
            fetch_netease_lyric_by_id(state, id1, n1, a1, target_dur).await
        }
        _ => None,
    }
}

async fn fetch_lrclib_search_list(state: &SharedState, url: String) -> Vec<LrclibItem> {
    let Ok(Ok(resp)) = tokio::time::timeout(
        Duration::from_millis(1450),
        state
            .http
            .get(&url)
            .header("User-Agent", "AuraWave-Rust/2.5")
            .send(),
    )
    .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    resp.json::<Vec<LrclibItem>>().await.unwrap_or_default()
}

async fn fetch_lrclib_exact_one(state: &SharedState, url: String) -> Option<LrclibItem> {
    let Ok(Ok(resp)) = tokio::time::timeout(
        Duration::from_millis(1150),
        state
            .http
            .get(&url)
            .header("User-Agent", "AuraWave-Rust/2.5")
            .send(),
    )
    .await
    else {
        return None;
    };
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<LrclibItem>().await.ok()
}

/// Source 3: Parallelized Scored LRCLIB search (replaces 3 sequential GETs with 1 concurrent wave!)
async fn fetch_lrclib_scored(
    state: &SharedState,
    core_title: &str,
    artist: &str,
    target_dur: f64,
    req_flags: VersionFlags,
) -> Option<LyricsResponse> {
    if core_title.trim().is_empty() {
        return None;
    }
    let primary_artist = extract_primary_artist(artist);
    let enc_title = urlencoding::encode(core_title);
    let enc_artist = urlencoding::encode(&primary_artist);

    let exact_fut = async {
        if primary_artist.is_empty() {
            return None;
        }
        let dur_qs = if target_dur > 20.0 {
            format!("&duration={}", target_dur.round() as u64)
        } else {
            String::new()
        };
        fetch_lrclib_exact_one(
            state,
            format!(
                "https://lrclib.net/api/get?track_name={}&artist_name={}{}",
                enc_title, enc_artist, dur_qs
            ),
        )
        .await
    };

    let structured_url = if primary_artist.is_empty() {
        format!("https://lrclib.net/api/search?track_name={}", enc_title)
    } else {
        format!(
            "https://lrclib.net/api/search?track_name={}&artist_name={}",
            enc_title, enc_artist
        )
    };
    let free_url = format!(
        "https://lrclib.net/api/search?q={}",
        urlencoding::encode(
            format!("{} {}", core_title, primary_artist).trim()
        )
    );
    let title_only_url = format!(
        "https://lrclib.net/api/search?track_name={}",
        enc_title
    );

    let (exact_opt, mut list_a, mut list_b, mut list_c) = tokio::join!(
        exact_fut,
        fetch_lrclib_search_list(state, structured_url),
        fetch_lrclib_search_list(state, free_url),
        fetch_lrclib_search_list(state, title_only_url),
    );

    let mut all_candidates: Vec<LrclibItem> =
        Vec::with_capacity(1 + list_a.len() + list_b.len() + list_c.len());
    if let Some(ex) = exact_opt {
        all_candidates.push(ex);
    }
    all_candidates.append(&mut list_a);
    all_candidates.append(&mut list_b);
    all_candidates.append(&mut list_c);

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
            && art_sim < 0.42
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
            let normalized = finalize_synced_lines(parse_lrc(lrc));
            if normalized.len() >= 4
                && (target_dur <= 20.0 || dur_diff <= 12.0)
                && synced_lines_fit_duration(&normalized, target_dur)
            {
                let plain = item
                    .plain_lyrics
                    .as_deref()
                    .map(decode_lyric_text)
                    .filter(|s| !s.is_empty())
                    .or_else(|| plain_text_from_lines(&normalized));
                let candidate_resp = LyricsResponse {
                    synced: true,
                    plain_text: plain,
                    lines: normalized,
                    source: "LRCLIB".to_string(),
                    matched_title: Some(format!("{} — {}", cand_title, cand_artist)),
                };
                if best_synced.as_ref().map_or(true, |(bs, _)| score > *bs) {
                    best_synced = Some((score, candidate_resp));
                }
            }
        }

        if let Some(ref plain_raw) = item.plain_lyrics {
            let trimmed = decode_lyric_text(plain_raw);
            if !trimmed.is_empty() {
                let candidate_resp = LyricsResponse {
                    synced: false,
                    plain_text: Some(trimmed),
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
    eff_dur: f64,
) -> Option<LyricsResponse> {
    if video_id.is_empty() || video_id.starts_with("sp_") {
        return None;
    }
    let body = json!({
        "videoId": video_id,
        "context": ytmusic::web_remix_context()
    });

    let resp = tokio::time::timeout(
        Duration::from_millis(1150),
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

    let cap_resp = tokio::time::timeout(
        Duration::from_millis(950),
        state.http.get(&json3_url).send(),
    )
    .await
    .ok()?
    .ok()?;
    let cap_json: Value = cap_resp.json().await.ok()?;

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
                .replace('\n', " ");
            let decoded = decode_lyric_text(&text);
            if !decoded.is_empty() && decoded.chars().count() > 1 {
                lines.push(LyricLine {
                    time_sec: (start_ms / 1000.0 * 100.0).round() / 100.0,
                    text: decoded,
                });
            }
        }
    }

    let normalized = finalize_synced_lines(lines);
    if normalized.len() >= 5 && synced_lines_fit_duration(&normalized, eff_dur) {
        let plain = plain_text_from_lines(&normalized);
        Some(LyricsResponse {
            synced: true,
            plain_text: plain,
            lines: normalized,
            source: "Timed Subtitles".to_string(),
            matched_title: None,
        })
    } else {
        None
    }
}

/// Source 5: Parallel canonical YouTube Music song lookup when an upload's own `videoId` lacks
/// `MPLYt` (e.g. Lofi/Live/channel uploads or ASCII-unaccented titles). Validates duration fit so
/// matching-length editions keep `Timed Lyrics` while abridged covers/cuts downgrade cleanly to
/// `Official Lyrics` (`plain_text`) with zero timestamp overflow!
async fn fetch_canonical_ytmusic_fallback(
    state: &SharedState,
    eff_vid: &str,
    raw_title: &str,
    raw_artist: &str,
    core_title: &str,
    eff_dur: f64,
) -> (Option<LyricsResponse>, Option<LyricsResponse>) {
    if core_title.trim().is_empty() {
        return (None, None);
    }
    let primary_artist = extract_primary_artist(raw_artist);
    let search_q = format!(
        "{} {}",
        normalize_vn_music_spelling(core_title),
        primary_artist
    )
    .trim()
    .to_string();

    let Ok(mut candidates) = tokio::time::timeout(
        Duration::from_millis(850),
        ytmusic::search_songs(state, &search_q),
    )
    .await
    else {
        return (None, None);
    };

    // If artist is a re-upload/lofi/tiktok channel name, also allow a fast title-only fallback
    if candidates.is_empty() && !primary_artist.is_empty() {
        if let Ok(by_title) = tokio::time::timeout(
            Duration::from_millis(650),
            ytmusic::search_songs(state, core_title),
        )
        .await
        {
            candidates = by_title;
        }
    }

    let _ = raw_title;
    let mut best_plain: Option<LyricsResponse> = None;

    for (idx, cand) in candidates.iter().take(3).enumerate() {
        if cand.video_id == eff_vid {
            continue;
        }
        // Top result (#0) is allowed if title matches OR if core_title contained composite uploader
        // prefix like "Artist - Song"; subsequent results require strict title compatibility.
        let title_ok = titles_strictly_compatible(core_title, &cand.title)
            || (idx == 0 && {
                let qf = fold_vietnamese(core_title);
                let cf = fold_vietnamese(&cand.title);
                !cf.is_empty() && (qf.contains(&cf) || cf.contains(&qf))
            });
        if !title_ok {
            continue;
        }

        let (c_timed, c_plain) = fetch_ytmusic_exact_lyrics(state, &cand.video_id, eff_dur).await;
        if let Some(mut timed) = c_timed {
            let cand_dur_ok = eff_dur <= 35.0
                || cand.duration_sec == 0
                || ((cand.duration_sec as f64) - eff_dur).abs() <= 12.0;
            if cand_dur_ok && synced_lines_fit_duration(&timed.lines, eff_dur) {
                timed.matched_title = Some(format!("{} — {}", cand.title, cand.artist));
                return (Some(timed), None);
            }
            if best_plain.is_none() {
                if let Some(p) = timed
                    .plain_text
                    .or_else(|| plain_text_from_lines(&timed.lines))
                {
                    best_plain = Some(LyricsResponse {
                        synced: false,
                        plain_text: Some(p),
                        lines: Vec::new(),
                        source: "Official Lyrics".to_string(),
                        matched_title: Some(format!("{} — {}", cand.title, cand.artist)),
                    });
                }
            }
        }
        if best_plain.is_none() {
            if let Some(mut p) = c_plain {
                if p.matched_title.is_none() {
                    p.matched_title = Some(format!("{} — {}", cand.title, cand.artist));
                }
                best_plain = Some(p);
            }
        }
        if best_plain.is_some() {
            break;
        }
    }

    (None, best_plain)
}

async fn resolve_lyrics_uncached(
    state: &SharedState,
    eff_vid: &str,
    raw_title: &str,
    raw_artist: &str,
    core_title: &str,
    flags: VersionFlags,
    eff_dur: f64,
) -> LyricsResponse {
    // Fast path for explicit instrumental / karaoke beat recordings:
    // Verify once via YTMusic `MPLYt` (in case vocal track was mis-tagged), otherwise return
    // clean `"instrumental"` status in ~200ms without polluting with mismatched vocal lyrics!
    if is_likely_instrumental_track(raw_title, raw_artist) {
        let (ytm_timed, ytm_plain) = fetch_ytmusic_exact_lyrics(state, eff_vid, eff_dur).await;
        if let Some(timed) = ytm_timed {
            return timed;
        }
        if let Some(plain) = ytm_plain {
            return plain;
        }
        return LyricsResponse {
            synced: false,
            plain_text: None,
            lines: Vec::new(),
            source: "instrumental".to_string(),
            matched_title: None,
        };
    }

    // Tier-1 Hedged Race:
    // Launch exact `videoId`-bound `ANDROID_MUSIC` Timed Lyrics immediately (0ms).
    // Only spawn Tier-2..5 (`NetEase` + parallel `LRCLIB` + `Captions` + `Canonical YTMusic`) if
    // Tier-1 has not completed with valid synced lyrics within 330ms OR finishes early without synced!
    let ytm_fut = fetch_ytmusic_exact_lyrics(state, eff_vid, eff_dur);
    tokio::pin!(ytm_fut);

    let mut ytm_result: Option<(Option<LyricsResponse>, Option<LyricsResponse>)> = None;

    tokio::select! {
        res = &mut ytm_fut => {
            if let Some(timed) = res.0 {
                return timed;
            }
            ytm_result = Some(res);
        }
        _ = tokio::time::sleep(Duration::from_millis(330)) => {}
    }

    // Hedge Tier-2..5 concurrently; if `ytm_fut` is still in flight and wins with valid synced
    // lyrics, `tokio::select!` immediately cancels/drops all secondary futures!
    let secondary_fut = async {
        tokio::join!(
            fetch_netease_synced(state, core_title, raw_artist, eff_dur, flags),
            fetch_lrclib_scored(state, core_title, raw_artist, eff_dur, flags),
            fetch_youtube_timed_captions(state, eff_vid, eff_dur),
            fetch_canonical_ytmusic_fallback(
                state, eff_vid, raw_title, raw_artist, core_title, eff_dur
            ),
        )
    };
    tokio::pin!(secondary_fut);

    let (ytm_plain, netease_res, lrc_res, yt_caps, (canon_timed, canon_plain)) =
        if let Some((_, plain_already)) = ytm_result {
            let (ne, lrc, caps, canon) = secondary_fut.await;
            (plain_already, ne, lrc, caps, canon)
        } else {
            tokio::select! {
                res = &mut ytm_fut => {
                    if let Some(timed) = res.0 {
                        return timed;
                    }
                    let (ne, lrc, caps, canon) = secondary_fut.await;
                    (res.1, ne, lrc, caps, canon)
                }
                sec = &mut secondary_fut => {
                    let res = ytm_fut.await;
                    if let Some(timed) = res.0 {
                        return timed;
                    }
                    (res.1, sec.0, sec.1, sec.2, sec.3)
                }
            }
        };

    if let Some(ne) = netease_res {
        return ne;
    }
    if let Some(ref res) = lrc_res {
        if res.synced {
            return res.clone();
        }
    }
    if let Some(caps) = yt_caps {
        return caps;
    }
    if let Some(c_timed) = canon_timed {
        return c_timed;
    }

    // Verified plain text lyrics (zero timestamp overflow drift!)
    if let Some(plain_ytm) = ytm_plain {
        return plain_ytm;
    }
    if let Some(plain_canon) = canon_plain {
        return plain_canon;
    }
    if let Some(plain_lrc) = lrc_res {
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

/// Master Multi-Source Millisecond-Synced Lyrics Resolver
pub async fn resolve_lyrics(
    state: &SharedState,
    video_id: &str,
    raw_title: &str,
    raw_artist: &str,
    duration_sec: f64,
) -> LyricsResponse {
    // Resolve `sp_xxxxxxxx` chart virtual IDs to real YouTube `videoId` first so MPLYt timed lyrics hit
    let mut eff_vid = video_id.trim().to_string();
    let mut eff_dur = duration_sec;
    if eff_vid.starts_with("sp_") {
        if let Some(real) = crate::spotify_charts::resolve_virtual_video_id(state, &eff_vid).await {
            eff_vid = real.video_id;
            if eff_dur <= 1.0 && real.duration_sec > 0 {
                eff_dur = real.duration_sec as f64;
            }
        }
    }

    // Backfill duration from `known_tracks` when caller sends `duration=0`
    if eff_dur <= 1.0 && !eff_vid.is_empty() {
        if let Some(kt) = state.known_tracks.read().await.get(&eff_vid) {
            if kt.duration_sec > 0 {
                eff_dur = kt.duration_sec as f64;
            }
        }
    }

    let (core_title, flags) = extract_core_title_and_tags(raw_title, raw_artist);
    let primary_artist = extract_primary_artist(raw_artist);
    let meta_key = format!(
        "meta:{}|{}|{}",
        fold_vietnamese(&core_title),
        fold_vietnamese(&primary_artist),
        flags.cache_tag()
    );
    let primary_key = if eff_vid.len() == 11 && !eff_vid.starts_with("sp_") {
        format!("vid:{}", eff_vid)
    } else {
        meta_key.clone()
    };

    let st = state.clone();
    let eff_vid_owned = eff_vid.clone();
    let raw_title_owned = raw_title.to_string();
    let raw_artist_owned = raw_artist.to_string();
    let core_title_owned = core_title.clone();

    state
        .lyrics_store
        .get_or_resolve(primary_key, eff_vid, meta_key, eff_dur, move || async move {
            resolve_lyrics_uncached(
                &st,
                &eff_vid_owned,
                &raw_title_owned,
                &raw_artist_owned,
                &core_title_owned,
                flags,
                eff_dur,
            )
            .await
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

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

    #[test]
    fn applies_lrc_offset_decodes_entities_and_injects_intro_sentinel() {
        let raw_lrc = "[offset:500]\n[00:12.50]A &amp; B &#39;Live&#39;\n[00:16.00]Line two";
        let parsed = parse_lrc(raw_lrc);
        assert_eq!(parsed.len(), 2);
        assert!((parsed[0].time_sec - 12.0).abs() < 0.001);
        assert_eq!(parsed[0].text, "A & B 'Live'");

        let finalized = finalize_synced_lines(parsed);
        assert_eq!(finalized.len(), 3);
        assert_eq!(finalized[0].time_sec, 0.0);
        assert_eq!(finalized[0].text, "♪");
        assert!((finalized[1].time_sec - 12.0).abs() < 0.001);
    }

    #[test]
    fn rejects_content_id_studio_duration_overflow_on_short_covers() {
        let studio_lines = vec![
            LyricLine {
                time_sec: 0.0,
                text: "♪".into(),
            },
            LyricLine {
                time_sec: 45.0,
                text: "Verse 1".into(),
            },
            LyricLine {
                time_sec: 140.0,
                text: "Chorus".into(),
            },
            LyricLine {
                time_sec: 232.2,
                text: "Outro".into(),
            },
        ];
        // A 61s cover clip must NOT accept 232.2s studio timestamps!
        assert!(!synced_lines_fit_duration(&studio_lines, 61.0));
        // The full 235s studio track accepts them cleanly.
        assert!(synced_lines_fit_duration(&studio_lines, 235.0));
        // Unknown duration (0s) also accepts them until real duration is provided.
        assert!(synced_lines_fit_duration(&studio_lines, 0.0));
    }

    #[test]
    fn cleans_unicode_en_dash_promo_suffixes_and_detects_instrumentals() {
        let (core, _) = extract_core_title_and_tags(
            "Tin Nhắn Lúc Hai Giờ Đêm – Nhạc Trẻ Mới Nhất 2026",
            "Ly Nova",
        );
        assert_eq!(core, "Tin Nhắn Lúc Hai Giờ Đêm");

        let (core2, _) = extract_core_title_and_tags(
            "Trạng Thái Mộng Mơ (SKYNOTE) (cùng với Hoàng Dũng và Bùi Công Nam)",
            "Quốc Thiên",
        );
        assert_eq!(core2, "Trạng Thái Mộng Mơ");

        assert!(is_likely_instrumental_track(
            "Con Đường Xưa Em Đi (Nhạc Không Lời) - Hòa Tấu Guitar",
            "Nhạc Sống VN365"
        ));
        assert!(is_likely_instrumental_track(
            "Pop Ballad 2021 (Beat)",
            "Hoàng Dũng"
        ));
        assert!(!is_likely_instrumental_track("Váy Cưới", "Erik và Kai Đinh"));
    }

    #[tokio::test]
    async fn singleflight_deduplicates_concurrent_requests_and_persists_across_reopen() {
        let tmp_dir =
            std::env::temp_dir().join(format!("aw_lyrics_store_test_{}", unix_now_secs()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let store = Arc::new(LyricsStore::open(&tmp_dir));
        let upstream_calls = Arc::new(AtomicUsize::new(0));

        let mut handles = Vec::new();
        for _ in 0..8 {
            let st = store.clone();
            let calls = upstream_calls.clone();
            handles.push(tokio::spawn(async move {
                st.get_or_resolve(
                    "vid:7u4g483WTzw".into(),
                    "7u4g483WTzw".into(),
                    "meta:dung lam trai tim anh dau|son tung m tp|0".into(),
                    279.0,
                    || async move {
                        calls.fetch_add(1, AtomicOrdering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(45)).await;
                        LyricsResponse {
                            synced: true,
                            plain_text: Some("Line 1\nLine 2\nLine 3\nLine 4".into()),
                            lines: vec![
                                LyricLine { time_sec: 0.0, text: "♪".into() },
                                LyricLine { time_sec: 14.2, text: "Line 1".into() },
                                LyricLine { time_sec: 18.5, text: "Line 2".into() },
                                LyricLine { time_sec: 24.0, text: "Line 3".into() },
                            ],
                            source: "Timed Lyrics".into(),
                            matched_title: None,
                        }
                    },
                )
                .await
            }));
        }

        for h in handles {
            let res = h.await.expect("task join");
            assert!(res.synced);
            assert_eq!(res.lines.len(), 4);
        }
        // All 8 simultaneous requests MUST coalesce into 1 upstream invocation!
        assert_eq!(upstream_calls.load(AtomicOrdering::SeqCst), 1);

        // Duration=0 query on same `videoId` hits canonical `vid:7u4g483WTzw` cache!
        assert!(store
            .get_cached(
                "vid:7u4g483WTzw",
                "meta:dung lam trai tim anh dau|son tung m tp|0",
                0.0
            )
            .is_some());

        // Reopen a brand-new `LyricsStore` (simulating full app restart) and verify SQLite hit!
        drop(store);
        let reopened = LyricsStore::open(&tmp_dir);
        let persisted = reopened
            .get_cached(
                "vid:7u4g483WTzw",
                "meta:dung lam trai tim anh dau|son tung m tp|0",
                279.0,
            )
            .expect("should hit SQLite WAL cache after restart");
        assert!(persisted.synced);
        assert_eq!(persisted.source, "Timed Lyrics");

        // Bounded LRU eviction check
        let mem_only = LyricsStore::open_in_memory();
        for i in 0..(MEM_LRU_CAPACITY + 40) {
            mem_only.put_cached(
                &format!("vid:test_{:06}", i),
                &format!("test_{:06}", i),
                "",
                &persisted,
            );
        }
        assert_eq!(mem_only.mem.lock().unwrap().len(), MEM_LRU_CAPACITY);

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
