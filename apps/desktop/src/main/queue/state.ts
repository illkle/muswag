import type { NowPlaying, PlaybackItem, QueueSourceRef, SourceCursor, SourceItem, SourceWindow } from "@muswag/model";

/** Everything the window has materialised, in playback order. */
export function sourceWindowItems(window: SourceWindow): SourceItem[] {
  return [...window.previous, ...(window.current ? [window.current] : []), ...window.next];
}

/** What main's queue manager publishes: the occurrence playing, the user queue and the source around it. */
export type QueueManagerState = {
  nowPlaying: NowPlaying | null;
  userQueue: readonly PlaybackItem[];
  userQueueTotal: number;
  source: { ref: QueueSourceRef; window: SourceWindow } | null;
};

export const emptyQueueState = (): QueueManagerState => ({ nowPlaying: null, userQueueTotal: 0, userQueue: [], source: null });

/** The occurrence "next" would move to: the user queue always wins over the source. */
export function nextTarget(state: QueueManagerState): PlaybackItem | undefined {
  return state.userQueue[0] ?? state.source?.window.next[0];
}

/** The occurrence Play starts when the player holds none: the one playing, which the player has yet to load, or else the next. */
export function startTarget(state: QueueManagerState): PlaybackItem | undefined {
  return state.nowPlaying ?? nextTarget(state);
}

/** The occurrence "previous" would move to. A user-queued track steps back into the source it interrupted. */
export function previousTarget(state: QueueManagerState): PlaybackItem | undefined {
  const source = state.source?.window;
  return (state.nowPlaying?.origin === "user" ? source?.current : undefined) ?? source?.previous.at(-1);
}

/** A queue with an occurrence playing. */
export type PlayingQueueState = QueueManagerState & { nowPlaying: NowPlaying };

/**
 * The queue once playback is on the occurrence `key` it holds: the one playing, a queued track, or one
 * in the window of the source. Queued tracks passed over on the way leave the queue, as they do when
 * stepped through one at a time, and one that was playing does not go back into it. `undefined` when the
 * queue does not hold `key`.
 */
export function queueStateAt(state: QueueManagerState, key: string): PlayingQueueState | undefined {
  if (state.nowPlaying?.key === key) return { ...state, nowPlaying: state.nowPlaying };
  const queued = state.userQueue.findIndex((item) => item.key === key);
  if (queued >= 0)
    return { nowPlaying: { ...state.userQueue[queued]!, origin: "user" }, userQueueTotal: state.userQueueTotal - queued - 1, userQueue: state.userQueue.slice(queued + 1), source: state.source };
  const source = state.source;
  const reached = source && sourceWindowItems(source.window).find((item) => item.key === key);
  if (!source || !reached) return undefined;
  return {
    nowPlaying: { key: reached.key, track: reached.track, origin: "source" },
    // The user queue plays before what follows in the source, so getting there passes all of it.
    userQueueTotal: source.window.next.includes(reached) ? 0 : state.userQueueTotal,
    userQueue: source.window.next.includes(reached) ? [] : state.userQueue,
    source: { ref: source.ref, window: windowAround({ type: "item", key: reached.key, offset: reached.offset }, sourceWindowItems(source.window), source.window.hasMore) },
  };
}

/** `items`, in playback order, as the window around `cursor`. A gap cursor has no current occurrence; what follows it starts at its offset. */
export function windowAround(cursor: SourceCursor, items: readonly SourceItem[], hasMore: boolean): SourceWindow {
  return {
    cursor,
    previous: items.filter(({ offset }) => offset < cursor.offset),
    current: cursor.type === "item" ? (items.find(({ key }) => key === cursor.key) ?? null) : null,
    next: items.filter(({ offset }) => (cursor.type === "item" ? offset > cursor.offset : offset >= cursor.offset)),
    hasMore,
  };
}
