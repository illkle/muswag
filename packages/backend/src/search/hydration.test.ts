import { describe, expect, it } from "@effect/vitest";
import type { PlaylistState } from "@muswag/model";
import { Effect } from "effect";

import { apiAlbum, apiSong, seed, TestDatabase } from "../test/index.js";
import { SearchQueries } from "./hydration.js";

const layer = TestDatabase();

describe("SearchQueries.searchResults", () => {
  it.effect("reads the rows of what a search found, in its order, songs without the columns only main reads, leaving out what has gone", () =>
    Effect.gen(function* () {
      yield* seed({ albums: [apiAlbum("album")], artists: [{ id: "artist", name: "Someone" }], songs: [apiSong("song", "album", { title: "Harvest", path: "music/harvest.flac" })] });

      const results = yield* SearchQueries.searchResults([
        { type: "song", id: "song" },
        { type: "artist", id: "gone" },
        { type: "artist", id: "artist" },
        { type: "album", id: "album" },
      ]);

      expect(results.map(({ type, id }) => `${type}:${id}`)).toEqual(["song:song", "artist:artist", "album:album"]);
      expect(results[0]).toMatchObject({ song: { title: "Harvest", albumId: "album" } });
      expect(results[0]?.type === "song" && "path" in results[0].song).toBe(false);
      expect(results[1]).toMatchObject({ artist: { name: "Someone" } });
      expect(yield* SearchQueries.searchResults([])).toEqual([]);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads the playlists a search found with the first four albums they draw on, but not those awaiting deletion", () =>
    Effect.gen(function* () {
      const state = (name: string, songIds: string[]): PlaylistState => ({
        name,
        comment: "",
        public: false,
        readonly: false,
        owner: "someone",
        entries: songIds.map((songId, index) => ({ id: `entry-${index}`, songId })),
      });
      yield* seed({
        songs: ["a", "b", "c", "d", "e"].flatMap((album) => [apiSong(`${album}-1`, album), apiSong(`${album}-2`, album)]),
        playlists: [
          { id: "mix", serverId: "mix", base: null, local: state("Mix", ["a-1", "missing", "a-2", "b-1", "c-1", "d-1", "e-1"]), revision: 0 },
          { id: "long", serverId: "long", base: null, local: state("Long", [...Array<string>(49).fill("a-1"), "b-2", "c-1"]), revision: 0 },
          { id: "gone", serverId: "gone", base: state("Gone", []), local: null, revision: 0 },
        ],
      });

      expect(
        yield* SearchQueries.searchResults([
          { type: "playlist", id: "gone" },
          { type: "playlist", id: "mix" },
        ]),
      ).toEqual([{ type: "playlist", id: "mix", playlist: { id: "mix", name: "Mix", songCount: 7, owner: "someone", albumIds: ["a", "b", "c", "d"] } }]);
      expect(yield* SearchQueries.searchResults([{ type: "playlist", id: "long" }])).toEqual([
        { type: "playlist", id: "long", playlist: { id: "long", name: "Long", songCount: 51, owner: "someone", albumIds: ["a", "b"] } },
      ]);
    }).pipe(Effect.provide(layer)),
  );
});
