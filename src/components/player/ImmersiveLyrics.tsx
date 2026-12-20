import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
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
import styles from './ImmersiveLyrics.module.css';

interface ImmersiveLyricsProps {
  track: Track | null;
  isPlaying: boolean;
  currentTime: number;
  lyricOffsetSec: number;
  onAdjustOffset: (delta: number, reset?: boolean) => void;
  duration: number;
  lyrics: LyricsResponse | null;
  onTogglePlay: () => void;
  onPrev: () => void;
  onNext: () => void;
  onSeek: (sec: number) => void;
  onClose: () => void;
}

export const ImmersiveLyrics: React.FC<ImmersiveLyricsProps> = ({
  track,
  isPlaying,
  currentTime,
  lyricOffsetSec,
  onAdjustOffset,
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

  const activeIndex = useMemo(() => {
    if (!lyrics?.synced || !lyrics.lines.length) return -1;
    const effectiveTime = currentTime + lyricOffsetSec;
    let idx = 0;
    for (let i = 0; i < lyrics.lines.length; i++) {
      if (effectiveTime + 0.22 >= lyrics.lines[i].timeSec) idx = i;
      else break;
    }
    return idx;
  }, [lyrics, currentTime, lyricOffsetSec]);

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

  const effectiveDur = duration > 0 ? duration : track?.durationSec || 0;
  const pct =
    effectiveDur > 0 ? Math.min(100, (currentTime / effectiveDur) * 100) : 0;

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
        {lyrics?.synced && (
          <div
            className={styles.closeBtn}
            style={{ gap: 8, padding: '6px 12px' }}
            title="Chỉnh lời chạy sớm (+) hoặc trễ (-) nửa giây"
          >
            <span style={{ opacity: 0.75, fontSize: 12 }}>Khớp lời:</span>
            <button type="button" onClick={() => onAdjustOffset(-0.5)}>
              -0.5s
            </button>
            <button
              type="button"
              style={{
                color:
                  lyricOffsetSec !== 0 ? 'var(--color-accent-primary)' : '#fff',
                minWidth: 38,
              }}
              onClick={() => onAdjustOffset(0, true)}
            >
              {lyricOffsetSec > 0
                ? `+${lyricOffsetSec.toFixed(1)}s`
                : `${lyricOffsetSec.toFixed(1)}s`}
            </button>
            <button type="button" onClick={() => onAdjustOffset(0.5)}>
              +0.5s
            </button>
          </div>
        )}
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
                type="range"
                min={0}
                max={effectiveDur || 100}
                step={0.5}
                value={Math.min(currentTime, effectiveDur || 100)}
                onChange={(e) => onSeek(Number(e.target.value))}
                className="aw-range"
                style={{ ['--pct' as any]: `${pct}%` }}
              />
              <div className={styles.timeRow}>
                <span>{formatTime(currentTime)}</span>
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
          <div className={styles.lyricsInner}>
            {lyrics?.synced && lyrics.lines.length > 0 ? (
              lyrics.lines.map((line, i) => {
                const active = i === activeIndex;
                return (
                  <div
                    key={`${line.timeSec}-${i}`}
                    ref={active ? activeRef : null}
                    className={`${styles.line} ${
                      active ? styles.lineActive : ''
                    }`}
                    onClick={() => {
                      manualScrollUntilRef.current = 0;
                      setIsManualScroll(false);
                      onSeek(line.timeSec);
                    }}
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
