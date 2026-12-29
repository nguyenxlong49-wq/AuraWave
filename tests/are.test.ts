import test from 'node:test';
import assert from 'node:assert/strict';
import {
  areTrackToUiTrack,
  createAreEventId,
  getAreSessionId,
  sanitizePublicExplanation,
} from '../src/lib/areApi';

test('createAreEventId and getAreSessionId satisfy backend 6..=64 identifier schema', () => {
  const sessionId = getAreSessionId();
  assert.ok(sessionId.length >= 6 && sessionId.length <= 64);
  assert.match(sessionId, /^[a-zA-Z0-9_:-]+$/);

  const id1 = createAreEventId('playback_progress');
  const id2 = createAreEventId('playback_progress');
  assert.notEqual(id1, id2);
  assert.ok(id1.length >= 6 && id1.length <= 64);
  assert.match(id1, /^[a-zA-Z0-9_:-]+$/);
});

test('sanitizePublicExplanation strips accidental internal model scores while preserving Vietnamese explanation', () => {
  assert.equal(
    sanitizePublicExplanation('Vì bạn đã nghe "Đi Về Nhà" (0.942) score=0.88'),
    'Vì bạn đã nghe "Đi Về Nhà"'
  );
  assert.equal(
    sanitizePublicExplanation('Hợp gu nghệ sĩ bạn yêu thích • Đen Vâu'),
    'Hợp gu nghệ sĩ bạn yêu thích • Đen Vâu'
  );
});

test('areTrackToUiTrack maps ARE v1 DTO cleanly to AuraWave Track interface', () => {
  const track = areTrackToUiTrack({
    songId: 'sng_123456',
    videoId: '7u4g483WTzw',
    title: 'Nơi Này Có Anh',
    artist: 'Sơn Tùng M-TP',
    album: 'Single',
    durationSec: 260,
    coverUrl: 'https://i.ytimg.com/vi/7u4g483WTzw/hqdefault.jpg',
    verified: true,
    eligibilityStatus: 'eligible',
    explanation: 'Hợp gu nghệ sĩ bạn yêu thích • Sơn Tùng M-TP',
  });

  assert.equal(track.videoId, '7u4g483WTzw');
  assert.equal(track.durationText, '4:20');
  assert.equal(track.verified, true);
  assert.equal(track.reason, 'Hợp gu nghệ sĩ bạn yêu thích • Sơn Tùng M-TP');
});
