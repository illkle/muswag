import type { NowPlaying, PlaybackItem, QueueSourceRef, SourceItem, SourceWindow } from "@muswag/model";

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

/** Resolve the current track or a source occurrence. Manual selections consume their prefix in storage. */
export function queueStateAt(state: QueueManagerState, key: string): PlayingQueueState | undefined {
  if (state.nowPlaying?.key === key) return { ...state, nowPlaying: state.nowPlaying };
  if (!state.source) return undefined;
  const { ref, window } = state.source;
  const items = sourceWindowItems(window);
  const index = items.findIndex((item) => item.key === key);
  const current = items[index];
  if (!current) return undefined;
  // Advancing in the source passes the entire manual queue.
  const passedQueue = window.next.includes(current);
  return {
    nowPlaying: { key, track: current.track, origin: "source" },
    userQueueTotal: passedQueue ? 0 : state.userQueueTotal,
    userQueue: passedQueue ? [] : state.userQueue,
    source: {
      ref,
      window: {
        cursor: { type: "item", key, offset: current.offset },
        previous: items.slice(0, index),
        current,
        next: items.slice(index + 1),
        hasMore: window.hasMore,
      },
    },
  };
}
