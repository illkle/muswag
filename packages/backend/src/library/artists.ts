import { albums, artists, songs, type ArtistIndex, type ArtistDetail, type ArtistAppearances, type Discography } from "@muswag/model";
import { eq, inArray, notInArray, sql, type SQL } from "drizzle-orm";
import { Effect } from "effect";

import { Db } from "../db/database.js";
import { isMainArtist, ownAlbum, creditedOnOthers } from "./credits.js";
import { albumSongOrder, artistAlbumOrder } from "./ordering.js";
import { LIBRARY_ALBUM_COLUMNS, LIBRARY_ARTIST_COLUMNS, LIBRARY_SONG_COLUMNS } from "./projections.js";

/** Artists' names as the artists page lists them: by the letters, whatever their case or accents, and numbers by their value. */
const byName = new Intl.Collator(undefined, { sensitivity: "base", numeric: true });

export const ArtistQueries = {
  /** The artists the artists page lists, by name: those with an album of their own, and the rest, which the server lists for their credits on others' albums. */
  artistIndex: () =>
    Db.use((db) => {
      const owners = sql`(
        SELECT ${albums.artistId} FROM ${albums} WHERE ${albums.artistId} IS NOT NULL
        UNION
        SELECT json_extract(billed.value, '$.id') FROM ${albums}, json_each(${albums.artists}) AS billed
        WHERE json_extract(billed.value, '$.id') IS NOT NULL AND ${isMainArtist}
      )`;
      return Effect.all({
        withAlbums: db.select(LIBRARY_ARTIST_COLUMNS).from(artists).where(inArray(artists.id, owners)),
        featured: db.select(LIBRARY_ARTIST_COLUMNS).from(artists).where(notInArray(artists.id, owners)),
      });
    }).pipe(
      Effect.map(({ withAlbums, featured }): ArtistIndex => {
        const byNames = (left: { name: string }, right: { name: string }) => byName.compare(left.name, right.name);
        return { withAlbums: withAlbums.sort(byNames), featured: featured.sort(byNames) };
      }),
    ),

  /** An artist's row and its own albums in `ARTIST_ALBUM_ORDER`, from one transaction. */
  artist: (artistId: string) =>
    Db.use((db) =>
      db.transaction((tx) =>
        Effect.all({
          artist: tx
            .select(LIBRARY_ARTIST_COLUMNS)
            .from(artists)
            .where(eq(artists.id, artistId))
            .pipe(Effect.map(([artist]) => artist ?? null)),
          albums: tx
            .select(LIBRARY_ALBUM_COLUMNS)
            .from(albums)
            .where(ownAlbum(artistId))
            .orderBy(...artistAlbumOrder()),
        }),
      ),
    ).pipe(Effect.map((detail): ArtistDetail => detail)),

  /**
   * An artist's albums and their songs album after album, then the songs that credit it on others'
   * albums, in the order the artist plays in (`openArtist`), from one transaction.
   */
  discography: (artistId: string) =>
    Db.use((db) =>
      db.transaction((tx) =>
        Effect.gen(function* () {
          const songsWhere = (where: SQL | undefined) =>
            tx
              .select(LIBRARY_SONG_COLUMNS)
              .from(songs)
              .innerJoin(albums, eq(albums.id, songs.albumId))
              .where(where)
              .orderBy(...artistAlbumOrder(), ...albumSongOrder());
          const discography: Discography = {
            albums: yield* tx
              .select(LIBRARY_ALBUM_COLUMNS)
              .from(albums)
              .where(ownAlbum(artistId))
              .orderBy(...artistAlbumOrder()),
            songs: yield* songsWhere(ownAlbum(artistId)),
            appearsOn: yield* songsWhere(creditedOnOthers(artistId)),
          };
          return discography;
        }),
      ),
    ),

  /**
   * Where `artistId` appears on other artists' albums: the albums with a song that credits it. The
   * credits are JSON on each song, so this reads every song, which SQLite does far faster than a page.
   * Only the songs whose credits hold the id as JSON writes it, quoted, are taken apart: the few
   * that might credit it. JSON.stringify wrote the column, and writes the id the same way here.
   */
  artistAppearances: (artistId: string) =>
    Db.use((db) =>
      db.all<{ albumId: string; name: string | null }>(sql`
        SELECT DISTINCT ${songs.albumId} AS albumId, json_extract(credit.value, '$.name') AS name
        FROM ${songs}
        JOIN ${albums} ON ${albums.id} = ${songs.albumId}
        JOIN json_each(${songs.artists}) AS credit
        WHERE instr(${songs.artists}, ${JSON.stringify(artistId)}) > 0
          AND json_extract(credit.value, '$.id') = ${artistId} AND NOT ${ownAlbum(artistId)}
      `),
    ).pipe(Effect.map((rows): ArtistAppearances => ({ albumIds: [...new Set(rows.map(({ albumId }) => albumId))], name: rows.find(({ name }) => name)?.name ?? null }))),
};
