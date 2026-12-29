//! Module D — Deterministic 128-d Song Feature Engineering.
//!
//! Produces an L2-normalized, fully explainable content embedding from licensed metadata only
//! (no audio fingerprinting / no third-party audio storage). Block layout:
//!
//! | Dims      | Block                                   | Weight |
//! |-----------|-----------------------------------------|--------|
//! | 0..24     | Genre slots (fixed taxonomy + hashed)   | 1.00   |
//! | 24..32    | Language one-hot (vi,en,ko,ja,zh,other) | 0.80   |
//! | 32..40    | Energy scalar + mood one-hot (7)        | 0.70   |
//! | 40..46    | Duration bucket one-hot (6)             | 0.30   |
//! | 46..48    | Verified authority, popularity          | 0.30   |
//! | 48..96    | Artist identity signed-hash (primary+feat) | 1.10 |
//! | 96..128   | Title/album char-trigram signed-hash    | 0.35   |
//!
//! Hashing uses FNV-1a 64 (stable across Rust versions/platforms) so embeddings are reproducible
//! between Desktop SQLite mode, PostgreSQL `pgvector`, and Qwen 4.0-Max's Python pipeline.

use crate::are::domain::DEFAULT_EMBEDDING_DIM;
use crate::are::online_store::SongWithRelations;
use crate::track_filter::fold_words;

pub const FEATURE_SCHEMA_VERSION: &str = "are-content-v1";

const GENRE_START: usize = 0;
const GENRE_LEN: usize = 24;
const LANG_START: usize = 24;
const MOOD_START: usize = 32;
const DUR_START: usize = 40;
const AUTH_START: usize = 46;
const ARTIST_START: usize = 48;
const ARTIST_LEN: usize = 48;
const NGRAM_START: usize = 96;
const NGRAM_LEN: usize = 32;

const KNOWN_GENRES: [&str; 12] = [
    "v-pop",
    "hip-hop-rap",
    "indie-alternative",
    "acoustic-ballad",
    "lofi-chill",
    "rnb-soul",
    "k-pop",
    "j-pop",
    "global-pop",
    "edm-dance",
    "rock",
    "bolero-traditional",
];

const MOODS: [&str; 7] = [
    "energetic",
    "chill",
    "melancholic",
    "focus",
    "smooth",
    "upbeat",
    "balanced",
];

pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn signed_hash_into(out: &mut [f32], start: usize, len: usize, key: &str, weight: f32, probes: u32) {
    for p in 0..probes {
        let h = fnv1a64(format!("{}#{}", key, p).as_bytes());
        let slot = start + (h % len as u64) as usize;
        let sign = if (h >> 63) & 1 == 1 { -1.0 } else { 1.0 };
        out[slot] += sign * weight;
    }
}

fn language_slot(code: &str) -> usize {
    match code {
        "vi" => 0,
        "en" => 1,
        "ko" => 2,
        "ja" => 3,
        "zh" => 4,
        _ => 5,
    }
}

fn duration_slot(sec: u32) -> usize {
    match sec {
        0..=149 => 0,
        150..=209 => 1,
        210..=269 => 2,
        270..=329 => 3,
        330..=419 => 4,
        _ => 5,
    }
}

pub fn l2_normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-9 {
        for x in v.iter_mut() {
            *x /= norm;
        }
    }
}

#[inline]
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let mut sum0 = 0.0_f32;
    let mut sum1 = 0.0_f32;
    let mut sum2 = 0.0_f32;
    let mut sum3 = 0.0_f32;
    let chunks = n / 4;
    for i in 0..chunks {
        let base = i * 4;
        sum0 += a[base] * b[base];
        sum1 += a[base + 1] * b[base + 1];
        sum2 += a[base + 2] * b[base + 2];
        sum3 += a[base + 3] * b[base + 3];
    }
    for i in (chunks * 4)..n {
        sum0 += a[i] * b[i];
    }
    (sum0 + sum1) + (sum2 + sum3)
}

/// Builds the canonical 128-d L2-normalized content embedding for a song.
pub fn build_song_embedding(rel: &SongWithRelations) -> Vec<f32> {
    let mut v = vec![0.0_f32; DEFAULT_EMBEDDING_DIM];
    let s = &rel.song;

    // Genre block
    for (slug, conf) in &rel.genres {
        let w = (*conf as f32).clamp(0.0, 1.0);
        if let Some(i) = KNOWN_GENRES.iter().position(|g| g == slug) {
            v[GENRE_START + i] += w;
        } else {
            let tail = GENRE_LEN - KNOWN_GENRES.len();
            let slot = KNOWN_GENRES.len() + (fnv1a64(slug.as_bytes()) % tail as u64) as usize;
            v[GENRE_START + slot] += w;
        }
    }
    scale_block(&mut v, GENRE_START, GENRE_LEN, 1.0);

    // Language block
    v[LANG_START + language_slot(&s.language_code)] = 0.80;

    // Energy + mood block
    v[MOOD_START] = (s.energy as f32).clamp(0.0, 1.0) * 0.70;
    let mood_idx = MOODS.iter().position(|m| *m == s.valence_mood).unwrap_or(6);
    v[MOOD_START + 1 + mood_idx] = 0.70;

    // Duration block
    v[DUR_START + duration_slot(s.duration_sec)] = 0.30;

    // Authority & popularity
    v[AUTH_START] = (rel.primary_artist_authority as f32).clamp(0.0, 1.0) * 0.30;
    v[AUTH_START + 1] = (s.popularity_score as f32).clamp(0.0, 1.0) * 0.30;

    // Artist identity
    signed_hash_into(
        &mut v,
        ARTIST_START,
        ARTIST_LEN,
        &format!("artist:{}", s.primary_artist_id),
        1.0,
        3,
    );
    for feat in &rel.featured_artist_ids {
        signed_hash_into(&mut v, ARTIST_START, ARTIST_LEN, &format!("artist:{}", feat), 0.5, 3);
    }
    scale_block(&mut v, ARTIST_START, ARTIST_LEN, 1.10);

    // Title/album character trigrams
    let text = format!(
        "{} {}",
        fold_words(&s.canonical_title).join(" "),
        fold_words(&s.album_title).join(" ")
    );
    let chars: Vec<char> = text.chars().collect();
    if chars.len() >= 3 {
        for w in chars.windows(3) {
            let tri: String = w.iter().collect();
            if tri.trim().len() < 2 {
                continue;
            }
            signed_hash_into(&mut v, NGRAM_START, NGRAM_LEN, &format!("tri:{}", tri), 1.0, 1);
        }
    }
    scale_block(&mut v, NGRAM_START, NGRAM_LEN, 0.35);

    l2_normalize(&mut v);
    v
}

/// Normalizes a block to unit length, then scales it by `weight`, so each block contributes a
/// controlled share of the final cosine similarity regardless of how many tokens it contains.
fn scale_block(v: &mut [f32], start: usize, len: usize, weight: f32) {
    let block = &mut v[start..start + len];
    let norm = block.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-9 {
        for x in block.iter_mut() {
            *x = *x / norm * weight;
        }
    }
}

/// Weighted centroid of embeddings (used for cold user vectors from liked/played songs).
pub fn weighted_centroid(items: &[(&[f32], f32)]) -> Option<Vec<f32>> {
    let mut acc = vec![0.0_f32; DEFAULT_EMBEDDING_DIM];
    let mut total = 0.0_f32;
    for (emb, w) in items {
        if emb.len() != DEFAULT_EMBEDDING_DIM || *w <= 0.0 {
            continue;
        }
        for (a, e) in acc.iter_mut().zip(emb.iter()) {
            *a += e * w;
        }
        total += w;
    }
    if total <= 0.0 {
        return None;
    }
    l2_normalize(&mut acc);
    Some(acc)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::are::domain::{canonical_artist_id, CanonicalSong, EligibilityStatus};

    pub(crate) fn rel(
        id: &str,
        title: &str,
        artist: &str,
        genre: &str,
        lang: &str,
        mood: &str,
        energy: f64,
    ) -> SongWithRelations {
        SongWithRelations {
            song: CanonicalSong {
                song_id: id.into(),
                canonical_title: title.into(),
                normalized_title: title.to_lowercase(),
                primary_artist_id: canonical_artist_id(artist),
                album_title: "Single".into(),
                duration_sec: 240,
                language_code: lang.into(),
                release_year: None,
                tempo_bpm: None,
                energy,
                valence_mood: mood.into(),
                cover_url: String::new(),
                eligibility_status: EligibilityStatus::Eligible,
                eligibility_reason: None,
                popularity_score: 0.6,
                embedding: Vec::new(),
            },
            primary_artist_name: artist.into(),
            primary_artist_verified: true,
            primary_artist_authority: 0.9,
            featured_artist_ids: Vec::new(),
            featured_artist_names: Vec::new(),
            genres: vec![(genre.into(), 0.9)],
            provider: "ytmusic".into(),
            provider_track_id: format!("{:0>11}", id.len()),
            is_available: true,
        }
    }

    #[test]
    fn embeddings_are_128d_unit_norm_and_deterministic() {
        let r = rel("s1", "Nơi Này Có Anh", "Sơn Tùng M-TP", "v-pop", "vi", "balanced", 0.6);
        let a = build_song_embedding(&r);
        let b = build_song_embedding(&r);
        assert_eq!(a.len(), 128);
        assert_eq!(a, b);
        let norm = a.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-4);
        // FNV-1a is stable across platforms (reference vector from the FNV spec)
        assert_eq!(fnv1a64(b"a"), 0xaf63dc4c8601ec8c);
    }

    #[test]
    fn same_artist_and_genre_is_closer_than_cross_genre_foreign_track() {
        let a = build_song_embedding(&rel("s1", "Đi Về Nhà", "Đen Vâu", "hip-hop-rap", "vi", "energetic", 0.72));
        let b = build_song_embedding(&rel("s2", "Bài Này Chill Phết", "Đen Vâu", "hip-hop-rap", "vi", "energetic", 0.70));
        let c = build_song_embedding(&rel("s3", "Dynamite", "BTS", "k-pop", "ko", "upbeat", 0.8));
        let ab = dot(&a, &b);
        let ac = dot(&a, &c);
        assert!(ab > 0.75, "same artist+genre similarity too low: {}", ab);
        assert!(ab > ac + 0.4, "ab={} ac={}", ab, ac);
    }
}
