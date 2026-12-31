import React from 'react';
import {
  Play,
  Pause,
  SkipBack,
  SkipForward,
  Shuffle,
  Repeat,
  Repeat1,
  Volume2,
  Volume1,
  VolumeX,
  Mic2,
  ListMusic,
  SquarePlay,
  Check,
  PlusCircle,
  Loader2,
  BadgeCheck,
} from 'lucide-react';
import { RepeatMode, RightPanelMode, Track } from '../../types/music';
import { formatTime } from '../../lib/api';
import { getPlaybackTime } from '../../lib/playbackClock';
import { usePlaybackProgress } from '../../hooks/usePlaybackClock';
import styles from './PlayerBar.module.css';

interface PlayerBarProps {
  currentTrack: Track | null;
  isPlaying: boolean;
  isBuffering: boolean;
  duration: number;
  volume: number;
  isMuted: boolean;
  shuffle: boolean;
  repeatMode: RepeatMode;
  isLiked: boolean;
  rightPanelMode: RightPanelMode;
  immersiveLyrics: boolean;
  onTogglePlay: () => void;
  onPrev: () => void;
  onNext: () => void;
  onSeek: (sec: number) => void;
  onVolumeChange: (vol: number) => void;
  onToggleMute: () => void;
  onToggleShuffle: () => void;
  onCycleRepeat: () => void;
  onToggleLike: () => void;
  onToggleRightMode: (mode: Exclude<RightPanelMode, null>) => void;
  onToggleImmersiveLyrics: () => void;
}

const PlayerBarComponent: React.FC<PlayerBarProps> = ({
  currentTrack,
  isPlaying,
  isBuffering,
  duration,
  volume,
  isMuted,
  shuffle,
  repeatMode,
  isLiked,
  rightPanelMode,
  immersiveLyrics,
  onTogglePlay,
  onPrev,
  onNext,
  onSeek,
  onVolumeChange,
  onToggleMute,
  onToggleShuffle,
  onCycleRepeat,
  onToggleLike,
  onToggleRightMode,
  onToggleImmersiveLyrics,
}) => {
  const effectiveDuration =
    duration > 0 ? duration : currentTrack?.durationSec || 0;
  const volPct = (isMuted ? 0 : volume) * 100;
  const { currentLabelRef, rangeRef } = usePlaybackProgress(effectiveDuration);

  return (
    <footer className={styles.playerBar}>
      <div className={styles.left}>
        {currentTrack ? (
          <>
            <button
              type="button"
              className={styles.trackTrigger}
              onClick={onToggleImmersiveLyrics}
              title="Bấm để mở lời bài hát Karaoke"
            >
              <img
                src={currentTrack.coverUrl}
                alt={currentTrack.title}
                className={styles.cover}
              />
              <div className={styles.meta}>
                <span className={styles.title} title={currentTrack.title}>
                  {currentTrack.title}
                </span>
                <span className={styles.artist} title={currentTrack.artist} style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                  <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{currentTrack.artist}</span>
                  {currentTrack.verified && (
                    <BadgeCheck size={13} style={{ color: '#38bdf8', flexShrink: 0 }} />
                  )}
                </span>
              </div>
            </button>
            <button
              type="button"
              className="aw-icon-btn"
              onClick={onToggleLike}
              title={isLiked ? 'Đã lưu trong Yêu thích' : 'Lưu vào Yêu thích'}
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
                <PlusCircle size={18} />
              )}
            </button>
          </>
        ) : (
          <div className={styles.meta}>
            <span className={styles.title}>Chưa phát bài hát</span>
            <span className={styles.artist}>Chọn bài bất kỳ để nghe trọn bài</span>
          </div>
        )}
      </div>

      <div className={styles.center}>
        <div className={styles.controls}>
          <button
            type="button"
            className={`aw-icon-btn ${shuffle ? 'aw-icon-btn--active' : ''}`}
            onClick={onToggleShuffle}
            title="Trộn bài"
          >
            <Shuffle size={16} />
          </button>

          <button
            type="button"
            className="aw-icon-btn"
            onClick={onPrev}
            title="Bài trước"
          >
            <SkipBack size={18} fill="currentColor" />
          </button>

          <button
            type="button"
            className={styles.playCircle}
            onClick={onTogglePlay}
            title={isPlaying ? 'Tạm dừng' : 'Phát'}
          >
            {isBuffering ? (
              <Loader2 size={17} className="aw-spin" />
            ) : isPlaying ? (
              <Pause size={17} fill="currentColor" />
            ) : (
              <Play size={17} fill="currentColor" style={{ marginLeft: 2 }} />
            )}
          </button>

          <button
            type="button"
            className="aw-icon-btn"
            onClick={onNext}
            title="Bài tiếp theo"
          >
            <SkipForward size={18} fill="currentColor" />
          </button>

          <button
            type="button"
            className={`aw-icon-btn ${
              repeatMode !== 'off' ? 'aw-icon-btn--active' : ''
            }`}
            onClick={onCycleRepeat}
            title="Lặp lại"
          >
            {repeatMode === 'one' ? <Repeat1 size={16} /> : <Repeat size={16} />}
          </button>
        </div>

        <div className={styles.timeline}>
          <span ref={currentLabelRef} className={styles.timeText}>
            {formatTime(getPlaybackTime())}
          </span>
          <input
            ref={rangeRef}
            type="range"
            min={0}
            max={effectiveDuration || 100}
            step={0.5}
            defaultValue={0}
            aria-label="Tiến độ phát"
            onChange={(e) => onSeek(Number(e.target.value))}
            className="aw-range"
          />
          <span className={styles.timeText}>{formatTime(effectiveDuration)}</span>
        </div>
      </div>

      <div className={styles.right}>
        <button
          type="button"
          className={`aw-icon-btn ${
            rightPanelMode === 'nowplaying' ? 'aw-icon-btn--active' : ''
          }`}
          onClick={() => onToggleRightMode('nowplaying')}
          title="Chế độ xem Đang phát"
        >
          <SquarePlay size={17} />
        </button>

        <button
          type="button"
          className={`aw-icon-btn ${
            immersiveLyrics ? 'aw-icon-btn--active' : ''
          }`}
          onClick={onToggleImmersiveLyrics}
          title="Lời bài hát toàn màn hình (Apple Music)"
        >
          <Mic2 size={17} />
        </button>

        <button
          type="button"
          className={`aw-icon-btn ${
            rightPanelMode === 'queue' ? 'aw-icon-btn--active' : ''
          }`}
          onClick={() => onToggleRightMode('queue')}
          title="Danh sách chờ"
        >
          <ListMusic size={17} />
        </button>

        <button
          type="button"
          className="aw-icon-btn"
          onClick={onToggleMute}
          title={isMuted ? 'Bật tiếng' : 'Tắt tiếng'}
        >
          {isMuted || volume === 0 ? (
            <VolumeX size={17} />
          ) : volume < 0.5 ? (
            <Volume1 size={17} />
          ) : (
            <Volume2 size={17} />
          )}
        </button>

        <div className={styles.volSlider}>
          <input
            type="range"
            min={0}
            max={1}
            step={0.01}
            value={isMuted ? 0 : volume}
            onChange={(e) => onVolumeChange(Number(e.target.value))}
            className="aw-range"
            style={{ ['--pct' as any]: `${volPct}%` }}
          />
        </div>
      </div>
    </footer>
  );
};

export const PlayerBar = React.memo(PlayerBarComponent);
