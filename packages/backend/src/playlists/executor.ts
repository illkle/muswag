import { playlistAttempts, playlists, SubsonicDecodeError, type SubsonicApiError } from "@muswag/model";
import { eq } from "drizzle-orm";
import { Effect } from "effect";
import type { SubsonicApiService } from "../api/subsonic-api.js";
import { type Database, write } from "../db/database.js";
import { sameArray, songIds } from "./operations.js";
import { readRecord } from "./outbox.js";
import { creationDetails, sameRemoteVersion, updateArgs, type Plan } from "./planner.js";
import { readRemote } from "./remote.js";

const NOT_FOUND = 70;
const REFUSED = [10, 50, NOT_FOUND];

/** Persist the exact write before sending. The user may have edited again during preflight. */
function begin(db: Database, { id, revision, attempt }: Plan) {
  return write(
    Effect.gen(function* () {
      const [current] = yield* db.select({ revision: playlists.revision }).from(playlists).where(eq(playlists.id, id));
      if (!current || current.revision !== revision) return false;
      yield* db.insert(playlistAttempts).values({ playlistId: id, revision, attempt });
      return true;
    }),
  );
}

function dispatch(db: Database, api: SubsonicApiService, { id, attempt, expected }: Plan) {
  return Effect.gen(function* () {
    if (attempt.type === "create") {
      const { state } = attempt;
      const { playlist } = yield* api.createPlaylist({ name: state.name, songId: songIds(state) });
      if (!playlist.id || attempt.knownIds.includes(playlist.id))
        return yield* new SubsonicDecodeError({ method: "createPlaylist", message: "The server did not return a new playlist ID.", cause: null });
      // Bind the id before the second request, even if a delete was queued while creating.
      yield* write(db.update(playlists).set({ serverId: playlist.id }).where(eq(playlists.id, id)));
      const patch = creationDetails(playlist, state);
      if (Object.keys(patch).length) yield* api.updatePlaylist({ playlistId: playlist.id, ...patch });
      return playlist.id;
    }
    if (!expected) return yield* Effect.die(new Error("Missing server playlist for a mutation"));
    if (attempt.type === "delete") yield* api.deletePlaylist({ id: expected.id });
    else yield* api.updatePlaylist(updateArgs(expected, attempt.state));
    return expected.id;
  });
}

/** Only a definite refusal can be retried by the user. An error on the metadata step of a
 * create must never make the create itself retryable. */
function rejected(db: Database, plan: Plan, error: SubsonicApiError) {
  return write(
    Effect.gen(function* () {
      const current = yield* readRecord(db, plan.id);
      const condition = eq(playlistAttempts.playlistId, plan.id);
      const attached = plan.attempt.type === "create" && current?.serverId != null;
      if (!attached && current?.revision !== plan.revision) {
        yield* db.delete(playlistAttempts).where(condition);
        return;
      }
      const message =
        error.code === NOT_FOUND ? "The server could not find this playlist or one of its songs. Check the entries before retrying." : `The server refused this change (${error.message}).`;
      yield* db
        .update(playlistAttempts)
        .set({
          issue: attached ? `The playlist was created, but the server refused its details. Check who can see it. ${error.message}` : message,
          attempt: { ...plan.attempt, refused: true },
        })
        .where(condition);
    }),
  );
}

/** Transport and decoding errors keep the attempt intact for recovery, including interruption on quit. */
export function execute(db: Database, api: SubsonicApiService, plan: Plan) {
  return Effect.gen(function* () {
    const { expected, attempt, id } = plan;
    if (expected && (attempt.type === "delete" || (attempt.type === "update" && !sameArray(expected.songIds, songIds(attempt.state))))) {
      const latest = yield* readRemote(api, expected.id);
      if (!sameRemoteVersion(latest, expected)) return null;
    }
    if (!(yield* begin(db, plan))) return null;
    const result = yield* Effect.result(dispatch(db, api, plan));
    if (result._tag === "Failure") {
      const error = result.failure;
      if (error._tag !== "SubsonicApiError" || !REFUSED.includes(error.code ?? 0)) return yield* error;
      // A missing delete target is success, subject to the same read-back as any deletion.
      if (attempt.type !== "delete" || error.code !== NOT_FOUND) {
        yield* rejected(db, plan, error);
        return null;
      }
    }
    yield* write(db.update(playlistAttempts).set({ confirmed: true }).where(eq(playlistAttempts.playlistId, id)));
    return result._tag === "Success" ? result.success : null;
  });
}
