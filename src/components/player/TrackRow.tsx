import React from 'react';
import { Play, Pause, Check, PlusCircle, ArrowDown } from 'lucide-react';
import { Track } from '../../types/music';
import { prewarmTracks } from '../../lib/api';
import styles from './TrackRow.module.css';

interface TrackRowProps {
  index: number;
  track: Track;
  isCurrent: boolean;
  isPlaying: boolean;
  isLiked: boolean;
  isCached: boolean;
  onPlay: (track: Track) => void;
  onToggleLike: (track: Track) => void;
}

export const TrackRow: React.FC<TrackRowProps> = ({
  index,
  track,
  isCurrent,
  isPlaying,
  isLiked,
  isCached,
  onPlay,
  onToggleLike,
}) => {
  return (
    <div
      role="button"
      tabIndex={0}
      className={`${styles.row} ${isCurrent ? styles.activeRow : ''}`}
      onMouseEnter={() => prewarmTracks(track)}
      onClick={() => onPlay(track)}
      onKeyDown={(e) => {
        if (e.key === 'Enter') onPlay(track);
      }}
    >
      <div className={styles.indexCell}>
        {isCurrent && isPlaying ? (
          <span className="aw-eq" aria-label="Đang phát">
            <span />
            <span />
            <span />
          </span>
        ) : (
          <>
            <span
              className={`${styles.indexNum} ${
                isCurrent ? styles.activeIndex : ''
              }`}
            >
              {index + 1}
            </span>
            <span className={styles.playHoverIcon}>
              {isCurrent && isPlaying ? (
                <Pause size={15} fill="currentColor" />
              ) : (
                <Play size={15} fill="currentColor" />
              )}
            </span>
          </>
        )}
      </div>

      <div className={styles.trackInfo}>
        <img
          src={track.coverUrl}
          alt={track.title}
          className={styles.thumb}
          loading="lazy"
        />
        <div className={styles.meta}>
          <span className={styles.title} title={track.title}>
            {track.title}
          </span>
          <div className={styles.subLine}>
            {isCached && (
              <span className={styles.cachedDot} title="Đã tải Offline">
                <ArrowDown size={10} strokeWidth={3} />
              </span>
            )}
            <span className={styles.artist} title={track.artist}>
              {track.artist}
            </span>
          </div>
        </div>
      </div>

      <div className={styles.album} title={track.album}>
        {track.album}
      </div>

      <div>
        <button
          type="button"
          className={`${styles.likeBtn} ${isLiked ? styles.liked : ''}`}
          title={isLiked ? 'Xóa khỏi Bài hát đã thích' : 'Lưu vào Bài hát đã thích'}
          onClick={(e) => {
            e.stopPropagation();
            onToggleLike(track);
          }}
        >
          {isLiked ? (
            <span
              style={{
                width: 18,
                height: 18,
                borderRadius: '50%',
                background: 'var(--color-accent-primary)',
                color: '#000',
                display: 'inline-flex',
                alignItems: 'center',
                justifyContent: 'center',
              }}
            >
              <Check size={12} strokeWidth={3.2} />
            </span>
          ) : (
            <PlusCircle size={17} />
          )}
        </button>
      </div>

      <div className={styles.duration}>{track.durationText}</div>
    </div>
  );
};
