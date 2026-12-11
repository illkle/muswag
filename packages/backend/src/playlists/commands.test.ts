import { describe, expect, it } from "@effect/vitest";
import { playlistOperations, playlists, type PlaylistRecord, type PlaylistState } from "@muswag/model";
import { Effect, Fiber, Layer, Stream } from "effect";

import { Db } from "../db/database.js";
import { rowOf, seed, TestDatabase } from "../test/index.js";
import { PlaylistCommands, PlaylistEdits } from "./commands.js";

const layer = PlaylistCommands.layer.pipe(Layer.provideMerge(PlaylistEdits.layer), Layer.provideMerge(TestDatabase()));

const saved = (id: string) => rowOf(playlists, id).pipe(Effect.map((row) => row as PlaylistRecord));

const synced = (overrides: Partial<PlaylistState> = {}): PlaylistState => ({ name: "Synced", comment: "", public: false, readonly: false, entries: [], ...overrides });

describe("PlaylistCommands", () => {
  it.effect("persists one patch per submit, skips no-ops and rolls back when the journal cannot be written", () =>
    Effect.gen(function* () {
      const db = yield* Db;
      const commands = yield* PlaylistCommands;
      const { id } = yield* commands.create({ name: "Mix", public: true, comment: "Notes" });
      const patch = { name: "Changed", comment: "", public: false };
      yield* commands.updateDetails(id, patch);
      yield* commands.updateDetails(id, patch);
      expect(yield* db.select().from(playlistOperations)).toMatchObject([{ revision: 0 }, { revision: 1, operation: { type: "details", patch } }]);
      yield* db.run("CREATE TEMP TRIGGER fail_append BEFORE INSERT ON playlist_operations BEGIN SELECT RAISE(ABORT,'journal full'); END");
      expect((yield* Effect.exit(commands.rename(id, "Lost")))._tag).toBe("Failure");
      expect(yield* saved(id)).toMatchObject({ revision: 1, local: patch });
    }).pipe(Effect.provide(layer)),
  );

  it.effect("validates and moves a large selection with repeated songs in playlist order", () =>
    Effect.gen(function* () {
      const commands = yield* PlaylistCommands;
      const { id, local } = yield* commands.create({ name: "Large", songIds: Array.from({ length: 10000 }, (_, i) => String(i % 8)) });
      const entries = local!.entries;
      const selected = entries.filter((_, index) => index % 2 === 0).map((e) => e.id);
      yield* commands.moveEntries(id, [...selected].reverse(), null);
      expect((yield* saved(id)).local!.entries.slice(5000).map((e) => e.id)).toEqual(selected);
      yield* commands.removeEntries(id, selected);
      expect((yield* saved(id)).local!.entries).toHaveLength(5000);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("applies ordered offline edits to the persisted playlist row", () =>
    Effect.gen(function* () {
      const commands = yield* PlaylistCommands;
      const playlist = yield* commands.create({ name: "Draft", songIds: ["song-a", "song-a"] });
      const [appended] = yield* commands.addEntries(playlist.id, ["song-b"]);

      yield* commands.addEntries(playlist.id, ["song-c"], appended!.id);
      yield* commands.removeEntry(playlist.id, playlist.local!.entries[1]!.id);
      yield* commands.rename(playlist.id, "Offline mix");
      yield* commands.setComment(playlist.id, "Train ride");
      yield* commands.setVisibility(playlist.id, true);

      const row = yield* saved(playlist.id);
      expect(row.local).toMatchObject({ name: "Offline mix", comment: "Train ride", public: true });
      expect(row.local?.entries.map(({ songId }) => songId)).toEqual(["song-a", "song-c", "song-b"]);
      expect(row.revision).toBe(6);
      expect(row.base).toBeNull();
    }).pipe(Effect.provide(layer)),
  );

  it.effect("preserves the synced snapshot", () =>
    Effect.gen(function* () {
      const state = synced({ entries: [{ id: "remote:server-1:0", songId: "song-a" }] });
      yield* seed({ playlists: [{ id: "server-1", serverId: "server-1", base: state, local: state, revision: 0 }] });
      const commands = yield* PlaylistCommands;

      yield* commands.rename("server-1", "Edited");
      yield* commands.addEntries("server-1", ["song-b"]);
      yield* commands.removeEntry("server-1", state.entries[0]!.id);

      const row = yield* saved("server-1");
      expect(row.base).toEqual(state);
      expect(row.local?.name).toBe("Edited");
      expect(row.local?.entries.map(({ songId }) => songId)).toEqual(["song-b"]);
      expect(row.revision).toBe(3);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("keeps a tombstone for an unsynced create until sync can rule out an in-flight create", () =>
    Effect.gen(function* () {
      const commands = yield* PlaylistCommands;
      const playlist = yield* commands.create({ name: "Temporary" });

      yield* commands.delete(playlist.id);

      expect(yield* saved(playlist.id)).toMatchObject({ serverId: null, base: null, local: null, revision: 1 });
    }).pipe(Effect.provide(layer)),
  );

  it.effect("keeps a tombstone for a server playlist", () =>
    Effect.gen(function* () {
      yield* seed({ playlists: [{ id: "local-1", serverId: "server-1", base: synced(), local: synced(), revision: 0 }] });

      yield* (yield* PlaylistCommands).delete("local-1");

      expect(yield* saved("local-1")).toMatchObject({ serverId: "server-1", local: null, revision: 1 });
    }).pipe(Effect.provide(layer)),
  );

  it.effect("adds many songs as one revision with unique entry ids", () =>
    Effect.gen(function* () {
      const commands = yield* PlaylistCommands;
      const playlist = yield* commands.create({ name: "Album drop", songIds: ["song-a"] });

      const added = yield* commands.addEntries(playlist.id, ["song-b", "song-c", "song-b"]);

      const row = yield* saved(playlist.id);
      expect(row.revision).toBe(1);
      expect(row.local?.entries.map(({ songId }) => songId)).toEqual(["song-a", "song-b", "song-c", "song-b"]);
      expect(new Set(row.local!.entries.map(({ id }) => id)).size).toBe(4);
      expect(added.map(({ songId }) => songId)).toEqual(["song-b", "song-c", "song-b"]);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("inserts bulk additions before the anchor entry", () =>
    Effect.gen(function* () {
      const commands = yield* PlaylistCommands;
      const playlist = yield* commands.create({ name: "Anchored", songIds: ["song-a", "song-b"] });

      yield* commands.addEntries(playlist.id, ["song-x", "song-y"], playlist.local!.entries[1]!.id);

      expect((yield* saved(playlist.id)).local?.entries.map(({ songId }) => songId)).toEqual(["song-a", "song-x", "song-y", "song-b"]);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("moves entries before another one or to the end, as one revision each, and no edit where they are", () =>
    Effect.gen(function* () {
      const commands = yield* PlaylistCommands;
      const playlist = yield* commands.create({ name: "Ordered", songIds: ["song-a", "song-b", "song-c", "song-a"] });
      const [first, second, third, last] = playlist.local!.entries.map(({ id }) => id) as [string, string, string, string];
      const order = saved(playlist.id).pipe(Effect.map((row) => row.local!.entries.map(({ id }) => id)));

      yield* commands.moveEntries(playlist.id, [third], first);
      expect(yield* order).toEqual([third, first, second, last]);

      yield* commands.moveEntries(playlist.id, [third], null);
      expect(yield* order).toEqual([first, second, last, third]);

      // Before the entry that follows it already, or before itself: the order stays, and nothing is written.
      yield* commands.moveEntries(playlist.id, [first], second);
      yield* commands.moveEntries(playlist.id, [first, second], second);
      expect(yield* order).toEqual([first, second, last, third]);
      expect((yield* saved(playlist.id)).revision).toBe(2);

      // Several go together in playlist order, wherever they were.
      yield* commands.moveEntries(playlist.id, [third, first], last);
      expect(yield* order).toEqual([second, first, third, last]);

      // The two entries of one song are told apart by their ids.
      yield* commands.moveEntries(playlist.id, [last], second);
      const row = yield* saved(playlist.id);
      expect(row.local!.entries).toEqual([last, second, first, third].map((id) => playlist.local!.entries.find((entry) => entry.id === id)));
      expect(row.revision).toBe(4);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("removes several entries as one revision", () =>
    Effect.gen(function* () {
      const commands = yield* PlaylistCommands;
      const playlist = yield* commands.create({ name: "Trim", songIds: ["song-a", "song-b", "song-a", "song-c"] });
      const [first, second, third, last] = playlist.local!.entries;

      yield* commands.removeEntries(playlist.id, [third!.id, first!.id]);
      const row = yield* saved(playlist.id);
      // Of the two entries of one song, only the one named goes.
      expect(row.local!.entries).toEqual([second, last]);
      expect(row.revision).toBe(1);

      yield* commands.removeEntries(playlist.id, []);
      expect((yield* saved(playlist.id)).revision).toBe(1);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("does not mint entry ids that collide across revisions", () =>
    Effect.gen(function* () {
      const commands = yield* PlaylistCommands;
      const playlist = yield* commands.create({ name: "Repeated", songIds: ["song-a"] });

      yield* commands.addEntries(playlist.id, ["song-b", "song-c"]);
      yield* commands.addEntries(playlist.id, ["song-d"]);
      yield* commands.addEntries(playlist.id, ["song-e", "song-f"]);

      const ids = (yield* saved(playlist.id)).local!.entries.map(({ id }) => id);
      expect(new Set(ids).size).toBe(ids.length);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("leaves the playlist untouched when an entry id is unknown", () =>
    Effect.gen(function* () {
      const commands = yield* PlaylistCommands;
      const playlist = yield* commands.create({ name: "Intact", songIds: ["song-a", "song-b"] });

      const errors = yield* Effect.all([
        Effect.flip(commands.removeEntries(playlist.id, [playlist.local!.entries[0]!.id, "nope"])),
        Effect.flip(commands.moveEntries(playlist.id, ["nope"], null)),
        Effect.flip(commands.moveEntries(playlist.id, [playlist.local!.entries[0]!.id], "nope")),
        Effect.flip(commands.addEntries(playlist.id, ["song-c"], "nope")),
      ]);

      expect(errors.map(({ message }) => message)).toEqual(Array(4).fill("Playlist entry not found: nope"));
      expect(yield* saved(playlist.id)).toEqual(playlist);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("rejects edits to read-only playlists and empty names", () =>
    Effect.gen(function* () {
      yield* seed({ playlists: [{ id: "smart", serverId: "smart", base: synced({ readonly: true }), local: synced({ readonly: true }), revision: 0 }] });
      const commands = yield* PlaylistCommands;

      expect((yield* Effect.flip(commands.rename("smart", "Changed"))).message).toBe("Playlist is read-only: smart");
      expect((yield* Effect.flip(commands.moveEntries("smart", ["a"], null))).message).toBe("Playlist is read-only: smart");
      expect((yield* Effect.flip(commands.rename("smart", "  "))).message).toBe("Playlist name cannot be empty");
      expect((yield* Effect.flip(commands.create({ name: "" }))).message).toBe("Playlist name cannot be empty");
      expect((yield* Effect.flip(commands.setComment("missing", "x"))).message).toBe("Playlist not found: missing");
    }).pipe(Effect.provide(layer)),
  );

  it.effect("announces every saved edit", () =>
    Effect.gen(function* () {
      const commands = yield* PlaylistCommands;
      const edits = yield* PlaylistEdits;
      const received = yield* edits.stream.pipe(Stream.take(3), Stream.runCollect, Effect.forkChild);
      yield* Effect.yieldNow;

      const playlist = yield* commands.create({ name: "Announced" });
      yield* Effect.flip(commands.rename(playlist.id, ""));
      yield* commands.addEntries(playlist.id, []);
      // Moving nothing is no edit.
      yield* commands.moveEntries(playlist.id, [], null);
      yield* commands.rename(playlist.id, "Renamed");
      yield* commands.delete(playlist.id);

      expect(yield* Fiber.join(received)).toHaveLength(3);
    }).pipe(Effect.provide(layer)),
  );
});
