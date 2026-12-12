import { albums, artists, songs, projectAlbum, projectArtist, projectSong } from "@muswag/model";
import { getColumns, sql } from "drizzle-orm";
import type { SQLiteColumn } from "drizzle-orm/sqlite-core";
import { Effect } from "effect";

import type { Database } from "../db/database.js";

// Project at SELECT time so main never decodes private fields for a renderer query.
export const LIBRARY_SONG_COLUMNS = projectSong(getColumns(songs));
export const LIBRARY_ALBUM_COLUMNS = projectAlbum(getColumns(albums));
export const LIBRARY_ARTIST_COLUMNS = projectArtist(getColumns(artists));

/** `column IN` the values of `ids`, as one parameter however many there are: SQLite caps the parameters of a statement. */
export const inIds = (column: SQLiteColumn, ids: ReadonlyArray<string>) => sql`${column} IN (SELECT value FROM json_each(${JSON.stringify(ids)}))`;

/** The songs of `ids` that the library has, as renderers get them, in no particular order. */
export const librarySongsIn = (db: Pick<Database, "select">, ids: ReadonlyArray<string>) =>
  ids.length === 0
    ? Effect.succeed([])
    : db
        .select(LIBRARY_SONG_COLUMNS)
        .from(songs)
        .where(inIds(songs.id, [...new Set(ids)]));
