import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { SubsonicDecodeError } from "@muswag/model";
import { Effect } from "effect";
import { HttpClientError, HttpClientRequest } from "effect/http";
import { createDb, createManager, FakePlaylistApi, settle, waitForCompletedSync } from "../test/playlist-sync.js";

describe("playlist recovery", () => {
  const lostReply = () =>
    Effect.fail(new HttpClientError.HttpClientError({ reason: new HttpClientError.TransportError({ request: HttpClientRequest.post("https://music.example/rest/"), description: "Reply lost" }) }));

  it("recovers a committed create after the whole database and worker are reopened, including edits made during the request", async () => {
    const directory = await mkdtemp(join(tmpdir(), "muswag-playlist-"));
    const filename = join(directory, "library.db");
    const api = new FakePlaylistApi();
    const create = api.createPlaylist.bind(api);
    let markSent!: () => void;
    const sent = new Promise<void>((resolve) => {
      markSent = resolve;
    });
    api.createPlaylist = ((args) =>
      create(args).pipe(
        Effect.tap(() => Effect.sync(markSent)),
        Effect.andThen(Effect.never),
      )) as typeof api.createPlaylist;
    const db = await createDb([], filename);
    const draft = await db.create({ name: "Mix", songIds: ["a", "a"], public: true, comment: "keep" });
    const manager = createManager(db, api);
    try {
      await sent;
      await db.removeEntry(draft.id, draft.local!.entries[0]!.id);
      await db.addEntry(draft.id, "b");
      await db.rename(draft.id, "Edited");
      await manager.destroy();
      await db.runtime.dispose();
      api.createPlaylist = create;
      const reopened = await createDb([], filename);
      const worker = createManager(reopened, api);
      try {
        await worker.sync();
        expect([...api.playlists.values()]).toEqual([{ id: "server-1", name: "Edited", songIds: ["a", "b"], public: true, comment: "keep" }]);
        const saved = await reopened.get(draft.id);
        expect(saved?.local).toEqual(saved?.base);
        expect(saved?.local?.entries[0]?.id).toBe(draft.local!.entries[1]!.id);
        expect(await reopened.conflicts()).toEqual([]);
      } finally {
        await worker.destroy();
        await reopened.runtime.dispose();
      }
    } finally {
      await manager.destroy();
      await db.runtime.dispose();
      await rm(directory, { force: true, recursive: true });
    }
  });

  it.each([0, 2])("pauses an unconfirmed create with %i possible matches, even with an identical old playlist", async (count) => {
    const db = await createDb();
    const api = new FakePlaylistApi();
    const mix = { name: "Mix", comment: "", public: false, songIds: ["a"] };
    api.playlists.set("old", { ...mix, id: "old" });
    const manager = createManager(db, api);
    try {
      await manager.sync();
      let calls = 0;
      api.createPlaylist = (() =>
        Effect.sync(() => {
          calls++;
          for (let i = 0; i < count; i++) api.playlists.set(String(i), { ...mix, id: String(i) });
        }).pipe(Effect.andThen(lostReply()))) as typeof api.createPlaylist;
      const draft = await db.create({ name: "Mix", songIds: ["a"] });
      await manager.sync();
      await manager.sync();
      expect(calls).toBe(1);
      expect(await db.conflicts()).toMatchObject([{ id: draft.id, canCopy: true }]);
      await expect(db.resolve(draft.id, 0, "retry")).rejects.toThrow(/already/);
      expect((await db.get(draft.id))?.serverId).toBeNull();
      expect(await db.all()).toHaveLength(count + 2);
    } finally {
      await manager.destroy();
      await db.runtime.dispose();
    }
  });

  it("keeps a local edit after remote deletion and can rescue it as a private playlist", async () => {
    const db = await createDb();
    const api = new FakePlaylistApi();
    api.playlists.set("old", { id: "old", name: "Mix", comment: "", public: true, songIds: ["a"] });
    const manager = createManager(db, api);
    try {
      await manager.sync();
      await db.addEntry("old", "b");
      api.playlists.clear();
      await manager.sync();
      expect(api.playlists.size).toBe(0);
      expect(await db.conflicts()).toMatchObject([{ id: "old", revision: 1, canCopy: true }]);
      await db.resolve("old", 1, "copy");
      await manager.sync();
      expect(await db.get("old")).toBeUndefined();
      expect([...api.playlists.values()]).toMatchObject([{ name: "Mix (copy)", public: false, songIds: ["a", "b"] }]);
    } finally {
      await manager.destroy();
      await db.runtime.dispose();
    }
  });

  it("keeps a refused deletion visible for review and restores the current version on discard", async () => {
    const db = await createDb();
    const api = new FakePlaylistApi();
    api.playlists.set("old", { id: "old", name: "Mix", comment: "", public: false, songIds: ["a"] });
    const manager = createManager(db, api);
    try {
      await manager.sync();
      api.refusals.set("Mix", 50);
      await db.delete("old");
      await manager.sync();
      expect(await db.conflicts()).toMatchObject([{ id: "old", name: "Mix", canCopy: false }]);
      await expect(db.resolve("old", 1, "copy")).rejects.toThrow(/deleted/);
      api.playlists.get("old")!.songIds = ["b"];
      await db.resolve("old", 1, "discard");
      await manager.sync();
      expect((await db.get("old"))?.local?.entries).toMatchObject([{ songId: "b" }]);
    } finally {
      await manager.destroy();
      await db.runtime.dispose();
    }
  });

  it("rejects a truncated detail before planning an index-based change", async () => {
    const db = await createDb();
    const api = new FakePlaylistApi();
    api.playlists.set("old", { id: "old", name: "Mix", comment: "", public: false, songIds: ["a", "b"] });
    const manager = createManager(db, api);
    try {
      await manager.sync();
      const entry = (await db.get("old"))!.local!.entries[1]!;
      await db.removeEntry("old", entry.id);
      const get = api.getPlaylist.bind(api);
      api.getPlaylist = (args) => get(args).pipe(Effect.map((response) => ({ ...response, playlist: { ...response.playlist, entry: response.playlist.entry?.slice(0, 1) ?? [] } })));
      expect((await manager.sync()).error).toContain("Incomplete playlist");
      expect(api.updatePlaylistCalls).toEqual([]);
      api.getPlaylist = get;
      await manager.sync();
      expect(api.playlists.get("old")?.songIds).toEqual(["a"]);
    } finally {
      await manager.destroy();
      await db.runtime.dispose();
    }
  });

  it("reserves an unconfirmed create while another playlist cannot be read", async () => {
    const db = await createDb();
    const api = new FakePlaylistApi();
    const manager = createManager(db, api);
    try {
      await manager.sync();
      const create = api.createPlaylist.bind(api);
      const get = api.getPlaylist.bind(api);
      api.createPlaylist = (args) =>
        create(args).pipe(
          Effect.tap(() =>
            Effect.sync(() => {
              api.playlists.set("broken", { id: "broken", name: "Unrelated", comment: "", public: false, songIds: [] });
              api.getPlaylist = ((args) =>
                args.id === "broken" ? Effect.fail(new SubsonicDecodeError({ method: "getPlaylist", message: "Unreadable", cause: null })) : get(args)) as typeof api.getPlaylist;
            }),
          ),
          Effect.andThen(lostReply()),
        );
      const draft = await db.create({ name: "Mix", songIds: ["a"] });
      await manager.sync();
      expect(await db.all()).toHaveLength(1);
      api.getPlaylist = get;
      await manager.sync();
      expect(await db.get(draft.id)).toMatchObject({ serverId: "server-1" });
      expect(await db.conflicts()).toEqual([]);
      expect(api.playlists.size).toBe(2);
    } finally {
      await manager.destroy();
      await db.runtime.dispose();
    }
  });

  it("converges on a reference list across repeated edits, duplicates, reorders and dropped replies", async () => {
    const db = await createDb();
    const api = new FakePlaylistApi();
    const manager = createManager(db, api);
    let seed = 147;
    const random = (max: number) => {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      return Math.floor((seed / 2 ** 32) * max);
    };
    try {
      const draft = await db.create({ name: "Mix", songIds: ["a", "a", "b"] });
      await manager.sync();
      const model = [...draft.local!.entries];
      const update = api.updatePlaylist.bind(api);
      let writes = 0;
      api.updatePlaylist = ((args) => (++writes % 3 === 0 ? update(args).pipe(Effect.andThen(lostReply())) : update(args))) as typeof api.updatePlaylist;
      for (let round = 0; round < 30; round++) {
        for (let edit = 0; edit < 6; edit++) {
          const action = random(4);
          const at = random(model.length);
          if (action < 2 || model.length === 0) {
            model.push(await db.addEntry(draft.id, String(random(4))));
          } else if (action === 2) {
            const [entry] = model.splice(at, 1);
            await db.removeEntry(draft.id, entry!.id);
          } else {
            const [entry] = model.splice(at, 1);
            const to = random(model.length + 1);
            await db.moveEntries(draft.id, [entry!.id], model[to]?.id ?? null);
            model.splice(to, 0, entry!);
          }
        }
        await manager.sync();
        const saved = await db.get(draft.id);
        expect(saved?.local?.entries).toEqual(model);
        expect(saved?.base).toEqual(saved?.local);
        expect(api.playlists.get("server-1")?.songIds).toEqual(model.map((e) => e.songId));
        expect(await db.conflicts()).toEqual([]);
      }
    } finally {
      await manager.destroy();
      await db.runtime.dispose();
    }
  });

  it("does not create a second playlist after the first create landed but its reply was lost", async () => {
    const db = await createDb();
    const api = new FakePlaylistApi();
    const manager = createManager(db, api);
    try {
      await waitForCompletedSync(manager);
      await settle();
      const create = api.createPlaylist.bind(api);
      api.createPlaylist = ((args) => {
        api.createPlaylist = create;
        return create(args).pipe(Effect.andThen(lostReply()));
      }) as typeof api.createPlaylist;
      await db.create({ name: "Mix", songIds: ["a"] });
      await manager.sync();
      expect(api.playlists.size).toBe(1);
      await manager.sync();
      expect(api.playlists.size).toBe(1);
    } finally {
      await manager.destroy();
      await db.runtime.dispose();
    }
  });

  it("does not append a song twice after a successful update loses its reply", async () => {
    const db = await createDb();
    const api = new FakePlaylistApi();
    api.playlists.set("old", { id: "old", name: "Mix", comment: "", public: false, songIds: ["a"] });
    const manager = createManager(db, api);
    try {
      await waitForCompletedSync(manager);
      await settle();
      const update = api.updatePlaylist.bind(api);
      api.updatePlaylist = ((args) => {
        api.updatePlaylist = update;
        return update(args).pipe(Effect.andThen(lostReply()));
      }) as typeof api.updatePlaylist;
      await db.addEntry("old", "b");
      await manager.sync();
      expect(api.playlists.get("old")?.songIds).toEqual(["a", "b"]);
      await manager.sync();
      expect(api.playlists.get("old")?.songIds).toEqual(["a", "b"]);
    } finally {
      await manager.destroy();
      await db.runtime.dispose();
    }
  });

  it("keeps a comment changed on another device while a rename is in flight", async () => {
    const db = await createDb();
    const api = new FakePlaylistApi();
    api.playlists.set("old", { id: "old", name: "Mix", comment: "", public: false, songIds: ["a"] });
    const manager = createManager(db, api);
    try {
      await waitForCompletedSync(manager);
      await settle();
      const update = api.updatePlaylist.bind(api);
      api.updatePlaylist = (args) => {
        api.updatePlaylist = update;
        api.playlists.get("old")!.comment = "From another device";
        return update(args);
      };
      await db.rename("old", "Renamed");
      await manager.sync();
      expect(api.playlists.get("old")).toMatchObject({ name: "Renamed", comment: "From another device" });
    } finally {
      await manager.destroy();
      await db.runtime.dispose();
    }
  });
});
