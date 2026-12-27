import { Track, View } from '../types/music';

export interface NavState {
  stack: View[];
  index: number;
}

export function viewsEqual(a: View | undefined, b: View): boolean {
  if (!a || a.kind !== b.kind) return false;
  if (a.kind === 'collection' && b.kind === 'collection') {
    return a.id === b.id;
  }
  return true;
}

/** Atomic single-state navigation updater (eliminates stale closure drift on rapid clicks). */
export function navPush(prev: NavState, next: View): NavState {
  const safeIndex = Math.min(Math.max(0, prev.index), Math.max(0, prev.stack.length - 1));
  const cur = prev.stack[safeIndex];
  if (viewsEqual(cur, next)) {
    return prev;
  }
  const sliced = prev.stack.slice(0, safeIndex + 1);
  return {
    stack: [...sliced, next],
    index: sliced.length,
  };
}

export function navBack(prev: NavState): NavState {
  if (prev.index <= 0) return prev;
  return { stack: prev.stack, index: prev.index - 1 };
}

export function navForward(prev: NavState): NavState {
  if (prev.index >= prev.stack.length - 1) return prev;
  return { stack: prev.stack, index: prev.index + 1 };
}

/**
 * Generates a deterministic Fisher-Yates shuffle order over unique videoIds,
 * pinning `anchorVideoId` at index 0 so:
 * - No song repeats until the entire queue finishes
 * - Pressing Prev returns to the exact previous song in the shuffled order
 */
export function buildShuffledIds(
  tracks: Pick<Track, 'videoId'>[],
  anchorVideoId?: string | null,
  rng: () => number = Math.random
): string[] {
  const uniqueIds = Array.from(new Set(tracks.map((t) => t.videoId).filter(Boolean)));
  const rest = anchorVideoId ? uniqueIds.filter((id) => id !== anchorVideoId) : [...uniqueIds];
  for (let i = rest.length - 1; i > 0; i--) {
    const j = Math.floor(rng() * (i + 1));
    const tmp = rest[i];
    rest[i] = rest[j];
    rest[j] = tmp;
  }
  if (anchorVideoId && uniqueIds.includes(anchorVideoId)) {
    return [anchorVideoId, ...rest];
  }
  return rest;
}

export function stepQueueNext<T extends Pick<Track, 'videoId'>>(
  queue: T[],
  currentVideoId: string,
  shuffle: boolean,
  shuffledIds: string[]
): T | null {
  if (queue.length === 0) return null;
  if (shuffle && shuffledIds.length > 0) {
    const byId = new Map(queue.map((t) => [t.videoId, t]));
    const validOrder = shuffledIds.filter((id) => byId.has(id));
    if (validOrder.length > 0) {
      const idx = validOrder.indexOf(currentVideoId);
      const nextId = validOrder[idx >= 0 ? (idx + 1) % validOrder.length : 0];
      return byId.get(nextId) || null;
    }
  }
  const idx = queue.findIndex((t) => t.videoId === currentVideoId);
  const nextIdx = idx >= 0 ? (idx + 1) % queue.length : 0;
  return queue[nextIdx] || null;
}

export function stepQueuePrev<T extends Pick<Track, 'videoId'>>(
  queue: T[],
  currentVideoId: string,
  shuffle: boolean,
  shuffledIds: string[]
): T | null {
  if (queue.length === 0) return null;
  if (shuffle && shuffledIds.length > 0) {
    const byId = new Map(queue.map((t) => [t.videoId, t]));
    const validOrder = shuffledIds.filter((id) => byId.has(id));
    if (validOrder.length > 0) {
      const idx = validOrder.indexOf(currentVideoId);
      const prevId =
        validOrder[idx > 0 ? idx - 1 : validOrder.length - 1];
      return byId.get(prevId) || null;
    }
  }
  const idx = queue.findIndex((t) => t.videoId === currentVideoId);
  const prevIdx = idx > 0 ? idx - 1 : queue.length - 1;
  return queue[prevIdx] || null;
}

const INTERACTIVE_TAGS = new Set(['INPUT', 'TEXTAREA', 'SELECT', 'BUTTON', 'A']);
const INTERACTIVE_ROLES = new Set(['button', 'link', 'slider', 'checkbox', 'switch', 'menuitem', 'tab']);

/** Prevents global Spacebar listener from hijacking Space when focused on buttons/controls. */
export function shouldIgnoreSpacebarTarget(target: EventTarget | null): boolean {
  const el = target as HTMLElement | null;
  if (!el || typeof el !== 'object') return false;
  const tag = (el.tagName || '').toUpperCase();
  if (INTERACTIVE_TAGS.has(tag)) return true;
  if (el.isContentEditable) return true;
  const role = (el.getAttribute?.('role') || '').toLowerCase();
  if (INTERACTIVE_ROLES.has(role)) return true;
  if (typeof el.closest === 'function') {
    if (el.closest('button, a, input, textarea, select, [contenteditable="true"], [role="button"], [role="slider"]')) {
      return true;
    }
  }
  return false;
}
