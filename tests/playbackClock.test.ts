import test from 'node:test';
import assert from 'node:assert/strict';
import {
  findActiveLyricIndex,
  getPlaybackTime,
  resetPlaybackTime,
  setPlaybackTime,
  subscribePlaybackTime,
} from '../src/lib/playbackClock';

test('playback clock notifies listeners, ignores duplicate/invalid values and unsubscribes cleanly', () => {
  resetPlaybackTime();
  assert.equal(getPlaybackTime(), 0);

  const seen: number[] = [];
  const unsubscribe = subscribePlaybackTime((t) => seen.push(t));

  setPlaybackTime(1.25);
  setPlaybackTime(1.25); // duplicate is ignored
  setPlaybackTime(-5); // clamped to 0
  setPlaybackTime(Number.NaN); // invalid -> 0 (already 0, no notification)
  setPlaybackTime(Number.POSITIVE_INFINITY); // invalid -> 0
  setPlaybackTime(42.5);

  assert.deepEqual(seen, [1.25, 0, 42.5]);
  assert.equal(getPlaybackTime(), 42.5);

  unsubscribe();
  setPlaybackTime(99);
  assert.deepEqual(seen, [1.25, 0, 42.5]);
  assert.equal(getPlaybackTime(), 99);

  resetPlaybackTime();
  assert.equal(getPlaybackTime(), 0);
});

test('findActiveLyricIndex matches legacy linear-scan semantics for synced lyrics', () => {
  const lines = [
    { timeSec: 0, text: 'zero' },
    { timeSec: 5, text: 'five' },
    { timeSec: 10.5, text: 'ten' },
    { timeSec: 20, text: 'twenty' },
  ];

  assert.equal(findActiveLyricIndex(null, 3), -1);
  assert.equal(findActiveLyricIndex(undefined, 3), -1);
  assert.equal(findActiveLyricIndex([], 3), -1);

  // Before the first timestamp, legacy code keeps index 0 active.
  assert.equal(findActiveLyricIndex([{ timeSec: 4, text: 'late start' }], 0), 0);

  assert.equal(findActiveLyricIndex(lines, 0), 0);
  assert.equal(findActiveLyricIndex(lines, 4.65), 0);
  // 0.34s karaoke lead-in makes the next line active slightly early.
  assert.equal(findActiveLyricIndex(lines, 4.66), 1);
  assert.equal(findActiveLyricIndex(lines, 10.16), 2);
  assert.equal(findActiveLyricIndex(lines, 10.5), 2);
  assert.equal(findActiveLyricIndex(lines, 999), 3);

  // Custom lead-in is respected.
  assert.equal(findActiveLyricIndex(lines, 4.8, 0), 0);
  assert.equal(findActiveLyricIndex(lines, 5, 0), 1);

  // Binary search returns the right-most entry for duplicate timestamps,
  // matching the old loop which kept advancing while time >= line time.
  const duplicates = [
    { timeSec: 1, text: 'a' },
    { timeSec: 5, text: 'b' },
    { timeSec: 5, text: 'c' },
    { timeSec: 9, text: 'd' },
  ];
  assert.equal(findActiveLyricIndex(duplicates, 4.7), 2);
  assert.equal(findActiveLyricIndex(duplicates, 0), 0);
});

test('findActiveLyricIndex agrees with legacy linear scan over a dense random timeline', () => {
  const lines = Array.from({ length: 400 }, (_, i) => ({
    timeSec: i * 0.37,
    text: `line ${i}`,
  }));
  const legacy = (t: number) => {
    let idx = 0;
    for (let i = 0; i < lines.length; i++) {
      if (t + 0.34 >= lines[i].timeSec) idx = i;
      else break;
    }
    return idx;
  };
  for (let t = -1; t <= 160; t += 0.013) {
    assert.equal(findActiveLyricIndex(lines, t), legacy(t));
  }
});
