import { songs, artists, albums, playlists, type SearchHit, type SearchResult, type PlaylistSearchResult } from "@muswag/model";
import { and, isNotNull, sql } from "drizzle-orm";
import { Effect } from "effect";

import { Db, type Database } from "../db/database.js";
import { inIds, LIBRARY_SONG_COLUMNS, LIBRARY_ALBUM_COLUMNS, LIBRARY_ARTIST_COLUMNS } from "../library/projections.js";

/** Only the first 50 entries contribute to playlist artwork, even on a very long playlist. */
const ART_SONGS = 50;

/** Limit each artwork lookup in SQL to avoid decoding an entire playlist when a hit appears. */
const playlistResults = (db: Database, ids: ReadonlyArray<string>) =>
  Effect.gen(function* () {
    const rows = yield* db
      .select({
        id: playlists.id,
        name: sql<string>`json_extract(${playlists.local}, '$.name')`,
        owner: sql<string | null>`json_extract(${playlists.local}, '$.owner')`,
        songCount: sql<number>`json_array_length(${playlists.local}, '$.entries')`,
        firstSongs: sql`(
          SELECT json_group_array(songId) FROM (
            SELECT json_extract(value, '$.songId') AS songId
            FROM json_each(${playlists.local}, '$.entries')
            LIMIT ${ART_SONGS}
          )
        )`.mapWith((value): string[] => JSON.parse(String(value))),
      })
      .from(playlists)
      .where(and(inIds(playlists.id, ids), isNotNull(playlists.local)));
    const songIds = [...new Set(rows.flatMap((row) => row.firstSongs))];
    const tracks = songIds.length ? yield* db.select({ id: songs.id, albumId: songs.albumId }).from(songs).where(inIds(songs.id, songIds)) : [];
    const albumOf = new Map(tracks.map(({ id, albumId }) => [id, albumId]));
    return rows.map(({ firstSongs, ...playlist }): PlaylistSearchResult => ({
      ...playlist,
      albumIds: [...new Set(firstSongs.flatMap((songId) => albumOf.get(songId) ?? []))].slice(0, 4),
    }));
  });

export const SearchQueries = {
  /**
   * The rows of what a search found, in the order it found them, leaving out any that have gone since.
   * Songs come as renderers get them, and playlists with what their result shows.
   */
  searchResults: (hits: ReadonlyArray<SearchHit>) =>
    Db.use((db) => {
      const idsOf = (type: SearchHit["type"]) => hits.flatMap((hit) => (hit.type === type ? [hit.id] : []));
      const [songIds, albumIds, artistIds, playlistIds] = [idsOf("song"), idsOf("album"), idsOf("artist"), idsOf("playlist")];
      return Effect.all([
        songIds.length ? db.select(LIBRARY_SONG_COLUMNS).from(songs).where(inIds(songs.id, songIds)) : Effect.succeed([]),
        albumIds.length ? db.select(LIBRARY_ALBUM_COLUMNS).from(albums).where(inIds(albums.id, albumIds)) : Effect.succeed([]),
        artistIds.length ? db.select(LIBRARY_ARTIST_COLUMNS).from(artists).where(inIds(artists.id, artistIds)) : Effect.succeed([]),
        playlistIds.length ? playlistResults(db, playlistIds) : Effect.succeed([]),
      ]);
    }).pipe(
      Effect.map(([songRows, albumRows, artistRows, playlistRows]) => {
        const found = new Map<string, SearchResult>([
          ...songRows.map((song) => [`song:${song.id}`, { type: "song", id: song.id, song }] as const),
          ...albumRows.map((album) => [`album:${album.id}`, { type: "album", id: album.id, album }] as const),
          ...artistRows.map((artist) => [`artist:${artist.id}`, { type: "artist", id: artist.id, artist }] as const),
          ...playlistRows.map((playlist) => [`playlist:${playlist.id}`, { type: "playlist", id: playlist.id, playlist }] as const),
        ]);
        return hits.flatMap((hit) => found.get(`${hit.type}:${hit.id}`) ?? []);
      }),
    ),
};
