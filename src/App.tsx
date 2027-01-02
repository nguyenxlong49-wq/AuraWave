import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Play,
  Pause,
  Shuffle,
  Clock3,
  Sparkles,
  RefreshCw,
  Radio,
  BadgeCheck,
  ChevronLeft,
  ChevronRight,
} from 'lucide-react';
import {
  CollectionMeta,
  HomeSection,
  LyricsResponse,
  RecommendationsResponse,
  RepeatMode,
  RightPanelMode,
  Track,
  View,
} from './types/music';
import {
  API_BASE,
  apiFetch,
  consumeAndScrubLegacyLocalStorage,
  diagnoseStreamFailure,
  fetchVaultState,
  getSessionToken,
  greeting,
  prewarmTracks,
  saveVaultState,
  sendTasteEvent,
  streamUrl,
  totalDurationLabel,
} from './lib/api';
import {
  AreRecommendedArtistDto,
  emitAreEvent,
  fetchAreForYou,
  fetchAreSeededTracks,
  fetchAreSurfaceTracks,
} from './lib/areApi';
import {
  fetchTrackLyrics,
  getCachedTrackLyrics,
  prefetchTrackLyrics,
} from './lib/lyricsClient';
import {
  buildShuffledIds,
  navBack,
  navForward,
  navPush,
  NavState,
  shouldIgnoreSpacebarTarget,
  stepQueueNext,
  stepQueuePrev,
} from './lib/queue';
import {
  resetPlaybackTime,
  setPlaybackTime,
} from './lib/playbackClock';
import { useDominantColor } from './hooks/useDominantColor';
import { TitleBar } from './components/player/TitleBar';
import { Sidebar } from './components/player/Sidebar';
import { TrackCard } from './components/player/TrackCard';
import { TrackRow } from './components/player/TrackRow';
import { LyricsPanel } from './components/player/LyricsPanel';
import { ImmersiveLyrics } from './components/player/ImmersiveLyrics';
import { LaunchIntro } from './components/player/LaunchIntro';
import { PlayerBar } from './components/player/PlayerBar';
import { CoverTile } from './components/ui/CoverTile';
import styles from './App.module.css';

const LEGACY_FAVORITES_KEY = 'aurawave_favorites_v1';
const LEGACY_RECENT_TRACKS_KEY = 'aurawave_recent_tracks_v1';
const LEGACY_LYRIC_OFFSETS_KEY = 'aurawave_lyric_offsets_v1';

const COLLECTIONS: CollectionMeta[] = [
  {
    id: 'charts',
    title: 'Bảng xếp hạng',
    kindLabel: 'Xếp hạng lượt nghe',
    description:
      '100 ca khúc có lượt nghe cao nhất mỗi ngày — cập nhật liên tục.',
    gradient: ['#10b981', '#0f4c81'],
    icon: 'wave',
    query: 'charts',
  },
  {
    id: 'for-you',
    title: 'Đài Phát Hợp Gu',
    kindLabel: 'Dành riêng cho bạn',
    description: 'Tự động học từ lịch sử nghe & bài hát yêu thích của bạn bằng thuật toán Rust.',
    gradient: ['#1db954', '#0f4c81'],
    icon: 'wave',
  },
  {
    id: 'liked',
    title: 'Bài hát đã thích',
    kindLabel: 'Danh sách phát',
    description: 'Những ca khúc bạn đã lưu lại để nghe trọn đời.',
    gradient: ['#450af5', '#8e8ee5'],
    icon: 'heart',
  },
  {
    id: 'offline',
    title: 'Đã tải Offline',
    kindLabel: 'Bộ nhớ cục bộ',
    description: 'Tự động lưu trên ổ cứng Windows — phát tức thì 0ms không cần mạng.',
    gradient: ['#006450', '#1ed760'],
    icon: 'download',
  },
  {
    id: 'recent',
    title: 'Nghe gần đây',
    kindLabel: 'Lịch sử phát',
    description: 'Các bài hát bạn vừa thưởng thức trên AuraWave.',
    gradient: ['#1e3264', '#509bf5'],
    icon: 'clock',
  },
  {
    id: 'vpop-select',
    title: 'V-Pop Hits Tuyển Chọn',
    kindLabel: 'Tuyển tập',
    description: 'Sơn Tùng M-TP, HIEUTHUHAI, Wren Evans và những bản hit Việt đỉnh nhất.',
    gradient: ['#e8115b', '#ff7b29'],
    icon: 'wave',
    query: 'V-Pop hits mới nhất',
  },
  {
    id: 'indie-vn',
    title: 'Indie Việt Đêm Khuya',
    kindLabel: 'Tuyển tập',
    description: 'Vũ., Ngọt, Cá Hồi Hoang và những giai điệu tự sự nhẹ nhàng.',
    gradient: ['#148a08', '#0d73ec'],
    icon: 'wave',
    query: 'Nhạc Indie Việt chill',
  },
  {
    id: 'usuk-pop',
    title: 'US-UK Pop Anthems',
    kindLabel: 'Tuyển tập',
    description: 'The Weeknd, Billie Eilish, Taylor Swift, Bruno Mars.',
    gradient: ['#8d67ab', '#e8115b'],
    icon: 'wave',
    query: 'Top global pop hits',
  },
  {
    id: 'lofi-focus',
    title: 'Lofi Chill & Coding',
    kindLabel: 'Tuyển tập',
    description: 'Nhịp beat êm dịu giúp tập trung học tập và làm việc.',
    gradient: ['#27856a', '#1e3264'],
    icon: 'wave',
    query: 'Lofi hip hop chill beats',
  },
];

const BROWSE_CATEGORIES = [
  { title: 'Nhạc Trẻ V-Pop', query: 'nhạc trẻ V-Pop hot', bg: '#e8115b' },
  { title: 'Hip-Hop & Rap Việt', query: 'Rap Việt hot hits', bg: '#dc148c' },
  { title: 'Pop Quốc Tế', query: 'Global Pop Hits', bg: '#148a08' },
  { title: 'K-Pop Thịnh Hành', query: 'K-Pop trending hits', bg: '#8d67ab' },
  { title: 'Indie & Acoustic', query: 'Acoustic Indie Việt', bg: '#e13300' },
  { title: 'Remix & Vinahouse', query: 'Nhạc trẻ Remix hot', bg: '#1e3264' },
  { title: 'R&B Chill', query: 'R&B chill songs', bg: '#7358ff' },
  { title: 'Lofi Làm Việc', query: 'Lofi chill study beats', bg: '#006450' },
];

function hexToRgbTuple(hex: string): string {
  const c = hex.replace('#', '');
  const r = parseInt(c.slice(0, 2), 16);
  const g = parseInt(c.slice(2, 4), 16);
  const b = parseInt(c.slice(4, 6), 16);
  return `${r}, ${g}, ${b}`;
}

function hydrateTrackCovers(tracks: Track[]): Track[] {
  const tok = getSessionToken();
  return tracks.map((t) => {
    if (t.coverUrl && t.coverUrl.startsWith('/api/chart-cover/')) {
      const sep = t.coverUrl.includes('?') ? '&' : '?';
      const authSuffix = tok ? `${sep}awt=${encodeURIComponent(tok)}` : '';
      return { ...t, coverUrl: `${API_BASE}${t.coverUrl}${authSuffix}` };
    }
    return t;
  });
}

const CAROUSEL_INITIAL_ITEMS = 16;
const CAROUSEL_CHUNK_STEP = 24;

const HorizontalCarouselComponent: React.FC<{
  children: React.ReactNode;
  ariaLabel?: string;
}> = ({ children, ariaLabel }) => {
  const trackRef = useRef<HTMLDivElement | null>(null);
  const scrollRafRef = useRef<number | null>(null);
  const allItems = useMemo(() => React.Children.toArray(children), [children]);
  const [visibleCap, setVisibleCap] = useState(CAROUSEL_INITIAL_ITEMS);
  const [canLeft, setCanLeft] = useState(false);
  const [canRight, setCanRight] = useState(true);

  useEffect(() => {
    setVisibleCap((prev) =>
      allItems.length <= CAROUSEL_INITIAL_ITEMS
        ? allItems.length
        : Math.max(CAROUSEL_INITIAL_ITEMS, Math.min(prev, allItems.length))
    );
  }, [allItems.length]);

  const syncEdges = useCallback(() => {
    const el = trackRef.current;
    if (!el) return;
    const sl = el.scrollLeft;
    const cw = el.clientWidth;
    const sw = el.scrollWidth;
    setCanLeft(sl > 6);
    setCanRight(sl + cw < sw - 6 || visibleCap < allItems.length);
    if (visibleCap < allItems.length && sl + cw * 1.85 >= sw) {
      setVisibleCap((prev) => Math.min(allItems.length, prev + CAROUSEL_CHUNK_STEP));
    }
  }, [allItems.length, visibleCap]);

  const handleScroll = useCallback(() => {
    if (scrollRafRef.current !== null) return;
    scrollRafRef.current = window.requestAnimationFrame(() => {
      scrollRafRef.current = null;
      syncEdges();
    });
  }, [syncEdges]);

  useEffect(() => {
    syncEdges();
    const t = window.setTimeout(syncEdges, 120);
    window.addEventListener('resize', syncEdges);
    return () => {
      window.clearTimeout(t);
      if (scrollRafRef.current !== null) {
        window.cancelAnimationFrame(scrollRafRef.current);
        scrollRafRef.current = null;
      }
      window.removeEventListener('resize', syncEdges);
    };
  }, [allItems.length, visibleCap, syncEdges]);

  const slideBy = (dir: -1 | 1) => {
    const el = trackRef.current;
    if (!el) return;
    if (dir > 0 && visibleCap < allItems.length) {
      setVisibleCap((prev) => Math.min(allItems.length, prev + CAROUSEL_CHUNK_STEP));
    }
    const step = Math.max(360, Math.round(el.clientWidth * 0.72));
    el.scrollBy({ left: dir * step, behavior: 'smooth' });
  };

  const renderedItems = useMemo(
    () =>
      allItems.length > visibleCap ? allItems.slice(0, visibleCap) : allItems,
    [allItems, visibleCap]
  );

  return (
    <div className={styles.carouselOuter} aria-label={ariaLabel}>
      <div className={styles.carouselControlsRow}>
        <button
          type="button"
          className={styles.carouselArrowBtn}
          disabled={!canLeft}
          onClick={() => slideBy(-1)}
          aria-label="Trượt sang trái"
          title="Trượt sang trái"
        >
          <ChevronLeft size={16} />
        </button>
        <button
          type="button"
          className={styles.carouselArrowBtn}
          disabled={!canRight}
          onClick={() => slideBy(1)}
          aria-label="Trượt sang phải"
          title="Trượt sang phải"
        >
          <ChevronRight size={16} />
        </button>
      </div>
      <div
        ref={trackRef}
        className={styles.carouselTrack}
        onScroll={handleScroll}
      >
        {renderedItems}
      </div>
    </div>
  );
};

const HorizontalCarousel = React.memo(HorizontalCarouselComponent);

export const App: React.FC = () => {
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const scrollAreaRef = useRef<HTMLDivElement | null>(null);
  const searchSeqRef = useRef(0);
  const playSeqRef = useRef(0);
  const progress50SeqRef = useRef(0);
  const retryTimerRef = useRef<number | null>(null);

  // Atomic navigation history state (eliminates stale closure bugs on rapid clicks)
  const [nav, setNav] = useState<NavState>({
    stack: [{ kind: 'home' }],
    index: 0,
  });
  const activeView = nav.stack[nav.index] || { kind: 'home' };

  useEffect(() => {
    scrollAreaRef.current?.scrollTo({ top: 0 });
  }, [nav.index, activeView.kind]);

  useEffect(() => {
    return () => {
      if (retryTimerRef.current !== null) {
        window.clearTimeout(retryTimerRef.current);
      }
    };
  }, []);

  const navigateTo = useCallback((next: View) => {
    setNav((prev) => navPush(prev, next));
  }, []);

  const [homeFilter, setHomeFilter] = useState<'all' | 'vn' | 'intl'>('all');
  const [chartRegion, setChartRegion] = useState<'vn' | 'global'>('vn');
  const [homeSections, setHomeSections] = useState<HomeSection[]>([]);
  const [homeLoading, setHomeLoading] = useState(true);

  const [searchQuery, setSearchQuery] = useState('');
  const [searchLoading, setSearchLoading] = useState(false);
  const [searchResults, setSearchResults] = useState<Track[]>([]);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [toastMsg, setToastMsg] = useState<string | null>(null);

  const [cachedTracks, setCachedTracks] = useState<Track[]>([]);
  const [cachedIds, setCachedIds] = useState<Set<string>>(new Set());
  const [playlistCache, setPlaylistCache] = useState<Record<string, Track[]>>({});
  const [playlistLoadingId, setPlaylistLoadingId] = useState<string | null>(null);
  const [downloadingIds, setDownloadingIds] = useState<Set<string>>(new Set());

  const [favorites, setFavorites] = useState<Track[]>([]);
  const [recentTracks, setRecentTracks] = useState<Track[]>([]);
  const [vaultReady, setVaultReady] = useState(false);
  const [recommendations, setRecommendations] =
    useState<RecommendationsResponse>({
      topArtists: [],
      seedTitles: [],
      tracks: [],
      smartPlaylists: [],
    });
  const [recsLoading, setRecsLoading] = useState(false);
  const [areForYouTracks, setAreForYouTracks] = useState<Track[]>([]);
  const [areDailyMixTracks, setAreDailyMixTracks] = useState<Track[]>([]);
  const [areDiscoverTracks, setAreDiscoverTracks] = useState<Track[]>([]);
  const [areBecauseShelf, setAreBecauseShelf] = useState<{
    seedTitle: string;
    seedArtist: string;
    tracks: Track[];
  } | null>(null);
  const [areArtists, setAreArtists] = useState<AreRecommendedArtistDto[]>([]);
  const [areSimilarShelf, setAreSimilarShelf] = useState<{
    seedTitle: string;
    tracks: Track[];
  } | null>(null);
  const [areLoading, setAreLoading] = useState(false);
  const [areSimilarLoading, setAreSimilarLoading] = useState(false);
  const [areError, setAreError] = useState<string | null>(null);
  const [radioLoading, setRadioLoading] = useState(false);

  const [queue, setQueue] = useState<Track[]>([]);
  const [shuffledIds, setShuffledIds] = useState<string[]>([]);
  const [playingCollectionId, setPlayingCollectionId] = useState<string | null>(
    null
  );
  const [currentTrack, setCurrentTrack] = useState<Track | null>(null);
  const [isPlaying, setIsPlaying] = useState(false);
  const [isBuffering, setIsBuffering] = useState(false);
  const [duration, setDuration] = useState(0);
  const [volume, setVolume] = useState(0.85);
  const [isMuted, setIsMuted] = useState(false);
  const [shuffle, setShuffle] = useState(false);
  const [repeatMode, setRepeatMode] = useState<RepeatMode>('off');

  // Latest-value refs keep playTrack stable for memoized lists/cards without stale closures
  const currentTrackRef = useRef<Track | null>(null);
  const shuffleRef = useRef(false);
  useEffect(() => {
    currentTrackRef.current = currentTrack;
  }, [currentTrack]);
  useEffect(() => {
    shuffleRef.current = shuffle;
  }, [shuffle]);

  const [rightPanelMode, setRightPanelMode] =
    useState<RightPanelMode>('nowplaying');
  const [immersiveLyrics, setImmersiveLyrics] = useState(false);
  const [lyrics, setLyrics] = useState<LyricsResponse | null>(null);
  const [lyricsLoading, setLyricsLoading] = useState(false);

  const dynRgb = useDominantColor(currentTrack?.coverUrl);

  const favoriteIds = useMemo(
    () => new Set(favorites.map((t) => t.videoId)),
    [favorites]
  );

  useEffect(() => {
    if (!vaultReady) return;
    saveVaultState({ favorites });
  }, [favorites, vaultReady]);

  useEffect(() => {
    if (!vaultReady) return;
    saveVaultState({ recentTracks });
  }, [recentTracks, vaultReady]);

  const refreshAreSurfaces = useCallback(async (force = false) => {
    setAreLoading(true);
    setAreError(null);
    try {
      const [fyRes, dmRes, discRes] = await Promise.allSettled([
        fetchAreForYou(100, force),
        fetchAreSurfaceTracks('daily-mix', 35, force),
        fetchAreSurfaceTracks('discover', 35, force),
      ]);
      if (fyRes.status === 'fulfilled') {
        setAreForYouTracks(fyRes.value.tracks);
        setAreBecauseShelf(fyRes.value.becauseYouListened);
        setAreArtists(fyRes.value.recommendedArtists);
      } else {
        setAreError('Chưa thể đồng bộ đề xuất cá nhân hóa ARE. Bạn có thể bấm Thử lại.');
      }
      if (dmRes.status === 'fulfilled') {
        setAreDailyMixTracks(dmRes.value);
      }
      if (discRes.status === 'fulfilled') {
        setAreDiscoverTracks(discRes.value);
      }
    } catch {
      setAreError('Chưa thể tải đề xuất ARE lúc này.');
    } finally {
      setAreLoading(false);
    }
  }, []);

  const refreshRecommendations = useCallback(async () => {
    setRecsLoading(true);
    refreshAreSurfaces(true);
    try {
      const hour = new Date().getHours();
      const res = await apiFetch(`/api/recommendations?hour=${hour}`);
      if (!res.ok) return;
      const data = (await res.json()) as RecommendationsResponse;
      if (data && Array.isArray(data.tracks)) {
        setRecommendations({
          ...data,
          smartPlaylists: Array.isArray(data.smartPlaylists)
            ? data.smartPlaylists
            : [],
        });
      }
    } catch {
      // ignore
    } finally {
      setRecsLoading(false);
    }
  }, [refreshAreSurfaces]);

  const showToast = useCallback((msg: string) => {
    setToastMsg(msg);
    window.setTimeout(() => {
      setToastMsg((cur) => (cur === msg ? null : cur));
    }, 2200);
  }, []);

  const refreshCacheList = useCallback(async () => {
    try {
      const res = await apiFetch('/api/cache');
      if (!res.ok) return;
      const data = await res.json();
      if (Array.isArray(data.tracks)) {
        setCachedTracks(data.tracks);
        setCachedIds(new Set(data.tracks.map((t: Track) => t.videoId)));
      }
    } catch {
      // ignore
    }
  }, []);

  const handleDownload = useCallback(async (track: Track) => {
    setDownloadingIds((prev) => new Set(prev).add(track.videoId));
    showToast('Đang tải ' + track.title);
    try {
      const res = await apiFetch('/api/download', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(track),
      });
      if (!res.ok) throw new Error('Download failed');
      await refreshCacheList();
      showToast('Đã tải về ổ cứng (Music\\AuraWave) để nghe Offline');
    } catch {
      showToast('Không tải được bài hát. Vui lòng thử lại.');
    } finally {
      setDownloadingIds((prev) => {
        const next = new Set(prev);
        next.delete(track.videoId);
        return next;
      });
    }
  }, [refreshCacheList, showToast]);

  const handleDeleteDownload = useCallback(async (track: Track) => {
    try {
      const res = await apiFetch(`/api/cache/${encodeURIComponent(track.videoId)}`, {
        method: 'DELETE',
      });
      if (!res.ok) throw new Error('Delete failed');
      await refreshCacheList();
      showToast('Đã xóa bài hát đã tải khỏi ổ cứng');
    } catch {
      showToast('Không thể xóa bài hát lúc này.');
    }
  }, [refreshCacheList, showToast]);

  // Load multi-shelf Home + encrypted MongoDB Vault state
  useEffect(() => {
    let cancelled = false;
    const init = async () => {
      setHomeLoading(true);
      try {
        // Scrub obsolete plaintext localStorage keys & migrate once into encrypted MongoDB vault (MASVS-STORAGE-1)
        consumeAndScrubLegacyLocalStorage(LEGACY_LYRIC_OFFSETS_KEY);
        const legacyFavs =
          consumeAndScrubLegacyLocalStorage<Track[]>(LEGACY_FAVORITES_KEY);
        const legacyRecents =
          consumeAndScrubLegacyLocalStorage<Track[]>(LEGACY_RECENT_TRACKS_KEY);

        const vault = await fetchVaultState();
        const resolvedFavs =
          legacyFavs && legacyFavs.length > 0 && vault.favorites.length === 0
            ? legacyFavs
            : vault.favorites;
        const resolvedRecents =
          legacyRecents &&
          legacyRecents.length > 0 &&
          vault.recentTracks.length === 0
            ? legacyRecents
            : vault.recentTracks;

        if (!cancelled) {
          setFavorites(resolvedFavs);
          setRecentTracks(resolvedRecents);
          setVaultReady(true);
          if (
            (legacyFavs && legacyFavs.length > 0) ||
            (legacyRecents && legacyRecents.length > 0)
          ) {
            saveVaultState({
              favorites: resolvedFavs,
              recentTracks: resolvedRecents,
            });
          }
        }

        // Fast initial starter/discover so player has a track ready within 200ms
        apiFetch('/api/discover')
          .then((r) => (r.ok ? r.json() : null))
          .then((d) => {
            if (!cancelled && Array.isArray(d?.tracks) && d.tracks.length > 0) {
              setCurrentTrack((prev) => prev || d.tracks[0]);
              setQueue((prev) => (prev.length ? prev : d.tracks));
            }
          })
          .catch(() => {});

        // Sync user taste profile & load personalized "Hợp Gu" tracks
        sendTasteEvent({
          eventType: 'sync',
          favorites: resolvedFavs,
          recentTracks: resolvedRecents,
        });
        refreshRecommendations();

        const res = await apiFetch('/api/home');
        if (res.ok) {
          const data = await res.json();
          if (!cancelled && Array.isArray(data.sections)) {
            setHomeSections(data.sections);
            const firstTrack = data.sections[0]?.tracks?.[0];
            if (firstTrack) {
              setCurrentTrack((prev) => prev || firstTrack);
              setQueue((prev) =>
                prev.length ? prev : data.sections[0].tracks
              );
            }
          }
        }
        await refreshCacheList();
      } catch {
        if (!cancelled) {
          setErrorMsg('Đang khởi động Audio Engine nội bộ...');
        }
      } finally {
        if (!cancelled) setHomeLoading(false);
      }
    };
    init();
    return () => {
      cancelled = true;
    };
  }, [refreshCacheList]);

  // Fetch synced karaoke lyrics whenever active track identity changes (0ms client LRU hit + singleflight + abort on rapid skip)
  const activeLyricsVideoId = currentTrack?.videoId ?? '';
  const activeLyricsTitle = currentTrack?.title ?? '';
  const activeLyricsArtist = currentTrack?.artist ?? '';
  const activeLyricsDurSec = currentTrack?.durationSec ?? 0;

  useEffect(() => {
    if (!activeLyricsVideoId && !activeLyricsTitle) return;
    const lookup = {
      videoId: activeLyricsVideoId,
      title: activeLyricsTitle,
      artist: activeLyricsArtist,
      durationSec: activeLyricsDurSec,
    };

    const cachedHit = getCachedTrackLyrics(lookup);
    if (cachedHit) {
      setLyrics(cachedHit);
      setLyricsLoading(false);
      return;
    }

    const controller = new AbortController();
    let cancelled = false;
    setLyricsLoading(true);
    setLyrics(null);

    fetchTrackLyrics(lookup, { signal: controller.signal })
      .then((data) => {
        if (!cancelled && data) setLyrics(data);
      })
      .finally(() => {
        if (!cancelled) setLyricsLoading(false);
      });

    return () => {
      cancelled = true;
      controller.abort();
    };
  }, [
    activeLyricsVideoId,
    activeLyricsTitle,
    activeLyricsArtist,
    activeLyricsDurSec,
  ]);

  // Silently prefetch next queue track's lyrics 1.2s after playback settles for 0ms transition display
  useEffect(() => {
    if (!activeLyricsVideoId || queue.length < 2) return;
    const timer = window.setTimeout(() => {
      const upcoming = stepQueueNext(
        queue,
        activeLyricsVideoId,
        shuffle,
        shuffledIds
      );
      if (upcoming && upcoming.videoId !== activeLyricsVideoId) {
        prefetchTrackLyrics(upcoming);
      }
    }, 1200);
    return () => window.clearTimeout(timer);
  }, [activeLyricsVideoId, queue, shuffle, shuffledIds]);

  // ARE Surface 4: Similar Songs dynamically synced to currentTrack
  useEffect(() => {
    if (!currentTrack?.videoId) return;
    let cancelled = false;
    setAreSimilarLoading(true);
    fetchAreSeededTracks('similar', currentTrack.videoId, 24)
      .then((res) => {
        if (!cancelled) {
          setAreSimilarShelf({
            seedTitle: res.seedTitle || currentTrack.title,
            tracks: res.tracks,
          });
        }
      })
      .catch(() => {
        if (!cancelled) setAreSimilarShelf(null);
      })
      .finally(() => {
        if (!cancelled) setAreSimilarLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [currentTrack?.videoId, currentTrack?.title]);

  // ~20Hz playback clock: publishes audio position every ~48ms to the external clock store.
  // Prevents 120-144Hz monitor rAF thrashing while keeping lyric & progress updates silky smooth.
  useEffect(() => {
    if (!isPlaying) return;
    let rafId = 0;
    let lastTick = 0;
    const tick = (now: number) => {
      if (now - lastTick >= 48) {
        lastTick = now;
        const audio = audioRef.current;
        if (audio && !audio.paused && Number.isFinite(audio.currentTime)) {
          setPlaybackTime(audio.currentTime);
        }
      }
      rafId = window.requestAnimationFrame(tick);
    };
    rafId = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(rafId);
  }, [isPlaying]);

  const loadChartsRegion = useCallback(
    async (region: 'vn' | 'global', forceRefresh = false) => {
      const cacheKey = `charts:${region}`;
      setPlaylistLoadingId('charts');
      try {
        const res = await apiFetch(
          `/api/charts?region=${region}${forceRefresh ? '&refresh=true' : ''}`
        );
        if (!res.ok) return;
        const data = await res.json();
        const tracks = Array.isArray(data?.tracks)
          ? hydrateTrackCovers(data.tracks)
          : [];
        if (tracks.length > 0) {
          setPlaylistCache((prev) => ({ ...prev, [cacheKey]: tracks }));
        }
      } catch {
        // Keep previous cache intact and allow user retry
      } finally {
        setPlaylistLoadingId((cur) => (cur === 'charts' ? null : cur));
      }
    },
    []
  );

  // Load curated collection tracks when visiting a query-backed collection
  useEffect(() => {
    if (activeView.kind !== 'collection') return;
    const meta = COLLECTIONS.find((c) => c.id === activeView.id);
    if (!meta?.query) return;

    if (meta.id === 'charts') {
      const cacheKey = `charts:${chartRegion}`;
      if (!playlistCache[cacheKey] || playlistCache[cacheKey].length === 0) {
        loadChartsRegion(chartRegion, false);
      }
      return;
    }

    if (playlistCache[meta.id] && playlistCache[meta.id].length > 0) return;

    let cancelled = false;
    setPlaylistLoadingId(meta.id);
    apiFetch(`/api/search?q=${encodeURIComponent(meta.query)}`)
      .then((r) => (r.ok ? r.json() : null))
      .then((data) => {
        const tracks = Array.isArray(data?.tracks) ? data.tracks : [];
        if (!cancelled && tracks.length > 0) {
          setPlaylistCache((prev) => ({ ...prev, [meta.id]: tracks }));
        }
      })
      .catch(() => {})
      .finally(() => {
        if (!cancelled) {
          setPlaylistLoadingId((cur) => (cur === meta.id ? null : cur));
        }
      });

    return () => {
      cancelled = true;
    };
  }, [activeView, chartRegion, playlistCache, loadChartsRegion]);

  const handleSearch = useCallback(
    async (q: string, syncInput = true) => {
      const trimmed = q.trim();
      if (syncInput) setSearchQuery(q);
      navigateTo({ kind: 'search' });
      if (!trimmed) return;

      if (syncInput) {
        sendTasteEvent({ eventType: 'search', query: trimmed });
        emitAreEvent({ eventType: 'search', searchQuery: trimmed });
      }
      setSearchLoading(true);
      setErrorMsg(null);
      const seq = ++searchSeqRef.current;
      try {
        const res = await apiFetch(
          `/api/search?q=${encodeURIComponent(trimmed)}`
        );
        if (!res.ok) throw new Error('Search failed');
        const data = await res.json();
        if (seq === searchSeqRef.current) {
          setSearchResults(data.tracks || []);
        }
      } catch {
        if (seq === searchSeqRef.current) {
          setErrorMsg('Không thể tìm kiếm bài hát lúc này.');
        }
      } finally {
        if (seq === searchSeqRef.current) setSearchLoading(false);
      }
    },
    [navigateTo]
  );

  const handleNavBack = useCallback(() => {
    setNav((prev) => navBack(prev));
  }, []);

  const handleNavForward = useCallback(() => {
    setNav((prev) => navForward(prev));
  }, []);

  const handleGoHome = useCallback(() => {
    navigateTo({ kind: 'home' });
  }, [navigateTo]);

  const handleSearchSubmit = useCallback(
    (q: string) => {
      handleSearch(q, true);
    },
    [handleSearch]
  );

  // Live Spotify-style search update when on Search view
  useEffect(() => {
    if (activeView.kind !== 'search') return;
    const trimmed = searchQuery.trim();
    if (!trimmed) return;
    const timer = window.setTimeout(() => {
      handleSearch(trimmed, false);
    }, 240);
    return () => window.clearTimeout(timer);
  }, [searchQuery, activeView.kind, handleSearch]);

  const recordRecent = useCallback((track: Track) => {
    setRecentTracks((prev) =>
      [track, ...prev.filter((t) => t.videoId !== track.videoId)].slice(0, 30)
    );
  }, []);

  const playTrack = useCallback(
    (track: Track, contextList?: Track[], collectionId: string | null = null) => {
      const audio = audioRef.current;
      if (!audio) return;

      if (retryTimerRef.current !== null) {
        window.clearTimeout(retryTimerRef.current);
        retryTimerRef.current = null;
      }

      if (contextList && contextList.length > 0) {
        setQueue(contextList);
        if (shuffleRef.current) {
          setShuffledIds(buildShuffledIds(contextList, track.videoId));
        }
        setRightPanelMode('queue');
      }
      setPlayingCollectionId(collectionId);

      if (currentTrackRef.current?.videoId === track.videoId && audio.src) {
        if (audio.paused) audio.play().catch(() => {});
        else audio.pause();
        return;
      }

      const seq = ++playSeqRef.current;
      setErrorMsg(null);
      currentTrackRef.current = track;
      setCurrentTrack(track);
      recordRecent(track);
      sendTasteEvent({ eventType: 'play', track });
      emitAreEvent({
        eventType: 'play',
        track,
        playbackPosition: 0,
        songDuration: track.durationSec || 0,
      });
      resetPlaybackTime();
      setDuration(track.durationSec || 0);
      setIsBuffering(true);

      const url = streamUrl(track);
      audio.src = url;
      audio
        .play()
        .then(() => {
          if (seq !== playSeqRef.current) return;
          setIsPlaying(true);
        })
        .catch((err: any) => {
          if (seq !== playSeqRef.current || err?.name === 'AbortError') return;
          // Auto-retry once after 900ms, guarded by seq + cancelable retryTimerRef
          retryTimerRef.current = window.setTimeout(() => {
            retryTimerRef.current = null;
            if (seq !== playSeqRef.current) return;
            const curAudio = audioRef.current;
            if (curAudio && curAudio.src && curAudio.paused) {
              curAudio.load();
              curAudio
                .play()
                .then(() => {
                  if (seq !== playSeqRef.current) return;
                  setIsPlaying(true);
                  setIsBuffering(false);
                })
                .catch(async (retryErr: any) => {
                  if (seq !== playSeqRef.current || retryErr?.name === 'AbortError') return;
                  setIsBuffering(false);
                  const realReason = await diagnoseStreamFailure(track.videoId, track.title);
                  if (seq === playSeqRef.current) {
                    setErrorMsg(realReason);
                  }
                });
            }
          }, 900);
        });
    },
    [recordRecent]
  );

  const startMusicRadio = useCallback(
    async (seedTrack: Track) => {
      if (!seedTrack?.videoId || radioLoading) return;
      setRadioLoading(true);
      showToast(`Đang khởi tạo Music Radio từ "${seedTrack.title}"...`);
      try {
        const res = await fetchAreSeededTracks('radio', seedTrack.videoId, 16);
        const station = [
          seedTrack,
          ...res.tracks.filter((t) => t.videoId !== seedTrack.videoId),
        ];
        playTrack(station[0], station, `are:radio:${seedTrack.videoId}`);
        showToast(`Đang phát Music Radio • ${seedTrack.title}`);
      } catch {
        showToast('Chưa thể tạo Music Radio cho bài hát này. Vui lòng thử lại.');
      } finally {
        setRadioLoading(false);
      }
    },
    [playTrack, radioLoading, showToast]
  );

  const toggleShuffleMode = useCallback(() => {
    setShuffle((prev) => {
      const next = !prev;
      shuffleRef.current = next;
      if (next) {
        setShuffledIds(buildShuffledIds(queue, currentTrack?.videoId));
      } else {
        setShuffledIds([]);
      }
      return next;
    });
  }, [queue, currentTrack?.videoId]);

  const handleTogglePlay = useCallback(() => {
    const audio = audioRef.current;
    if (!audio || !currentTrack) return;

    if (!audio.src) {
      playTrack(currentTrack, queue.length ? queue : undefined, playingCollectionId);
      return;
    }

    if (audio.paused) audio.play().catch(() => {});
    else audio.pause();
  }, [currentTrack, queue, playingCollectionId, playTrack]);

  const handleNext = useCallback(() => {
    if (!queue.length || !currentTrack) return;
    if (audioRef.current && audioRef.current.currentTime > 3 && audioRef.current.currentTime < 20) {
      sendTasteEvent({ eventType: 'skip', track: currentTrack });
      emitAreEvent({
        eventType: 'skip',
        track: currentTrack,
        playbackPosition: audioRef.current.currentTime,
        songDuration: duration || currentTrack.durationSec || 0,
      });
    }
    const nextTrack = stepQueueNext(queue, currentTrack.videoId, shuffle, shuffledIds);
    if (nextTrack) {
      playTrack(nextTrack, undefined, playingCollectionId);
    }
  }, [queue, currentTrack, shuffle, shuffledIds, playTrack, playingCollectionId, duration]);

  const handlePrev = useCallback(() => {
    const audio = audioRef.current;
    if (audio && audio.currentTime > 3) {
      audio.currentTime = 0;
      resetPlaybackTime();
      return;
    }
    if (!queue.length || !currentTrack) return;
    const prevTrack = stepQueuePrev(queue, currentTrack.videoId, shuffle, shuffledIds);
    if (prevTrack) {
      playTrack(prevTrack, undefined, playingCollectionId);
    }
  }, [queue, currentTrack, shuffle, shuffledIds, playTrack, playingCollectionId, duration]);

  const handleSeek = useCallback((sec: number) => {
    const audio = audioRef.current;
    if (!audio) return;
    audio.currentTime = sec;
    setPlaybackTime(sec);
  }, []);

  const handleVolumeChange = useCallback((v: number) => {
    setIsMuted(false);
    setVolume(v);
  }, []);

  const handleToggleMute = useCallback(() => {
    setIsMuted((m) => !m);
  }, []);

  const handleCycleRepeat = useCallback(() => {
    setRepeatMode((m) => (m === 'off' ? 'all' : m === 'all' ? 'one' : 'off'));
  }, []);

  const handleToggleRightMode = useCallback(
    (mode: Exclude<RightPanelMode, null>) => {
      setRightPanelMode((cur) => (cur === mode ? null : mode));
    },
    []
  );

  const handleToggleImmersiveLyrics = useCallback(() => {
    setImmersiveLyrics((v) => !v);
  }, []);

  const handleOpenImmersiveLyrics = useCallback(() => {
    setImmersiveLyrics(true);
  }, []);

  const handleCloseImmersiveLyrics = useCallback(() => {
    setImmersiveLyrics(false);
  }, []);

  const handleToggleLike = useCallback(
    (track: Track) => {
      setFavorites((prev) => {
        const exists = prev.some((t) => t.videoId === track.videoId);
        if (exists) {
          sendTasteEvent({ eventType: 'unlike', track });
          emitAreEvent({ eventType: 'remove_from_playlist', track });
          showToast('Đã xóa khỏi Bài hát đã thích');
          window.setTimeout(refreshRecommendations, 600);
          return prev.filter((t) => t.videoId !== track.videoId);
        }
        sendTasteEvent({ eventType: 'like', track });
        emitAreEvent({ eventType: 'like', track });
        emitAreEvent({ eventType: 'add_to_playlist', track });
        showToast('Đã thêm vào Bài hát đã thích • Đã lưu mã hóa vào Vault');
        window.setTimeout(refreshRecommendations, 600);
        return [track, ...prev];
      });
    },
    [showToast, refreshRecommendations]
  );

  const handleToggleLikeCurrent = useCallback(() => {
    const track = currentTrackRef.current;
    if (track) handleToggleLike(track);
  }, [handleToggleLike]);

  const handleOpenCollection = useCallback(
    (id: string) => navigateTo({ kind: 'collection', id }),
    [navigateTo]
  );

  const handlePlayFromQueue = useCallback(
    (track: Track) => playTrack(track, queue),
    [playTrack, queue]
  );

  // Global Spacebar play/pause when not focused in an interactive control (input/button/link/slider)
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (shouldIgnoreSpacebarTarget(e.target)) return;
      if (e.code === 'Space') {
        e.preventDefault();
        handleTogglePlay();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [handleTogglePlay]);

  useEffect(() => {
    if (audioRef.current) {
      audioRef.current.volume = isMuted ? 0 : volume;
    }
  }, [volume, isMuted]);

  // Pre-warm current + next 2 tracks in queue so pressing Play / Next starts in ~30ms
  useEffect(() => {
    if (!currentTrack) return;
    const toWarm: Track[] = [currentTrack];
    if (queue.length > 1) {
      const idx = queue.findIndex((t) => t.videoId === currentTrack.videoId);
      if (idx >= 0) {
        toWarm.push(queue[(idx + 1) % queue.length]);
        if (queue.length > 2) toWarm.push(queue[(idx + 2) % queue.length]);
      }
    }
    prewarmTracks(toWarm, true);
  }, [currentTrack, queue]);

  // Windows 11 Hardware Media Keys
  useEffect(() => {
    if (!('mediaSession' in navigator) || !currentTrack) return;
    navigator.mediaSession.metadata = new MediaMetadata({
      title: currentTrack.title,
      artist: currentTrack.artist,
      album: currentTrack.album,
      artwork: [{ src: currentTrack.coverUrl, sizes: '512x512', type: 'image/jpeg' }],
    });
    navigator.mediaSession.setActionHandler('play', handleTogglePlay);
    navigator.mediaSession.setActionHandler('pause', handleTogglePlay);
    navigator.mediaSession.setActionHandler('previoustrack', handlePrev);
    navigator.mediaSession.setActionHandler('nexttrack', handleNext);
  }, [currentTrack, handleTogglePlay, handlePrev, handleNext]);

  // Debug helper for UI capture verification
  useEffect(() => {
    window.__awDebug = {
      goHome: () => navigateTo({ kind: 'home' }),
      openCollection: (id: string) => navigateTo({ kind: 'collection', id }),
      openSearch: (q?: string) => {
        if (typeof q === 'string') handleSearch(q, true);
        else navigateTo({ kind: 'search' });
      },
      setImmersive: (open: boolean) => setImmersiveLyrics(open),
      setRightMode: (m: RightPanelMode) => setRightPanelMode(m),
    };
  }, [navigateTo, handleSearch]);

  const localTracksPool = useMemo(() => {
    const map = new Map<string, Track>();
    const allHome = homeSections.flatMap((s) => s.tracks);
    for (const t of [
      ...allHome,
      ...favorites,
      ...cachedTracks,
      ...recentTracks,
      ...searchResults,
    ]) {
      if (!map.has(t.videoId)) map.set(t.videoId, t);
    }
    return Array.from(map.values());
  }, [homeSections, favorites, cachedTracks, recentTracks, searchResults]);

  const quickTiles = useMemo(() => {
    const pool = [...recentTracks, ...localTracksPool];
    const seen = new Set<string>();
    const out: Track[] = [];
    for (const t of pool) {
      if (seen.has(t.videoId)) continue;
      seen.add(t.videoId);
      out.push(t);
      if (out.length >= 6) break;
    }
    return out;
  }, [recentTracks, localTracksPool]);

  const filteredHomeSections = useMemo(() => {
    if (homeFilter === 'vn') {
      return homeSections.filter(
        (s) => s.id === 'vn-hot' || s.id === 'vpop-new' || s.id === 'chill'
      );
    }
    if (homeFilter === 'intl') {
      return homeSections.filter((s) => s.id === 'usuk' || s.id === 'kpop');
    }
    return homeSections;
  }, [homeSections, homeFilter]);

  const forYouDisplayTracks = useMemo(() => {
    const seen = new Set<string>();
    const merged: Track[] = [];
    for (const t of [...areForYouTracks, ...recommendations.tracks]) {
      if (!t?.videoId || seen.has(t.videoId)) continue;
      seen.add(t.videoId);
      merged.push(t);
      if (merged.length >= 100) break;
    }
    return merged;
  }, [areForYouTracks, recommendations.tracks]);

  const combinedSmartMixes = useMemo(() => {
    const base = [...(recommendations.smartPlaylists || [])];
    if (areDailyMixTracks.length > 0 && !base.some((p) => p.id === 'daily-mix')) {
      base.unshift({
        id: 'are-daily-mix',
        title: 'Daily Mix Hợp Gu',
        subtitle: 'Sự kết hợp cân bằng giữa nghệ sĩ quen thuộc và giai điệu hợp khung giờ',
        badge: 'Daily Mix',
        gradient: ['#1DB954', '#0F4C81'],
        tracks: areDailyMixTracks,
      });
    }
    if (areDiscoverTracks.length > 0) {
      const existingIdx = base.findIndex((p) => p.id === 'are-discover-weekly');
      const card = {
        id: 'are-discover-weekly',
        title: 'Discover Weekly',
        subtitle: 'Khám phá hàng tuần những ca khúc mới bạn chưa từng nghe nhưng hợp gu',
        badge: 'Hàng tuần',
        gradient: ['#6366F1', '#14B8A6'] as [string, string],
        tracks: areDiscoverTracks,
      };
      if (existingIdx >= 0) base[existingIdx] = card;
      else base.push(card);
    }
    return base;
  }, [recommendations.smartPlaylists, areDailyMixTracks, areDiscoverTracks]);

  const activeChartTracks = useMemo(
    () => playlistCache[`charts:${chartRegion}`] || [],
    [playlistCache, chartRegion]
  );

  const collectionCounts: Record<string, number> = useMemo(
    () => ({
      ...(Object.fromEntries(
        Object.entries(playlistCache).map(([k, v]) => [k, v.length])
      ) as Record<string, number>),
      charts: activeChartTracks.length || undefined,
      'for-you': forYouDisplayTracks.length,
      liked: favorites.length,
      offline: cachedTracks.length,
      recent: recentTracks.length,
    } as Record<string, number>),
    [
      activeChartTracks.length,
      forYouDisplayTracks.length,
      favorites.length,
      cachedTracks.length,
      recentTracks.length,
      playlistCache,
    ]
  );

  const activeCollection = useMemo(() => {
    if (activeView.kind !== 'collection') return null;
    if (activeView.id.startsWith('smart:')) {
      const smartId = activeView.id.slice('smart:'.length);
      const sp = combinedSmartMixes.find((p) => p.id === smartId);
      if (sp) {
        const meta: CollectionMeta = {
          id: activeView.id,
          title: sp.title,
          kindLabel: `Danh sách thông minh · ${sp.badge}`,
          description: sp.subtitle,
          gradient: sp.gradient,
          icon: 'wave',
        };
        return { meta, tracks: sp.tracks };
      }
    }
    const meta =
      COLLECTIONS.find((c) => c.id === activeView.id) || COLLECTIONS[0];
    let tracks: Track[] = [];
    if (meta.id === 'charts') tracks = activeChartTracks;
    else if (meta.id === 'for-you') tracks = forYouDisplayTracks;
    else if (meta.id === 'liked') tracks = favorites;
    else if (meta.id === 'offline') tracks = cachedTracks;
    else if (meta.id === 'recent') tracks = recentTracks;
    else tracks = playlistCache[meta.id] || [];
    return {
      meta:
        meta.id === 'charts'
          ? {
              ...meta,
              kindLabel:
                chartRegion === 'global'
                  ? 'Xếp hạng lượt nghe · Toàn cầu'
                  : 'Xếp hạng lượt nghe · Trong nước',
              description:
                chartRegion === 'global'
                  ? '100 ca khúc được nghe nhiều nhất mỗi ngày trên toàn cầu.'
                  : '100 ca khúc được nghe nhiều nhất mỗi ngày trong nước.',
            }
          : meta,
      tracks,
    };
  }, [
    activeView,
    activeChartTracks,
    chartRegion,
    forYouDisplayTracks,
    combinedSmartMixes,
    favorites,
    cachedTracks,
    recentTracks,
    playlistCache,
  ]);

  return (
    <div className="aw-app-shell">
      <LaunchIntro isReady={vaultReady && !homeLoading} />
      <TitleBar
        isHome={activeView.kind === 'home'}
        canGoBack={nav.index > 0}
        canGoForward={nav.index < nav.stack.length - 1}
        onBack={handleNavBack}
        onForward={handleNavForward}
        onGoHome={handleGoHome}
        searchQuery={searchQuery}
        onSearchChange={setSearchQuery}
        onSearchSubmit={handleSearchSubmit}
        searchLoading={searchLoading}
        onPlayTrack={playTrack}
        currentTrack={currentTrack}
        isPlaying={isPlaying}
        localTracksPool={localTracksPool}
        apiBase={API_BASE}
        immersiveLyrics={immersiveLyrics}
        onToggleImmersiveLyrics={handleToggleImmersiveLyrics}
      />

      <div
        className={`aw-workspace ${
          !rightPanelMode ? 'aw-workspace--no-right' : ''
        }`}
      >
        <Sidebar
          collections={COLLECTIONS}
          counts={collectionCounts}
          activeView={activeView}
          playingCollectionId={playingCollectionId}
          isPlaying={isPlaying}
          onOpenCollection={handleOpenCollection}
        />

        <main className={styles.mainPanel}>
          <div ref={scrollAreaRef} className={styles.scrollArea}>
            {/* ================= HOME VIEW (Spotify Desktop) ================= */}
            {activeView.kind === 'home' && (
              <>
                <div
                  className={styles.homeGradient}
                  style={{
                    background: `linear-gradient(180deg, rgba(${dynRgb}, 0.55) 0%, rgba(18, 18, 18, 0) 100%)`,
                  }}
                />
                <div className={styles.homeContent}>
                  {errorMsg && (
                    <div className={styles.errorBanner}>{errorMsg}</div>
                  )}

                  <div className={styles.filterBar}>
                    <button
                      type="button"
                      className={styles.filterChip}
                      style={{
                        borderColor: 'rgba(110, 231, 183, 0.38)',
                        background: 'rgba(16, 185, 129, 0.14)',
                        color: 'var(--color-text-primary)',
                      }}
                      onClick={() => navigateTo({ kind: 'collection', id: 'charts' })}
                    >
                      Bảng xếp hạng
                    </button>
                    <button
                      type="button"
                      className={`${styles.filterChip} ${
                        homeFilter === 'all' ? styles.filterChipActive : ''
                      }`}
                      onClick={() => setHomeFilter('all')}
                    >
                      Tất cả
                    </button>
                    <button
                      type="button"
                      className={`${styles.filterChip} ${
                        homeFilter === 'vn' ? styles.filterChipActive : ''
                      }`}
                      onClick={() => setHomeFilter('vn')}
                    >
                      Nhạc Việt
                    </button>
                    <button
                      type="button"
                      className={`${styles.filterChip} ${
                        homeFilter === 'intl' ? styles.filterChipActive : ''
                      }`}
                      onClick={() => setHomeFilter('intl')}
                    >
                      Quốc tế
                    </button>
                  </div>

                  <h1 className={styles.greeting}>{greeting()}</h1>

                  {/* Signature Spotify 6-Tile Quick Access Grid */}
                  {quickTiles.length > 0 && (
                    <div className={styles.quickGrid}>
                      {quickTiles.map((t) => {
                        const active = currentTrack?.videoId === t.videoId;
                        return (
                          <div
                            key={t.videoId}
                            role="button"
                            tabIndex={0}
                            className={styles.quickTile}
                            onMouseEnter={() => prewarmTracks(t)}
                            onClick={() => playTrack(t, quickTiles)}
                            onKeyDown={(e) => {
                              if (e.key === 'Enter') playTrack(t, quickTiles);
                            }}
                          >
                            <img
                              src={t.coverUrl}
                              alt={t.title}
                              className={styles.quickArt}
                            />
                            <span className={styles.quickTitle}>{t.title}</span>
                            <span
                              className={`${styles.quickPlay} ${
                                active && isPlaying
                                  ? styles.quickPlayVisible
                                  : ''
                              }`}
                            >
                              {active && isPlaying ? (
                                <Pause size={17} fill="currentColor" />
                              ) : (
                                <Play
                                  size={17}
                                  fill="currentColor"
                                  style={{ marginLeft: 2 }}
                                />
                              )}
                            </span>
                          </div>
                        );
                      })}
                    </div>
                  )}

                  {/* Smart Playlists Shelf: Daily Mix & Discover Weekly */}
                  {combinedSmartMixes.length > 0 && (
                      <section className={styles.shelf}>
                        <div className={styles.shelfHeader}>
                          <div>
                            <h2 className={styles.shelfTitle}>
                              <Sparkles
                                size={18}
                                style={{
                                  color: 'var(--color-accent-primary)',
                                  marginRight: 8,
                                  verticalAlign: '-3px',
                                }}
                              />
                              Daily Mix &amp; Discover Weekly
                            </h2>
                            <span className={styles.shelfSub}>
                              Tự động tạo theo gu nghe, nghệ sĩ yêu thích và khung giờ hiện tại
                            </span>
                          </div>
                          <button
                            type="button"
                            className={styles.tasteRefreshBtn}
                            onClick={refreshRecommendations}
                            disabled={recsLoading || areLoading}
                          >
                            <RefreshCw
                              size={13}
                              className={recsLoading || areLoading ? 'aw-spin' : ''}
                            />
                            Tạo lại mix
                          </button>
                        </div>

                        <HorizontalCarousel ariaLabel="Daily Mix và Discover Weekly">
                          {combinedSmartMixes.map((sp) => {
                            const colId = `smart:${sp.id}`;
                            const isThisPlaying =
                              playingCollectionId === colId && isPlaying;
                            const covers = sp.tracks
                              .map((t) => t.coverUrl)
                              .filter(Boolean)
                              .slice(0, 4);
                            return (
                              <div key={sp.id} className={styles.carouselSlideWide}>
                                <div
                                  role="button"
                                  tabIndex={0}
                                  className={styles.smartCard}
                                  style={{
                                    height: '100%',
                                    background: `linear-gradient(145deg, rgba(${hexToRgbTuple(
                                      sp.gradient[0]
                                    )}, 0.28) 0%, rgba(${hexToRgbTuple(
                                      sp.gradient[1]
                                    )}, 0.16) 55%, rgba(255,255,255,0.03) 100%)`,
                                  }}
                                  onClick={() =>
                                    navigateTo({ kind: 'collection', id: colId })
                                  }
                                  onKeyDown={(e) => {
                                    if (e.key === 'Enter') {
                                      navigateTo({ kind: 'collection', id: colId });
                                    }
                                  }}
                                >
                                  <div className={styles.smartCardTop}>
                                    <div className={styles.smartMosaic}>
                                      {covers.length >= 4 ? (
                                        covers.map((url, idx) => (
                                          <img
                                            key={idx}
                                            src={url}
                                            alt=""
                                            className={styles.smartMosaicImg}
                                          />
                                        ))
                                      ) : covers[0] ? (
                                        <img
                                          src={covers[0]}
                                          alt={sp.title}
                                          className={styles.smartMosaicSingle}
                                        />
                                      ) : null}
                                    </div>
                                    <button
                                      type="button"
                                      className={`${styles.smartPlayBtn} ${
                                        isThisPlaying ? styles.smartPlayBtnVisible : ''
                                      }`}
                                      title={`Phát ${sp.title}`}
                                      onClick={(e) => {
                                        e.stopPropagation();
                                        if (!sp.tracks.length) return;
                                        if (isThisPlaying) {
                                          handleTogglePlay();
                                        } else {
                                          playTrack(sp.tracks[0], sp.tracks, colId);
                                        }
                                      }}
                                    >
                                      {isThisPlaying ? (
                                        <Pause size={18} fill="currentColor" />
                                      ) : (
                                        <Play
                                          size={18}
                                          fill="currentColor"
                                          style={{ marginLeft: 2 }}
                                        />
                                      )}
                                    </button>
                                  </div>

                                  <span className={styles.smartBadge}>
                                    {sp.badge} · {sp.tracks.length} bài
                                  </span>
                                  <div className={styles.smartTitle}>{sp.title}</div>
                                  <div className={styles.smartSub}>{sp.subtitle}</div>
                                </div>
                              </div>
                            );
                          })}
                        </HorizontalCarousel>
                      </section>
                    )}

                  {/* ARE Surface 1 & 7: Personalized "Dành Cho Bạn (For You)" + Music Radio */}
                  <section className={styles.tasteBanner}>
                    <div className={styles.tasteTop}>
                      <div className={styles.tasteLeft}>
                        <h2 className={styles.shelfTitle}>
                          <Sparkles
                            size={19}
                            style={{
                              color: 'var(--color-accent-primary)',
                              marginRight: 8,
                              verticalAlign: '-3px',
                            }}
                          />
                          Dành Cho Bạn • Hợp Gu
                        </h2>
                        {recommendations.topArtists.length > 0 && (
                          <div className={styles.tasteChips}>
                            <span
                              style={{
                                fontSize: 12,
                                color: 'var(--color-text-secondary)',
                              }}
                            >
                              Gu của bạn:
                            </span>
                            {recommendations.topArtists.map((art) => (
                              <span key={art} className={styles.tasteChip}>
                                {art}
                              </span>
                            ))}
                          </div>
                        )}
                      </div>

                      <div className={styles.tasteActions}>
                        <button
                          type="button"
                          className={styles.tasteRefreshBtn}
                          onClick={refreshRecommendations}
                          disabled={recsLoading || areLoading}
                        >
                          <RefreshCw
                            size={13}
                            className={recsLoading || areLoading ? 'aw-spin' : ''}
                          />
                          Làm mới gu
                        </button>
                        {(currentTrack || forYouDisplayTracks[0]) && (
                          <button
                            type="button"
                            className={styles.tasteRefreshBtn}
                            disabled={radioLoading}
                            onClick={() => {
                              const seed = currentTrack || forYouDisplayTracks[0];
                              if (seed) startMusicRadio(seed);
                            }}
                            title="Khởi tạo Music Radio liên tục từ bài hát hiện tại"
                          >
                            <Radio size={14} />
                            Music Radio
                          </button>
                        )}
                        {forYouDisplayTracks.length > 0 && (
                          <button
                            type="button"
                            className={styles.tasteRefreshBtn}
                            onClick={() =>
                              navigateTo({ kind: 'collection', id: 'for-you' })
                            }
                          >
                            Xem tất cả ({forYouDisplayTracks.length} bài)
                          </button>
                        )}
                        {forYouDisplayTracks.length > 0 && (
                          <button
                            type="button"
                            className={styles.tasteRadioBtn}
                            onClick={() =>
                              playTrack(
                                forYouDisplayTracks[0],
                                forYouDisplayTracks,
                                'for-you'
                              )
                            }
                          >
                            <Play size={15} fill="currentColor" />
                            Phát Dành Cho Bạn
                          </button>
                        )}
                      </div>
                    </div>

                    {areError && forYouDisplayTracks.length === 0 ? (
                      <div className={styles.areSurfaceState}>
                        <span>{areError}</span>
                        <button
                          type="button"
                          className={styles.tasteRefreshBtn}
                          onClick={() => refreshAreSurfaces(true)}
                        >
                          Thử lại
                        </button>
                      </div>
                    ) : areLoading && forYouDisplayTracks.length === 0 ? (
                      <div className={styles.cardGrid}>
                        {Array.from({ length: 6 }).map((_, i) => (
                          <div
                            key={i}
                            className="aw-skeleton"
                            style={{ height: 210, borderRadius: 10 }}
                          />
                        ))}
                      </div>
                    ) : forYouDisplayTracks.length === 0 ? (
                      <div className={styles.areSurfaceState}>
                        <span>
                          Hãy nghe hoặc thả tim vài ca khúc yêu thích để AuraWave học gu âm nhạc riêng của bạn.
                        </span>
                      </div>
                    ) : (
                      <HorizontalCarousel ariaLabel="Dành Cho Bạn">
                        {forYouDisplayTracks.map((track) => (
                          <div key={track.videoId} className={styles.carouselSlide}>
                            <TrackCard
                              track={track}
                              isCurrent={currentTrack?.videoId === track.videoId}
                              isPlaying={isPlaying && currentTrack?.videoId === track.videoId}
                              isCached={cachedIds.has(track.videoId)}
                              isDownloading={downloadingIds.has(track.videoId)}
                              onDownload={handleDownload}
                              onDeleteDownload={handleDeleteDownload}
                              onPlay={playTrack}
                              playContext={forYouDisplayTracks}
                              collectionId="for-you"
                            />
                          </div>
                        ))}
                      </HorizontalCarousel>
                    )}
                  </section>

                  {/* ARE Surface 5: Because You Listened ("Vì bạn đã nghe...") */}
                  {areBecauseShelf && areBecauseShelf.tracks.length > 0 && (
                    <section className={styles.shelf}>
                      <div className={styles.shelfHeader}>
                        <div>
                          <h2 className={styles.shelfTitle}>
                            Vì bạn đã nghe &ldquo;{areBecauseShelf.seedTitle}&rdquo;
                          </h2>
                          <span className={styles.shelfSub}>
                            Tuyển chọn những giai điệu đồng điệu với {areBecauseShelf.seedArtist}
                          </span>
                        </div>
                      </div>
                      <HorizontalCarousel ariaLabel="Vì bạn đã nghe">
                        {areBecauseShelf.tracks.map((track) => (
                          <div key={track.videoId} className={styles.carouselSlide}>
                            <TrackCard
                              track={track}
                              isCurrent={currentTrack?.videoId === track.videoId}
                              isPlaying={isPlaying && currentTrack?.videoId === track.videoId}
                              isCached={cachedIds.has(track.videoId)}
                              isDownloading={downloadingIds.has(track.videoId)}
                              onDownload={handleDownload}
                              onDeleteDownload={handleDeleteDownload}
                              onPlay={playTrack}
                              playContext={areBecauseShelf.tracks}
                              collectionId="because-you-listened"
                            />
                          </div>
                        ))}
                      </HorizontalCarousel>
                    </section>
                  )}

                  {/* ARE Surface 4 & 7: Similar Songs + Music Radio Launcher */}
                  {currentTrack && (areSimilarLoading || (areSimilarShelf && areSimilarShelf.tracks.length > 0)) && (
                    <section className={styles.shelf}>
                      <div className={styles.shelfHeader}>
                        <div>
                          <h2 className={styles.shelfTitle}>
                            Bài hát tương tự &ldquo;{currentTrack.title}&rdquo;
                          </h2>
                          <span className={styles.shelfSub}>
                            Gợi ý theo âm sắc, ngôn ngữ và thể loại tương đồng với {currentTrack.artist}
                          </span>
                        </div>
                        <button
                          type="button"
                          className={styles.tasteRefreshBtn}
                          disabled={radioLoading}
                          onClick={() => startMusicRadio(currentTrack)}
                        >
                          <Radio size={13} />
                          Phát Radio từ bài này
                        </button>
                      </div>

                      {areSimilarLoading ? (
                        <div className={styles.cardGrid}>
                          {Array.from({ length: 6 }).map((_, i) => (
                            <div
                              key={i}
                              className="aw-skeleton"
                              style={{ height: 210, borderRadius: 10 }}
                            />
                          ))}
                        </div>
                      ) : areSimilarShelf ? (
                        <HorizontalCarousel ariaLabel="Bài hát tương tự">
                          {areSimilarShelf.tracks.map((track) => (
                            <div key={track.videoId} className={styles.carouselSlide}>
                              <TrackCard
                                track={track}
                                isCurrent={currentTrack?.videoId === track.videoId}
                                isPlaying={isPlaying && currentTrack?.videoId === track.videoId}
                                isCached={cachedIds.has(track.videoId)}
                                isDownloading={downloadingIds.has(track.videoId)}
                                onDownload={handleDownload}
                                onDeleteDownload={handleDeleteDownload}
                                onPlay={playTrack}
                                playContext={areSimilarShelf.tracks}
                                collectionId="similar-songs"
                              />
                            </div>
                          ))}
                        </HorizontalCarousel>
                      ) : null}
                    </section>
                  )}

                  {/* ARE Surface 6: Recommended Artists ("Nghệ sĩ gợi ý hợp gu") */}
                  {areArtists.length > 0 && (
                    <section className={styles.shelf}>
                      <div className={styles.shelfHeader}>
                        <div>
                          <h2 className={styles.shelfTitle}>Nghệ sĩ gợi ý cho bạn</h2>
                          <span className={styles.shelfSub}>
                            Các nghệ sĩ nổi bật phù hợp với hồ sơ gu nghe của bạn
                          </span>
                        </div>
                      </div>
                      <HorizontalCarousel ariaLabel="Nghệ sĩ gợi ý">
                        {areArtists.map((artist) => (
                          <div key={artist.artistId} className={styles.carouselSlideArtist}>
                            <button
                              type="button"
                              className={styles.artistGlassCard}
                              style={{ width: '100%' }}
                              onClick={() => handleSearch(artist.name, true)}
                              title={`Khám phá nhạc của ${artist.name}`}
                            >
                              {artist.sampleCoverUrl ? (
                                <img
                                  src={artist.sampleCoverUrl}
                                  alt={artist.name}
                                  className={styles.artistAvatar}
                                  loading="lazy"
                                />
                              ) : (
                                <span className={styles.artistAvatarFallback}>
                                  {artist.name.slice(0, 1).toUpperCase()}
                                </span>
                              )}
                              <div className={styles.artistCardBody}>
                                <span className={styles.artistCardName}>
                                  <span style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>
                                    {artist.name}
                                  </span>
                                  {artist.verified && (
                                    <BadgeCheck
                                      size={13}
                                      style={{ color: '#38bdf8', flexShrink: 0 }}
                                    />
                                  )}
                                </span>
                                <span className={styles.artistCardReason}>
                                  {artist.explanation}
                                </span>
                              </div>
                            </button>
                          </div>
                        ))}
                      </HorizontalCarousel>
                    </section>
                  )}

                  {/* Multi-shelf horizontal sections */}
                  {homeLoading && homeSections.length === 0 ? (
                    <div className={styles.cardGrid}>
                      {Array.from({ length: 6 }).map((_, i) => (
                        <div
                          key={i}
                          className="aw-skeleton"
                          style={{ height: 220, borderRadius: 8 }}
                        />
                      ))}
                    </div>
                  ) : (
                    filteredHomeSections.map((sec) => (
                      <section key={sec.id} className={styles.shelf}>
                        <div className={styles.shelfHeader}>
                          <h2 className={styles.shelfTitle}>{sec.title}</h2>
                          {sec.subtitle && (
                            <span className={styles.shelfSub}>
                              {sec.subtitle}
                            </span>
                          )}
                        </div>
                        <HorizontalCarousel ariaLabel={sec.title}>
                          {sec.tracks.map((track) => (
                            <div key={track.videoId} className={styles.carouselSlide}>
                              <TrackCard
                                track={track}
                                isCurrent={
                                  currentTrack?.videoId === track.videoId
                                }
                                isPlaying={
                                  isPlaying &&
                                  currentTrack?.videoId === track.videoId
                                }
                                isCached={cachedIds.has(track.videoId)}
                                isDownloading={downloadingIds.has(track.videoId)}
                                onDownload={handleDownload}
                                onDeleteDownload={handleDeleteDownload}
                                onPlay={playTrack}
                                playContext={sec.tracks}
                              />
                            </div>
                          ))}
                        </HorizontalCarousel>
                      </section>
                    ))
                  )}
                </div>
              </>
            )}

            {/* ================= COLLECTION / PLAYLIST VIEW ================= */}
            {activeView.kind === 'collection' && activeCollection && (
              <div className="aw-fade-in">
                <header
                  className={styles.collectionHero}
                  style={{
                    background: `linear-gradient(180deg, rgba(${hexToRgbTuple(
                      activeCollection.meta.gradient[0]
                    )}, 0.85) 0%, rgba(${hexToRgbTuple(
                      activeCollection.meta.gradient[0]
                    )}, 0.28) 100%)`,
                  }}
                >
                  <CoverTile
                    meta={activeCollection.meta}
                    size={192}
                    radius={6}
                    style={{ boxShadow: '0 8px 48px rgba(0,0,0,0.55)' }}
                  />
                  <div className={styles.collectionMeta}>
                    <span className={styles.eyebrow}>
                      {activeCollection.meta.kindLabel}
                    </span>
                    <h1 className={styles.collectionTitle}>
                      {activeCollection.meta.title}
                    </h1>
                    <p className={styles.collectionDesc}>
                      {activeCollection.meta.description}
                    </p>
                    <span className={styles.collectionStats}>
                      AuraWave • {activeCollection.tracks.length} bài hát
                      {activeCollection.tracks.length > 0
                        ? `, ${totalDurationLabel(activeCollection.tracks)}`
                        : ''}
                    </span>
                  </div>
                </header>

                <div className={styles.collectionBody}>
                  <div className={styles.actionRow}>
                    <button
                      type="button"
                      className="aw-play-fab"
                      disabled={activeCollection.tracks.length === 0}
                      onClick={() => {
                        if (!activeCollection.tracks.length) return;
                        if (
                          playingCollectionId === activeCollection.meta.id &&
                          currentTrack
                        ) {
                          handleTogglePlay();
                        } else {
                          playTrack(
                            activeCollection.tracks[0],
                            activeCollection.tracks,
                            activeCollection.meta.id
                          );
                        }
                      }}
                      title="Phát danh sách này"
                    >
                      {playingCollectionId === activeCollection.meta.id &&
                      isPlaying ? (
                        <Pause size={24} fill="currentColor" />
                      ) : (
                        <Play
                          size={24}
                          fill="currentColor"
                          style={{ marginLeft: 2 }}
                        />
                      )}
                    </button>

                    <button
                      type="button"
                      className={`aw-icon-btn ${
                        shuffle ? 'aw-icon-btn--active' : ''
                      }`}
                      style={{ width: 40, height: 40 }}
                      onClick={toggleShuffleMode}
                      title="Phát trộn bài"
                    >
                      <Shuffle size={22} />
                    </button>

                    {activeCollection.meta.id === 'charts' && (
                      <div
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          gap: 8,
                          flexWrap: 'wrap',
                          marginLeft: 8,
                        }}
                      >
                        {(
                          [
                            { id: 'vn', label: 'Trong nước' },
                            { id: 'global', label: 'Toàn cầu' },
                          ] as const
                        ).map((tab) => (
                          <button
                            key={tab.id}
                            type="button"
                            className={`${styles.filterChip} ${
                              chartRegion === tab.id
                                ? styles.filterChipActive
                                : ''
                            }`}
                            onClick={() => setChartRegion(tab.id)}
                          >
                            {tab.label}
                          </button>
                        ))}
                        <button
                          type="button"
                          className={styles.filterChip}
                          title="Làm mới bảng xếp hạng mới nhất"
                          onClick={() => loadChartsRegion(chartRegion, true)}
                        >
                          <RefreshCw size={13} />
                          Làm mới
                        </button>
                      </div>
                    )}
                  </div>

                  {playlistLoadingId === activeCollection.meta.id ? (
                    <div
                      style={{
                        display: 'flex',
                        flexDirection: 'column',
                        gap: 8,
                      }}
                    >
                      {Array.from({ length: 6 }).map((_, i) => (
                        <div
                          key={i}
                          className="aw-skeleton"
                          style={{ height: 54 }}
                        />
                      ))}
                    </div>
                  ) : activeCollection.tracks.length === 0 ? (
                    activeCollection.meta.id === 'charts' ? (
                      <div
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          gap: 12,
                          flexWrap: 'wrap',
                        }}
                      >
                        <p style={{ color: 'var(--color-text-secondary)' }}>
                          Đang kết nối dữ liệu bảng xếp hạng...
                        </p>
                        <button
                          type="button"
                          className={styles.filterChip}
                          onClick={() => loadChartsRegion(chartRegion, true)}
                        >
                          Thử lại
                        </button>
                      </div>
                    ) : (
                      <p style={{ color: 'var(--color-text-secondary)' }}>
                        Danh sách này hiện chưa có bài hát nào. Hãy khám phá và
                        thêm bài hát bạn yêu thích!
                      </p>
                    )
                  ) : (
                    <>
                      <div className={styles.tableHeader}>
                        <span style={{ textAlign: 'center' }}>#</span>
                        <span>Tiêu đề</span>
                        <span>
                          {activeCollection.meta.id === 'charts'
                            ? 'Lượt nghe'
                            : 'Album'}
                        </span>
                        <span />
                        <span
                          style={{
                            display: 'flex',
                            justifyContent: 'flex-end',
                          }}
                        >
                          <Clock3 size={15} />
                        </span>
                      </div>

                      <div className={styles.trackList}>
                        {activeCollection.tracks.map((track, idx) => (
                          <TrackRow
                            key={track.videoId}
                            index={idx}
                            track={track}
                            isCurrent={
                              currentTrack?.videoId === track.videoId
                            }
                            isPlaying={
                              isPlaying &&
                              currentTrack?.videoId === track.videoId
                            }
                            isLiked={favoriteIds.has(track.videoId)}
                            isCached={cachedIds.has(track.videoId)}
                            isDownloading={downloadingIds.has(track.videoId)}
                            onDownload={handleDownload}
                            onDeleteDownload={handleDeleteDownload}
                            onPlay={playTrack}
                            playContext={activeCollection.tracks}
                            collectionId={activeCollection.meta.id}
                            onToggleLike={handleToggleLike}
                          />
                        ))}
                      </div>
                    </>
                  )}
                </div>
              </div>
            )}

            {/* ================= SEARCH VIEW (Spotify Top Result + Browse) ================= */}
            {activeView.kind === 'search' && (
              <div className={styles.homeContent}>
                {!searchQuery.trim() ? (
                  <section className={styles.shelf}>
                    <h2 className={styles.shelfTitle}>Duyệt tìm tất cả</h2>
                    <div className={styles.browseGrid}>
                      {BROWSE_CATEGORIES.map((cat) => (
                        <button
                          key={cat.title}
                          type="button"
                          className={styles.browseCard}
                          style={{ backgroundColor: cat.bg }}
                          onClick={() => handleSearch(cat.query, true)}
                        >
                          {cat.title}
                        </button>
                      ))}
                    </div>
                  </section>
                ) : searchResults.length > 0 ? (
                  <>
                    <div className={styles.searchTopSplit}>
                      <div className={styles.shelf}>
                        <h2 className={styles.shelfTitle}>Kết quả hàng đầu</h2>
                        <div
                          role="button"
                          tabIndex={0}
                          className={styles.topResultCard}
                          onClick={() =>
                            playTrack(searchResults[0], searchResults)
                          }
                        >
                          <img
                            src={searchResults[0].coverUrl}
                            alt={searchResults[0].title}
                            className={styles.topResultCover}
                          />
                          <div>
                            <div
                              className={`${styles.topResultTitle} aw-ellipsis`}
                            >
                              {searchResults[0].title}
                            </div>
                            <div className={styles.topResultArtist}>
                              <span className={styles.typePill}>Bài hát</span>
                              <span>{searchResults[0].artist}</span>
                            </div>
                          </div>
                          <span
                            className={`aw-play-fab ${styles.topResultPlay}`}
                          >
                            {currentTrack?.videoId ===
                              searchResults[0].videoId && isPlaying ? (
                              <Pause size={22} fill="currentColor" />
                            ) : (
                              <Play
                                size={22}
                                fill="currentColor"
                                style={{ marginLeft: 2 }}
                              />
                            )}
                          </span>
                        </div>
                      </div>

                      <div className={styles.shelf}>
                        <h2 className={styles.shelfTitle}>Bài hát</h2>
                        <div className={styles.trackList}>
                          {searchResults.slice(0, 4).map((t, idx) => (
                            <TrackRow
                              key={t.videoId}
                              index={idx}
                              track={t}
                              isCurrent={currentTrack?.videoId === t.videoId}
                              isPlaying={isPlaying && currentTrack?.videoId === t.videoId}
                              isLiked={favoriteIds.has(t.videoId)}
                              isCached={cachedIds.has(t.videoId)}
                              isDownloading={downloadingIds.has(t.videoId)}
                              onDownload={handleDownload}
                              onDeleteDownload={handleDeleteDownload}
                              onPlay={playTrack}
                              playContext={searchResults}
                              onToggleLike={handleToggleLike}
                            />
                          ))}
                        </div>
                      </div>
                    </div>

                    {searchResults.length > 4 && (
                      <section className={styles.shelf}>
                        <h2 className={styles.shelfTitle}>
                          Tất cả kết quả phù hợp
                        </h2>
                        <div className={styles.trackList}>
                          {searchResults.slice(4).map((t, idx) => (
                            <TrackRow
                              key={t.videoId}
                              index={idx + 4}
                              track={t}
                              isCurrent={currentTrack?.videoId === t.videoId}
                              isPlaying={isPlaying && currentTrack?.videoId === t.videoId}
                              isLiked={favoriteIds.has(t.videoId)}
                              isCached={cachedIds.has(t.videoId)}
                              isDownloading={downloadingIds.has(t.videoId)}
                              onDownload={handleDownload}
                              onDeleteDownload={handleDeleteDownload}
                              onPlay={playTrack}
                              playContext={searchResults}
                              onToggleLike={handleToggleLike}
                            />
                          ))}
                        </div>
                      </section>
                    )}
                  </>
                ) : (
                  <p style={{ color: 'var(--color-text-secondary)' }}>
                    {searchLoading
                      ? 'Đang tìm bài hát từ YouTube Music...'
                      : `Không tìm thấy kết quả cho "${searchQuery}".`}
                  </p>
                )}
              </div>
            )}
          </div>
        </main>

        {rightPanelMode && (
          <LyricsPanel
            mode={rightPanelMode}
            onModeChange={setRightPanelMode}
            currentTrack={currentTrack}
            dynRgb={dynRgb}
            isLiked={
              currentTrack ? favoriteIds.has(currentTrack.videoId) : false
            }
            onToggleLike={handleToggleLikeCurrent}
            lyrics={lyrics}
            lyricsLoading={lyricsLoading}
            queue={queue}
            onPlayTrack={handlePlayFromQueue}
            onOpenImmersiveLyrics={handleOpenImmersiveLyrics}
            onSeekTo={handleSeek}
          />
        )}
      </div>

      <PlayerBar
        currentTrack={currentTrack}
        isPlaying={isPlaying}
        isBuffering={isBuffering}
        duration={duration}
        volume={volume}
        isMuted={isMuted}
        shuffle={shuffle}
        repeatMode={repeatMode}
        isLiked={currentTrack ? favoriteIds.has(currentTrack.videoId) : false}
        rightPanelMode={rightPanelMode}
        immersiveLyrics={immersiveLyrics}
        onTogglePlay={handleTogglePlay}
        onPrev={handlePrev}
        onNext={handleNext}
        onSeek={handleSeek}
        onVolumeChange={handleVolumeChange}
        onToggleMute={handleToggleMute}
        onToggleShuffle={toggleShuffleMode}
        onCycleRepeat={handleCycleRepeat}
        onToggleLike={handleToggleLikeCurrent}
        onToggleRightMode={handleToggleRightMode}
        onToggleImmersiveLyrics={handleToggleImmersiveLyrics}
      />

      {immersiveLyrics && (
        <ImmersiveLyrics
          track={currentTrack}
          isPlaying={isPlaying}
          duration={duration}
          lyrics={lyrics}
          onTogglePlay={handleTogglePlay}
          onPrev={handlePrev}
          onNext={handleNext}
          onSeek={handleSeek}
          onClose={handleCloseImmersiveLyrics}
        />
      )}

      {toastMsg && <div className="aw-toast">{toastMsg}</div>}

      <audio
        ref={audioRef}
        preload="auto"
        onPlay={(e) => {
          setPlaybackTime(e.currentTarget.currentTime);
          setIsPlaying(true);
          setIsBuffering(false);
        }}
        onPause={(e) => {
          setPlaybackTime(e.currentTarget.currentTime);
          setIsPlaying(false);
        }}
        onWaiting={() => setIsBuffering(true)}
        onPlaying={() => setIsBuffering(false)}
        onError={async () => {
          const cur = currentTrack;
          const seq = playSeqRef.current;
          setIsBuffering(false);
          setIsPlaying(false);
          if (!cur || retryTimerRef.current !== null) return;
          const realReason = await diagnoseStreamFailure(cur.videoId, cur.title);
          if (seq === playSeqRef.current) {
            setErrorMsg(realReason);
          }
        }}
        onTimeUpdate={(e) => {
          const ct = e.currentTarget.currentTime;
          setPlaybackTime(ct);
          const dur = duration || currentTrack?.durationSec || 0;
          if (
            currentTrack &&
            dur > 20 &&
            ct >= dur * 0.5 &&
            progress50SeqRef.current !== playSeqRef.current
          ) {
            progress50SeqRef.current = playSeqRef.current;
            emitAreEvent({
              eventType: 'playback_progress',
              track: currentTrack,
              playbackPosition: ct,
              songDuration: dur,
            });
          }
        }}
        onLoadedMetadata={(e) => {
          if (
            Number.isFinite(e.currentTarget.duration) &&
            e.currentTarget.duration > 0
          ) {
            setDuration(e.currentTarget.duration);
          }
          setIsBuffering(false);
        }}
        onEnded={() => {
          if (currentTrack) {
            const dur = duration || currentTrack.durationSec || 0;
            emitAreEvent({
              eventType: repeatMode === 'one' ? 'replay' : 'complete',
              track: currentTrack,
              playbackPosition: dur,
              songDuration: dur,
            });
          }
          if (repeatMode === 'one' && audioRef.current) {
            audioRef.current.currentTime = 0;
            resetPlaybackTime();
            audioRef.current.play().catch(() => {});
            return;
          }
          // Auto-Radio: when reaching end of queue with repeat off, continue with personalized ARE For You tracks!
          if (
            repeatMode === 'off' &&
            currentTrack &&
            queue.length > 0 &&
            queue[queue.length - 1].videoId === currentTrack.videoId &&
            forYouDisplayTracks.length > 0
          ) {
            const nextRec =
              forYouDisplayTracks.find(
                (t) => t.videoId !== currentTrack.videoId
              ) || forYouDisplayTracks[0];
            if (nextRec) {
              showToast('Đang phát tiếp Đài Phát Hợp Gu của bạn');
              playTrack(nextRec, forYouDisplayTracks, 'for-you');
              refreshRecommendations();
              return;
            }
          }
          handleNext();
        }}
      />
    </div>
  );
};
