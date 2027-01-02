import React, { useCallback, useEffect, useRef, useState } from 'react';
import {
  Minimize2,
  Play,
  Pause,
  SkipBack,
  SkipForward,
  RotateCcw,
} from 'lucide-react';
import { LyricsResponse, Track } from '../../types/music';
import { formatTime } from '../../lib/api';
import { getPlaybackTime } from '../../lib/playbackClock';
import {
  useActiveLyricIndex,
  usePlaybackProgress,
} from '../../hooks/usePlaybackClock';
import styles from './ImmersiveLyrics.module.css';

interface ImmersiveLyricsProps {
  track: Track | null;
  isPlaying: boolean;
  duration: number;
  lyrics: LyricsResponse | null;
  onTogglePlay: () => void;
  onPrev: () => void;
  onNext: () => void;
  onSeek: (sec: number) => void;
  onClose: () => void;
}

const ImmersiveLyricsComponent: React.FC<ImmersiveLyricsProps> = ({
  track,
  isPlaying,
  duration,
  lyrics,
  onTogglePlay,
  onPrev,
  onNext,
  onSeek,
  onClose,
}) => {
  const scrollContainerRef = useRef<HTMLDivElement | null>(null);
  const activeRef = useRef<HTMLDivElement | null>(null);
  const manualScrollUntilRef = useRef(0);
  const manualTimerRef = useRef<number | null>(null);
  const [isManualScroll, setIsManualScroll] = useState(false);

  const activeIndex = useActiveLyricIndex(lyrics);
  const effectiveDur = duration > 0 ? duration : track?.durationSec || 0;
  const { currentLabelRef, rangeRef } = usePlaybackProgress(effectiveDur);

  const handleLyricsInnerClick = useCallback(
    (e: React.MouseEvent<HTMLDivElement>) => {
      const target = (e.target as HTMLElement | null)?.closest<HTMLElement>(
        '[data-lyric-idx]'
      );
      if (!target || !lyrics?.lines) return;
      const idx = Number(target.dataset.lyricIdx);
      if (Number.isInteger(idx) && idx >= 0 && idx < lyrics.lines.length) {
        manualScrollUntilRef.current = 0;
        setIsManualScroll(false);
        onSeek(lyrics.lines[idx].timeSec);
      }
    },
    [lyrics?.lines, onSeek]
  );

  const centerActiveLine = useCallback((smooth = true) => {
    const container = scrollContainerRef.current;
    const activeEl = activeRef.current;
    if (!container || !activeEl) return;
    const targetTop = Math.max(
      0,
      activeEl.offsetTop - container.clientHeight * 0.36
    );
    container.scrollTo({
      top: targetTop,
      behavior: smooth ? 'smooth' : 'auto',
    });
  }, []);

  // Reset scroll to top whenever track changes
  useEffect(() => {
    manualScrollUntilRef.current = 0;
    setIsManualScroll(false);
    scrollContainerRef.current?.scrollTo({ top: 0, behavior: 'auto' });
  }, [track?.videoId]);

  // Auto-follow active lyric unless user is manually scrolling down/up
  useEffect(() => {
    if (Date.now() < manualScrollUntilRef.current) return;
    centerActiveLine(true);
  }, [activeIndex, centerActiveLine]);

  const handleUserWheel = () => {
    manualScrollUntilRef.current = Date.now() + 5000;
    setIsManualScroll(true);
    if (manualTimerRef.current) window.clearTimeout(manualTimerRef.current);
    manualTimerRef.current = window.setTimeout(() => {
      setIsManualScroll(false);
    }, 5000);
  };

  useEffect(() => {
    return () => {
      if (manualTimerRef.current) window.clearTimeout(manualTimerRef.current);
    };
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);

  return (
    <div className={styles.overlay}>
      {track && (
        <div
          className={styles.bgMesh}
          style={{ backgroundImage: `url("${track.coverUrl}")` }}
        />
      )}
      <div className={styles.bgTint} />

      <div className={styles.closeBar}>
        {isManualScroll && lyrics?.synced && (
          <button
            type="button"
            className={`${styles.closeBtn} ${styles.syncBtn}`}
            onClick={() => {
              manualScrollUntilRef.current = 0;
              setIsManualScroll(false);
              centerActiveLine(true);
            }}
          >
            <RotateCcw size={13} />
            Đồng bộ lời đang hát
          </button>
        )}
        <button type="button" className={styles.closeBtn} onClick={onClose}>
          <Minimize2 size={14} />
          Thu nhỏ (Esc)
        </button>
      </div>

      <div className={styles.stage}>
        {track && (
          <div className={styles.leftCol}>
            <img src={track.coverUrl} alt={track.title} className={styles.art} />
            <div className={styles.meta}>
              <div className={`${styles.title} aw-ellipsis`}>{track.title}</div>
              <div className={`${styles.artist} aw-ellipsis`}>
                {track.artist}
              </div>
            </div>

            <div className={styles.progressWrap}>
              <input
                ref={rangeRef}
                type="range"
                min={0}
                max={effectiveDur || 100}
                step={0.5}
                defaultValue={0}
                aria-label="Tiến độ phát"
                onChange={(e) => onSeek(Number(e.target.value))}
                className="aw-range"
              />
              <div className={styles.timeRow}>
                <span ref={currentLabelRef}>{formatTime(getPlaybackTime())}</span>
                <span>{formatTime(effectiveDur)}</span>
              </div>
            </div>

            <div className={styles.controls}>
              <button
                type="button"
                className={styles.appleNavBtn}
                onClick={onPrev}
                title="Bài trước"
              >
                <SkipBack size={20} fill="currentColor" />
              </button>
              <button
                type="button"
                className={styles.applePlayBtn}
                onClick={onTogglePlay}
                title={isPlaying ? 'Tạm dừng' : 'Phát'}
              >
                {isPlaying ? (
                  <Pause size={24} fill="currentColor" />
                ) : (
                  <Play size={24} fill="currentColor" style={{ marginLeft: 2 }} />
                )}
              </button>
              <button
                type="button"
                className={styles.appleNavBtn}
                onClick={onNext}
                title="Bài tiếp"
              >
                <SkipForward size={20} fill="currentColor" />
              </button>
            </div>
          </div>
        )}

        <div
          ref={scrollContainerRef}
          className={styles.lyricsScroll}
          onWheel={handleUserWheel}
        >
          <div
            className={styles.lyricsInner}
            onClick={handleLyricsInnerClick}
          >
            {lyrics?.synced && lyrics.lines.length > 0 ? (
              lyrics.lines.map((line, i) => {
                const active = i === activeIndex;
                return (
                  <div
                    key={`${line.timeSec}-${i}`}
                    ref={active ? activeRef : null}
                    data-lyric-idx={i}
                    className={`${styles.line} ${
                      active ? styles.lineActive : ''
                    }`}
                  >
                    {line.text || '♪ • •'}
                  </div>
                );
              })
            ) : lyrics?.plainText ? (
              <div className={styles.plainBlock}>{lyrics.plainText}</div>
            ) : (
              <div className={`${styles.line} ${styles.lineActive}`}>
                ♪ Đang thưởng thức giai điệu {track?.title || ''}...
              </div>
            )}
            <div className={styles.bottomSpacer} aria-hidden="true" />
          </div>
        </div>
      </div>
    </div>
  );
};

export const ImmersiveLyrics = React.memo(ImmersiveLyricsComponent);
