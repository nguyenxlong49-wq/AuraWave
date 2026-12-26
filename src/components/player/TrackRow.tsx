import React from 'react';
import { Play, Pause, Check, PlusCircle, ArrowDown, Download, LoaderCircle, Trash2, BadgeCheck } from 'lucide-react';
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
  isDownloading: boolean;
  onDownload: (track: Track) => void;
  onDeleteDownload?: (track: Track) => void;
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
  isDownloading,
  onDownload,
  onDeleteDownload,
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
        if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) {
          e.preventDefault();
          onPlay(track);
        }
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
            {track.verified && (
              <span
                title="Nghệ sĩ / Công ty chủ quản đã xác minh (Tích xanh)"
                style={{ display: 'inline-flex', alignItems: 'center', color: '#38bdf8', flexShrink: 0 }}
              >
                <BadgeCheck size={13} />
              </span>
            )}
          </div>
        </div>
      </div>

      <div className={styles.album} title={track.album}>
        {track.album}
      </div>

      <div className={styles.actions}>
        <button
          type="button"
          className={`${styles.downloadBtn} ${isCached ? styles.downloadedBtn : ''}`}
          disabled={isDownloading}
          title={
            isDownloading
              ? 'Đang tải về ổ cứng...'
              : isCached
                ? 'Đã tải Offline · Bấm để xóa khỏi ổ cứng'
                : 'Tải về ổ cứng nghe Offline'
          }
          aria-label={isCached ? 'Xóa bài hát đã tải' : 'Tải bài hát'}
          onClick={(e) => {
            e.stopPropagation();
            if (isCached) {
              onDeleteDownload?.(track);
            } else {
              onDownload(track);
            }
          }}
        >
          {isDownloading ? (
            <LoaderCircle size={16} className={styles.spinning} />
          ) : isCached ? (
            <Trash2 size={15} />
          ) : (
            <Download size={16} />
          )}
        </button>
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
