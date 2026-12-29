import { Track } from '../types/music';
import { apiFetch, formatTime } from './api';

export type AreEventType =
  | 'play'
  | 'playback_progress'
  | 'complete'
  | 'skip'
  | 'replay'
  | 'like'
  | 'dislike'
  | 'add_to_playlist'
  | 'remove_from_playlist'
  | 'search';

export interface ArePublicTrackDto {
  songId: string;
  videoId: string;
  title: string;
  artist: string;
  album: string;
  durationSec: number;
  coverUrl: string;
  verified: boolean;
  eligibilityStatus: 'eligible' | 'restricted' | 'unknown';
  explanation: string;
}

export interface AreRecommendedArtistDto {
  artistId: string;
  name: string;
  verified: boolean;
  explanation: string;
  sampleCoverUrl: string;
}

export interface AreBecauseYouListenedDto {
  seedSongId: string;
  seedTitle: string;
  seedArtist: string;
  tracks: ArePublicTrackDto[];
}

export interface AreBatchResponseDto {
  ok: boolean;
  requestId: string;
  surface: string;
  seedSongId?: string;
  seedTitle?: string;
  title: string;
  subtitle: string;
  tracks: ArePublicTrackDto[];
  becauseYouListened?: AreBecauseYouListenedDto;
  recommendedArtists?: AreRecommendedArtistDto[];
  pagination: {
    limit: number;
    offset: number;
    returned: number;
    hasMore: boolean;
  };
  fallbackUsed: boolean;
}

function randomToken(len = 10): string {
  const alphabet = 'abcdefghijklmnopqrstuvwxyz0123456789';
  let out = '';
  for (let i = 0; i < len; i++) {
    out += alphabet[Math.floor(Math.random() * alphabet.length)];
  }
  return out;
}

const ARE_SESSION_ID = `ses_win_${Date.now().toString(36)}_${randomToken(8)}`;

export function getAreSessionId(): string {
  return ARE_SESSION_ID;
}

export function createAreEventId(eventType: AreEventType): string {
  const tag = eventType.replace(/[^a-z0-9_]/gi, '').slice(0, 14);
  return `evt_${tag}_${Date.now().toString(36)}_${randomToken(8)}`.slice(0, 64);
}

/**
 * Defense-in-depth sanitizer ensuring internal raw model scores (e.g. "score=0.842" or "0.91")
 * are never rendered on user-facing cards (Mandatory Section 12).
 */
export function sanitizePublicExplanation(raw?: string): string {
  if (!raw || typeof raw !== 'string') {
    return 'Gợi ý cá nhân hóa theo gu nghe của bạn';
  }
  const cleaned = raw
    .replace(/\b(?:score|weight|sim|prob)\s*[:=]\s*-?\d+(?:\.\d+)?/gi, '')
    .replace(/\(\s*-?0\.\d+\s*\)/g, '')
    .replace(/\b0\.\d{2,}\b/g, '')
    .replace(/\s{2,}/g, ' ')
    .trim();
  return cleaned || 'Gợi ý cá nhân hóa theo gu nghe của bạn';
}

export function areTrackToUiTrack(dto: ArePublicTrackDto): Track {
  const dur = Number.isFinite(dto.durationSec) && dto.durationSec > 0 ? dto.durationSec : 0;
  return {
    id: dto.videoId,
    videoId: dto.videoId,
    title: dto.title,
    artist: dto.artist,
    album: dto.album || 'Single',
    durationSec: dur,
    durationText: formatTime(dur),
    coverUrl: dto.coverUrl || `https://i.ytimg.com/vi/${dto.videoId}/hqdefault.jpg`,
    verified: Boolean(dto.verified),
    reason: sanitizePublicExplanation(dto.explanation),
    source: 'ytmusic',
  };
}

export function emitAreEvent(params: {
  eventType: AreEventType;
  track?: Track | null;
  playbackPosition?: number;
  songDuration?: number;
  searchQuery?: string;
}): void {
  const payload: Record<string, unknown> = {
    eventId: createAreEventId(params.eventType),
    sessionId: ARE_SESSION_ID,
    eventType: params.eventType,
    eventVersion: 1,
    timestamp: Math.floor(Date.now() / 1000),
    playbackPosition: Math.max(0, Number(params.playbackPosition || 0)),
    songDuration: Math.max(
      0,
      Number(params.songDuration ?? params.track?.durationSec ?? 0)
    ),
    sourcePlatform: 'windows',
  };

  if (params.track?.videoId) {
    payload.videoId = params.track.videoId;
    payload.track = params.track;
  }
  if (params.searchQuery) {
    payload.searchQuery = params.searchQuery.trim().slice(0, 160);
  }

  apiFetch('/v1/events', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  }).catch(() => {
    // Non-blocking telemetry: never interrupt playback
  });
}

export async function fetchAreForYou(
  limit = 12,
  refresh = false
): Promise<{
  tracks: Track[];
  becauseYouListened: {
    seedTitle: string;
    seedArtist: string;
    tracks: Track[];
  } | null;
  recommendedArtists: AreRecommendedArtistDto[];
}> {
  const hour = new Date().getHours();
  const qs = new URLSearchParams({
    limit: String(limit),
    hour: String(hour),
    ...(refresh ? { refresh: 'true' } : {}),
  });
  const res = await apiFetch(`/v1/recommendations/for-you?${qs.toString()}`);
  if (!res.ok) {
    throw new Error(`ARE for-you HTTP ${res.status}`);
  }
  const data = (await res.json()) as AreBatchResponseDto;
  const tracks = Array.isArray(data.tracks)
    ? data.tracks.filter((t) => Boolean(t.videoId)).map(areTrackToUiTrack)
    : [];
  const becauseYouListened =
    data.becauseYouListened &&
    Array.isArray(data.becauseYouListened.tracks) &&
    data.becauseYouListened.tracks.length > 0
      ? {
          seedTitle: data.becauseYouListened.seedTitle,
          seedArtist: data.becauseYouListened.seedArtist,
          tracks: data.becauseYouListened.tracks
            .filter((t) => Boolean(t.videoId))
            .map(areTrackToUiTrack),
        }
      : null;
  const recommendedArtists = Array.isArray(data.recommendedArtists)
    ? data.recommendedArtists.map((a) => ({
        ...a,
        explanation: sanitizePublicExplanation(a.explanation),
      }))
    : [];
  return { tracks, becauseYouListened, recommendedArtists };
}

export async function fetchAreSurfaceTracks(
  surface: 'daily-mix' | 'discover',
  limit = 14,
  refresh = false
): Promise<Track[]> {
  const hour = new Date().getHours();
  const qs = new URLSearchParams({
    limit: String(limit),
    hour: String(hour),
    ...(refresh ? { refresh: 'true' } : {}),
  });
  const res = await apiFetch(`/v1/recommendations/${surface}?${qs.toString()}`);
  if (!res.ok) {
    throw new Error(`ARE ${surface} HTTP ${res.status}`);
  }
  const data = (await res.json()) as AreBatchResponseDto;
  return Array.isArray(data.tracks)
    ? data.tracks.filter((t) => Boolean(t.videoId)).map(areTrackToUiTrack)
    : [];
}

export async function fetchAreSeededTracks(
  mode: 'similar' | 'radio',
  videoId: string,
  limit = 12
): Promise<{ title: string; subtitle: string; seedTitle?: string; tracks: Track[] }> {
  const hour = new Date().getHours();
  const qs = new URLSearchParams({
    limit: String(limit),
    hour: String(hour),
  });
  const res = await apiFetch(
    `/v1/recommendations/${mode}/${encodeURIComponent(videoId)}?${qs.toString()}`
  );
  if (!res.ok) {
    throw new Error(`ARE ${mode} HTTP ${res.status}`);
  }
  const data = (await res.json()) as AreBatchResponseDto;
  return {
    title: data.title,
    subtitle: data.subtitle,
    seedTitle: data.seedTitle,
    tracks: Array.isArray(data.tracks)
      ? data.tracks.filter((t) => Boolean(t.videoId)).map(areTrackToUiTrack)
      : [],
  };
}
