import test from 'node:test';
import assert from 'node:assert/strict';
import {
  buildShuffledIds,
  navBack,
  navForward,
  navPush,
  NavState,
  shouldIgnoreSpacebarTarget,
  stepQueueNext,
  stepQueuePrev,
} from '../src/lib/queue';

test('atomic navigation reducer handles rapid sequential pushes and back/forward cleanly', () => {
  let state: NavState = { stack: [{ kind: 'home' }], index: 0 };
  state = navPush(state, { kind: 'search' });
  state = navPush(state, { kind: 'collection', id: 'liked' });
  state = navPush(state, { kind: 'collection', id: 'liked' }); // duplicate push ignored
  state = navPush(state, { kind: 'collection', id: 'smart:daily-mix' });

  assert.equal(state.stack.length, 4);
  assert.equal(state.index, 3);

  state = navBack(state);
  state = navBack(state);
  assert.equal(state.index, 1);
  assert.deepEqual(state.stack[state.index], { kind: 'search' });

  // Pushing after going back truncates forward history atomically
  state = navPush(state, { kind: 'collection', id: 'offline' });
  assert.equal(state.stack.length, 3);
  assert.equal(state.index, 2);
  assert.deepEqual(state.stack[state.index], { kind: 'collection', id: 'offline' });

  state = navBack(state);
  state = navForward(state);
  assert.equal(state.index, 2);
});

test('deterministic shuffle visits every song once without repeats and Prev walks back accurately', () => {
  const queue = [
    { videoId: 'song_A____1' },
    { videoId: 'song_B____2' },
    { videoId: 'song_C____3' },
    { videoId: 'song_D____4' },
    { videoId: 'song_E____5' },
  ];

  // Seeded deterministic PRNG
  let seed = 42;
  const rng = () => {
    seed = (seed * 1664525 + 1013904223) % 4294967296;
    return seed / 4294967296;
  };

  const order = buildShuffledIds(queue, 'song_C____3', rng);
  assert.equal(order[0], 'song_C____3');
  assert.equal(order.length, 5);
  assert.equal(new Set(order).size, 5);

  // Step forward 5 times -> visits every track once and wraps back to anchor
  const visited: string[] = ['song_C____3'];
  let cur = 'song_C____3';
  for (let i = 0; i < 4; i++) {
    const next = stepQueueNext(queue, cur, true, order);
    assert.ok(next);
    visited.push(next.videoId);
    cur = next.videoId;
  }
  assert.equal(new Set(visited).size, 5);

  // Step backward -> returns to the exact previous songs in reverse order!
  for (let i = visited.length - 2; i >= 0; i--) {
    const prev = stepQueuePrev(queue, cur, true, order);
    assert.ok(prev);
    assert.equal(prev.videoId, visited[i]);
    cur = prev.videoId;
  }
});

test('shouldIgnoreSpacebarTarget ignores buttons, inputs, links and role=button', () => {
  assert.equal(shouldIgnoreSpacebarTarget({ tagName: 'BUTTON' } as unknown as EventTarget), true);
  assert.equal(shouldIgnoreSpacebarTarget({ tagName: 'INPUT' } as unknown as EventTarget), true);
  assert.equal(shouldIgnoreSpacebarTarget({ tagName: 'TEXTAREA' } as unknown as EventTarget), true);
  assert.equal(
    shouldIgnoreSpacebarTarget({
      tagName: 'DIV',
      getAttribute: (k: string) => (k === 'role' ? 'button' : null),
    } as unknown as EventTarget),
    true
  );
  assert.equal(
    shouldIgnoreSpacebarTarget({
      tagName: 'DIV',
      getAttribute: () => null,
      closest: () => null,
    } as unknown as EventTarget),
    false
  );
});
