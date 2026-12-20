import { Track } from '../types/music';

export const API_BASE =
  typeof window !== 'undefined' && window.location.protocol === 'file:'
    ? 'http://127.0.0.1:47831'
    : '';

export function proxiedImage(url?: string): string {
  if (!url) return '';
  return `${API_BASE}/api/img?u=${encodeURIComponent(url)}`;
}

export function formatTime(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return '0:00';
  const total = Math.floor(sec);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) return `${h}:${m < 10 ? '0' : ''}${m}:${s < 10 ? '0' : ''}${s}`;
  return `${m}:${s < 10 ? '0' : ''}${s}`;
}

export function totalDurationLabel(tracks: Track[]): string {
  const total = tracks.reduce((acc, t) => acc + (t.durationSec || 0), 0);
  if (total <= 0) return '';
  const h = Math.floor(total / 3600);
  const m = Math.round((total % 3600) / 60);
  if (h > 0) return `khoảng ${h} giờ ${m} phút`;
  return `${m} phút`;
}

export function streamUrl(track: Track): string {
  const params = new URLSearchParams({
    title: track.title,
    artist: track.artist,
    album: track.album,
    durationSec: String(track.durationSec || 0),
    durationText: track.durationText || '0:00',
    coverUrl: track.coverUrl,
  });
  return `${API_BASE}/api/stream/${encodeURIComponent(track.videoId)}?${params.toString()}`;
}

const prewarmedSessionIds = new Set<string>();
let hoverTimer: number | null = null;

/** Pre-resolves stream URL & opens Keep-Alive TLS socket so clicking Play starts in ~30ms */
export function prewarmTracks(input: Track | Track[], immediate = false) {
  const list = (Array.isArray(input) ? input : [input]).filter(
    (t) => t?.videoId && !prewarmedSessionIds.has(t.videoId)
  );
  if (!list.length) return;

  const fire = () => {
    const batch = list
      .filter((t) => !prewarmedSessionIds.has(t.videoId))
      .slice(0, 3);
    if (!batch.length) return;
    for (const t of batch) prewarmedSessionIds.add(t.videoId);

    fetch(`${API_BASE}/api/prewarm`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        tracks: batch.map((t) => ({
          videoId: t.videoId,
          title: t.title,
          artist: t.artist,
        })),
      }),
    }).catch(() => {
      for (const t of batch) prewarmedSessionIds.delete(t.videoId);
    });
  };

  if (immediate) {
    fire();
    return;
  }
  if (hoverTimer) window.clearTimeout(hoverTimer);
  hoverTimer = window.setTimeout(fire, 75);
}

export function greeting(date = new Date()): string {
  const h = date.getHours();
  if (h < 5) return 'Chúc ngủ ngon';
  if (h < 11) return 'Chào buổi sáng';
  if (h < 13) return 'Chào buổi trưa';
  if (h < 18) return 'Chào buổi chiều';
  return 'Chào buổi tối';
}

export function loadJSON<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
}

export function saveJSON(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // ignore quota
  }
}

export function sendTasteEvent(payload: {
  eventType: 'play' | 'like' | 'unlike' | 'search' | 'sync';
  track?: Track;
  favorites?: Track[];
  recentTracks?: Track[];
  query?: string;
}) {
  fetch(`${API_BASE}/api/taste/event`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  }).catch(() => {});
}
