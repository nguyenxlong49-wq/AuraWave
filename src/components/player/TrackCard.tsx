import React from 'react';
import { Play, Pause, Download, Trash2, LoaderCircle, BadgeCheck } from 'lucide-react';
import { Track } from '../../types/music';
import { prewarmTracks } from '../../lib/api';
import styles from './TrackCard.module.css';

interface TrackCardProps {
  track: Track;
  isCurrent: boolean;
  isPlaying: boolean;
  isCached: boolean;
  isDownloading: boolean;
  onDownload: (track: Track) => void;
  onDeleteDownload?: (track: Track) => void;
  onPlay: (track: Track) => void;
}

export const TrackCard: React.FC<TrackCardProps> = ({
  track,
  isCurrent,
  isPlaying,
  isCached,
  isDownloading,
  onDownload,
  onDeleteDownload,
  onPlay,
}) => {
  return (
    <div
      role="button"
      tabIndex={0}
      className={styles.card}
      onMouseEnter={() => prewarmTracks(track)}
      onClick={() => onPlay(track)}
      onKeyDown={(e) => {
        if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) {
          e.preventDefault();
          onPlay(track);
        }
      }}
    >
      <div className={styles.coverWrap}>
        <img
          src={track.coverUrl}
          alt={track.title}
          className={styles.cover}
          loading="lazy"
        />
        <button
          type="button"
          className={`${styles.downloadFab} ${isCached ? styles.downloadFabCached : ''}`}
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
          {isDownloading ? <LoaderCircle size={16} className="aw-spin" /> : isCached ? <Trash2 size={15} /> : <Download size={16} />}
        </button>
        <span
          className={`${styles.playFab} ${
            isCurrent && isPlaying ? styles.playFabVisible : ''
          }`}
        >
          {isCurrent && isPlaying ? (
            <Pause size={20} fill="currentColor" />
          ) : (
            <Play size={20} fill="currentColor" style={{ marginLeft: 2 }} />
          )}
        </span>
      </div>
      <div
        className={`${styles.title} ${isCurrent ? styles.activeTitle : ''}`}
        title={track.title}
      >
        {track.title}
      </div>
      <div className={styles.artist} title={track.artist} style={{ display: 'flex', alignItems: 'center', gap: 4 }}>
        <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{track.artist}</span>
        {track.verified && (
          <span
            title="Nghệ sĩ / Công ty chủ quản đã xác minh (Tích xanh)"
            style={{ display: 'inline-flex', alignItems: 'center', color: '#38bdf8', flexShrink: 0 }}
          >
            <BadgeCheck size={13} />
          </span>
        )}
      </div>
      {track.reason && (
        <div className={styles.reasonTag} title={track.reason}>
          ✦ {track.reason}
        </div>
      )}
    </div>
  );
};
