import { LyricsResponse, Track } from '../types/music';
import { apiFetch } from './api';

export const LYRICS_CLIENT_LRU_CAPACITY = 128;

export type LyricsLookupTrack = Pick<
  Track,
  'videoId' | 'title' | 'artist' | 'durationSec'
>;

type FetcherFn = (path: string, init?: RequestInit) => Promise<Response>;

const lruCache = new Map<string, LyricsResponse>();
const inFlightRequests = new Map<
  string,
  {
    promise: Promise<LyricsResponse | null>;
    controller: AbortController;
    waiters: number;
  }
>();

export function canonicalLyricsKey(track: LyricsLookupTrack): string {
  const vid = (track.videoId || '').trim();
  if (vid.length > 0) {
    return `vid:${vid}`;
  }
  return `meta:${(track.title || '').trim().toLowerCase()}|${(
    track.artist || ''
  )
    .trim()
    .toLowerCase()}`;
}

function isCacheableLyrics(data: LyricsResponse | null | undefined): data is LyricsResponse {
  if (!data || typeof data !== 'object') return false;
  if (data.synced && Array.isArray(data.lines) && data.lines.length > 0) {
    return true;
  }
  if (typeof data.plainText === 'string' && data.plainText.trim().length > 0) {
    return true;
  }
  if (data.source === 'instrumental') {
    return true;
  }
  return false;
}

function putLru(key: string, value: LyricsResponse): void {
  if (lruCache.has(key)) {
    lruCache.delete(key);
  } else if (lruCache.size >= LYRICS_CLIENT_LRU_CAPACITY) {
    const oldestKey = lruCache.keys().next().value;
    if (oldestKey !== undefined) {
      lruCache.delete(oldestKey);
    }
  }
  lruCache.set(key, value);
}

export function getCachedTrackLyrics(
  track: LyricsLookupTrack | null | undefined
): LyricsResponse | null {
  if (!track) return null;
  const key = canonicalLyricsKey(track);
  const hit = lruCache.get(key);
  if (!hit) return null;
  // Refresh LRU recency
  lruCache.delete(key);
  lruCache.set(key, hit);
  return hit;
}

export async function fetchTrackLyrics(
  track: LyricsLookupTrack,
  options?: {
    signal?: AbortSignal;
    durationOverrideSec?: number;
    fetcher?: FetcherFn;
  }
): Promise<LyricsResponse | null> {
  const signal = options?.signal;
  if (signal?.aborted) return null;

  const cached = getCachedTrackLyrics(track);
  if (cached) return cached;

  const key = canonicalLyricsKey(track);
  const fetcher: FetcherFn = options?.fetcher ?? apiFetch;

  let entry = inFlightRequests.get(key);
  if (!entry) {
    const controller = new AbortController();
    const dur = Math.max(
      0,
      Math.round(options?.durationOverrideSec || track.durationSec || 0)
    );
    const params = new URLSearchParams({
      videoId: track.videoId || '',
      title: track.title || '',
      artist: track.artist || '',
      duration: String(dur),
    });

    const promise = fetcher(`/api/lyrics?${params.toString()}`, {
      signal: controller.signal,
    })
      .then(async (res) => {
        if (!res.ok) return null;
        const data = (await res.json()) as LyricsResponse | null;
        if (isCacheableLyrics(data)) {
          putLru(key, data);
        }
        return data;
      })
      .catch(() => null)
      .finally(() => {
        inFlightRequests.delete(key);
      });

    entry = { promise, controller, waiters: 0 };
    inFlightRequests.set(key, entry);
  }

  entry.waiters += 1;

  if (!signal) {
    try {
      return await entry.promise;
    } finally {
      entry.waiters = Math.max(0, entry.waiters - 1);
    }
  }

  return new Promise<LyricsResponse | null>((resolve) => {
    let settled = false;
    const activeEntry = entry!;

    const onAbort = () => {
      if (settled) return;
      settled = true;
      activeEntry.waiters = Math.max(0, activeEntry.waiters - 1);
      if (activeEntry.waiters === 0) {
        activeEntry.controller.abort();
        inFlightRequests.delete(key);
      }
      resolve(null);
    };

    signal.addEventListener('abort', onAbort, { once: true });

    activeEntry.promise.then((result) => {
      signal.removeEventListener('abort', onAbort);
      if (settled) return;
      settled = true;
      activeEntry.waiters = Math.max(0, activeEntry.waiters - 1);
      resolve(result);
    });
  });
}

/**
 * Silently warms the bounded client & backend SQLite lyrics cache for the upcoming track in queue.
 * Never surfaces errors or interrupts playback.
 */
export function prefetchTrackLyrics(
  track: LyricsLookupTrack | null | undefined,
  fetcher?: FetcherFn
): void {
  if (!track || (!track.videoId && !track.title)) return;
  if (getCachedTrackLyrics(track)) return;
  const key = canonicalLyricsKey(track);
  if (inFlightRequests.has(key)) return;
  void fetchTrackLyrics(track, { fetcher });
}

export function clearLyricsClientCacheForTests(): void {
  lruCache.clear();
  inFlightRequests.clear();
}

export function getLyricsClientCacheSizeForTests(): number {
  return lruCache.size;
}
