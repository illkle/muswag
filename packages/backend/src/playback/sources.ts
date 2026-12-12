import { albums, artists, playlists, songs, type QueueSourceRef, type SourceCursor, type SourceItem, type SourceWindow } from "@muswag/model";
import { eq, inArray, sql } from "drizzle-orm";
import { Effect } from "effect";

import { chunks, STATEMENT_IDS } from "../db/upsert.js";
import { Db } from "../db/database.js";
import type { SongIdList } from "./shuffle-order.js";
import { openSource } from "./open-source.js";

export const PlaybackSources = {
  songsByIds: (ids: ReadonlyArray<string>) =>
    Db.use((db) =>
      Effect.forEach(chunks([...new Set(ids)], STATEMENT_IDS), (chunk) =>
        db
          .select()
          .from(songs)
          .where(inArray(songs.id, [...chunk])),
      ),
    ).pipe(Effect.map((pages) => pages.flat())),

  /** What the album, artist or playlist `ref` is called; `null` for the library, or for one the library does not have. */
  sourceName: (ref: QueueSourceRef) =>
    Db.use((db): Effect.Effect<string | null, unknown> => {
      switch (ref.type) {
        case "album":
          return db
            .select({ name: albums.name })
            .from(albums)
            .where(eq(albums.id, ref.albumId))
            .pipe(Effect.map(([row]) => row?.name ?? null));
        case "artist":
          return db
            .select({ name: artists.name })
            .from(artists)
            .where(eq(artists.id, ref.artistId))
            .pipe(Effect.map(([row]) => row?.name ?? null));
        case "playlist":
          return db
            .select({ name: sql<string | null>`json_extract(${playlists.local}, '$.name')` })
            .from(playlists)
            .where(eq(playlists.id, ref.playlistId))
            .pipe(Effect.map(([row]) => row?.name ?? null));
        case "library":
          return Effect.succeed(null);
      }
    }),

  /**
   * The part of a queue source around `at`: the occurrence `at.key` where the source has it, and
   * otherwise the gap at `at.offset`, which is where that occurrence was. `null` when the source has
   * neither. Up to `behind` occurrences come before the cursor and up to `ahead` after it. A shuffled
   * library is read through `songIds`, every song id it has.
   */
  sourceWindow: (ref: QueueSourceRef, at: { readonly key: string | null; readonly offset: number | null }, size: { readonly behind: number; readonly ahead: number }, songIds?: SongIdList) =>
    Db.use((db) =>
      db.transaction((tx) =>
        Effect.gen(function* () {
          const source = yield* openSource(tx, ref, at.key, songIds);
          const cursor: SourceCursor | null =
            at.key !== null && source.offset !== null ? { type: "item", key: at.key, offset: source.offset } : at.offset !== null ? { type: "gap", offset: at.offset } : null;
          if (!cursor) return null;
          // A gap holds no occurrence, so what follows starts at its offset.
          const after = cursor.type === "item" ? cursor.offset + 1 : cursor.offset;
          // A read can come back short, where a playlist has entries that cannot be played: reading
          // goes on until the window is full or the source ends.
          const next: SourceItem[] = [];
          let end = after;
          while (next.length < size.ahead && end < source.length) {
            const to = end + size.ahead - next.length;
            next.push(...(yield* source.read(end, to)));
            end = to;
          }
          const previous: SourceItem[] = [];
          // A gap may be past the end of a source that shrank.
          let start = Math.min(cursor.offset, source.length);
          while (previous.length < size.behind && start > 0) {
            const from = Math.max(0, start - (size.behind - previous.length));
            previous.unshift(...(yield* source.read(from, start)));
            start = from;
          }
          const [current = null] = cursor.type === "item" ? yield* source.read(cursor.offset, after) : [];
          const window: SourceWindow = { cursor, previous, current, next, hasMore: end < source.length };
          return window;
        }),
      ),
    ),
};
