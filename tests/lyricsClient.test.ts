import test from 'node:test';
import assert from 'node:assert/strict';
import {
  clearLyricsClientCacheForTests,
  fetchTrackLyrics,
  getCachedTrackLyrics,
  getLyricsClientCacheSizeForTests,
  LYRICS_CLIENT_LRU_CAPACITY,
  prefetchTrackLyrics,
} from '../src/lib/lyricsClient';
import { LyricsResponse } from '../src/types/music';

function makeSyncedPayload(title: string): LyricsResponse {
  return {
    synced: true,
    plainText: `${title} line 1\n${title} line 2`,
    lines: [
      { timeSec: 0, text: '♪' },
      { timeSec: 8.4, text: `${title} line 1` },
      { timeSec: 13.1, text: `${title} line 2` },
    ],
    source: 'Timed Lyrics',
  };
}

test('fetchTrackLyrics coalesces concurrent identical requests via singleflight and serves 0ms LRU hits', async () => {
  clearLyricsClientCacheForTests();
  let networkCalls = 0;

  const mockFetcher = async () => {
    networkCalls += 1;
    await new Promise((r) => setTimeout(r, 25));
    return new Response(JSON.stringify(makeSyncedPayload('Váy Cưới')), {
      status: 200,
      headers: { 'Content-Type': 'application/json' },
    });
  };

  const track = {
    videoId: '-ez5YpQQ5ro',
    title: 'Váy Cưới',
    artist: 'Erik và Kai Đinh',
    durationSec: 224,
  };

  const burst = await Promise.all(
    Array.from({ length: 6 }, () =>
      fetchTrackLyrics(track, { fetcher: mockFetcher })
    )
  );

  assert.equal(networkCalls, 1);
  for (const r of burst) {
    assert.ok(r?.synced);
    assert.equal(r?.lines[0].text, '♪');
  }

  // Subsequent lookup with a different durationSec still hits canonical `vid:-ez5YpQQ5ro` synchronously
  const syncHit = getCachedTrackLyrics({ ...track, durationSec: 0 });
  assert.ok(syncHit?.synced);
  assert.equal(networkCalls, 1);
});

test('client LRU cache strictly bounds memory to LYRICS_CLIENT_LRU_CAPACITY entries', async () => {
  clearLyricsClientCacheForTests();
  const mockFetcher = async (path: string) =>
    new Response(JSON.stringify(makeSyncedPayload(path)), { status: 200 });

  for (let i = 0; i < LYRICS_CLIENT_LRU_CAPACITY + 30; i++) {
    const vid = `vid_${String(i).padStart(7, '0')}`;
    await fetchTrackLyrics(
      { videoId: vid, title: `Song ${i}`, artist: 'Artist', durationSec: 200 },
      { fetcher: mockFetcher }
    );
  }

  assert.equal(getLyricsClientCacheSizeForTests(), LYRICS_CLIENT_LRU_CAPACITY);
  // Oldest 30 entries must have been evicted
  assert.equal(
    getCachedTrackLyrics({
      videoId: 'vid_0000000',
      title: 'Song 0',
      artist: 'Artist',
      durationSec: 200,
    }),
    null
  );
  // Newest entries remain cached
  assert.ok(
    getCachedTrackLyrics({
      videoId: `vid_${String(LYRICS_CLIENT_LRU_CAPACITY + 29).padStart(7, '0')}`,
      title: 'Recent',
      artist: 'Artist',
      durationSec: 200,
    })?.synced
  );
});

test('rapid track skip AbortController cancels sole in-flight request and negative responses do not poison cache', async () => {
  clearLyricsClientCacheForTests();
  let abortedUpstream = false;

  const slowFetcher = (_path: string, init?: RequestInit) =>
    new Promise<Response>((_resolve, reject) => {
      init?.signal?.addEventListener('abort', () => {
        abortedUpstream = true;
        reject(new DOMException('Aborted', 'AbortError'));
      });
    });

  const ac = new AbortController();
  const track = {
    videoId: 'B45PFGE9xKE',
    title: 'Kẻ Say Tình 3',
    artist: 'Quốc Thiên',
    durationSec: 274,
  };

  const pending = fetchTrackLyrics(track, {
    signal: ac.signal,
    fetcher: slowFetcher,
  });
  ac.abort();
  const abortedResult = await pending;
  assert.equal(abortedResult, null);
  assert.equal(abortedUpstream, true);

  // Transient `source: "none"` miss must NOT permanently poison the client LRU cache
  let attempts = 0;
  const recoveringFetcher = async () => {
    attempts += 1;
    if (attempts === 1) {
      return new Response(
        JSON.stringify({ synced: false, plainText: null, lines: [], source: 'none' }),
        { status: 200 }
      );
    }
    return new Response(JSON.stringify(makeSyncedPayload('Kẻ Say Tình 3')), {
      status: 200,
    });
  };

  const firstTry = await fetchTrackLyrics(track, { fetcher: recoveringFetcher });
  assert.equal(firstTry?.synced, false);
  assert.equal(getCachedTrackLyrics(track), null);

  prefetchTrackLyrics(track, recoveringFetcher);
  await new Promise((r) => setTimeout(r, 15));
  assert.equal(attempts, 2);
  assert.equal(getCachedTrackLyrics(track)?.synced, true);
});
