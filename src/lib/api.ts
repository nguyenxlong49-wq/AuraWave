import { Track } from '../types/music';

export const API_BASE =
  typeof window !== 'undefined' && window.location.protocol === 'file:'
    ? 'http://127.0.0.1:47831'
    : '';

export function getSessionToken(): string {
  if (typeof window === 'undefined') return '';
  try {
    return window.aurawaveDesktop?.getAuthToken?.() || '';
  } catch {
    return '';
  }
}

export function authHeaders(extra?: Record<string, string>): Record<string, string> {
  const token = getSessionToken();
  const headers: Record<string, string> = { ...(extra || {}) };
  if (token) {
    headers['X-AuraWave-Token'] = token;
  }
  return headers;
}

export function apiFetch(path: string, init: RequestInit = {}): Promise<Response> {
  const mergedHeaders: Record<string, string> = {
    ...authHeaders(),
    ...((init.headers as Record<string, string>) || {}),
  };
  return fetch(`${API_BASE}${path}`, {
    ...init,
    headers: mergedHeaders,
  });
}

export function proxiedImage(url?: string): string {
  if (!url) return '';
  const params = new URLSearchParams({ u: url });
  const token = getSessionToken();
  if (token) params.set('awt', token);
  return `${API_BASE}/api/img?${params.toString()}`;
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
  const token = getSessionToken();
  if (token) params.set('awt', token);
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

    apiFetch('/api/prewarm', {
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
  hoverTimer = window.setTimeout(fire, 320);
}

export function cancelHoverPrewarm() {
  if (hoverTimer) {
    window.clearTimeout(hoverTimer);
    hoverTimer = null;
  }
}

export function greeting(date = new Date()): string {
  const h = date.getHours();
  if (h < 5) return 'Chúc ngủ ngon';
  if (h < 11) return 'Chào buổi sáng';
  if (h < 13) return 'Chào buổi trưa';
  if (h < 18) return 'Chào buổi chiều';
  return 'Chào buổi tối';
}

export interface VaultStatePayload {
  favorites?: Track[];
  recentTracks?: Track[];
  recentSearches?: string[];
}

export async function fetchVaultState(): Promise<{
  favorites: Track[];
  recentTracks: Track[];
  recentSearches: string[];
}> {
  try {
    const res = await apiFetch('/api/vault/state');
    if (res.ok) {
      const data = await res.json();
      return {
        favorites: Array.isArray(data.favorites) ? data.favorites : [],
        recentTracks: Array.isArray(data.recentTracks) ? data.recentTracks : [],
        recentSearches: Array.isArray(data.recentSearches) ? data.recentSearches : [],
      };
    }
  } catch {
    // ignore
  }
  return { favorites: [], recentTracks: [], recentSearches: [] };
}

export function saveVaultState(payload: VaultStatePayload) {
  apiFetch('/api/vault/state', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  }).catch(() => {});
}

/** One-time legacy localStorage reader + immediate wipe (OWASP MASVS-STORAGE-1) */
export function consumeAndScrubLegacyLocalStorage<T>(key: string): T | null {
  try {
    const raw = localStorage.getItem(key);
    if (raw !== null) {
      localStorage.removeItem(key);
      return JSON.parse(raw) as T;
    }
  } catch {
    try {
      localStorage.removeItem(key);
    } catch {
      // ignore
    }
  }
  return null;
}

export function sendTasteEvent(payload: {
  eventType: 'play' | 'like' | 'unlike' | 'skip' | 'search' | 'sync';
  track?: Track;
  favorites?: Track[];
  recentTracks?: Track[];
  query?: string;
}) {
  apiFetch('/api/taste/event', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  }).catch(() => {});
}

/**
 * Queries `/api/health` and `/api/stream-error/:videoId` to report the REAL cause
 * of a playback failure instead of falsely guessing copyright/region blocks.
 */
export async function diagnoseStreamFailure(videoId: string, title: string): Promise<string> {
  try {
    const healthRes = await fetch(`${API_BASE}/api/health`, {
      headers: { Accept: 'application/json' },
      signal: AbortSignal.timeout(1800),
    });
    if (!healthRes.ok) {
      return `Audio Engine nội bộ phản hồi lỗi HTTP ${healthRes.status}. Xem chi tiết trong %APPDATA%\\AuraWave\\logs\\backend.log.`;
    }
  } catch {
    return 'Mất kết nối tới AuraWave Rust Backend (127.0.0.1:47831). Hãy khởi động lại ứng dụng.';
  }

  try {
    const errRes = await apiFetch(`/api/stream-error/${encodeURIComponent(videoId)}`);
    if (errRes.ok) {
      const data = await errRes.json();
      const rawErr = typeof data?.error === 'string' ? data.error : '';
      if (rawErr) {
        if (rawErr.includes('403') || rawErr.includes('429')) {
          return `YouTube từ chối luồng phát "${title}" (HTTP 403/429). Hệ thống đang xoay vòng client & cập nhật yt-dlp.`;
        }
        if (rawErr.includes('LOGIN_REQUIRED') || rawErr.includes('Sign in')) {
          return `YouTube yêu cầu xác thực phiên cho "${title}" (LOGIN_REQUIRED).`;
        }
        if (rawErr.includes('UNPLAYABLE') || rawErr.includes('Video unavailable')) {
          return `Bài hát "${title}" hiện không khả dụng từ nguồn YouTube (${rawErr.slice(0, 90)}).`;
        }
        if (rawErr.includes('network error') || rawErr.includes('timed out')) {
          return `Lỗi kết nối mạng khi tải luồng nhạc "${title}". Kiểm tra mạng Internet của bạn.`;
        }
        return `Lỗi phát "${title}": ${rawErr.slice(0, 140)}`;
      }
    }
  } catch {
    // ignore
  }
  return `Không thể giải mã hoặc tải luồng âm thanh cho "${title}" (kiểm tra kết nối mạng hoặc thử lại).`;
}
