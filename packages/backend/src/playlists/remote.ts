import { playlistAttempts, playlistOperations, playlists, SubsonicDecodeError, type PlaylistWithSongs, type RemotePlaylist } from "@muswag/model";
import { Effect } from "effect";
import { sql } from "drizzle-orm";
import type { SubsonicApiService, SubsonicClientError } from "../api/subsonic-api.js";
import type { Database } from "../db/database.js";

/**
 * Most servers (Navidrome included) never send `readonly`, so ownership is what actually decides
 * whether we may edit a playlist. A playlist with no owner is treated as ours.
 */
function isReadonlyForUser(playlist: { owner?: string | undefined; readonly?: boolean | undefined }, currentUsername: string): boolean {
  if (playlist.readonly === true) return true;
  if (playlist.owner === undefined) return false;
  return playlist.owner.toLowerCase() !== currentUsername.toLowerCase();
}

function toRemotePlaylist(playlist: PlaylistWithSongs, currentUsername: string): RemotePlaylist {
  return {
    id: playlist.id,
    name: playlist.name,
    comment: playlist.comment ?? "",
    public: playlist.public ?? false,
    readonly: isReadonlyForUser(playlist, currentUsername),
    songIds: (playlist.entry ?? []).map(({ id }) => id),
    ...(playlist.owner !== undefined && { owner: playlist.owner }),
    created: playlist.created,
    changed: playlist.changed,
    duration: playlist.duration,
    ...(playlist.coverArt !== undefined && { coverArt: playlist.coverArt }),
    ...(playlist.allowedUser !== undefined && { allowedUser: [...playlist.allowedUser] }),
    ...(playlist.validUntil !== undefined && { validUntil: playlist.validUntil }),
  };
}

/** A failed detail read is never evidence of deletion. */
export function readRemote(api: SubsonicApiService, id: string) {
  return api.getPlaylist({ id }).pipe(
    Effect.flatMap(({ playlist }) => {
      if (playlist.id !== id || (playlist.entry?.length ?? 0) !== playlist.songCount) {
        return Effect.fail(new SubsonicDecodeError({ method: "getPlaylist", message: "Incomplete playlist response for " + id, cause: null }));
      }
      return Effect.succeed(toRemotePlaylist(playlist, api.username));
    }),
  );
}

export type Snapshot = {
  ids: Set<string>;
  remote: Map<string, RemotePlaylist>;
  failures: SubsonicClientError[];
};

/** A changed timestamp can miss same-second edits. Startup, retries and manual passes always read every playlist. */
export function fetchSnapshot(db: Database, api: SubsonicApiService, concurrency: number, full: boolean, force: ReadonlySet<string> = new Set()) {
  return Effect.gen(function* () {
    const summaries = (yield* api.getPlaylists).playlists.playlist ?? [];
    const ids = new Set(summaries.map((row) => row.id));
    if (ids.size !== summaries.length) return yield* new SubsonicDecodeError({ method: "getPlaylists", message: "Duplicate playlist identifiers in server listing", cause: null });
    const cached = new Map<string, { changed: string; count: number; name: string }>();
    if (!full) {
      const rows = yield* db
        .select({
          id: playlists.serverId,
          name: sql<string>`json_extract(${playlists.base}, '$.name')`,
          changed: sql<string>`json_extract(${playlists.base}, '$.changed')`,
          count: sql<number>`json_array_length(${playlists.base}, '$.entries')`,
        })
        .from(playlists).where(sql`${playlists.base} is not null
        AND NOT EXISTS (SELECT 1 FROM ${playlistOperations} WHERE ${playlistOperations.playlistId} = ${playlists.id})
        AND NOT EXISTS (SELECT 1 FROM ${playlistAttempts} WHERE ${playlistAttempts.playlistId} = ${playlists.id})`);
      for (const row of rows) if (row.id) cached.set(row.id, row);
    }
    const remote = new Map<string, RemotePlaylist>();
    const failures: SubsonicClientError[] = [];
    yield* Effect.forEach(
      summaries,
      (summary) => {
        const previous = cached.get(summary.id);
        if (!force.has(summary.id) && previous && previous.changed === summary.changed && previous.count === summary.songCount && previous.name === summary.name) return Effect.void;
        return readRemote(api, summary.id).pipe(
          Effect.match({
            onSuccess: (value) => {
              remote.set(value.id, value);
            },
            onFailure: (error) => {
              failures.push(error);
            },
          }),
        );
      },
      { concurrency: Math.max(1, concurrency), discard: true },
    );
    return { ids, remote, failures };
  });
}
