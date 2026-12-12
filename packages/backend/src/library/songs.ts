import { LIBRARY_ORDERS, librarySortParts, songs, sortKey, type LibrarySort, type SongPage, type SongPageRequest, type SongRange } from "@muswag/model";
import { gt, lt } from "drizzle-orm";
import { Effect } from "effect";

import { Db } from "../db/database.js";
import { beside, ordered, placeOf } from "./ordering.js";
import { LIBRARY_SONG_COLUMNS, librarySongsIn } from "./projections.js";

/** After every character a sort key has, so text followed by it comes after every key that starts with the text. */
const PAST_KEYS = "\u{10FFFF}";

/** Ranges in order, those that overlap or meet made one, empty ones left out. */
const merged = (ranges: ReadonlyArray<SongRange>) =>
  [...ranges]
    .filter(({ start, end }) => start < end)
    .sort((left, right) => left.start - right.start)
    .reduce<Array<{ start: number; end: number }>>((result, { start, end }) => {
      const last = result.at(-1);
      if (last && start <= last.end) last.end = Math.max(last.end, end);
      else result.push({ start, end });
      return result;
    }, []);

export const SongQueries = {
  /**
   * A page of the songs list in an order, songs as renderers get them, and how many songs there are
   * when `withTotal`; both from one transaction, so they agree. A page after or before a song is found
   * from where that song is through the order's index, and is `null` when the library no longer has it.
   */
  songPage: (sort: LibrarySort, request: SongPageRequest, withTotal: boolean) =>
    Db.use((db) =>
      db.transaction((tx) =>
        Effect.gen(function* () {
          const select = () => tx.select(LIBRARY_SONG_COLUMNS).from(songs);
          let rows;
          if ("offset" in request) {
            rows = yield* select()
              .orderBy(...ordered(sort))
              .limit(request.limit)
              .offset(request.offset);
          } else {
            const place = yield* placeOf(tx, sort, "after" in request ? request.after : request.before);
            if (!place) return null;
            // The songs before a place are read from it backwards, so the nearest are the ones the limit keeps.
            rows =
              "after" in request
                ? yield* select()
                    .where(beside(sort, "after", place))
                    .orderBy(...ordered(sort))
                    .limit(request.limit)
                : (yield* select()
                    .where(beside(sort, "before", place))
                    .orderBy(...ordered(sort, true))
                    .limit(request.limit)).reverse();
          }
          const page: SongPage = { songs: rows, total: withTotal ? yield* tx.$count(songs) : null };
          return page;
        }),
      ),
    ),

  /** The ids of the songs at `ranges` of the songs list in an order, in list order, from one transaction. Overlapping ranges read their songs once. */
  songIds: (sort: LibrarySort, ranges: ReadonlyArray<SongRange>) =>
    Db.use((db) =>
      db.transaction((tx) =>
        Effect.forEach(merged(ranges), ({ start, end }) =>
          tx
            .select({ id: songs.id })
            .from(songs)
            .orderBy(...ordered(sort))
            .limit(end - start)
            .offset(start),
        ),
      ),
    ).pipe(Effect.map((pages) => pages.flat().map(({ id }) => id))),

  /**
   * Where songs whose title, artist or album, as the order goes by, starts at or after `text` begin:
   * how many come before. The key of each order begins with the sort key of what it goes by, so one
   * comparison with the sort key of the text answers it for all of them. Going down, those before are
   * the songs whose key comes after every key that starts with the text.
   */
  songPosition: (sort: LibrarySort, text: string) => {
    const { by, descending } = librarySortParts(sort);
    const key = songs[LIBRARY_ORDERS[by][0]];
    return Db.use((db) => db.$count(songs, descending ? gt(key, sortKey(text) + PAST_KEYS) : lt(key, sortKey(text))));
  },

  /** The songs of `ids` that the library has, as renderers get them, in no particular order. */
  librarySongsByIds: (ids: ReadonlyArray<string>) => Db.use((db) => librarySongsIn(db, ids)),
};
