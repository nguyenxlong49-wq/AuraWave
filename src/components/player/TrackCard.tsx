import React from 'react';
import { Play, Pause } from 'lucide-react';
import { Track } from '../../types/music';
import { prewarmTracks } from '../../lib/api';
import styles from './TrackCard.module.css';

interface TrackCardProps {
  track: Track;
  isCurrent: boolean;
  isPlaying: boolean;
  onPlay: (track: Track) => void;
}

export const TrackCard: React.FC<TrackCardProps> = ({
  track,
  isCurrent,
  isPlaying,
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
        if (e.key === 'Enter' || e.key === ' ') onPlay(track);
      }}
    >
      <div className={styles.coverWrap}>
        <img
          src={track.coverUrl}
          alt={track.title}
          className={styles.cover}
          loading="lazy"
        />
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
