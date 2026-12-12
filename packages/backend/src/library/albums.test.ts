import { describe, expect, it } from "@effect/vitest";
import type { AlbumSort } from "@muswag/model";
import { Effect } from "effect";

import { apiAlbum, apiSong, seed, TestDatabase } from "../test/index.js";
import { AlbumQueries } from "./albums.js";
import { SongQueries } from "./songs.js";

const layer = TestDatabase();

describe("AlbumQueries", () => {
  it.effect("sorts full and partial release dates with original-date and year fallbacks", () =>
    Effect.gen(function* () {
      yield* seed({
        albums: [
          apiAlbum("day", { year: 1990, releaseDate: { year: 2020, month: 5, day: 20 } }),
          apiAlbum("earlier", { releaseDate: { year: 2020 }, originalReleaseDate: { year: 2020, month: 5, day: 2 } }),
          apiAlbum("month", { releaseDate: { year: 2020, month: 5 }, originalReleaseDate: { year: 1990, month: 12, day: 31 } }),
          apiAlbum("year", { year: 2020, releaseDate: {} }),
          apiAlbum("original", { releaseDate: {}, originalReleaseDate: { year: 2021, month: 1, day: 1 } }),
          apiAlbum("none"),
        ],
      });
      const descending = ["original", "day", "earlier", "month", "year", "none"];
      for (const sort of ["year-desc", "artist", "artist-desc"] as const) {
        expect((yield* AlbumQueries.albumPage(sort, { offset: 0, limit: 20 }, false)).albums.map(({ id }) => id)).toEqual(descending);
      }
      expect((yield* AlbumQueries.albumPage("year", { offset: 0, limit: 20 }, false)).albums.map(({ id }) => id)).toEqual(["year", "month", "earlier", "day", "original", "none"]);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads the albums newest first, those without a year last, albums of a year by id, with the total when asked for", () =>
    Effect.gen(function* () {
      yield* seed({
        albums: [apiAlbum("c", { year: 1990 }), apiAlbum("none-b"), apiAlbum("b", { year: 2001 }), apiAlbum("a", { year: 1990 }), apiAlbum("none-a"), apiAlbum("d", { year: 2020 })],
      });
      const order = ["d", "b", "a", "c", "none-a", "none-b"];
      const pages: string[][] = [];
      for (let offset = 0; offset < order.length; offset += 4) {
        const page = yield* AlbumQueries.albumPage("year-desc", { offset, limit: 4 }, offset === 0);
        expect(page.total).toBe(offset === 0 ? order.length : null);
        pages.push(page.albums.map(({ id }) => id));
      }

      expect(pages).toEqual([order.slice(0, 4), order.slice(4)]);
      expect(yield* AlbumQueries.albumPage("year-desc", { offset: 10, limit: 4 }, true)).toEqual({ albums: [], total: order.length });
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads the albums oldest first, by artist either way, and the most recently added first, those without a year last", () =>
    Effect.gen(function* () {
      yield* seed({
        albums: [
          apiAlbum("c", { year: 1990, artist: "beta", created: "2026-03-01T00:00:00Z" }),
          apiAlbum("none", { artist: "Alpha", created: "2026-01-01T00:00:00Z" }),
          apiAlbum("b", { year: 2001, artist: "Beta", created: "2026-05-01T00:00:00Z" }),
          apiAlbum("a", { year: 1990, artist: "alpha", created: "2026-02-01T00:00:00Z" }),
          apiAlbum("anonymous", { year: 2020, artist: undefined, created: "2026-04-01T00:00:00Z" }),
          apiAlbum("u", { year: 1995, artist: "Ärzte", created: "2026-06-01T00:00:00Z" }),
          apiAlbum("x", { year: 2000, artist: "баста", created: "2026-07-01T00:00:00Z" }),
          apiAlbum("y", { year: 2010, artist: "Баста", created: "2026-08-01T00:00:00Z" }),
        ],
      });
      const ids = (sort: AlbumSort) => AlbumQueries.albumPage(sort, { offset: 0, limit: 10 }, false).pipe(Effect.map(({ albums }) => albums.map(({ id }) => id)));

      expect(yield* ids("year")).toEqual(["a", "c", "u", "x", "b", "y", "anonymous", "none"]);
      // An artist's albums newest first, whatever the case or accents of its name, in any script.
      expect(yield* ids("artist")).toEqual(["anonymous", "a", "none", "u", "b", "c", "y", "x"]);
      expect(yield* ids("artist-desc")).toEqual(["y", "x", "b", "c", "u", "a", "none", "anonymous"]);
      expect(yield* ids("added")).toEqual(["y", "x", "u", "b", "anonymous", "c", "a", "none"]);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads an album with its songs in the order it plays in, and nothing for one it does not have", () =>
    Effect.gen(function* () {
      yield* seed({
        albums: [apiAlbum("album"), apiAlbum("other")],
        songs: [apiSong("b", "album", { discNumber: 1, track: 2 }), apiSong("c", "album", { discNumber: 2, track: 1 }), apiSong("a", "album", { discNumber: 1, track: 1 }), apiSong("x", "other")],
      });

      const { album, songs } = yield* AlbumQueries.album("album");
      expect(album).toMatchObject({ id: "album", name: "Album album" });
      expect(album).not.toHaveProperty("coverArtPath");
      expect(songs.map(({ id }) => id)).toEqual(["a", "b", "c"]);
      expect(songs[0]).not.toHaveProperty("path");
      expect(yield* AlbumQueries.album("gone")).toEqual({ album: null, songs: [] });
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads albums and songs by id, leaving out those the library does not have", () =>
    Effect.gen(function* () {
      yield* seed({ albums: [apiAlbum("a", { year: 2000 }), apiAlbum("b", { year: 2010 })], songs: [apiSong("one", "a"), apiSong("two", "b")] });

      expect((yield* AlbumQueries.albumsByIds(["a", "gone", "b", "a"])).map(({ id }) => id)).toEqual(["b", "a"]);
      expect((yield* SongQueries.librarySongsByIds(["two", "gone", "one"])).map(({ id }) => id).sort()).toEqual(["one", "two"]);
      expect(yield* AlbumQueries.albumsByIds([])).toEqual([]);
      // More ids than SQLite takes parameters in a statement.
      expect(yield* SongQueries.librarySongsByIds(Array.from({ length: 40_000 }, (_, index) => `missing-${index}`))).toEqual([]);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads the songs of albums, album after album as asked, each in the order its page lists them", () =>
    Effect.gen(function* () {
      yield* seed({
        albums: [apiAlbum("one"), apiAlbum("two")],
        songs: [apiSong("one-2", "one", { track: 2 }), apiSong("two-1", "two", { track: 1 }), apiSong("one-1", "one", { track: 1 })],
      });

      expect(yield* AlbumQueries.albumSongIds(["two", "gone", "one"])).toEqual(["two-1", "one-1", "one-2"]);
      const many = Array.from({ length: 40000 }, (_, i) => String(i));
      expect(yield* AlbumQueries.albumSongIds(["one", ...many, "two", "one"])).toEqual(["one-1", "one-2", "two-1", "one-1", "one-2"]);
      expect(yield* AlbumQueries.albumSongIds([])).toEqual([]);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads the cover art ids of the albums asked for that the library has", () =>
    Effect.gen(function* () {
      yield* seed({ albums: [apiAlbum("covered", { coverArt: "al-covered" }), apiAlbum("bare"), apiAlbum("other", { coverArt: "al-other" })] });

      const coverArts = yield* AlbumQueries.albumCoverArts(["covered", "bare", "gone", "covered"]);
      expect([...coverArts].sort((left, right) => left.id.localeCompare(right.id))).toEqual([
        { id: "bare", coverArt: null },
        { id: "covered", coverArt: "al-covered" },
      ]);
      expect(yield* AlbumQueries.albumCoverArts([])).toEqual([]);
    }).pipe(Effect.provide(layer)),
  );
});
