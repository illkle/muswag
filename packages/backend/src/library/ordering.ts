import { ALBUM_ORDER, ARTIST_ALBUM_ORDER, LIBRARY_ORDERS, librarySortParts, songs, albums, type LibrarySort, type AlbumSort } from "@muswag/model";
import { asc, desc, eq, sql, type SQL } from "drizzle-orm";
import { Effect } from "effect";

import type { Database } from "../db/database.js";

/** Pages, selections and playback must use the same ordering. */
const orderColumns = (sort: LibrarySort) => LIBRARY_ORDERS[librarySortParts(sort).by].map((key) => songs[key]);

/** The library in an order, or `backwards` against it. SQLite reads the order's index either way. */
export const ordered = (sort: LibrarySort, backwards = false) => orderColumns(sort).map((column) => (librarySortParts(sort).descending !== backwards ? desc : asc)(column));

/** Where a song is in an order: its values of the order's columns. `undefined` when the library does not have it. */
export const placeOf = (db: Pick<Database, "select">, sort: LibrarySort, id: string) =>
  db
    .select({ key: songs[LIBRARY_ORDERS[librarySortParts(sort).by][0]], id: songs.id })
    .from(songs)
    .where(eq(songs.id, id))
    .pipe(Effect.map(([place]) => place));

/**
 * The songs before or after a place in an order, as a row value comparison, which SQLite answers from
 * the index the order sorts by. Spelled out as `key < ? OR (key = ? AND id < ?)` it reads every song.
 */
export const beside = (sort: LibrarySort, side: "before" | "after", place: { readonly key: string; readonly id: string }) =>
  sql`(${sql.join(orderColumns(sort), sql`, `)}) ${sql.raw((side === "before") !== librarySortParts(sort).descending ? "<" : ">")} (${place.key}, ${place.id})`;

// Prefer a more precise original date when its known components agree with the release date.
// Empty OpenSubsonic dates must not hide a useful fallback.
// Missing month/day sort before the known dates in that year/month.
const albumDate = sql`CASE
  WHEN json_extract(${albums.releaseDate}, '$.year') = json_extract(${albums.originalReleaseDate}, '$.year')
    AND (
      (coalesce(json_extract(${albums.releaseDate}, '$.month'), 0) = 0 AND json_extract(${albums.originalReleaseDate}, '$.month') > 0)
      OR (json_extract(${albums.releaseDate}, '$.month') = json_extract(${albums.originalReleaseDate}, '$.month')
        AND coalesce(json_extract(${albums.releaseDate}, '$.day'), 0) = 0 AND json_extract(${albums.originalReleaseDate}, '$.day') > 0)
    ) THEN ${albums.originalReleaseDate}
  WHEN json_extract(${albums.releaseDate}, '$.year') > 0 THEN ${albums.releaseDate}
  WHEN json_extract(${albums.originalReleaseDate}, '$.year') > 0 THEN ${albums.originalReleaseDate}
  ELSE NULL END`;
const albumDateOrder = sql`coalesce(json_extract(${albumDate}, '$.year'), nullif(${albums.year}, 0)) * 10000
  + coalesce(json_extract(${albumDate}, '$.month'), 0) * 100
  + coalesce(json_extract(${albumDate}, '$.day'), 0)`;

/** Undated albums come last in both date orders. The id breaks ties in every order. */
export const ALBUM_ORDERS: Record<AlbumSort, () => SQL[]> = {
  "year-desc": () => [desc(albumDateOrder), asc(albums.id)],
  year: () => [sql`${albumDateOrder} ASC NULLS LAST`, asc(albums.id)],
  artist: () => [asc(albums.artistSortKey), desc(albumDateOrder), asc(albums.id)],
  "artist-desc": () => [desc(albums.artistSortKey), desc(albumDateOrder), asc(albums.id)],
  added: () => [desc(albums.created), asc(albums.id)],
};

/** An artist's albums in `ARTIST_ALBUM_ORDER`. SQLite puts nulls first going up and last going down, as the order asks. */
export const artistAlbumOrder = () => ARTIST_ALBUM_ORDER.map(({ column, direction }) => (direction === "desc" ? desc : asc)(column === "year" ? albumDateOrder : albums[column]));
/** An album's songs in `ALBUM_ORDER`. */
export const albumSongOrder = () => ALBUM_ORDER.map((column) => asc(songs[column]));
