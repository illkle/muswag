import { isDeepStrictEqual } from "node:util";
import { playlistAttempts, playlistOperations, playlists, type PlaylistRecord } from "@muswag/model";
import { eq, inArray } from "drizzle-orm";
import { Effect } from "effect";
import { type Database, write } from "../db/database.js";
import { chunks, STATEMENT_IDS } from "../db/upsert.js";
import { acknowledge, append, type AttemptRow, type Edit } from "./outbox.js";
import { plan, type Plan } from "./planner.js";
import { matchCreations, rebase, remoteState } from "./reconcile.js";
import type { Snapshot } from "./remote.js";

function pauseSync(db: Database, current: PlaylistRecord, sent: AttemptRow | undefined, issue: string) {
  const { id, revision, local } = current;
  if (sent) return db.update(playlistAttempts).set({ issue }).where(eq(playlistAttempts.playlistId, id));
  return db.insert(playlistAttempts).values({ playlistId: id, revision, attempt: local ? { type: "update", state: local } : { type: "delete" }, issue });
}

/** Snapshot and journal are read together after the network finishes. No transaction waits on the server. */
export function pull(db: Database, snapshot: Snapshot) {
  return write(
    Effect.gen(function* () {
      const { remote, ids } = snapshot;
      const plans: Plan[] = [];
      const attempts = new Map((yield* db.select().from(playlistAttempts)).map((row) => [row.playlistId, row]));
      const pending = new Map<string, Edit[]>();
      for (const edit of yield* db.select().from(playlistOperations).orderBy(playlistOperations.playlistId, playlistOperations.revision)) {
        const list = pending.get(edit.playlistId) ?? [];
        list.push(edit);
        pending.set(edit.playlistId, list);
      }

      // Do not decode both entry lists of every unchanged playlist on an incremental pass.
      const all = yield* db.select({ id: playlists.id, serverId: playlists.serverId }).from(playlists);
      const used = new Set(all.map((row) => row.id));
      const claimed = new Set(all.flatMap((row) => (row.serverId === null ? [] : [row.serverId])));
      const wanted = all.filter((row) => row.serverId === null || !ids.has(row.serverId) || remote.has(row.serverId)).map((row) => row.id);
      const records: PlaylistRecord[] = [];
      for (const batch of chunks(wanted, STATEMENT_IDS))
        records.push(
          ...(yield* db
            .select()
            .from(playlists)
            .where(inArray(playlists.id, [...batch]))),
        );
      const unbound = records.flatMap((row) => {
        const sent = attempts.get(row.id);
        return row.serverId === null && sent && !sent.issue && sent.attempt.type === "create" ? [sent] : [];
      });
      const { matches, possible } = matchCreations(unbound, remote, claimed);
      for (const current of records.sort((a, b) => a.id.localeCompare(b.id))) {
        const { id, revision } = current;
        const sent = attempts.get(id);
        if (sent?.issue) continue;
        const edits = pending.get(id) ?? [];
        let serverId = current.serverId;
        const pause = (issue: string) => pauseSync(db, current, sent, issue);
        if (serverId === null && sent?.attempt.type === "create") {
          if (snapshot.failures.length) continue;
          const match = matches.get(id);
          if (!match || !current.local) {
            yield* pause("The server did not confirm creation. Check for an existing copy before saving another.");
            continue;
          }
          serverId = match;
          claimed.add(serverId);
        }
        if (serverId === null) {
          const draft = plan(current, null);
          if (draft) plans.push(draft);
          else yield* db.delete(playlists).where(eq(playlists.id, id));
          continue;
        }

        const observed = remote.get(serverId);
        if (!observed) {
          // Unread is different from absent. A removed playlist with offline edits needs a decision.
          if (ids.has(serverId)) continue;
          if (current.local && (edits.length || sent)) yield* pause("The server no longer lists this playlist. Your changes are still on this device.");
          else yield* db.delete(playlists).where(eq(playlists.id, id));
          continue;
        }
        const result = rebase(current, observed, edits, sent);
        if (typeof result === "string") {
          yield* pause(result);
          continue;
        }
        const { record, through, remaining } = result;
        const next = plan(record, observed);
        if (!next && record.local) record.base = record.local;
        if (next) plans.push(next);
        if (!next && (edits.length || sent)) yield* acknowledge(db, id, revision);
        else if (through >= 0) {
          yield* acknowledge(db, id, through);
          if (Object.keys(remaining).length) yield* append(db, id, through, { type: "details", patch: remaining });
        } else if (sent) yield* db.delete(playlistAttempts).where(eq(playlistAttempts.playlistId, id));
        if (!isDeepStrictEqual(current, record)) {
          yield* db.update(playlists).set({ serverId: record.serverId, base: record.base, local: record.local }).where(eq(playlists.id, id));
        }
      }

      for (const observed of remote.values()) {
        // Reserving possible matches across a partial read keeps them available to recovery on retry.
        if (claimed.has(observed.id) || (snapshot.failures.length && possible.has(observed.id))) continue;
        const state = remoteState(observed, null);
        const id = used.has(observed.id) ? crypto.randomUUID() : observed.id;
        used.add(id);
        yield* db.insert(playlists).values({ id, serverId: observed.id, local: state, base: state, revision: 0 });
      }
      return plans;
    }),
  );
}
