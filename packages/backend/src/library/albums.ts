import { albums, songs, type AlbumDetail, type AlbumPage, type AlbumPageRequest, type AlbumSort } from "@muswag/model";
import { eq, inArray } from "drizzle-orm";
import { Effect } from "effect";

import { Db } from "../db/database.js";
import { chunks, STATEMENT_IDS } from "../db/upsert.js";
import { ALBUM_ORDERS, albumSongOrder, artistAlbumOrder } from "./ordering.js";
import { inIds, LIBRARY_ALBUM_COLUMNS, LIBRARY_SONG_COLUMNS } from "./projections.js";

export const AlbumQueries = {
  /** A page of albums and its optional total, read from the same snapshot. */
  albumPage: (sort: AlbumSort, request: AlbumPageRequest, withTotal: boolean) =>
    Db.use((db) =>
      db.transaction((tx) =>
        Effect.gen(function* () {
          const rows = yield* tx
            .select(LIBRARY_ALBUM_COLUMNS)
            .from(albums)
            .orderBy(...ALBUM_ORDERS[sort]())
            .limit(request.limit)
            .offset(request.offset);
          const page: AlbumPage = { albums: rows, total: withTotal ? yield* tx.$count(albums) : null };
          return page;
        }),
      ),
    ),

  /** An album and its songs in `ALBUM_ORDER`, the order it plays in, from one transaction. */
  album: (albumId: string) =>
    Db.use((db) =>
      db.transaction((tx) =>
        Effect.all({
          album: tx
            .select(LIBRARY_ALBUM_COLUMNS)
            .from(albums)
            .where(eq(albums.id, albumId))
            .pipe(Effect.map(([album]) => album ?? null)),
          songs: tx
            .select(LIBRARY_SONG_COLUMNS)
            .from(songs)
            .where(eq(songs.albumId, albumId))
            .orderBy(...albumSongOrder()),
        }),
      ),
    ).pipe(Effect.map((detail): AlbumDetail => detail)),

  /** The albums of `ids` that the library has, in `ARTIST_ALBUM_ORDER`. */
  albumsByIds: (ids: ReadonlyArray<string>) =>
    Db.use((db) =>
      db
        .select(LIBRARY_ALBUM_COLUMNS)
        .from(albums)
        .where(inIds(albums.id, [...new Set(ids)]))
        .orderBy(...artistAlbumOrder()),
    ),

  /** The cover art ids of the albums in `ids` that the library has, which a song shows its album's cover by. */
  albumCoverArts: (ids: ReadonlyArray<string>) =>
    Db.use((db) =>
      Effect.forEach(chunks([...new Set(ids)], STATEMENT_IDS), (chunk) =>
        db
          .select({ id: albums.id, coverArt: albums.coverArt })
          .from(albums)
          .where(inArray(albums.id, [...chunk])),
      ),
    ).pipe(Effect.map((pages) => pages.flat())),

  /** The songs of the albums `ids`, album after album in that order, each album's in `ALBUM_ORDER`, as its page lists them. */
  albumSongIds: (ids: ReadonlyArray<string>) =>
    Db.use((db) =>
      Effect.forEach(chunks([...new Set(ids)], STATEMENT_IDS), (chunk) =>
        db
          .select({ id: songs.id, albumId: songs.albumId })
          .from(songs)
          .where(inArray(songs.albumId, [...chunk]))
          .orderBy(...albumSongOrder()),
      ),
    ).pipe(
      Effect.map((pages) => {
        const byAlbum = new Map<string | null, string[]>();
        for (const { id, albumId } of pages.flat()) {
          const album = byAlbum.get(albumId);
          if (album) album.push(id);
          else byAlbum.set(albumId, [id]);
        }
        return ids.flatMap((id) => byAlbum.get(id) ?? []);
      }),
    ),
};
