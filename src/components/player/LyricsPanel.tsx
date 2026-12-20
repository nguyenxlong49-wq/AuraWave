import React, { useEffect, useMemo, useRef } from 'react';
import { X, Maximize2, Check, PlusCircle, Loader2 } from 'lucide-react';
import { LyricsResponse, RightPanelMode, Track } from '../../types/music';
import styles from './LyricsPanel.module.css';

interface LyricsPanelProps {
  mode: Exclude<RightPanelMode, null>;
  onModeChange: (mode: RightPanelMode) => void;
  currentTrack: Track | null;
  currentTime: number;
  lyricOffsetSec: number;
  onAdjustOffset: (delta: number, reset?: boolean) => void;
  dynRgb: string;
  isLiked: boolean;
  onToggleLike: () => void;
  lyrics: LyricsResponse | null;
  lyricsLoading: boolean;
  queue: Track[];
  onPlayTrack: (track: Track) => void;
  onOpenImmersiveLyrics: () => void;
  onSeekTo: (sec: number) => void;
}

export const LyricsPanel: React.FC<LyricsPanelProps> = ({
  mode,
  onModeChange,
  currentTrack,
  currentTime,
  lyricOffsetSec,
  onAdjustOffset,
  dynRgb,
  isLiked,
  onToggleLike,
  lyrics,
  lyricsLoading,
  queue,
  onPlayTrack,
  onOpenImmersiveLyrics,
  onSeekTo,
}) => {
  const cardScrollRef = useRef<HTMLDivElement | null>(null);
  const activeLineRef = useRef<HTMLDivElement | null>(null);
  const manualScrollUntilRef = useRef(0);

  const activeIdx = useMemo(() => {
    if (!lyrics?.synced || !lyrics.lines.length) return -1;
    const effectiveTime = currentTime + lyricOffsetSec;
    let idx = 0;
    for (let i = 0; i < lyrics.lines.length; i++) {
      if (effectiveTime + 0.2 >= lyrics.lines[i].timeSec) idx = i;
      else break;
    }
    return idx;
  }, [lyrics, currentTime, lyricOffsetSec]);

  useEffect(() => {
    manualScrollUntilRef.current = 0;
    cardScrollRef.current?.scrollTo({ top: 0, behavior: 'auto' });
  }, [currentTrack?.videoId]);

  useEffect(() => {
    if (Date.now() < manualScrollUntilRef.current) return;
    const box = cardScrollRef.current;
    const line = activeLineRef.current;
    if (!box || !line) return;
    const targetTop = Math.max(0, line.offsetTop - box.clientHeight * 0.35);
    box.scrollTo({ top: targetTop, behavior: 'smooth' });
  }, [activeIdx]);

  const nextTrack = useMemo(() => {
    if (!currentTrack || queue.length < 2) return null;
    const idx = queue.findIndex((t) => t.videoId === currentTrack.videoId);
    return queue[(idx + 1) % queue.length] || null;
  }, [currentTrack, queue]);

  return (
    <aside className={styles.panel}>
      <div className={styles.header}>
        <div className={styles.tabs}>
          <button
            type="button"
            className={`${styles.tab} ${
              mode === 'nowplaying' ? styles.tabActive : ''
            }`}
            onClick={() => onModeChange('nowplaying')}
          >
            Đang phát
          </button>
          <button
            type="button"
            className={`${styles.tab} ${mode === 'queue' ? styles.tabActive : ''}`}
            onClick={() => onModeChange('queue')}
          >
            Danh sách chờ ({queue.length})
          </button>
        </div>

        <button
          type="button"
          className="aw-icon-btn aw-icon-btn--circle"
          onClick={() => onModeChange(null)}
          title="Đóng bảng bên phải"
        >
          <X size={17} />
        </button>
      </div>

      {mode === 'nowplaying' ? (
        <div className={styles.body}>
          {currentTrack ? (
            <>
              <div className={styles.bigCoverWrap}>
                <img
                  src={currentTrack.coverUrl}
                  alt={currentTrack.title}
                  className={styles.bigCover}
                />
              </div>

              <div className={styles.titleBlock}>
                <div className={styles.titleTexts}>
                  <span className={styles.songTitle} title={currentTrack.title}>
                    {currentTrack.title}
                  </span>
                  <span className={styles.songArtist} title={currentTrack.artist}>
                    {currentTrack.artist}
                  </span>
                </div>

                <button
                  type="button"
                  className="aw-icon-btn"
                  onClick={onToggleLike}
                  title={isLiked ? 'Đã thích' : 'Thêm vào Yêu thích'}
                >
                  {isLiked ? (
                    <span
                      style={{
                        width: 22,
                        height: 22,
                        borderRadius: '50%',
                        background: 'var(--color-accent-primary)',
                        color: '#000',
                        display: 'inline-flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                      }}
                    >
                      <Check size={14} strokeWidth={3.2} />
                    </span>
                  ) : (
                    <PlusCircle size={22} />
                  )}
                </button>
              </div>

              {/* Spotify-style vibrant coloured Lyrics Card with FULL scrollable lyrics */}
              <div
                className={styles.lyricsCard}
                style={{
                  background: `linear-gradient(160deg, rgba(${dynRgb}, 0.95) 0%, rgba(${dynRgb}, 0.62) 100%)`,
                }}
              >
                <div className={styles.cardHeader}>
                  <span className={styles.cardTitle}>Lời bài hát</span>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 5 }}>
                    {lyrics?.synced && (
                      <div
                        style={{
                          display: 'inline-flex',
                          alignItems: 'center',
                          gap: 2,
                          background: 'rgba(0,0,0,0.34)',
                          borderRadius: 999,
                          padding: '2px 5px',
                          fontSize: 11,
                          fontWeight: 700,
                        }}
                        title="Chỉnh nhanh/chậm lời bài hát (bấm số giữa để đặt lại 0s)"
                      >
                        <button
                          type="button"
                          style={{ padding: '1px 5px', color: '#fff' }}
                          onClick={() => onAdjustOffset(-0.5)}
                        >
                          -0.5s
                        </button>
                        <button
                          type="button"
                          style={{
                            padding: '1px 4px',
                            color:
                              lyricOffsetSec !== 0
                                ? 'var(--color-accent-primary)'
                                : 'rgba(255,255,255,0.7)',
                          }}
                          onClick={() => onAdjustOffset(0, true)}
                        >
                          {lyricOffsetSec > 0
                            ? `+${lyricOffsetSec.toFixed(1)}s`
                            : `${lyricOffsetSec.toFixed(1)}s`}
                        </button>
                        <button
                          type="button"
                          style={{ padding: '1px 5px', color: '#fff' }}
                          onClick={() => onAdjustOffset(0.5)}
                        >
                          +0.5s
                        </button>
                      </div>
                    )}
                    <button
                      type="button"
                      className={styles.expandBtn}
                      onClick={onOpenImmersiveLyrics}
                    >
                      <Maximize2 size={12} />
                      Toàn màn hình
                    </button>
                  </div>
                </div>

                {lyricsLoading ? (
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      gap: 8,
                      padding: '12px 0',
                      fontSize: 13,
                    }}
                  >
                    <Loader2 size={16} className="aw-spin" />
                    <span>Đang đồng bộ lời Karaoke...</span>
                  </div>
                ) : lyrics?.synced && lyrics.lines.length > 0 ? (
                  <div
                    ref={cardScrollRef}
                    className={styles.lyricsCardScroll}
                    onWheel={() => {
                      manualScrollUntilRef.current = Date.now() + 5000;
                    }}
                  >
                    <div className={styles.lyricSnippet}>
                      {lyrics.lines.map((line, i) => {
                        const isCurrent = i === activeIdx;
                        return (
                          <div
                            key={`${line.timeSec}-${i}`}
                            ref={isCurrent ? activeLineRef : null}
                            className={`${styles.snippetLine} ${
                              isCurrent ? styles.snippetActive : ''
                            }`}
                            onClick={() => {
                              manualScrollUntilRef.current = 0;
                              onSeekTo(line.timeSec);
                            }}
                          >
                            {line.text || '♪'}
                          </div>
                        );
                      })}
                    </div>
                  </div>
                ) : lyrics?.plainText ? (
                  <div
                    ref={cardScrollRef}
                    className={styles.lyricsCardScroll}
                  >
                    <div className={styles.plainFull}>{lyrics.plainText}</div>
                  </div>
                ) : (
                  <p style={{ fontSize: 13, color: 'rgba(255,255,255,0.75)' }}>
                    Chưa có dữ liệu lời bài hát cho ca khúc này.
                  </p>
                )}
              </div>

              {/* Next in Queue Card */}
              {nextTrack && (
                <div className={styles.nextCard}>
                  <div className={styles.cardHeader}>
                    <span className={styles.cardTitle}>
                      Tiếp theo trong danh sách
                    </span>
                    <button
                      type="button"
                      style={{
                        fontSize: 12,
                        fontWeight: 700,
                        color: 'var(--color-text-secondary)',
                        whiteSpace: 'nowrap',
                      }}
                      onClick={() => onModeChange('queue')}
                    >
                      Mở hàng chờ
                    </button>
                  </div>

                  <div
                    className={styles.nextRow}
                    onClick={() => onPlayTrack(nextTrack)}
                  >
                    <img
                      src={nextTrack.coverUrl}
                      alt={nextTrack.title}
                      className={styles.smallThumb}
                    />
                    <div className={styles.titleTexts} style={{ flex: 1 }}>
                      <span
                        style={{
                          fontSize: 14,
                          fontWeight: 600,
                          color: '#fff',
                        }}
                        className="aw-ellipsis"
                      >
                        {nextTrack.title}
                      </span>
                      <span
                        style={{
                          fontSize: 12,
                          color: 'var(--color-text-secondary)',
                        }}
                        className="aw-ellipsis"
                      >
                        {nextTrack.artist}
                      </span>
                    </div>
                  </div>
                </div>
              )}
            </>
          ) : (
            <p style={{ color: 'var(--color-text-secondary)', fontSize: 14 }}>
              Chọn bài hát bất kỳ để bắt đầu phát.
            </p>
          )}
        </div>
      ) : (
        <div className={styles.body} style={{ gap: 6 }}>
          {currentTrack && (
            <>
              <div className={styles.queueSectionLabel}>Đang phát</div>
              <div className={`${styles.nextRow} ${styles.queueActive}`}>
                <img
                  src={currentTrack.coverUrl}
                  alt={currentTrack.title}
                  className={styles.smallThumb}
                />
                <div className={styles.titleTexts} style={{ flex: 1 }}>
                  <span
                    style={{
                      fontSize: 14,
                      fontWeight: 700,
                      color: 'var(--color-accent-primary)',
                    }}
                    className="aw-ellipsis"
                  >
                    {currentTrack.title}
                  </span>
                  <span
                    style={{
                      fontSize: 12,
                      color: 'var(--color-text-secondary)',
                    }}
                    className="aw-ellipsis"
                  >
                    {currentTrack.artist}
                  </span>
                </div>
              </div>
            </>
          )}

          <div className={styles.queueSectionLabel}>Tiếp theo</div>
          {queue
            .filter((t) => t.videoId !== currentTrack?.videoId)
            .map((item) => (
              <div
                key={item.videoId}
                className={styles.nextRow}
                onClick={() => onPlayTrack(item)}
              >
                <img
                  src={item.coverUrl}
                  alt={item.title}
                  className={styles.smallThumb}
                />
                <div className={styles.titleTexts} style={{ flex: 1 }}>
                  <span
                    style={{ fontSize: 14, fontWeight: 500, color: '#fff' }}
                    className="aw-ellipsis"
                  >
                    {item.title}
                  </span>
                  <span
                    style={{
                      fontSize: 12,
                      color: 'var(--color-text-secondary)',
                    }}
                    className="aw-ellipsis"
                  >
                    {item.artist}
                  </span>
                </div>
                <span
                  style={{
                    fontSize: 12,
                    color: 'var(--color-text-muted)',
                    fontVariantNumeric: 'tabular-nums',
                  }}
                >
                  {item.durationText}
                </span>
              </div>
            ))}
        </div>
      )}
    </aside>
  );
};
