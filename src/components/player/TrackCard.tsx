import React from 'react';
import { Play, Pause, Download, Check, LoaderCircle } from 'lucide-react';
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
  onPlay: (track: Track) => void;
}

export const TrackCard: React.FC<TrackCardProps> = ({
  track,
  isCurrent,
  isPlaying,
  isCached,
  isDownloading,
  onDownload,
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
          className={styles.downloadFab}
          disabled={isCached || isDownloading}
          title={isCached ? 'Đã tải Offline' : isDownloading ? 'Đang tải' : 'Tải để nghe Offline'}
          aria-label={isCached ? 'Đã tải Offline' : 'Tải bài hát'}
          onClick={(e) => {
            e.stopPropagation();
            onDownload(track);
          }}
        >
          {isDownloading ? <LoaderCircle size={18} className="aw-spin" /> : isCached ? <Check size={18} /> : <Download size={18} />}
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
      <div className={styles.artist} title={track.artist}>
        {track.artist}
      </div>
      {track.reason && (
        <div className={styles.reasonTag} title={track.reason}>
          ✦ {track.reason}
        </div>
      )}
    </div>
  );
};
