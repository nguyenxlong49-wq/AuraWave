//! Module B & Section 9 — Real-Time User Taste Profile Service.
//!
//! Performs incremental, exponential-decay updates to `UserProfileRecord` (`top_artist_weights`,
//! `top_genre_weights`, `preferred_languages`, 128-d `taste_embedding` EMA) and tracks live
//! per-user `SessionContextSnapshot` without retraining deep learning models on every event.

use crate::are::cache::DualModeCache;
use crate::are::domain::{
    unix_now_sec, AreError, AreResult, EventType, UserEventRecord, UserPreferencesRecord,
    UserProfileRecord, DEFAULT_EMBEDDING_DIM,
};
use crate::are::features::l2_normalize;
use crate::are::online_store::SongWithRelations;
use crate::are::storage::DualModeAreStorage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

const PROFILE_CACHE_TTL: Duration = Duration::from_secs(300);
const MAX_TRACKED_WEIGHTS: usize = 64;
const SESSION_HISTORY_CAP: usize = 25;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SessionContextSnapshot {
    pub session_id: String,
    pub recent_song_ids: Vec<String>,
    pub recent_artist_ids: Vec<String>,
    pub recent_genre_slugs: Vec<String>,
    pub dominant_mood: Option<String>,
    pub consecutive_skips: u32,
    pub last_event_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedAffinity {
    pub id: String,
    pub name: String,
    pub verified: bool,
    pub weight: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserTasteSummary {
    pub profile: UserProfileRecord,
    pub preferences: UserPreferencesRecord,
    pub top_artists: Vec<NamedAffinity>,
    pub top_genres: Vec<NamedAffinity>,
    pub active_session: Option<SessionContextSnapshot>,
}

pub fn validate_identifier(raw: &str, field: &str) -> AreResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(AreError::Validation(format!(
            "{} must be 1..=64 characters",
            field
        )));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':'))
    {
        return Err(AreError::Validation(format!(
            "{} contains disallowed characters",
            field
        )));
    }
    Ok(trimmed.to_string())
}

pub struct UserTasteProfileService {
    storage: Arc<DualModeAreStorage>,
    cache: Arc<DualModeCache>,
    sessions: RwLock<HashMap<String, SessionContextSnapshot>>,
}

impl UserTasteProfileService {
    pub fn new(storage: Arc<DualModeAreStorage>, cache: Arc<DualModeCache>) -> Self {
        Self {
            storage,
            cache,
            sessions: RwLock::new(HashMap::new()),
        }
    }

    fn profile_cache_key(user_id: &str) -> String {
        format!("are:profile:{}", user_id)
    }

    pub async fn get_profile(&self, user_id: &str) -> AreResult<UserProfileRecord> {
        let uid = validate_identifier(user_id, "user_id")?;
        let key = Self::profile_cache_key(&uid);
        if let Some(cached_json) = self.cache.get(&key).await {
            if let Ok(parsed) = serde_json::from_str::<UserProfileRecord>(&cached_json) {
                return Ok(parsed);
            }
        }
        let profile = self.storage.get_or_create_user_profile(&uid).await?;
        if let Ok(serialized) = serde_json::to_string(&profile) {
            self.cache.set(&key, &serialized, PROFILE_CACHE_TTL).await;
        }
        Ok(profile)
    }

    pub async fn get_preferences(&self, user_id: &str) -> AreResult<UserPreferencesRecord> {
        let uid = validate_identifier(user_id, "user_id")?;
        self.storage.get_user_preferences(&uid).await
    }

    pub async fn update_preferences(
        &self,
        prefs: &UserPreferencesRecord,
    ) -> AreResult<UserPreferencesRecord> {
        validate_identifier(&prefs.user_id, "user_id")?;
        prefs.validate()?;
        self.storage.upsert_user_preferences(prefs).await?;
        self.cache
            .invalidate_prefix(&format!("are:recs:{}:", prefs.user_id))
            .await;
        self.storage.get_user_preferences(&prefs.user_id).await
    }

    pub async fn set_privacy_opt_out(
        &self,
        user_id: &str,
        opt_out: bool,
        purge_history: bool,
    ) -> AreResult<UserProfileRecord> {
        let uid = validate_identifier(user_id, "user_id")?;
        self.storage
            .set_privacy_opt_out(&uid, opt_out, purge_history)
            .await?;
        self.cache.invalidate(&Self::profile_cache_key(&uid)).await;
        self.cache
            .invalidate_prefix(&format!("are:recs:{}:", uid))
            .await;
        if purge_history {
            if let Ok(mut guard) = self.sessions.write() {
                guard.remove(&uid);
            }
        }
        self.get_profile(&uid).await
    }

    pub fn get_session_snapshot(&self, user_id: &str) -> Option<SessionContextSnapshot> {
        self.sessions
            .read()
            .ok()
            .and_then(|g| g.get(user_id).cloned())
    }

    pub async fn get_taste_summary(&self, user_id: &str) -> AreResult<UserTasteSummary> {
        let uid = validate_identifier(user_id, "user_id")?;
        let profile = self.get_profile(&uid).await?;
        let preferences = self.get_preferences(&uid).await?;
        let active_session = self.get_session_snapshot(&uid);

        let mut art_ranked: Vec<(String, f64)> = profile
            .top_artist_weights
            .iter()
            .filter(|(_, w)| **w > 0.0)
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        art_ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        art_ranked.truncate(12);

        let art_ids: Vec<String> = art_ranked.iter().map(|(id, _)| id.clone()).collect();
        let art_lookup = self.storage.artist_names(&art_ids).await.unwrap_or_default();
        let top_artists = art_ranked
            .into_iter()
            .map(|(id, weight)| {
                let (name, verified) = art_lookup
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| (id.clone(), false));
                NamedAffinity {
                    id,
                    name,
                    verified,
                    weight,
                }
            })
            .collect();

        let genre_lookup = self.storage.genre_display_names().await.unwrap_or_default();
        let mut gen_ranked: Vec<(String, f64)> = profile
            .top_genre_weights
            .iter()
            .filter(|(_, w)| **w > 0.0)
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        gen_ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        gen_ranked.truncate(10);
        let top_genres = gen_ranked
            .into_iter()
            .map(|(slug, weight)| {
                let name = genre_lookup
                    .get(&slug)
                    .cloned()
                    .unwrap_or_else(|| slug.clone());
                NamedAffinity {
                    id: slug,
                    name,
                    verified: false,
                    weight,
                }
            })
            .collect();

        Ok(UserTasteSummary {
            profile,
            preferences,
            top_artists,
            top_genres,
            active_session,
        })
    }

    /// Computes incremental weight delta for an event.
    /// Critical invariant (Section 5): Unplayed songs NEVER get negative feedback; only explicit
    /// negative signals (`Dislike`, `RemoveFromPlaylist`, or early `Skip < 20s / < 15%`) apply
    /// bounded negative adjustments.
    pub fn event_taste_delta(ev: &UserEventRecord) -> f64 {
        let ratio = if ev.song_duration_sec > 1.0 {
            (ev.playback_position_sec / ev.song_duration_sec).clamp(0.0, 1.0)
        } else {
            0.0
        };
        match ev.event_type {
            EventType::Like => 4.0,
            EventType::AddToPlaylist => 3.5,
            EventType::Replay => 3.0,
            EventType::Complete => 2.2,
            EventType::Play => 1.0,
            EventType::PlaybackProgress => {
                if ratio >= 0.75 {
                    0.9
                } else if ratio >= 0.50 {
                    0.5
                } else {
                    0.15
                }
            }
            EventType::Skip => {
                if ev.playback_position_sec < 20.0 || (ev.song_duration_sec > 30.0 && ratio < 0.15)
                {
                    -1.2
                } else if ratio >= 0.65 {
                    0.25
                } else {
                    -0.2
                }
            }
            EventType::RemoveFromPlaylist => -1.0,
            EventType::Dislike => -4.0,
            EventType::Search => 0.0,
        }
    }

    /// Incrementally updates `UserProfileRecord` + in-memory `SessionContextSnapshot` after a newly
    /// persisted event, saving back to `DualModeAreStorage` and refreshing `DualModeCache`.
    pub async fn apply_event_increment(
        &self,
        ev: &UserEventRecord,
        song_rel: Option<&SongWithRelations>,
    ) -> AreResult<()> {
        let mut profile = self.storage.get_or_create_user_profile(&ev.user_id).await?;
        if profile.privacy_opt_out {
            return Ok(());
        }

        // 1. Exponential recency decay (~3% per day, capped at 30 days)
        let now = unix_now_sec().max(ev.occurred_at);
        let elapsed_days = ((now - profile.updated_at).max(0) as f64) / 86_400.0;
        if elapsed_days >= 0.05 {
            let decay = (-0.03 * elapsed_days.min(30.0)).exp();
            for val in profile.top_artist_weights.values_mut() {
                *val *= decay;
            }
            for val in profile.top_genre_weights.values_mut() {
                *val *= decay;
            }
        }

        let delta = Self::event_taste_delta(ev);
        if let Some(rel) = song_rel {
            update_bounded_weight(
                &mut profile.top_artist_weights,
                &rel.song.primary_artist_id,
                delta,
            );
            for feat_id in &rel.featured_artist_ids {
                update_bounded_weight(&mut profile.top_artist_weights, feat_id, delta * 0.65);
            }
            for (slug, conf) in &rel.genres {
                update_bounded_weight(
                    &mut profile.top_genre_weights,
                    slug,
                    delta * 0.85 * conf.clamp(0.3, 1.0),
                );
            }

            if delta >= 1.0
                && !rel.song.language_code.is_empty()
                && !profile.preferred_languages.contains(&rel.song.language_code)
            {
                profile
                    .preferred_languages
                    .push(rel.song.language_code.clone());
                if profile.preferred_languages.len() > 5 {
                    profile.preferred_languages.remove(0);
                }
            }

            if rel.song.embedding.len() == DEFAULT_EMBEDDING_DIM && delta.abs() >= 0.25 {
                apply_embedding_ema(&mut profile.taste_embedding, &rel.song.embedding, delta);
            }

            self.record_session_activity(ev, rel);
        }

        prune_top_weights(&mut profile.top_artist_weights, MAX_TRACKED_WEIGHTS);
        prune_top_weights(&mut profile.top_genre_weights, MAX_TRACKED_WEIGHTS);
        profile.updated_at = now;

        self.storage.save_user_profile_taste(&profile).await?;
        if let Ok(serialized) = serde_json::to_string(&profile) {
            self.cache
                .set(
                    &Self::profile_cache_key(&ev.user_id),
                    &serialized,
                    PROFILE_CACHE_TTL,
                )
                .await;
        }
        if matches!(
            ev.event_type,
            EventType::Like
                | EventType::Dislike
                | EventType::Skip
                | EventType::Replay
                | EventType::AddToPlaylist
        ) {
            self.cache
                .invalidate_prefix(&format!("are:recs:{}:", ev.user_id))
                .await;
        }

        Ok(())
    }

    fn record_session_activity(&self, ev: &UserEventRecord, rel: &SongWithRelations) {
        let Ok(mut guard) = self.sessions.write() else {
            return;
        };
        let entry = guard.entry(ev.user_id.clone()).or_default();
        if entry.session_id != ev.session_id {
            *entry = SessionContextSnapshot {
                session_id: ev.session_id.clone(),
                ..Default::default()
            };
        }

        if ev.event_type == EventType::Skip && ev.playback_position_sec < 25.0 {
            entry.consecutive_skips = entry.consecutive_skips.saturating_add(1);
        } else if matches!(
            ev.event_type,
            EventType::Complete | EventType::Like | EventType::Replay
        ) {
            entry.consecutive_skips = 0;
            entry.dominant_mood = Some(rel.song.valence_mood.clone());
        }

        push_ring(
            &mut entry.recent_song_ids,
            &rel.song.song_id,
            SESSION_HISTORY_CAP,
        );
        push_ring(
            &mut entry.recent_artist_ids,
            &rel.song.primary_artist_id,
            SESSION_HISTORY_CAP,
        );
        for (slug, _) in &rel.genres {
            push_ring(&mut entry.recent_genre_slugs, slug, SESSION_HISTORY_CAP);
        }
        entry.last_event_at = ev.occurred_at;
    }
}

fn update_bounded_weight(map: &mut HashMap<String, f64>, key: &str, delta: f64) {
    if key.is_empty() {
        return;
    }
    let next = (map.get(key).copied().unwrap_or(0.0) + delta).clamp(-8.0, 40.0);
    if next.abs() < 0.05 {
        map.remove(key);
    } else {
        map.insert(key.to_string(), next);
    }
}

fn prune_top_weights(map: &mut HashMap<String, f64>, max_entries: usize) {
    if map.len() <= max_entries {
        return;
    }
    let mut pairs: Vec<(String, f64)> = map.drain().collect();
    pairs.sort_by(|a, b| {
        b.1.abs()
            .partial_cmp(&a.1.abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    pairs.truncate(max_entries);
    for (k, v) in pairs {
        map.insert(k, v);
    }
}

fn push_ring(vec: &mut Vec<String>, item: &str, cap: usize) {
    vec.retain(|x| x != item);
    vec.insert(0, item.to_string());
    vec.truncate(cap);
}

fn apply_embedding_ema(taste_emb: &mut Vec<f32>, song_emb: &[f32], delta: f64) {
    if song_emb.len() != DEFAULT_EMBEDDING_DIM {
        return;
    }
    let sign = if delta >= 0.0 { 1.0_f32 } else { -0.35_f32 };
    let alpha = ((delta.abs() / 16.0).clamp(0.04, 0.28) as f32) * sign;

    if taste_emb.len() != DEFAULT_EMBEDDING_DIM {
        *taste_emb = song_emb
            .iter()
            .map(|v| v * sign.max(0.1))
            .collect::<Vec<f32>>();
    } else {
        let keep = 1.0_f32 - alpha.abs();
        for (u, s) in taste_emb.iter_mut().zip(song_emb.iter()) {
            *u = (*u * keep) + (*s * alpha);
        }
    }

    l2_normalize(taste_emb);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::are::domain::{SourcePlatform, DEFAULT_LOCAL_USER_ID};
    use crate::are::features::build_song_embedding;
    use crate::are::providers::normalize_track_to_bundle;
    use crate::are::storage::SqliteAreStorage;
    use crate::models::TrackMeta;

    fn sample_track(vid: &str, title: &str, artist: &str) -> TrackMeta {
        TrackMeta {
            id: vid.into(),
            video_id: vid.into(),
            title: title.into(),
            artist: artist.into(),
            album: "Single".into(),
            duration_sec: 240,
            duration_text: "4:00".into(),
            cover_url: format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", vid),
            cached: None,
            source: Some("ytmusic".into()),
            reason: None,
            verified: None,
        }
    }

    #[tokio::test]
    async fn taste_profile_updates_incrementally_and_honors_privacy_purge() {
        let store = Arc::new(DualModeAreStorage::Sqlite(
            SqliteAreStorage::open_in_memory().unwrap(),
        ));
        let cache = Arc::new(DualModeCache::new_in_memory(256));
        let svc = UserTasteProfileService::new(store.clone(), cache);

        let bundle =
            normalize_track_to_bundle(&sample_track("5e7e_KZINA4", "Đi Về Nhà", "Đen Vâu"), "ytmusic")
                .unwrap();
        store.ingest_bundle(&bundle).await.unwrap();
        let mut rel = store
            .load_song_with_relations(&bundle.song.song_id)
            .await
            .unwrap()
            .unwrap();
        let emb = build_song_embedding(&rel);
        store
            .update_song_embedding(&bundle.song.song_id, &emb)
            .await
            .unwrap();
        rel.song.embedding = emb;

        let ev = UserEventRecord {
            event_id: "evt_taste_like_01".into(),
            user_id: DEFAULT_LOCAL_USER_ID.into(),
            song_id: Some(bundle.song.song_id.clone()),
            session_id: "ses_live_01".into(),
            event_type: EventType::Like,
            event_version: 1,
            playback_position_sec: 120.0,
            song_duration_sec: 240.0,
            source_platform: SourcePlatform::Windows,
            search_query: None,
            occurred_at: unix_now_sec(),
        };
        store.record_event_idempotent(&ev).await.unwrap();
        svc.apply_event_increment(&ev, Some(&rel)).await.unwrap();

        let summary = svc.get_taste_summary(DEFAULT_LOCAL_USER_ID).await.unwrap();
        assert!(!summary.top_artists.is_empty());
        assert_eq!(summary.top_artists[0].name, "Đen Vâu");
        assert_eq!(summary.profile.taste_embedding.len(), 128);
        assert_eq!(
            summary.active_session.unwrap().recent_song_ids,
            vec![bundle.song.song_id]
        );

        // Opt-out with history purge clears events, interactions, weights, and taste embedding
        let purged = svc
            .set_privacy_opt_out(DEFAULT_LOCAL_USER_ID, true, true)
            .await
            .unwrap();
        assert!(purged.privacy_opt_out);
        assert!(purged.top_artist_weights.is_empty());
        assert!(purged.taste_embedding.is_empty());
        assert_eq!(store.count_user_events(DEFAULT_LOCAL_USER_ID).await.unwrap(), 0);
    }

    #[test]
    fn late_skip_is_not_penalized_as_early_skip() {
        let early = UserEventRecord {
            event_id: "evt_early_skip".into(),
            user_id: "usr_1".into(),
            song_id: Some("sng_1".into()),
            session_id: "ses_1".into(),
            event_type: EventType::Skip,
            event_version: 1,
            playback_position_sec: 8.0,
            song_duration_sec: 240.0,
            source_platform: SourcePlatform::Windows,
            search_query: None,
            occurred_at: 1_700_000_000,
        };
        let late = UserEventRecord {
            playback_position_sec: 190.0,
            ..early.clone()
        };
        assert!(UserTasteProfileService::event_taste_delta(&early) < -1.0);
        assert!(UserTasteProfileService::event_taste_delta(&late) > 0.0);
    }
}
