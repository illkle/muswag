import { playlistAttempts, playlistOperations, playlists, type PlaylistDetail, type PlaylistSummary, type PlaylistConflict } from "@muswag/model";
import { eq, isNotNull, sql } from "drizzle-orm";
import { Effect } from "effect";

import { Db } from "../db/database.js";
import { librarySongsIn } from "../library/projections.js";

export const PlaylistQueries = {
  /** Read the visible entries and their tracks in a single transaction. */
  playlist: (playlistId: string) =>
    Db.use((db) =>
      db.transaction((tx) =>
        Effect.gen(function* () {
          const [row] = yield* tx.select({ id: playlists.id, serverId: playlists.serverId, local: playlists.local }).from(playlists).where(eq(playlists.id, playlistId));
          if (!row?.local) return { playlist: null, songs: [] };
          const { name, comment, public: isPublic, readonly, owner, entries } = row.local;
          const detail: PlaylistDetail = {
            playlist: { id: row.id, serverId: row.serverId, local: { name, comment, public: isPublic, readonly, ...(owner !== undefined && { owner }), entries } },
            songs: yield* librarySongsIn(
              tx,
              entries.map(({ songId }) => songId),
            ),
          };
          return detail;
        }),
      ),
    ),

  /** Keep both snapshots and occurrence lists out of the sidebar and off IPC. */
  playlists: () =>
    Db.use((db) =>
      db
        .select({
          id: playlists.id,
          name: sql<string>`json_extract(${playlists.local}, '$.name')`,
          comment: sql<string>`json_extract(${playlists.local}, '$.comment')`,
          public: sql`json_extract(${playlists.local}, '$.public')`.mapWith(Boolean),
          readonly: sql`json_extract(${playlists.local}, '$.readonly')`.mapWith(Boolean),
          owner: sql<string | null>`json_extract(${playlists.local}, '$.owner')`,
          songCount: sql<number>`json_array_length(${playlists.local}, '$.entries')`,
          pending: sql`EXISTS (SELECT 1 FROM ${playlistOperations} WHERE ${playlistOperations.playlistId} = ${playlists.id})
            OR EXISTS (SELECT 1 FROM ${playlistAttempts} WHERE ${playlistAttempts.playlistId} = ${playlists.id})`.mapWith(Boolean),
        })
        .from(playlists)
        .where(isNotNull(playlists.local)),
    ).pipe(Effect.map((rows): PlaylistSummary[] => rows)),

  /** A drop needs the songs in occurrence order, including repeated tracks. */
  playlistSongIds: (id: string) =>
    Db.use((db) =>
      db.all<{ songId: string }>(sql`
        SELECT json_extract(entry.value, '$.songId') AS songId
        FROM ${playlists}, json_each(${playlists.local}, '$.entries') AS entry
        WHERE ${playlists.id} = ${id}
        ORDER BY entry.key
      `),
    ).pipe(Effect.map((rows) => rows.map((row) => row.songId))),

  /** Includes tombstones, which no longer have a sidebar entry. */
  playlistConflicts: () =>
    Db.use((db) =>
      db
        .select({
          id: playlists.id,
          revision: playlists.revision,
          name: sql<string>`coalesce(json_extract(${playlists.local}, '$.name'), json_extract(${playlists.base}, '$.name'), json_extract(${playlistAttempts.attempt}, '$.state.name'), 'Playlist')`,
          message: sql<string>`${playlistAttempts.issue}`,
          canRetry: sql`json_extract(${playlistAttempts.attempt}, '$.refused') IS 1`.mapWith(Boolean),
          canCopy: sql`${playlists.local} IS NOT NULL`.mapWith(Boolean),
        })
        .from(playlistAttempts)
        .innerJoin(playlists, eq(playlists.id, playlistAttempts.playlistId))
        .where(isNotNull(playlistAttempts.issue))
        .orderBy(playlists.id),
    ).pipe(Effect.map((rows): PlaylistConflict[] => rows)),
};
