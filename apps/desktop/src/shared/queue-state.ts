import type { LibrarySong, QueueSourceRef, SourceCursor } from "@muswag/model";
export type QueueItemView = { readonly key: string; readonly track: LibrarySong };
type SourceItemView = QueueItemView & { readonly offset: number };
export type QueueView = {
  readonly nowPlaying: (QueueItemView & { readonly origin: "user" | "source" }) | null;
  /** A small head for transport controls. The panel pages through the full list by revision. */
  readonly userQueue: readonly QueueItemView[];
  readonly userQueueTotal: number;
  readonly revision: number;
  readonly source: {
    readonly ref: QueueSourceRef;
    readonly window: {
      readonly cursor: SourceCursor;
      readonly previous: readonly SourceItemView[];
      readonly current: SourceItemView | null;
      readonly next: readonly SourceItemView[];
      readonly hasMore: boolean;
    };
  } | null;
};

type Controls = Pick<QueueView, "userQueue" | "nowPlaying" | "source">;
export function getQueueCanGoNext(state: Controls): boolean {
  return Boolean(state.userQueue.length || state.source?.window.next.length);
}

/** Previous restarts the occurrence playing once it has started, or steps back to the one before it. */
export function getQueueCanGoPrevious(state: Controls, positionSeconds: number): boolean {
  if (!state.nowPlaying) return false;
  return positionSeconds > 0 || Boolean(state.source?.window.previous.length || (state.nowPlaying.origin === "user" && state.source?.window.current));
}

export function getQueueCanStart(state: Controls): boolean {
  return Boolean(state.nowPlaying || getQueueCanGoNext(state));
}
