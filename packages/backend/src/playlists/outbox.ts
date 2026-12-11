import { playlistAttempts, playlistOperations, playlists, type PlaylistOperation, type PlaylistRecord, type PlaylistState } from "@muswag/model";
import { and, eq, lte } from "drizzle-orm";
import { Effect } from "effect";
import type { Database } from "../db/database.js";

export type AttemptRow = typeof playlistAttempts.$inferSelect;
export type Edit = Omit<typeof playlistOperations.$inferSelect, "id">;

/** These helpers run inside the caller's write transaction. Acknowledging a prefix never consumes later edits. */
export function acknowledge(db: Database, id: string, revision: number) {
  return Effect.gen(function* () {
    yield* db.delete(playlistOperations).where(and(eq(playlistOperations.playlistId, id), lte(playlistOperations.revision, revision)));
    yield* db.delete(playlistAttempts).where(and(eq(playlistAttempts.playlistId, id), lte(playlistAttempts.revision, revision)));
  });
}

export function append(db: Database, playlistId: string, revision: number, operation: PlaylistOperation) {
  return db.insert(playlistOperations).values({ playlistId, revision, operation });
}

export function createDraft(db: Database, state: PlaylistState) {
  return Effect.gen(function* () {
    const record: PlaylistRecord = { id: crypto.randomUUID(), serverId: null, base: null, local: state, revision: 0 };
    yield* db.insert(playlists).values(record);
    yield* append(db, record.id, 0, { type: "create", state });
    return record;
  });
}

export function readRecord(db: Database, id: string) {
  return db
    .select()
    .from(playlists)
    .where(eq(playlists.id, id))
    .pipe(Effect.map((rows) => rows[0]));
}
