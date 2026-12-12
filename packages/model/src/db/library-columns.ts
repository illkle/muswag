import { getColumns } from "drizzle-orm";

import { LIBRARY_ALBUM_FIELDS, LIBRARY_ARTIST_FIELDS, LIBRARY_SONG_FIELDS } from "../library-views.js";
import { albums, artists, songs } from "./schema.js";

/** A sort change moves rows in a page even though the key itself never crosses IPC. */
function unannounced<T extends object>(columns: T, relevant: readonly Extract<keyof T, string>[]) {
  const watched = new Set<string>(relevant);
  return Object.keys(columns).filter((key) => !watched.has(key));
}

export const UNANNOUNCED_COLUMNS = {
  songs: unannounced(getColumns(songs), [...LIBRARY_SONG_FIELDS, "titleSortKey", "albumOrderKey", "artistOrderKey"]),
  albums: unannounced(getColumns(albums), [...LIBRARY_ALBUM_FIELDS, "artistSortKey", "created"]),
  artists: unannounced(getColumns(artists), LIBRARY_ARTIST_FIELDS),
};
