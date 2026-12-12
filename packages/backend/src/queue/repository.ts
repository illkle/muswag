import { queueItems, queueResume, queueState, type QueueItemRow, type QueueStateRow } from "@muswag/model";
import { eq, inArray } from "drizzle-orm";
import { Effect } from "effect";

import { Db } from "../db/database.js";
import { chunks, STATEMENT_IDS } from "../db/upsert.js";

export const QueueRepository = {
  /** The playback queue as stored: its single state row, if any, its occurrences, and where playback resumes. */
  loadQueue: Db.use((db) =>
    Effect.all({
      state: db
        .select()
        .from(queueState)
        .where(eq(queueState.id, 1))
        .pipe(Effect.map((rows) => rows[0] ?? null)),
      items: db.select().from(queueItems),
      resumePositionSeconds: db
        .select()
        .from(queueResume)
        .where(eq(queueResume.id, 1))
        .pipe(Effect.map((rows) => rows[0]?.positionSeconds ?? 0)),
    }),
  ),

  /** Applies a change to the stored queue in one transaction; `null` leaves the state row or the resume position as it is. The queue's tables are not announced. */
  writeQueue: (change: { readonly upsert: ReadonlyArray<QueueItemRow>; readonly remove: ReadonlyArray<string>; readonly state: QueueStateRow | null; readonly resumePositionSeconds: number | null }) =>
    Db.use((db) =>
      db.transaction((tx) =>
        Effect.gen(function* () {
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
