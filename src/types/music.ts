export interface Track {
  id: string;
  videoId: string;
  title: string;
  artist: string;
  album: string;
  durationSec: number;
  durationText: string;
  coverUrl: string;
  cached?: boolean;
  source?: 'ytmusic' | 'jamendo' | 'curated' | 'spotify';
  reason?: string;
  verified?: boolean;
  chartRank?: number;
  rankChange?: string;
  dailyStreams?: number;
  weeklyStreams?: number;
  totalStreams?: number;
  spotifyTrackId?: string;
}

export interface SmartPlaylist {
  id: string;
  title: string;
  subtitle: string;
  badge: string;
  gradient: [string, string];
  tracks: Track[];
}

export interface RecommendationsResponse {
  topArtists: string[];
  seedTitles: string[];
  tracks: Track[];
  smartPlaylists?: SmartPlaylist[];
}

export interface LyricLine {
  timeSec: number;
  text: string;
}

export interface LyricsResponse {
  synced: boolean;
  plainText: string | null;
  lines: LyricLine[];
  source: string;
  matchedTitle?: string;
}

export interface HomeSection {
  id: string;
  title: string;
  subtitle?: string;
  tracks: Track[];
}

export type CollectionIcon = 'heart' | 'download' | 'clock' | 'wave';

export interface CollectionMeta {
  id: string;
  title: string;
  kindLabel: string;
  description: string;
  gradient: [string, string];
  icon: CollectionIcon;
  query?: string;
}

export type View =
  | { kind: 'home' }
  | { kind: 'search' }
  | { kind: 'collection'; id: string };

export type RepeatMode = 'off' | 'all' | 'one';
export type RightPanelMode = 'nowplaying' | 'queue' | null;

declare global {
  interface Window {
    aurawaveDesktop?: {
      isElectron: boolean;
      platform: string;
      getAuthToken?: () => string;
      minimize: () => Promise<void>;
      toggleMaximize: () => Promise<boolean>;
      close: () => Promise<void>;
      isMaximized: () => Promise<boolean>;
      onMaximizedChange: (cb: (maximized: boolean) => void) => () => void;
    };
    __awDebug?: Record<string, (...args: any[]) => void>;
  }
}
