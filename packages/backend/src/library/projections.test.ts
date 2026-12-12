import { expect, it } from "@effect/vitest";
import { albums, artists, songs, LIBRARY_ALBUM_FIELDS, LIBRARY_ARTIST_FIELDS, LIBRARY_SONG_FIELDS, projectAlbum, projectArtist, projectSong } from "@muswag/model";
import { Effect } from "effect";

import { Db } from "../db/database.js";
import { SearchQueries } from "../search/hydration.js";
import { apiAlbum, apiSong, seed, TestDatabase } from "../test/index.js";
import { AlbumQueries } from "./albums.js";
import { ArtistQueries } from "./artists.js";
import { SongQueries } from "./songs.js";

it.effect("uses the same public fields in pages, details, search results and playback updates", () =>
  Effect.gen(function* () {
    yield* seed({
      songs: [apiSong("track", "record", { path: "private.flac", bitRate: 512 })],
      albums: [apiAlbum("record", { artistId: "band", musicBrainzId: "private" })],
      artists: [{ id: "band", name: "Band" }],
    });
    const db = yield* Db;
    const [track] = yield* db.select().from(songs);
    const [record] = yield* db.select().from(albums);
    const [band] = yield* db.select().from(artists);
    expect(track).toMatchObject({ path: "private.flac", bitRate: 512 });
    const song = projectSong(track!);
    const album = projectAlbum(record!);
    const artist = projectArtist(band!);
    expect(Object.keys(song)).toEqual(LIBRARY_SONG_FIELDS);
    expect(Object.keys(album)).toEqual(LIBRARY_ALBUM_FIELDS);
    expect(Object.keys(artist)).toEqual(LIBRARY_ARTIST_FIELDS);
    for (const key of ["titleSortKey", "albumOrderKey", "artistOrderKey", "path", "bitRate"]) expect(song).not.toHaveProperty(key);
    for (const key of ["artistSortKey", "musicBrainzId", "coverArtPath"]) expect(album).not.toHaveProperty(key);
    for (const key of ["artistImageUrl", "coverArtPath"]) expect(artist).not.toHaveProperty(key);

    const page = { offset: 0, limit: 10 };
    expect((yield* SongQueries.songPage("title", page, false))?.songs).toStrictEqual([song]);
    expect((yield* AlbumQueries.albumPage("artist", page, false)).albums).toStrictEqual([album]);
    expect((yield* ArtistQueries.artistIndex()).withAlbums).toStrictEqual([artist]);
    expect(yield* AlbumQueries.album("record")).toStrictEqual({ album, songs: [song] });
    expect(yield* ArtistQueries.artist("band")).toStrictEqual({ artist, albums: [album] });
    expect(yield* ArtistQueries.discography("band")).toStrictEqual({ albums: [album], songs: [song], appearsOn: [] });
    expect(
      yield* SearchQueries.searchResults([
        { type: "song", id: song.id },
        { type: "album", id: album.id },
        { type: "artist", id: artist.id },
      ]),
    ).toStrictEqual([
      { type: "song", id: song.id, song },
      { type: "album", id: album.id, album },
      { type: "artist", id: artist.id, artist },
    ]);
  }).pipe(Effect.provide(TestDatabase())),
);
