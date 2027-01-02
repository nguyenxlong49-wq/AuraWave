import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Search,
  X,
  Loader2,
  Play,
  Pause,
  Clock,
  ArrowUpLeft,
  ArrowRight,
  TrendingUp,
} from 'lucide-react';
import { Track } from '../../types/music';
import {
  apiFetch,
  consumeAndScrubLegacyLocalStorage,
  fetchVaultState,
  prewarmTracks,
  saveVaultState,
} from '../../lib/api';
import styles from './SearchInput.module.css';

const LEGACY_RECENT_SEARCHES_KEY = 'aurawave_recent_searches_v1';

// Client-side memory caches so backspacing / retyping is 0ms instant
const clientKwCache = new Map<string, string[]>();
const clientTrackCache = new Map<string, Track[]>();

export interface SearchInputProps {
  value: string;
  onChange: (value: string) => void;
  onSubmit: (value: string) => void;
  onPlayTrack?: (track: Track, context?: Track[]) => void;
  currentTrack?: Track | null;
  isPlaying?: boolean;
  localTracksPool?: Track[];
  apiBase?: string;
  loading?: boolean;
  placeholder?: string;
}

function renderHighlighted(text: string, query: string): React.ReactNode {
  const q = query.trim();
  if (!q) return text;
  const idx = text.toLowerCase().indexOf(q.toLowerCase());
  if (idx < 0) return text;
  return (
    <>
      {text.slice(0, idx)}
      <span className={styles.matchHighlight}>
        {text.slice(idx, idx + q.length)}
      </span>
      {text.slice(idx + q.length)}
    </>
  );
}

const SearchInputComponent: React.FC<SearchInputProps> = ({
  value: externalValue,
  onChange,
  onSubmit,
  onPlayTrack,
  currentTrack,
  isPlaying = false,
  localTracksPool = [],
  apiBase = '',
  loading = false,
  placeholder = 'Gõ 1 chữ để gợi ý bài hát, nghệ sĩ, V-Pop, US-UK...',
}) => {
  const containerRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const syncTimerRef = useRef<number | null>(null);

  const [value, setValue] = useState(externalValue);
  useEffect(() => {
    setValue(externalValue);
  }, [externalValue]);

  const emitChangeDeferred = useCallback(
    (next: string, immediate = false) => {
      setValue(next);
      if (syncTimerRef.current !== null) {
        window.clearTimeout(syncTimerRef.current);
        syncTimerRef.current = null;
      }
      if (immediate) {
        React.startTransition(() => onChange(next));
      } else {
        syncTimerRef.current = window.setTimeout(() => {
          syncTimerRef.current = null;
          React.startTransition(() => onChange(next));
        }, 160);
      }
    },
    [onChange]
  );

  useEffect(() => {
    return () => {
      if (syncTimerRef.current !== null) {
        window.clearTimeout(syncTimerRef.current);
      }
    };
  }, []);

  const [isOpen, setIsOpen] = useState(false);
  const [keywords, setKeywords] = useState<string[]>([]);
  const [suggestedTracks, setSuggestedTracks] = useState<Track[]>([]);
  const [suggestLoading, setSuggestLoading] = useState(false);
  const [activeIndex, setActiveIndex] = useState(-1);

  const [recentSearches, setRecentSearches] = useState<string[]>([]);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      const legacy = consumeAndScrubLegacyLocalStorage<string[]>(
        LEGACY_RECENT_SEARCHES_KEY
      );
      const vault = await fetchVaultState();
      if (cancelled) return;
      if (legacy && legacy.length > 0 && vault.recentSearches.length === 0) {
        const cleanLegacy = legacy.slice(0, 5);
        setRecentSearches(cleanLegacy);
        saveVaultState({ recentSearches: cleanLegacy });
      } else {
        setRecentSearches(vault.recentSearches.slice(0, 5));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  const saveRecentSearch = useCallback((term: string) => {
    const clean = term.trim();
    if (!clean) return;
    setRecentSearches((prev) => {
      const next = [
        clean,
        ...prev.filter((item) => item.toLowerCase() !== clean.toLowerCase()),
      ].slice(0, 5);
      saveVaultState({ recentSearches: next });
      return next;
    });
  }, []);

  const removeRecentSearch = useCallback((term: string, e: React.MouseEvent) => {
    e.stopPropagation();
    setRecentSearches((prev) => {
      const next = prev.filter((item) => item !== term);
      saveVaultState({ recentSearches: next });
      return next;
    });
  }, []);

  const clearAllRecent = useCallback(() => {
    setRecentSearches([]);
    saveVaultState({ recentSearches: [] });
  }, []);

  // Global Ctrl+K shortcut & click-outside handler
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        inputRef.current?.focus();
        setIsOpen(true);
      }
    };
    const onPointerDown = (e: MouseEvent) => {
      if (
        containerRef.current &&
        !containerRef.current.contains(e.target as Node)
      ) {
        setIsOpen(false);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('mousedown', onPointerDown);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('mousedown', onPointerDown);
    };
  }, []);

  // 0ms instant local match from already loaded tracks
  const instantLocalMatches = useMemo(() => {
    const q = value.trim().toLowerCase();
    if (!q) return localTracksPool.slice(0, 4);
    const seen = new Set<string>();
    const matches: Track[] = [];
    for (const t of localTracksPool) {
      if (seen.has(t.videoId)) continue;
      if (
        t.title.toLowerCase().includes(q) ||
        t.artist.toLowerCase().includes(q)
      ) {
        seen.add(t.videoId);
        matches.push(t);
      }
    }
    return matches.slice(0, 5);
  }, [value, localTracksPool]);

  // Trigger live keyword + song suggestions from the very 1st character!
  useEffect(() => {
    const trimmed = value.trim();
    setActiveIndex(-1);

    if (!trimmed) {
      setKeywords([]);
      setSuggestedTracks([]);
      setSuggestLoading(false);
      return;
    }

    const key = trimmed.toLowerCase();
    const cachedKw = clientKwCache.get(key);
    const cachedTr = clientTrackCache.get(key);

    if (cachedKw) setKeywords(cachedKw);
    if (cachedTr) setSuggestedTracks(cachedTr);
    if (cachedKw && cachedTr) {
      setSuggestLoading(false);
      return;
    }

    const abortCtrl = new AbortController();
    setSuggestLoading(!cachedTr);

    // 1. Ultra-fast keyword autocomplete (50ms debounce)
    const kwTimer = window.setTimeout(async () => {
      if (cachedKw) return;
      try {
        const res = await apiFetch(
          `/api/suggest-keywords?q=${encodeURIComponent(trimmed)}`,
          { signal: abortCtrl.signal }
        );
        if (!res.ok) return;
        const data = await res.json();
        if (Array.isArray(data.keywords)) {
          const sliced = data.keywords.slice(0, 5);
          clientKwCache.set(key, sliced);
          setKeywords(sliced);
        }
      } catch {
        // aborted or network error
      }
    }, 50);

    // 2. Live YouTube Music song suggestions (130ms debounce)
    const trackTimer = window.setTimeout(async () => {
      if (cachedTr) return;
      try {
        const res = await apiFetch(
          `/api/suggest-tracks?q=${encodeURIComponent(trimmed)}`,
          { signal: abortCtrl.signal }
        );
        if (!res.ok) return;
        const data = await res.json();
        if (Array.isArray(data.tracks)) {
          clientTrackCache.set(key, data.tracks);
          setSuggestedTracks(data.tracks);
        }
      } catch {
        // aborted or network error
      } finally {
        if (!abortCtrl.signal.aborted) {
          setSuggestLoading(false);
        }
      }
    }, 130);

    return () => {
      window.clearTimeout(kwTimer);
      window.clearTimeout(trackTimer);
      abortCtrl.abort();
    };
  }, [value, apiBase]);

  // Combine instant local matches with live API tracks without duplicates
  const displayedTracks = useMemo(() => {
    if (!value.trim()) return localTracksPool.slice(0, 4);
    const map = new Map<string, Track>();
    for (const t of [...suggestedTracks, ...instantLocalMatches]) {
      if (!map.has(t.videoId)) map.set(t.videoId, t);
    }
    return Array.from(map.values()).slice(0, 6);
  }, [value, suggestedTracks, instantLocalMatches, localTracksPool]);

  const displayedKeywords = useMemo(() => {
    return value.trim() ? keywords : recentSearches;
  }, [value, keywords, recentSearches]);

  // Build unified keyboard navigation list: [keywords..., tracks..., footer?]
  const navItems = useMemo(() => {
    const items: Array<
      | { type: 'keyword'; keyword: string }
      | { type: 'track'; track: Track }
      | { type: 'submitAll' }
    > = [];
    for (const kw of displayedKeywords) {
      items.push({ type: 'keyword', keyword: kw });
    }
    for (const tr of displayedTracks) {
      items.push({ type: 'track', track: tr });
    }
    if (value.trim()) {
      items.push({ type: 'submitAll' });
    }
    return items;
  }, [displayedKeywords, displayedTracks, value]);

  const commitKeywordSearch = useCallback(
    (term: string) => {
      const clean = term.trim();
      if (!clean) return;
      emitChangeDeferred(clean, true);
      saveRecentSearch(clean);
      onSubmit(clean);
      setIsOpen(false);
    },
    [emitChangeDeferred, onSubmit, saveRecentSearch]
  );

  const commitTrackPlay = useCallback(
    (track: Track) => {
      if (value.trim()) saveRecentSearch(value.trim());
      onPlayTrack?.(track, displayedTracks);
      setIsOpen(false);
    },
    [value, saveRecentSearch, onPlayTrack, displayedTracks]
  );

  const handleKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Escape') {
      setIsOpen(false);
      return;
    }

    if (e.key === 'ArrowDown') {
      e.preventDefault();
      setIsOpen(true);
      if (navItems.length > 0) {
        setActiveIndex((prev) => (prev + 1) % navItems.length);
      }
      return;
    }

    if (e.key === 'ArrowUp') {
      e.preventDefault();
      setIsOpen(true);
      if (navItems.length > 0) {
        setActiveIndex((prev) => (prev <= 0 ? navItems.length - 1 : prev - 1));
      }
      return;
    }

    if (e.key === 'Enter') {
      e.preventDefault();
      if (isOpen && activeIndex >= 0 && activeIndex < navItems.length) {
        const chosen = navItems[activeIndex];
        if (chosen.type === 'keyword') {
          commitKeywordSearch(chosen.keyword);
        } else if (chosen.type === 'track') {
          commitTrackPlay(chosen.track);
        } else {
          commitKeywordSearch(value);
        }
        return;
      }
      commitKeywordSearch(value);
    }
  };

  const hasQuery = value.trim().length > 0;
  const showDropdown =
    isOpen &&
    (hasQuery || displayedKeywords.length > 0 || displayedTracks.length > 0);

  return (
    <div ref={containerRef} className={styles.container}>
      <div
        className={`${styles.wrapper} ${showDropdown ? styles.wrapperOpen : ''}`}
      >
        <span className={styles.icon}>
          {loading || suggestLoading ? (
            <Loader2 size={16} className="aw-spin" />
          ) : (
            <Search size={16} />
          )}
        </span>

        <input
          ref={inputRef}
          type="text"
          value={value}
          onFocus={() => setIsOpen(true)}
          onChange={(e) => {
            emitChangeDeferred(e.target.value, false);
            setIsOpen(true);
          }}
          onKeyDown={handleKeyDown}
          placeholder={placeholder}
          className={styles.input}
          autoComplete="off"
          spellCheck={false}
        />

        {value ? (
          <button
            type="button"
            className={styles.clearBtn}
            onClick={() => {
              emitChangeDeferred('', true);
              setIsOpen(true);
              inputRef.current?.focus();
            }}
            aria-label="Xóa tìm kiếm"
          >
            <X size={14} />
          </button>
        ) : (
          <span className={styles.kbd}>Ctrl+K</span>
        )}
      </div>

      {showDropdown && (
        <div className={styles.dropdown}>
          {/* 1. Keyword Suggestions (or Recent Searches when empty) */}
          {displayedKeywords.length > 0 && (
            <div>
              <div className={styles.sectionHeader}>
                <span>
                  {hasQuery ? 'Gợi ý tìm kiếm' : 'Tìm kiếm gần đây'}
                </span>
                {!hasQuery && recentSearches.length > 0 && (
                  <button
                    type="button"
                    className={styles.clearHistoryBtn}
                    onClick={clearAllRecent}
                  >
                    Xóa tất cả
                  </button>
                )}
              </div>

              {displayedKeywords.map((kw, idx) => {
                const highlighted = activeIndex === idx;
                return (
                  <div
                    key={kw}
                    role="button"
                    tabIndex={-1}
                    className={`${styles.keywordRow} ${
                      highlighted ? styles.itemHighlighted : ''
                    }`}
                    onMouseEnter={() => setActiveIndex(idx)}
                    onClick={() => commitKeywordSearch(kw)}
                  >
                    <span className={styles.keywordLeft}>
                      {hasQuery ? (
                        <Search size={14} />
                      ) : (
                        <Clock size={14} />
                      )}
                      <span className={styles.keywordText}>
                        {hasQuery ? renderHighlighted(kw, value) : kw}
                      </span>
                    </span>

                    {hasQuery ? (
                      <button
                        type="button"
                        className={styles.fillBtn}
                        title="Điền lên ô tìm kiếm"
                        onClick={(e) => {
                          e.stopPropagation();
                          emitChangeDeferred(kw, false);
                          inputRef.current?.focus();
                        }}
                      >
                        <ArrowUpLeft size={14} />
                      </button>
                    ) : (
                      <button
                        type="button"
                        className={styles.fillBtn}
                        title="Xóa khỏi lịch sử"
                        onClick={(e) => removeRecentSearch(kw, e)}
                      >
                        <X size={13} />
                      </button>
                    )}
                  </div>
                );
              })}
            </div>
          )}

          {displayedKeywords.length > 0 &&
            (displayedTracks.length > 0 || suggestLoading) && (
              <div className={styles.divider} />
            )}

          {/* 2. Rich Song Suggestions right inside the Search Bar */}
          {(displayedTracks.length > 0 || suggestLoading) && (
            <div>
              <div className={styles.sectionHeader}>
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}>
                  {!hasQuery && <TrendingUp size={12} />}
                  {hasQuery ? 'Bài hát đề xuất (Nhấn để phát ngay)' : 'Đề xuất phát nhanh'}
                </span>
                {suggestLoading && (
                  <span style={{ textTransform: 'none', fontWeight: 500 }}>
                    Đang tìm...
                  </span>
                )}
              </div>

              {displayedTracks.map((track, tIdx) => {
                const navIdx = displayedKeywords.length + tIdx;
                const highlighted = activeIndex === navIdx;
                const isCurrent = currentTrack?.videoId === track.videoId;

                return (
                  <div
                    key={track.videoId}
                    role="button"
                    tabIndex={-1}
                    className={`${styles.trackRow} ${
                      highlighted ? styles.itemHighlighted : ''
                    } ${isCurrent ? styles.trackPlaying : ''}`}
                    onMouseEnter={() => {
                      setActiveIndex(navIdx);
                      prewarmTracks(track);
                    }}
                    onClick={() => commitTrackPlay(track)}
                  >
                    <div className={styles.thumbWrap}>
                      <img
                        src={track.coverUrl}
                        alt={track.title}
                        className={styles.thumb}
                        loading="lazy"
                      />
                      <span
                        className={`${styles.thumbOverlay} ${
                          isCurrent ? styles.thumbOverlayVisible : ''
                        }`}
                      >
                        {isCurrent && isPlaying ? (
                          <span className="aw-eq">
                            <span />
                            <span />
                            <span />
                          </span>
                        ) : isCurrent ? (
                          <Pause size={15} fill="currentColor" />
                        ) : (
                          <Play
                            size={15}
                            fill="currentColor"
                            style={{ marginLeft: 1 }}
                          />
                        )}
                      </span>
                    </div>

                    <div className={styles.trackMeta}>
                      <span className={styles.trackTitle}>
                        {hasQuery
                          ? renderHighlighted(track.title, value)
                          : track.title}
                      </span>
                      <span className={styles.trackSub}>
                        {hasQuery
                          ? renderHighlighted(track.artist, value)
                          : track.artist}{' '}
                        • {track.album}
                      </span>
                    </div>

                    <div className={styles.trackRight}>
                      <span className={styles.playBadge}>
                        {isCurrent && isPlaying ? 'Tạm dừng' : 'Phát'}
                      </span>
                      <span className={styles.duration}>{track.durationText}</span>
                    </div>
                  </div>
                );
              })}

              {displayedTracks.length === 0 && suggestLoading && (
                <div className={styles.loadingHint}>
                  <Loader2 size={14} className="aw-spin" />
                  <span>Đang tải danh sách bài hát từ YouTube Music...</span>
                </div>
              )}
            </div>
          )}

          {/* 3. View All Results Footer */}
          {hasQuery && (
            <button
              type="button"
              className={`${styles.footerAction} ${
                activeIndex === navItems.length - 1
                  ? styles.itemHighlighted
                  : ''
              }`}
              onMouseEnter={() => setActiveIndex(navItems.length - 1)}
              onClick={() => commitKeywordSearch(value)}
            >
              <span>Xem tất cả kết quả cho &ldquo;{value.trim()}&rdquo;</span>
              <ArrowRight size={15} />
            </button>
          )}
        </div>
      )}
    </div>
  );
};

export const SearchInput = React.memo(SearchInputComponent);
