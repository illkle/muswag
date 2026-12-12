import { QueueRepository, type Db, type ManualEdit, type ManualPlan, type ManualMutation, type StoredQueue } from "@muswag/backend";
import type { PlaybackItem } from "@muswag/model";
import type { Effect } from "effect";
import type { QueueManagerState } from "./state";

export interface QueueStorage {
  ids(offset: number, limit: number, field: "key" | "song"): Promise<readonly string[]>;
  page(offset: number, limit: number): Promise<readonly PlaybackItem[]>;
  preview(edit: ManualEdit, total: number): Promise<ManualPlan | null>;
  load(): Promise<StoredQueue | null>;
  save(state: QueueManagerState, resumePositionSeconds: number | null, manual?: ManualMutation): Promise<void>;
  clear(): Promise<void>;
}

export function createQueueStorage(run: <A, E>(effect: Effect.Effect<A, E, Db>) => Promise<A>): QueueStorage {
  let saved: QueueManagerState | undefined;
  let position: number | undefined;
  return {
    ids: (offset, limit, field) => run(QueueRepository.ids(offset, limit, field)),
    page: (offset, limit) => run(QueueRepository.page(offset, limit)),
    preview: (edit, total) => run(QueueRepository.preview(edit, total)),
    async load() {
      const stored = await run(QueueRepository.loadQueue);
      saved = undefined;
      position = stored?.resumePositionSeconds;
      return stored;
    },
    async save(queue, resumePositionSeconds, manual) {
      // Manual edits and position ticks usually leave both playback references untouched.
      const { nowPlaying, source } = queue;
      const unchanged = saved?.nowPlaying === nowPlaying && saved.source === source;
      const state = unchanged ? null : { nowPlaying, source: source && { ref: source.ref, cursor: source.window.cursor } };
      const next = resumePositionSeconds === position ? null : resumePositionSeconds;
      if (!state && !manual && next === null) return;
      await run(QueueRepository.writeQueue({ state, resumePositionSeconds: next, ...(manual && { manual }) }));
      saved = queue;
      position = next ?? position;
    },
    async clear() {
      saved = undefined;
      position = undefined;
      await run(QueueRepository.clearQueue);
    },
  };
}
