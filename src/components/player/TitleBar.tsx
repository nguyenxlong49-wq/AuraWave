import React, { useEffect, useState } from 'react';
import {
  ChevronLeft,
  ChevronRight,
  Home,
  Mic2,
  Minus,
  Square,
  Copy,
  X,
  AudioWaveform,
} from 'lucide-react';
import { SearchInput } from '../ui/SearchInput';
import { Track } from '../../types/music';
import styles from './TitleBar.module.css';

interface TitleBarProps {
  isHome: boolean;
  canGoBack: boolean;
  canGoForward: boolean;
  onBack: () => void;
  onForward: () => void;
  onGoHome: () => void;
  searchQuery: string;
  onSearchChange: (val: string) => void;
  onSearchSubmit: (val: string) => void;
  searchLoading: boolean;
  onPlayTrack: (track: Track, context?: Track[]) => void;
  currentTrack: Track | null;
  isPlaying: boolean;
  localTracksPool: Track[];
  apiBase: string;
  immersiveLyrics: boolean;
  onToggleImmersiveLyrics: () => void;
}

const TitleBarComponent: React.FC<TitleBarProps> = ({
  isHome,
  canGoBack,
  canGoForward,
  onBack,
  onForward,
  onGoHome,
  searchQuery,
  onSearchChange,
  onSearchSubmit,
  searchLoading,
  onPlayTrack,
  currentTrack,
  isPlaying,
  localTracksPool,
  apiBase,
  immersiveLyrics,
  onToggleImmersiveLyrics,
}) => {
  const [maximized, setMaximized] = useState(false);
  const desktop =
    typeof window !== 'undefined' ? window.aurawaveDesktop : undefined;

  useEffect(() => {
    if (!desktop) return;
    desktop.isMaximized().then(setMaximized).catch(() => {});
    return desktop.onMaximizedChange(setMaximized);
  }, [desktop]);

  return (
    <header className={styles.titlebar}>
      <div className={styles.left}>
        <div className={styles.brand}>
          <span className={styles.logoCircle}>
            <AudioWaveform size={18} strokeWidth={2.5} />
          </span>
          <span className={styles.brandName}>AuraWave</span>
        </div>

        <div className={styles.navGroup}>
          <button
            type="button"
            className={styles.historyBtn}
            disabled={!canGoBack}
            onClick={onBack}
            title="Quay lại"
          >
            <ChevronLeft size={18} />
          </button>
          <button
            type="button"
            className={styles.historyBtn}
            disabled={!canGoForward}
            onClick={onForward}
            title="Tiến tới"
          >
            <ChevronRight size={18} />
          </button>
        </div>
      </div>

      <div className={styles.center}>
        <button
          type="button"
          className={`${styles.homeBtn} ${isHome ? styles.homeBtnActive : ''}`}
          onClick={onGoHome}
          title="Trang chủ"
        >
          <Home size={22} strokeWidth={isHome ? 2.6 : 2} />
        </button>

        <SearchInput
          value={searchQuery}
          onChange={onSearchChange}
          onSubmit={onSearchSubmit}
          onPlayTrack={onPlayTrack}
          currentTrack={currentTrack}
          isPlaying={isPlaying}
          localTracksPool={localTracksPool}
          apiBase={apiBase}
          loading={searchLoading}
          placeholder="Bạn muốn nghe bài hát hay nghệ sĩ nào?"
        />
      </div>

      <div className={styles.right}>
        <button
          type="button"
          className={`${styles.singPill} ${
            immersiveLyrics ? styles.singPillActive : ''
          }`}
          onClick={onToggleImmersiveLyrics}
          title="Chế độ lời nhạc toàn màn hình kiểu Apple Music"
        >
          <Mic2 size={14} />
          <span>Apple Lyrics</span>
        </button>

        <div className={styles.winControls}>
          <button
            type="button"
            className={styles.winBtn}
            title="Thu nhỏ"
            onClick={() => desktop?.minimize()}
          >
            <Minus size={15} />
          </button>
          <button
            type="button"
            className={styles.winBtn}
            title={maximized ? 'Thu vừa cửa sổ' : 'Phóng to'}
            onClick={() => desktop?.toggleMaximize()}
          >
            {maximized ? <Copy size={13} /> : <Square size={13} />}
          </button>
          <button
            type="button"
            className={`${styles.winBtn} ${styles.winClose}`}
            title="Đóng"
            onClick={() => {
              if (desktop) desktop.close();
              else window.close();
            }}
          >
            <X size={16} />
          </button>
        </div>
      </div>
    </header>
  );
};

export const TitleBar = React.memo(TitleBarComponent);
