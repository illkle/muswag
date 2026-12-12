import { queueItems, queueResume, queueState, type NowPlaying, type PlaybackItem, type QueueStateRow } from "@muswag/model";
import { eq, inArray } from "drizzle-orm";
import { Effect } from "effect";

import { Db } from "../db/database.js";
import { applyManual, previewManual, manualIds, manualPage, QUEUE_AHEAD, type ManualEdit, type ManualMutation } from "./manual.js";
export { QUEUE_AHEAD, type ManualEdit, type ManualMutation, type ManualPlan } from "./manual.js";

export type StoredQueue = {
  nowPlaying: NowPlaying | null;
  userQueue: readonly PlaybackItem[];
  userQueueTotal: number;
  source: QueueStateRow["source"];
  resumePositionSeconds: number;
};

export const QueueRepository = {
  ids: (offset: number, limit: number, field: "key" | "song") => Db.use((db) => manualIds(db, offset, limit, field)),
  page: (offset: number, limit: number) => Db.use((db) => manualPage(db, offset, limit)),
  preview: (edit: ManualEdit, total: number) => Db.use((db) => db.transaction((tx) => previewManual(tx, edit, total))),
  /** The library supplies a fresh window around the saved cursor on restart. */
  loadQueue: Db.use((db) =>
    db.transaction((tx) =>
      Effect.gen(function* () {
        const [state] = yield* tx.select().from(queueState).where(eq(queueState.id, 1));
        if (!state) return null;
        const { nowPlayingKey, nowPlayingOrigin, source } = state;
        // Older versions kept the playing track among its source neighbors. Its key works for both layouts.
        const [playing] = nowPlayingKey === null ? [] : yield* tx.select().from(queueItems).where(eq(queueItems.key, nowPlayingKey));
        const [resume] = yield* tx.select().from(queueResume).where(eq(queueResume.id, 1));
        return {
          nowPlaying: playing && nowPlayingOrigin ? { key: playing.key, track: playing.track, origin: nowPlayingOrigin } : null,
          userQueue: yield* manualPage(tx, 0, QUEUE_AHEAD),
          userQueueTotal: yield* tx.$count(queueItems, eq(queueItems.list, "user")),
          source: source && { ref: source.ref, cursor: source.cursor },
          resumePositionSeconds: resume?.positionSeconds ?? 0,
        } satisfies StoredQueue;
      }),
    ),
  ),

  /** Commit any manual edit, playback change and resume position together. Ticks only touch queue_resume. */
  writeQueue: (change: { readonly manual?: ManualMutation; readonly state: Pick<StoredQueue, "nowPlaying" | "source"> | null; readonly resumePositionSeconds: number | null }) =>
    Db.use((db) =>
      db.transaction((tx) =>
        Effect.gen(function* () {
          if (change.manual) yield* applyManual(tx, change.manual);
          if (change.state) {
            const { nowPlaying, source } = change.state;
            yield* tx.delete(queueItems).where(inArray(queueItems.list, ["now", "source"]));
            if (nowPlaying) yield* tx.insert(queueItems).values({ key: nowPlaying.key, list: "now", position: 0, track: nowPlaying.track });
            const row = { id: 1, nowPlayingKey: nowPlaying?.key ?? null, nowPlayingOrigin: nowPlaying?.origin ?? null, source };
            yield* tx.insert(queueState).values(row).onConflictDoUpdate({ target: queueState.id, set: row });
          }
          const positionSeconds = change.resumePositionSeconds;
          if (positionSeconds !== null) yield* tx.insert(queueResume).values({ id: 1, positionSeconds }).onConflictDoUpdate({ target: queueResume.id, set: { positionSeconds } });
        }),
      ),
    ),

  clearQueue: Db.use((db) => db.transaction((tx) => Effect.all([tx.delete(queueItems), tx.delete(queueState), tx.delete(queueResume)], { discard: true }))),
};
