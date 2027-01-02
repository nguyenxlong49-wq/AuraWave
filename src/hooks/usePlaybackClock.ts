import { useCallback, useEffect, useRef, useSyncExternalStore } from 'react';
import { LyricsResponse } from '../types/music';
import { formatTime } from '../lib/api';
import {
  findActiveLyricIndex,
  getPlaybackTime,
  subscribePlaybackTime,
} from '../lib/playbackClock';

/**
 * Subscribes to the playback clock and returns the active synced lyric index.
 * useSyncExternalStore compares the returned primitive, so components re-render
 * only when the active line changes (not on every playback tick).
 */
export function useActiveLyricIndex(
  lyrics: LyricsResponse | null,
  leadSec = 0.34
): number {
  const synced = Boolean(lyrics?.synced);
  const lines = lyrics?.lines;
  const getSnapshot = useCallback(() => {
    if (!synced || !lines || lines.length === 0) return -1;
    return findActiveLyricIndex(lines, getPlaybackTime(), leadSec);
  }, [synced, lines, leadSec]);

  return useSyncExternalStore(
    subscribePlaybackTime,
    getSnapshot,
    getSnapshot
  );
}

/**
 * Updates progress time text, range thumb/fill and aria-valuetext directly on
 * the DOM from the playback clock. This avoids re-rendering PlayerBar or the
 * fullscreen karaoke view on every animation frame.
 */
export function usePlaybackProgress(duration: number) {
  const currentLabelRef = useRef<HTMLSpanElement | null>(null);
  const rangeRef = useRef<HTMLInputElement | null>(null);
  const lastSecondRef = useRef(-1);
  const lastPctRef = useRef(-1);

  useEffect(() => {
    lastSecondRef.current = -1;
    lastPctRef.current = -1;
    const renderProgress = (time: number) => {
      const effectiveDuration = duration > 0 ? duration : 0;
      const max = effectiveDuration || 100;
      const clamped = Math.min(Math.max(time, 0), max);

      const range = rangeRef.current;
      if (range) {
        const pct =
          effectiveDuration > 0
            ? Math.min(100, (time / effectiveDuration) * 100)
            : 0;
        if (Math.abs(pct - lastPctRef.current) >= 0.08 || pct === 0 || pct === 100) {
          lastPctRef.current = pct;
          range.value = String(clamped);
          range.style.setProperty('--pct', `${pct.toFixed(2)}%`);
        }
      }

      const label = currentLabelRef.current;
      const second = Math.floor(time);
      if (label && second !== lastSecondRef.current) {
        lastSecondRef.current = second;
        const text = formatTime(time);
        label.textContent = text;
        rangeRef.current?.setAttribute('aria-valuetext', text);
      }
    };

    renderProgress(getPlaybackTime());
    return subscribePlaybackTime(renderProgress);
  }, [duration]);

  return { currentLabelRef, rangeRef };
}
