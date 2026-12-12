import { describe, expect, it } from "@effect/vitest";
import { ALBUM_ORDER, albumOccurrenceKey, artistOccurrenceKey, LIBRARY_ORDERS, libraryOccurrenceKey, playlistOccurrenceKey, sortKey, type QueueSourceRef } from "@muswag/model";
import { Effect, Layer } from "effect";
import { SqlClient } from "effect/sql/SqlClient";

import { write } from "../db/database.js";
import { SongQueries } from "../library/songs.js";
import { PlaylistCommands, PlaylistEdits } from "../playlists/commands.js";
import { PlaylistQueries } from "../playlists/queries.js";
import { apiAlbum, apiSong, seed, TestDatabase } from "../test/index.js";
import { SIZE, windowAt, idsOf, SORTS, LIBRARY, libraryOrder, numberedId } from "../test/library-queries.js";
import type { SongIdList } from "./shuffle-order.js";
import { PlaybackSources } from "./sources.js";

const layer = PlaylistCommands.layer.pipe(Layer.provideMerge(PlaylistEdits.layer), Layer.provideMerge(TestDatabase()));

const titled = (id: string, title: string) => apiSong(id, "album", { title });
const songIdList = (ids: ReadonlyArray<string>): SongIdList => ({ length: ids.length, at: (index) => ids[index]!, indexOf: (id) => ids.indexOf(id) });

describe("PlaybackSources.sourceWindow", () => {
  it.effect("reads an album in disc and track order, around the occurrence asked for", () =>
    Effect.gen(function* () {
      yield* seed({
        songs: [apiSong("b", "album", { discNumber: 1, track: 2 }), apiSong("c", "album", { discNumber: 2, track: 1 }), apiSong("a", "album", { discNumber: 1, track: 1 }), apiSong("x", "other")],
      });
      const ref: QueueSourceRef = { type: "album", albumId: "album" };

      const window = yield* windowAt(ref, albumOccurrenceKey("album", "b"));

      expect(window.cursor).toEqual({ type: "item", key: albumOccurrenceKey("album", "b"), offset: 1 });
      expect([idsOf(window.previous), window.current?.track.id, idsOf(window.next)]).toEqual([["a"], "b", ["c"]]);
      expect(window.next[0]).toMatchObject({ key: albumOccurrenceKey("album", "c"), offset: 2 });
      expect(window.hasMore).toBe(false);
      expect(yield* PlaybackSources.sourceWindow(ref, { key: albumOccurrenceKey("album", "x"), offset: null }, SIZE)).toBeNull();
    }).pipe(Effect.provide(layer)),
  );

  it.effect("orders an album as the album page does: no number before any number, and by id where the numbers tie", () =>
    Effect.gen(function* () {
      // Without disc or track numbers, with some of them, and with the same ones twice.
      const numbered: Array<[id: string, discNumber: number | null, track: number | null]> = [
        ["m", 1, 2],
        ["b", 2, 1],
        ["z", null, null],
        ["k", 1, 2],
        ["c", 1, null],
        ["a", 2, null],
        ["y", null, 3],
        ["d", 1, 1],
        ["e", null, null],
        ["B", 1, 2],
        ["x", null, 1],
      ];
      yield* seed({ songs: numbered.map(([id, discNumber, track]) => apiSong(id, "album", { ...(discNumber !== null && { discNumber }), ...(track !== null && { track }) })) });

      const window = yield* PlaybackSources.sourceWindow({ type: "album", albumId: "album" }, { key: null, offset: 0 }, { behind: 0, ahead: numbered.length });

      // TanStack DB's comparison with `nulls: "first"` and `stringSort: "lexical"`, which the album page asks for.
      const expected = [...window!.next].sort((left, right) => {
        for (const column of ALBUM_ORDER) {
          const [a, b] = [left.track[column], right.track[column]];
          if (a === b) continue;
          if (a === null) return -1;
          if (b === null) return 1;
          return a < b ? -1 : 1;
        }
        return 0;
      });
      expect(idsOf(window!.next)).toEqual(idsOf(expected));
      expect(idsOf(window!.next)).toEqual(["e", "z", "x", "y", "c", "d", "B", "k", "m", "a", "b"]);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads an artist's albums newest first, undated ones last and tied years by id, each album in disc and track order", () =>
    Effect.gen(function* () {
      yield* seed({
        albums: [
          apiAlbum("old", { artistId: "artist", year: 2001 }),
          apiAlbum("undated", { artistId: "artist" }),
          apiAlbum("new-b", { artistId: "artist", year: 2020 }),
          apiAlbum("new-a", { artistId: "artist", year: 2020 }),
          apiAlbum("other", { artistId: "someone else", year: 2030 }),
        ],
        songs: [
          apiSong("old-2", "old", { track: 2 }),
          apiSong("old-1", "old", { track: 1 }),
          apiSong("undated-1", "undated", { track: 1 }),
          apiSong("new-b-1", "new-b", { track: 1 }),
          apiSong("new-a-1", "new-a", { track: 1 }),
          apiSong("other-1", "other", { track: 1 }),
        ],
      });
      const ref: QueueSourceRef = { type: "artist", artistId: "artist" };

      const window = yield* windowAt(ref, artistOccurrenceKey("artist", "new-b-1"));

      expect([idsOf(window.previous), window.current?.track.id, idsOf(window.next)]).toEqual([["new-a-1"], "new-b-1", ["old-1", "old-2", "undated-1"]]);
      expect(yield* PlaybackSources.sourceWindow(ref, { key: artistOccurrenceKey("artist", "other-1"), offset: null }, SIZE)).toBeNull();
    }).pipe(Effect.provide(layer)),
  );

  it.effect("keeps to the size asked for and says whether the source goes on", () =>
    Effect.gen(function* () {
      yield* seed({ songs: Array.from({ length: 10 }, (_, index) => apiSong(numberedId(index), "album", { track: index })) });
      const ref: QueueSourceRef = { type: "album", albumId: "album" };
      const size = { behind: 2, ahead: 5 };

      const start = yield* windowAt(ref, albumOccurrenceKey("album", "00"), size);
      expect(idsOf(start.next)).toEqual(["01", "02", "03", "04", "05"]);
      expect(start.hasMore).toBe(true);

      const later = yield* windowAt(ref, albumOccurrenceKey("album", "04"), size);
      expect(idsOf(later.previous)).toEqual(["02", "03"]);
      expect(idsOf(later.next)).toEqual(["05", "06", "07", "08", "09"]);
      expect(later.hasMore).toBe(false);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("finds an occurrence that moved, and leaves a gap where one was removed", () =>
    Effect.gen(function* () {
      yield* seed({ songs: [apiSong("a", "album", { track: 1 }), apiSong("b", "album", { track: 2 }), apiSong("c", "album", { track: 3 })] });
      const ref: QueueSourceRef = { type: "album", albumId: "album" };
      const key = albumOccurrenceKey("album", "b");

      yield* write(SqlClient.use((sql) => sql`UPDATE songs SET track = 4 WHERE id = 'b'`));
      const moved = yield* PlaybackSources.sourceWindow(ref, { key, offset: 1 }, SIZE);
      expect(moved?.cursor).toEqual({ type: "item", key, offset: 2 });
      expect(idsOf(moved!.previous)).toEqual(["a", "c"]);

      yield* write(SqlClient.use((sql) => sql`DELETE FROM songs WHERE id = 'b'`));
      const gone = yield* PlaybackSources.sourceWindow(ref, { key, offset: 1 }, SIZE);
      expect(gone).toMatchObject({ cursor: { type: "gap", offset: 1 }, current: null });
      // What took the removed occurrence's place comes next.
      expect([idsOf(gone!.previous), idsOf(gone!.next)]).toEqual([["a"], ["c"]]);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads a playlist's entries in order, leaving out songs the library does not have", () =>
    Effect.gen(function* () {
      yield* seed({ songs: [apiSong("a", "album"), apiSong("b", "album")] });
      const commands = yield* PlaylistCommands;
      const playlist = yield* commands.create({ name: "Mix", songIds: ["b", "missing", "a", "b"] });
      const entries = playlist.local!.entries;
      const ref: QueueSourceRef = { type: "playlist", playlistId: playlist.id };

      const window = yield* windowAt(ref, playlistOccurrenceKey(playlist.id, entries[0]!.id));

      expect(window.current).toMatchObject({ offset: 0, track: { id: "b" } });
      // The same song twice is two occurrences, each at its own offset.
      expect(window.next.map(({ key, offset, track }) => [key, offset, track.id])).toEqual([
        [playlistOccurrenceKey(playlist.id, entries[2]!.id), 2, "a"],
        [playlistOccurrenceKey(playlist.id, entries[3]!.id), 3, "b"],
      ]);
      expect(yield* PlaybackSources.sourceWindow({ type: "playlist", playlistId: "none" }, { key: "none", offset: null }, SIZE)).toBeNull();
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads past entries that cannot be played until the window is full", () =>
    Effect.gen(function* () {
      yield* seed({ songs: [apiSong("a", "album"), apiSong("z", "album")] });
      const commands = yield* PlaylistCommands;
      const missing = Array.from({ length: 35 }, (_, index) => `missing-${index}`);
      const playlist = yield* commands.create({ name: "Mix", songIds: ["z", ...missing, "a", ...missing, "z"] });
      const entries = playlist.local!.entries;
      const ref: QueueSourceRef = { type: "playlist", playlistId: playlist.id };

      const window = yield* windowAt(ref, playlistOccurrenceKey(playlist.id, entries[36]!.id));

      expect(window.previous.map(({ offset }) => offset)).toEqual([0]);
      expect(window.current).toMatchObject({ offset: 36, track: { id: "a" } });
      expect(window.next.map(({ offset }) => offset)).toEqual([72]);
      expect(window.hasMore).toBe(false);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads what is left before a gap that is past the end of a source that shrank", () =>
    Effect.gen(function* () {
      yield* seed({ songs: Array.from({ length: 20 }, (_, index) => apiSong(numberedId(index), "album", { track: index })) });

      const window = yield* PlaybackSources.sourceWindow({ type: "album", albumId: "album" }, { key: null, offset: 500 }, SIZE);

      expect(window).toMatchObject({ cursor: { type: "gap", offset: 500 }, current: null, next: [], hasMore: false });
      expect(idsOf(window!.previous)).toEqual(Array.from({ length: 10 }, (_, index) => numberedId(index + 10)));
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads the library alphabetically around a song, telling songs with one title apart", () =>
    Effect.gen(function* () {
      yield* seed({ songs: [titled("c", "Intro"), titled("a", "Intro"), titled("b", "Intro"), titled("x", "apple"), titled("y", "Zzz"), titled("z", "Élan")] });
      const ref: QueueSourceRef = { type: "library", sort: "title" };

      const window = yield* windowAt(ref, libraryOccurrenceKey("b"));

      expect(window.cursor).toMatchObject({ type: "item", offset: 3 });
      expect([idsOf(window.previous), window.current?.track.id, idsOf(window.next)]).toEqual([["x", "z", "a"], "b", ["c", "y"]]);
      expect(yield* PlaybackSources.sourceWindow(ref, { key: libraryOccurrenceKey("missing"), offset: null }, SIZE)).toBeNull();
      expect(yield* PlaybackSources.sourceWindow(ref, { key: albumOccurrenceKey("album", "a"), offset: null }, SIZE)).toBeNull();
    }).pipe(Effect.provide(layer)),
  );

  it.effect("orders the library as the renderer does, by comparing the sort columns as JavaScript strings", () =>
    Effect.gen(function* () {
      // Titles the two comparisons would order differently if they were sorted as they are.
      const titles = ["🎵 Notes", "�?", " Private", "ＡＢＣ", "abd", "Abc", "ábc", "zz", "Zz", "中文", "\u{1F600}", "", "a\u{10000}", "aＡ", "", "10", "9"];
      yield* seed({ songs: titles.map((title, index) => titled(`id-${index}`, title)) });

      const window = yield* PlaybackSources.sourceWindow({ type: "library", sort: "title" }, { key: null, offset: 0 }, { behind: 0, ahead: titles.length });

      const expected = [...window!.next].sort((left, right) => {
        for (const column of LIBRARY_ORDERS.title) {
          if (left.track[column] < right.track[column]) return -1;
          if (left.track[column] > right.track[column]) return 1;
        }
        return 0;
      });
      expect(idsOf(window!.next)).toEqual(idsOf(expected));
      expect(window!.next).toHaveLength(titles.length);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("keeps a window of the library around its song as the library changes", () =>
    Effect.gen(function* () {
      yield* seed({ songs: Array.from({ length: 60 }, (_, index) => titled(`id-${numberedId(index)}`, `Song ${numberedId(index)}`)) });
      const ref: QueueSourceRef = { type: "library", sort: "title" };
      const key = libraryOccurrenceKey("id-20");

      const window = yield* windowAt(ref, key);
      expect(window.cursor).toMatchObject({ type: "item", offset: 20 });
      expect(idsOf(window.previous)).toEqual(Array.from({ length: 10 }, (_, index) => `id-${numberedId(index + 10)}`));
      expect(idsOf(window.next)).toEqual(Array.from({ length: 30 }, (_, index) => `id-${numberedId(index + 21)}`));
      expect(window.hasMore).toBe(true);

      // A song that sorts before the one playing pushes it one place down, and a rename moves it.
      yield* seed({ songs: [titled("early", "Song 05 again")] });
      expect((yield* PlaybackSources.sourceWindow(ref, { key, offset: 20 }, SIZE))?.cursor).toMatchObject({ type: "item", offset: 21 });
      yield* write(SqlClient.use((sql) => sql`UPDATE songs SET title = 'Zzz', titleSortKey = ${sortKey("Zzz")} WHERE id = 'id-20'`));
      const renamed = yield* PlaybackSources.sourceWindow(ref, { key, offset: 21 }, SIZE);
      expect(renamed).toMatchObject({ cursor: { type: "item", offset: 60 }, next: [], hasMore: false });
      expect(renamed?.previous).toHaveLength(10);
    }).pipe(Effect.provide(layer)),
  );
});

describe("PlaybackSources.sourceWindow of the library", () => {
  it.effect("plays the library in each order as the songs list shows it, from the song played", () =>
    Effect.gen(function* () {
      yield* seed({ songs: LIBRARY });
      expect(new Set(SORTS.map((sort) => libraryOrder(sort).join())).size).toBe(SORTS.length);
      for (const sort of SORTS) {
        const ref: QueueSourceRef = { type: "library", sort };
        const order = libraryOrder(sort);
        const listed = yield* SongQueries.songPage(sort, { offset: 0, limit: 100 }, false);
        expect(listed!.songs.map(({ id }) => id)).toEqual(order);

        const window = yield* windowAt(ref, libraryOccurrenceKey(order[12]!), { behind: 100, ahead: 100 });
        expect(window.cursor).toMatchObject({ type: "item", offset: 12 });
        expect([...idsOf(window.previous), window.current?.track.id, ...idsOf(window.next)]).toEqual(order);
      }
    }).pipe(Effect.provide(layer)),
  );
});

describe("PlaybackSources.sourceName", () => {
  it.effect("names the album, artist or playlist a queue plays from", () =>
    Effect.gen(function* () {
      yield* seed({ albums: [apiAlbum("album")], artists: [{ id: "artist", name: "The Artist" }] });
      const playlist = yield* (yield* PlaylistCommands).create({ name: "Mix" });

      expect(yield* PlaybackSources.sourceName({ type: "album", albumId: "album" })).toBe("Album album");
      expect(yield* PlaybackSources.sourceName({ type: "artist", artistId: "artist" })).toBe("The Artist");
      expect(yield* PlaybackSources.sourceName({ type: "playlist", playlistId: playlist.id })).toBe("Mix");
      expect(yield* PlaybackSources.sourceName({ type: "album", albumId: "gone" })).toBeNull();
      expect(yield* PlaybackSources.sourceName({ type: "library", sort: "title" })).toBeNull();
      expect((yield* PlaylistQueries.playlists()).map(({ name }) => name)).toEqual(["Mix"]);
    }).pipe(Effect.provide(layer)),
  );
});

describe("PlaybackSources.sourceWindow, shuffled", () => {
  const numbered = Array.from({ length: 60 }, (_, index) => apiSong(numberedId(index), "album", { track: index }));
  const ids = numbered.map(({ id }) => id);
  /** Everything `ref` plays, read by walking its window along as the queue does. */
  const walk = (ref: QueueSourceRef, songIds?: SongIdList) =>
    Effect.gen(function* () {
      const start = yield* PlaybackSources.sourceWindow(ref, { key: null, offset: 0 }, { behind: 0, ahead: 1 }, songIds);
      const played: string[] = [];
      for (let key = start!.next[0]?.key; key !== undefined;) {
        const window = yield* PlaybackSources.sourceWindow(ref, { key, offset: null }, { behind: 1, ahead: 1 }, songIds);
        played.push(window!.current!.track.id);
        expect(window!.cursor).toMatchObject({ type: "item", key, offset: played.length - 1 });
        expect(window!.previous.at(-1)?.track.id).toBe(played.at(-2));
        key = window!.next[0]?.key;
      }
      return played;
    });

  it.effect("plays all of a source once, in an order of its own, whichever kind it is", () =>
    Effect.gen(function* () {
      const commands = yield* PlaylistCommands;
      yield* seed({ albums: [apiAlbum("album", { artistId: "artist" })], songs: numbered });
      const { id: playlistId } = yield* commands.create({ name: "Mix", songIds: ids });

      const shuffle = { seed: 1234, first: null };
      const refs: ReadonlyArray<readonly [QueueSourceRef, SongIdList?]> = [
        [{ type: "album", albumId: "album", shuffle }],
        [{ type: "artist", artistId: "artist", shuffle }],
        [{ type: "playlist", playlistId, shuffle }],
        [{ type: "library", sort: "title", shuffle }, songIdList(ids)],
      ];
      for (const [ref, songIds] of refs) {
        const played = yield* walk(ref, songIds);
        expect(played).not.toEqual(ids);
        expect([...played].sort()).toEqual(ids);
      }
    }).pipe(Effect.provide(layer)),
  );

  it.effect("starts from the occurrence the shuffle was started from, with nothing before it", () =>
    Effect.gen(function* () {
      yield* seed({ songs: numbered });

      const album: QueueSourceRef = { type: "album", albumId: "album", shuffle: { seed: 5, first: albumOccurrenceKey("album", "40") } };
      const library: QueueSourceRef = { type: "library", sort: "title", shuffle: { seed: 5, first: libraryOccurrenceKey("40") } };
      const songIds = songIdList(ids);

      for (const [ref, list, key] of [
        [album, undefined, albumOccurrenceKey("album", "40")],
        [library, songIds, libraryOccurrenceKey("40")],
      ] as const) {
        const window = yield* PlaybackSources.sourceWindow(ref, { key, offset: null }, SIZE, list);
        expect(window).toMatchObject({ cursor: { type: "item", key, offset: 0 }, previous: [], hasMore: true });
        expect(window!.next).toHaveLength(SIZE.ahead);
        expect(yield* walk(ref, list)).toHaveLength(ids.length);
      }
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads nothing from a source with nothing left in it", () =>
    Effect.gen(function* () {
      const shuffle = { seed: 5, first: null };
      const album = yield* PlaybackSources.sourceWindow({ type: "album", albumId: "album", shuffle }, { key: null, offset: 0 }, SIZE);
      const library = yield* PlaybackSources.sourceWindow({ type: "library", sort: "title", shuffle }, { key: null, offset: 0 }, SIZE, songIdList([]));

      expect(album).toMatchObject({ current: null, previous: [], next: [], hasMore: false });
      expect(library).toMatchObject({ current: null, previous: [], next: [], hasMore: false });
    }).pipe(Effect.provide(layer)),
  );

  it.effect("leaves a song the ids still hold out of the window, and finds nothing for one they do not", () =>
    Effect.gen(function* () {
      yield* seed({ songs: numbered.slice(0, 50) });
      const ref: QueueSourceRef = { type: "library", sort: "title", shuffle: { seed: 5, first: null } };
      const songIds = songIdList(ids);

      const window = yield* PlaybackSources.sourceWindow(ref, { key: null, offset: 0 }, { behind: 0, ahead: 60 }, songIds);
      expect(idsOf(window!.next).sort()).toEqual(ids.slice(0, 50));

      expect(yield* PlaybackSources.sourceWindow(ref, { key: libraryOccurrenceKey("nope"), offset: null }, SIZE, songIds)).toBeNull();
    }).pipe(Effect.provide(layer)),
  );
});
