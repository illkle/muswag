import { describe, expect, it } from "@effect/vitest";
import { Effect, Layer } from "effect";

import { apiSong, seed, TestDatabase } from "../test/index.js";
import { PlaylistCommands, PlaylistEdits } from "./commands.js";
import { PlaylistQueries } from "./queries.js";

const layer = PlaylistCommands.layer.pipe(Layer.provideMerge(PlaylistEdits.layer), Layer.provideMerge(TestDatabase()));

describe("PlaylistQueries", () => {
  it.effect("keeps the journal and server metadata private and hides tombstones", () =>
    Effect.gen(function* () {
      const view = { name: "Mix", comment: "", owner: "me", public: false, readonly: false, entries: [{ id: "entry", songId: "missing" }] };
      const state = { ...view, allowedUser: ["someone"], duration: 123, changed: "2025-01-01" };
      yield* seed({
        playlists: [
          { id: "mix", serverId: "server", base: state, local: state, revision: 7 },
          { id: "removed", serverId: "removed", base: state, local: null, revision: 8 },
        ],
      });
      expect(yield* PlaylistQueries.playlist("mix")).toStrictEqual({ playlist: { id: "mix", serverId: "server", local: view }, songs: [] });
      expect(yield* PlaylistQueries.playlist("removed")).toStrictEqual({ playlist: null, songs: [] });
      expect(yield* PlaylistQueries.playlistSongIds("removed")).toEqual([]);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads a playlist with the songs of its entries that the library has", () =>
    Effect.gen(function* () {
      yield* seed({ songs: [apiSong("one", "album"), apiSong("two", "album")] });
      const playlist = yield* (yield* PlaylistCommands).create({ name: "Mix", songIds: ["two", "gone", "one", "two"] });

      expect(yield* PlaylistQueries.playlists()).toEqual([{ id: playlist.id, name: "Mix", comment: "", public: false, readonly: false, owner: null, songCount: 4, pending: true }]);
      expect(yield* PlaylistQueries.playlistSongIds(playlist.id)).toEqual(["two", "gone", "one", "two"]);
      const detail = yield* PlaylistQueries.playlist(playlist.id);
      expect(detail.playlist?.local?.entries.map(({ songId }) => songId)).toEqual(["two", "gone", "one", "two"]);
      expect(detail.songs.map(({ id }) => id).sort()).toEqual(["one", "two"]);
      expect(detail.songs[0]).not.toHaveProperty("path");
      expect(yield* PlaylistQueries.playlist("missing")).toEqual({ playlist: null, songs: [] });
    }).pipe(Effect.provide(layer)),
  );
});
