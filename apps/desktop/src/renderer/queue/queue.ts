import type { QueueSourceRef } from "@muswag/model";
import { useSelector } from "@tanstack/react-store";

import { appCommand } from "#/data/app-command";
import { appState } from "#/data/app-state";
import { useQuery } from "@tanstack/react-query";
import type { QueueView } from "#shared/queue-state";

/** The playback queue lives in main; these send it commands. */
export const QueueActions = {
  playSource: (ref: QueueSourceRef, key: string) => appCommand("queue:playSource", ref, key),
  /** Plays a source in a new random order. */
  shuffleSource: (ref: QueueSourceRef) => appCommand("queue:shuffleSource", ref),
  /** Puts the source playing in a new random order, or back in its own. */
  setShuffle: (on: boolean) => appCommand("queue:setShuffle", on),
  /** Plays an occurrence the queue holds: a queued track, or one of those next in its source. */
  select: (key: string) => appCommand("queue:select", key),
  /** Starts the queue when the player holds nothing. */
  play: () => appCommand("queue:play"),
  /** Queues songs before the queued occurrence `beforeKey`, or after the last. */
  enqueue: (songIds: readonly string[], beforeKey: string | null = null) => appCommand("queue:enqueue", songIds, beforeKey),
  /** Moves queued occurrences before the queued occurrence `beforeKey`, or to the end. */
  moveQueued: (keys: readonly string[], beforeKey: string | null) => appCommand("queue:moveQueued", keys, beforeKey),
  /** Takes queued occurrences out of the queue. */
  removeQueued: (keys: readonly string[]) => appCommand("queue:removeQueued", keys),
  next: () => appCommand("queue:next"),
  previous: () => appCommand("queue:previous"),
};

const EMPTY: QueueView = { nowPlaying: null, source: null, userQueue: [], userQueueTotal: 0, revision: 0 };

export const readQueueIds = (offset: number, limit: number, revision: number, field: "key" | "song") => appCommand("queue:ids", offset, limit, revision, field);

export function useQueuePage(offset: number, limit: number) {
  const revision = useQueueSelector((queue) => queue.revision);
  return useQuery({
    queryKey: ["queue-page", revision, offset, limit],
    queryFn: () => appCommand("queue:page", offset, limit, revision),
    enabled: limit > 0,
    staleTime: Infinity,
    gcTime: 10000,
    retry: false,
    networkMode: "always",
  });
}

/** What `select` makes of the queue, as main's queue manager holds it. The component re-renders only when that changes. */
export const useQueueSelector = <T>(select: (queue: QueueView) => T): T => useSelector(appState.queue, (queue) => select(queue ?? EMPTY));

export const useQueueManagerState = (): QueueView => useQueueSelector((state) => state);

/** Whether the source playing is shuffled; `null` when no source is playing, which leaves nothing to shuffle. */
export const useQueueShuffle = (): boolean | null => useQueueSelector(({ source }) => (source ? Boolean(source.ref.shuffle) : null));

/**
 * The key of the occurrence playing, when the queue is playing through a source `isSource` accepts, so that a
 * list of that source marks its row. A list re-renders only when this changes, and not with every change to the queue.
 */
export const usePlayingKey = (isSource: (ref: QueueSourceRef) => boolean): string | null =>
  useQueueSelector((state) => (state.source && isSource(state.source.ref) && state.nowPlaying?.origin === "source" ? state.nowPlaying.key : null));
