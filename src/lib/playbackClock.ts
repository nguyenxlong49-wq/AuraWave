import type { LyricLine } from '../types/music';

type ClockListener = (time: number) => void;

let currentTime = 0;
const listeners = new Set<ClockListener>();

/** Current audio position in seconds (kept outside React state to avoid tree re-renders). */
export function getPlaybackTime(): number {
  return currentTime;
}

/** Publish a new playback position; ignores no-op/non-finite values. */
export function setPlaybackTime(nextTime: number): void {
  const safeTime = Number.isFinite(nextTime) ? Math.max(0, nextTime) : 0;
  if (safeTime === currentTime) return;
  currentTime = safeTime;
  for (const listener of listeners) {
    listener(currentTime);
  }
}

export function resetPlaybackTime(): void {
  setPlaybackTime(0);
}

/** Subscribe to clock updates. Returns an unsubscribe function. */
export function subscribePlaybackTime(listener: ClockListener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/**
 * Binary-search the active synced lyric line for a playback position.
 * Preserves the legacy lead-in behaviour: line 0 is active before the first
 * timestamp, and -1 is returned when there are no synced lines.
 */
export function findActiveLyricIndex(
  lines: ReadonlyArray<Pick<LyricLine, 'timeSec'>> | null | undefined,
  timeSec: number,
  leadSec = 0.34
): number {
  if (!lines || lines.length === 0) return -1;
  const target = timeSec + leadSec;
  let lo = 0;
  let hi = lines.length - 1;
  let found = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (lines[mid].timeSec <= target) {
      found = mid;
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  return found < 0 ? 0 : found;
}
