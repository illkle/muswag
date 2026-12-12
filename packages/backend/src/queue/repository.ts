import { queueItems, queueResume, queueState, type QueueItemRow, type QueueStateRow } from "@muswag/model";
import { eq, inArray } from "drizzle-orm";
import { Effect } from "effect";

import { applyManual, previewManual, manualIds, manualPage, QUEUE_AHEAD, type ManualEdit, type ManualMutation } from "./manual.js";
export { QUEUE_AHEAD, type ManualEdit, type ManualMutation, type ManualPlan } from "./manual.js";
import { Db } from "../db/database.js";
import { chunks, STATEMENT_IDS } from "../db/upsert.js";

export const QueueRepository = {
  ids: (offset: number, limit: number, field: "key" | "song") => Db.use((db) => manualIds(db, offset, limit, field)),
  page: (offset: number, limit: number) => Db.use((db) => manualPage(db, offset, limit)),
  preview: (edit: ManualEdit, total: number) => Db.use((db) => db.transaction((tx) => previewManual(tx, edit, total))),
  /** Restore the source and manual playback windows, the manual count and the resume position. */
  loadQueue: Db.use((db) =>
    db.transaction((tx) =>
      Effect.all({
        state: tx
          .select()
          .from(queueState)
          .where(eq(queueState.id, 1))
          .pipe(Effect.map((rows) => rows[0] ?? null)),
        userQueueTotal: tx.$count(queueItems, eq(queueItems.list, "user")),
        items: Effect.all([
          tx
            .select()
            .from(queueItems)
            .where(inArray(queueItems.list, ["source", "now"])),
          tx.select().from(queueItems).where(eq(queueItems.list, "user")).orderBy(queueItems.position).limit(QUEUE_AHEAD),
        ]).pipe(Effect.map(([other, head]) => other.concat(head))),
        resumePositionSeconds: tx
          .select()
          .from(queueResume)
          .where(eq(queueResume.id, 1))
          .pipe(Effect.map((rows) => rows[0]?.positionSeconds ?? 0)),
      }),
    ),
  ),

  /** Applies a change to the stored queue in one transaction; `null` leaves the state row or the resume position as it is. The queue's tables are not announced. */
  writeQueue: (change: {
    readonly manual?: ManualMutation;
    readonly upsert: ReadonlyArray<QueueItemRow>;
    readonly remove: ReadonlyArray<string>;
    readonly state: QueueStateRow | null;
    readonly resumePositionSeconds: number | null;
  }) =>
    Db.use((db) =>
      db.transaction((tx) =>
        Effect.gen(function* () {
          if (change.manual) yield* applyManual(tx, change.manual);
          for (const chunk of chunks(change.remove, STATEMENT_IDS)) yield* tx.delete(queueItems).where(inArray(queueItems.key, [...chunk]));
          for (const row of change.upsert) {
            yield* tx
              .insert(queueItems)
              .values(row)
              .onConflictDoUpdate({ target: queueItems.key, set: { list: row.list, position: row.position, track: row.track } });
          }
          if (change.state) yield* tx.insert(queueState).values(change.state).onConflictDoUpdate({ target: queueState.id, set: change.state });
          const positionSeconds = change.resumePositionSeconds;
          if (positionSeconds !== null) yield* tx.insert(queueResume).values({ id: 1, positionSeconds }).onConflictDoUpdate({ target: queueResume.id, set: { positionSeconds } });
        }),
      ),
    ),

  clearQueue: Db.use((db) => db.transaction((tx) => Effect.all([tx.delete(queueItems), tx.delete(queueState), tx.delete(queueResume)], { discard: true }))),
};
