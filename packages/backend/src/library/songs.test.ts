import { describe, expect, it } from "@effect/vitest";
import type { LibrarySort } from "@muswag/model";
import { Effect } from "effect";

import { apiSong, seed, TestDatabase } from "../test/index.js";
import { SORTS, LIBRARY, libraryOrder } from "../test/library-queries.js";
import { SongQueries } from "./songs.js";

const layer = TestDatabase();

describe("SongQueries", () => {
  it.effect("orders by artist, then album, then disc and track, and by album the same without the artist", () =>
    Effect.gen(function* () {
      yield* seed({
        songs: [
          apiSong("b-x-2", "bx", { artist: "B", album: "X", track: 2 }),
          apiSong("b-x-1", "bx", { artist: "B", album: "X", track: 1 }),
          apiSong("a-y-1", "ay", { artist: "a", album: "Y", track: 1 }),
          apiSong("a-x", "ax", { artist: "a", album: "X" }),
          // An artist whose name another begins with comes before it.
          apiSong("ab-a-1", "aba", { artist: "a b", album: "A", track: 1 }),
        ],
      });
      const ids = (sort: LibrarySort) => SongQueries.songPage(sort, { offset: 0, limit: 10 }, false).pipe(Effect.map((page) => page!.songs.map(({ id }) => id)));

      expect(yield* ids("artist")).toEqual(["a-x", "a-y-1", "ab-a-1", "b-x-1", "b-x-2"]);
      // Two albums of one name are each kept together, by the album's id.
      expect(yield* ids("album")).toEqual(["ab-a-1", "a-x", "b-x-1", "b-x-2", "a-y-1"]);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads the same pages by offset as after and before a song, with the total when asked for", () =>
    Effect.gen(function* () {
      yield* seed({ songs: LIBRARY });
      const limit = 7;
      for (const sort of SORTS) {
        const order = libraryOrder(sort);
        const pages: string[][] = [];
        for (let offset = 0; offset < order.length; offset += limit) {
          const page = yield* SongQueries.songPage(sort, { offset, limit }, offset === 0);
          expect(page!.total).toBe(offset === 0 ? order.length : null);
          pages.push(page!.songs.map(({ id }) => id));
        }
        expect(pages.flat()).toEqual(order);
        for (const [index, page] of pages.entries()) {
          const after = yield* SongQueries.songPage(sort, { after: page.at(-1)!, limit }, true);
          expect(after).toEqual({ songs: expect.any(Array), total: order.length });
          expect(after!.songs.map(({ id }) => id)).toEqual(pages[index + 1] ?? []);
          const before = yield* SongQueries.songPage(sort, { before: page[0]!, limit }, false);
          expect(before!.songs.map(({ id }) => id)).toEqual(pages[index - 1] ?? []);
        }
        // Before a song closer to the start than a page, the page is short.
        expect((yield* SongQueries.songPage(sort, { before: order[3]!, limit }, false))!.songs.map(({ id }) => id)).toEqual(order.slice(0, 3));
      }
    }).pipe(Effect.provide(layer)),
  );

  it.effect("gives songs as renderers get them, and no page around a song the library no longer has", () =>
    Effect.gen(function* () {
      yield* seed({ songs: [apiSong("a", "album", { path: "music/a.flac" })] });

      const page = yield* SongQueries.songPage("title", { offset: 0, limit: 10 }, true);
      expect(page).toMatchObject({ songs: [{ id: "a", albumId: "album" }], total: 1 });
      expect(["path", "bitRate", "comment"].filter((column) => column in page!.songs[0]!)).toEqual([]);

      expect(yield* SongQueries.songPage("title", { after: "gone", limit: 10 }, true)).toBeNull();
      expect(yield* SongQueries.songPage("artist", { before: "gone", limit: 10 }, true)).toBeNull();
      expect(yield* SongQueries.songPage("album", { offset: 5, limit: 10 }, true)).toEqual({ songs: [], total: 1 });
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads the ids at ranges of positions in list order, ranges that overlap or meet read once", () =>
    Effect.gen(function* () {
      yield* seed({ songs: LIBRARY });
      for (const sort of SORTS) {
        const order = libraryOrder(sort);
        const ranges = [
          { start: 5, end: 8 },
          { start: 0, end: 3 },
          { start: 2, end: 4 },
          { start: 8, end: 10 },
          { start: 12, end: 12 },
          { start: 20, end: 40 },
        ];
        expect(yield* SongQueries.songIds(sort, ranges)).toEqual([...order.slice(0, 4), ...order.slice(5, 10), ...order.slice(20)]);
      }
      expect(yield* SongQueries.songIds("title", [])).toEqual([]);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("finds where the songs whose title, artist or album starts at or after a text begin", () =>
    Effect.gen(function* () {
      yield* seed({
        songs: [
          apiSong("1", "x", { title: "apple", artist: "Zed", album: "Moon" }),
          apiSong("2", "x", { title: "Banana", artist: "Zed", album: "Moon" }),
          apiSong("3", "y", { title: "cherry", artist: "Ábba", album: "Ünder" }),
          apiSong("4", "y", { title: "Élan", artist: "Ábba", album: "Ünder" }),
          apiSong("5", "z", { title: "zebra", artist: "Beatles", album: "Abbey Road" }),
        ],
      });
      const positions = (sort: LibrarySort, texts: string[]) => Effect.forEach(texts, (text) => SongQueries.songPosition(sort, text));

      expect(yield* positions("title", ["", "a", "BANANA", "c", "d", "É", "zz"])).toEqual([0, 0, 1, 2, 3, 3, 5]);
      // A text that is a whole artist or album comes before its songs.
      expect(yield* positions("artist", ["abba", "b", "beatles", "beatlesz", "z", "zed", "zz"])).toEqual([0, 2, 2, 3, 3, 3, 5]);
      expect(yield* positions("album", ["abbey road", "m", "u", "under", "v"])).toEqual([0, 1, 3, 3, 5]);
      // Going down, the songs that start with the text come after those past it.
      expect(yield* positions("title-desc", ["", "a", "BANANA", "c", "d", "É", "zz"])).toEqual([0, 4, 3, 2, 2, 1, 0]);
      expect(yield* positions("artist-desc", ["zed", "z", "beatles", "b", "abba"])).toEqual([0, 0, 2, 2, 3]);
    }).pipe(Effect.provide(layer)),
  );
});
