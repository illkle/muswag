import { afterEach, describe, expect, it, vi } from "vitest";

import { type ManualPlan, type ManualEdit, QueueRepository } from "@muswag/backend";
import { TestDatabase, apiSong, seed } from "@muswag/backend/testing";
import { ManagedRuntime } from "effect";
import { createUserPlaybackItem, songRow, type PlaybackItem, type QueueSourceRef, type Song, type SourceCursor, type SourceItem, type SourceWindow } from "@muswag/model";
import type { QueueManagerState } from "./state";
import type { QueueSources, SourceAnchor } from "./source";
import { DbQueueStorage, type QueueStorage, type QueueTables, type StoredQueue } from "./db-queue-storage";
import type { ApplyQueueInput, PlayerRuntimeState, QueuePlayerPort } from "./player-port";
import { QueueManager } from "./queue-manager";

const song = (id: string): Song => songRow({ id, title: id });
const sourceItem = (key: string, offset: number): SourceItem => ({ key, offset, track: song(key) });

class FakePlayer implements QueuePlayerPort {
  state: PlayerRuntimeState = { sequence: 0, current: null, status: "idle", positionSeconds: 0, paused: false, trackFailed: false };
  listeners = new Set<(state: PlayerRuntimeState) => void>();
  applies: ApplyQueueInput[] = [];
  applyError: Error | null = null;
  /** Whether a selection that fails with `applyError` is held all the same, as one is that mpv could not start. */
  holdsWhatItRefuses = false;
  stopError: Error | null = null;
  restarts = 0;

  /** As the player does, it holds a selection from the moment it takes the command; the track starts later. */
  async applyQueue(input: ApplyQueueInput): Promise<void> {
    this.applies.push(structuredClone(input));
    const { select } = input;
    const selected = select && input.items.find(({ key }) => key === select.key);
    if (selected && (!this.applyError || this.holdsWhatItRefuses)) {
      const status = this.applyError ? "error" : "loading";
      this.state = { ...this.state, current: structuredClone(selected), status, positionSeconds: select.positionSeconds ?? 0, paused: !select.play, trackFailed: false };
    }
    if (this.applyError) throw this.applyError;
  }
  async restartCurrent(): Promise<void> {
    this.restarts += 1;
  }
  /** The fake's state is where it is, which the real player would read from mpv. */
  async position(): Promise<{ key: string; positionSeconds: number } | null> {
    return this.state.current && { key: this.state.current.key, positionSeconds: this.state.positionSeconds };
  }
  /** Playback moves on to `positionSeconds` without the player saying so, as it does while a track plays. */
  playOn(positionSeconds: number): void {
    this.state = { ...this.state, positionSeconds };
  }
  async stop(): Promise<void> {
    if (this.stopError) throw this.stopError;
  }
  async getState(): Promise<PlayerRuntimeState> {
    return this.state;
  }
  subscribe(listener: (state: PlayerRuntimeState) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }
  /** The player says what it is doing with `item`. */
  report(item: PlaybackItem, sequence: number, state: Partial<PlayerRuntimeState>): void {
    this.state = { ...this.state, trackFailed: false, ...state, sequence, current: structuredClone(item) };
    for (const listener of this.listeners) listener(this.state);
  }
  start(item: PlaybackItem, sequence: number, positionSeconds = 0): void {
    this.report(item, sequence, { status: "playing", paused: false, positionSeconds });
  }
  /** The player holds `item`, which has not started yet: one it was told to play, or one mpv moved on to. */
  load(item: PlaybackItem, sequence: number): void {
    this.report(item, sequence, { status: "loading", positionSeconds: 0 });
  }
  /** Playback of `item` failed: because the track cannot be played, or for another reason. */
  fail(item: PlaybackItem, sequence: number, trackFailed = true): void {
    this.report(item, sequence, { status: "error", trackFailed });
  }
}

/** Albums kept in memory, each a list of occurrence keys in order, read whole. */
class FakeSources implements QueueSources {
  listeners = new Set<(affects: (ref: QueueSourceRef) => boolean) => void>();
  constructor(readonly albums: Record<string, string[]> = { album: ["a", "c"] }) {}

  async window(ref: QueueSourceRef, at: SourceAnchor): Promise<SourceWindow | null> {
    const keys = ref.type === "album" ? (this.albums[ref.albumId] ?? []) : [];
    // Shuffled here means backwards, from the first occurrence of the shuffle when it has one.
    const first = ref.shuffle?.first;
    const ordered = ref.shuffle ? [...(first != null && keys.includes(first) ? [first] : []), ...[...keys].reverse().filter((key) => key !== first)] : keys;
    const items = ordered.map(sourceItem);
    const found = items.findIndex(({ key }) => key === at.key);
    if (found < 0 && at.offset === null) return null;
    const cursor: SourceCursor = found < 0 ? { type: "gap", offset: at.offset! } : { type: "item", key: at.key!, offset: found };
    return { cursor, previous: items.slice(0, cursor.offset), current: items[found] ?? null, next: items.slice(found < 0 ? cursor.offset : found + 1), hasMore: false };
  }
  subscribe(listener: (affects: (ref: QueueSourceRef) => boolean) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }
  /** The library changed in a way that may touch any source. */
  changed(): void {
    for (const listener of this.listeners) listener(() => true);
  }
}

class MemoryStorage implements QueueStorage {
  /** What `load` returns. */
  stored: StoredQueue | null = null;
  saved: { state: QueueManagerState; resumePositionSeconds: number } | null = null;
  private get rows() {
    return this.saved?.state.userQueue ?? this.stored?.userQueue ?? [];
  }
  async ids(offset: number, limit: number, field: "song" | "key") {
    return (await this.page(offset, limit)).map((entry) => (field === "song" ? entry.track.id : entry.key));
  }
  async page(offset: number, limit: number) {
    return this.rows.slice(offset, offset + limit);
  }
  async preview(edit: ManualEdit): Promise<ManualPlan | null> {
    const rows = this.rows;
    if (edit.type === "consume") {
      const position = rows.findIndex((row) => row.key === edit.key);
      if (position < 0) return null;
      const head = rows.slice(position + 1);
      return { head, total: head.length, selected: rows[position]!, mutation: { type: "consume", position } };
    }
    const keys = new Set(edit.type === "insert" ? [] : edit.keys);
    const head = rows.filter((row) => !keys.has(row.key));
    if (edit.type === "remove") return head.length === rows.length ? null : { head, total: head.length, mutation: edit };
    const moving = edit.type === "insert" ? edit.songIds.map((id) => createUserPlaybackItem(song(id))) : rows.filter((row) => keys.has(row.key));
    const at = rows.findIndex((row) => row.key === edit.before);
    head.splice(at < 0 ? head.length : rows.slice(0, at).filter((row) => !keys.has(row.key)).length, 0, ...moving);
    return { head, total: head.length, mutation: edit.type === "move" ? edit : { type: "insert", before: edit.before, entries: moving.map(({ key, track }) => ({ key, songId: track.id })) } };
  }
  async load() {
    return this.stored;
  }
  async save(state: QueueManagerState, resumePositionSeconds: number | null) {
    this.saved = structuredClone({ state, resumePositionSeconds: resumePositionSeconds ?? this.saved?.resumePositionSeconds ?? 0 });
  }
  async clear() {
    this.stored = null;
    this.saved = null;
  }
}

const album = { type: "album" as const, albumId: "album" };
const factory = new FakeSources();
const occurrence = (key: string): PlaybackItem => ({ key, track: song(key) });
/** The occurrences the player was told to play, in order. */
const selections = (player: FakePlayer) => player.applies.flatMap(({ select }) => (select ? [select.key] : []));

async function flush(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 0));
  await new Promise((resolve) => setTimeout(resolve, 0));
}

describe("QueueManager", () => {
  afterEach(() => vi.useRealTimers());

  it("continues after mpv exhausts a window, and stays stopped after the actual end", async () => {
    const player = new FakePlayer();
    const queue = new QueueManager({ player, storage: new MemoryStorage(), sources: factory });
    await queue.enqueue(["x", "y", "z"]);
    await queue.play();
    const [y, z] = queue.store.state.userQueue;
    player.report(y!, 1, { status: "ended" });
    await flush();
    expect(player.applies.at(-1)?.select).toEqual({ key: z!.key, play: true });
    player.report(z!, 2, { status: "ended" });
    await flush();
    await queue.enqueue(["after"]);
    player.report(z!, 3, { status: "ended" });
    await flush();
    expect(queue.store.state.nowPlaying?.key).toBe(z!.key);
    queue.dispose();
  });

  it("orders edits behind startup and drains a pending write even when closing with no current track", async () => {
    const storage = new MemoryStorage();
    storage.stored = { nowPlaying: null, source: null, userQueue: [occurrence("saved")], userQueueTotal: 1, resumePositionSeconds: 0 };
    const queue = new QueueManager({ player: new FakePlayer(), storage, sources: factory });
    let ready!: () => void;
    const session = new Promise<void>((resolve) => {
      ready = resolve;
    });
    const restoring = queue.restore(session);
    const queued = queue.enqueue(["x"]);
    const closing = queue.close();
    expect(queue.close()).toBe(closing);
    await expect(queue.enqueue(["late"])).rejects.toThrow("closing");
    expect(storage.saved).toBeNull();
    ready();
    await Promise.all([restoring, queued, closing]);
    expect(storage.saved?.state.userQueue.map((item) => item.track.id)).toEqual(["saved", "x"]);
  });

  it("rolls a rejected edit back in mpv and retries an irreversible playback advance before another edit", async () => {
    const storage = new MemoryStorage();
    const player = new FakePlayer();
    const queue = new QueueManager({ player, storage, sources: factory });
    await queue.playSource(album, "a");
    await queue.enqueue(["x", "y"]);
    const before = queue.view();
    const save = vi.spyOn(storage, "save");
    save.mockRejectedValueOnce(new Error("disk full"));
    await expect(queue.enqueue(["z"])).rejects.toThrow("disk full");
    expect(queue.view()).toEqual(before);
    expect(player.applies.at(-1)?.items.map((item) => item.track.id)).toEqual(["a", "x", "y", "c"]);
    save.mockRejectedValueOnce(new Error("disk full"));
    await expect(queue.next()).rejects.toThrow("disk full");
    expect(queue.view().nowPlaying?.track.id).toBe("x");
    await queue.enqueue(["z"]);
    expect(storage.saved?.state.nowPlaying?.track.id).toBe("x");
    expect(storage.saved?.state.userQueue.map((item) => item.track.id)).toEqual(["y", "z"]);
    queue.dispose();
  });

  it("restores embedded snapshots, source cursor and position, always paused, before publishing", async () => {
    const player = new FakePlayer();
    const storage = new MemoryStorage();
    storage.stored = {
      userQueueTotal: 1,
      nowPlaying: { key: "a", origin: "source", track: song("embedded-deleted-library-row") },
      userQueue: [{ key: "user:saved", track: song("queued") }],
      source: { ref: { type: "album", albumId: "album" }, cursor: { type: "item", key: "a", offset: 0 } },
      resumePositionSeconds: 42,
    };
    const manager = new QueueManager({ player, sources: factory, storage });

    await manager.restore();
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: "a", track: { id: "embedded-deleted-library-row" } }, source: { window: { cursor: { key: "a", offset: 0 } } } });
    expect(player.applies.at(-1)?.select).toEqual({ key: "a", play: false, positionSeconds: 42 });
    expect(player.applies.at(-1)?.items.map(({ key }) => key)).toEqual(["a", "user:saved", "c"]);
    manager.dispose();
  });

  it("restores a queue with nothing playing without loading it, and keeps a queue mpv cannot load, for Play to start", async () => {
    const player = new FakePlayer();
    const storage = new MemoryStorage();
    storage.stored = { userQueueTotal: 1, nowPlaying: null, userQueue: [{ key: "user:saved", track: song("queued") }], source: null, resumePositionSeconds: 0 };
    const idle = new QueueManager({ player, sources: factory, storage });
    await idle.restore();
    expect(player.applies).toEqual([]);
    expect(idle.store.state.userQueue.map(({ key }) => key)).toEqual(["user:saved"]);
    idle.dispose();

    storage.stored = { ...storage.stored, nowPlaying: { key: "user:now", origin: "user", track: song("now") } };
    player.applyError = new Error("mpv is missing");
    const broken = new QueueManager({ player, sources: factory, storage });
    await broken.restore();
    expect(broken.store.state).toMatchObject({ nowPlaying: { key: "user:now" }, userQueue: [{ key: "user:saved" }] });

    // The player holds nothing, so Play is the queue's: it loads what the queue says is playing.
    player.applyError = null;
    await broken.play();
    expect(player.applies.at(-1)).toMatchObject({ select: { key: "user:now", play: true }, items: [{ key: "user:now" }, { key: "user:saved" }] });
    expect(broken.store.state).toMatchObject({ nowPlaying: { key: "user:now" }, userQueue: [{ key: "user:saved" }] });
    broken.dispose();
  });

  it("starts the queue with Play when nothing is playing, and leaves Play to the player once it holds a track", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: factory, storage: new MemoryStorage() });
    await manager.play();
    expect(player.applies).toEqual([]);

    await manager.enqueue(["x", "y"]);
    const [x, y] = manager.store.state.userQueue;
    await manager.play();
    expect(player.applies.at(-1)).toMatchObject({ select: { key: x!.key, play: true }, items: [{ key: x!.key }, { key: y!.key }] });
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: x!.key, origin: "user" }, userQueue: [{ key: y!.key }] });

    await manager.play();
    expect(selections(player)).toEqual([x!.key]);
    manager.dispose();
  });

  it("is on a selection once the player holds it, and keeps manual items out of source history", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: factory, storage: new MemoryStorage() });

    // A selection the player turned down without taking it is not the queue's either.
    player.applyError = new Error("the player is busy");
    await expect(manager.playSource({ type: "album", albumId: "album" }, "a")).rejects.toThrow("the player is busy");
    expect(manager.store.state).toEqual({ nowPlaying: null, userQueueTotal: 0, userQueue: [], source: null });
    player.applyError = null;

    await manager.playSource({ type: "album", albumId: "album" }, "a");
    expect(manager.store.state.nowPlaying).toMatchObject({ key: "a", origin: "source" });
    player.start({ key: "a", track: song("a") }, 1);
    await flush();
    expect(manager.store.state.nowPlaying).toMatchObject({ key: "a", origin: "source" });

    await manager.enqueue(["b"]);
    const user = manager.store.state.userQueue[0]!;
    await manager.next();
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: user.key, origin: "user" }, userQueue: [] });
    player.start(user, 2);
    await flush();
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: user.key, origin: "user" }, userQueue: [] });

    await manager.next();
    expect(player.applies.at(-1)?.select?.key).toBe("c");
    player.start({ key: "c", track: song("c") }, 3);
    await flush();
    await manager.previous();
    expect(player.applies.at(-1)?.select?.key).toBe("a");
    manager.dispose();
  });

  it("steps on from an occurrence that is still loading, and drops the queued tracks it skips", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: new FakeSources({ album: ["a", "b", "c"] }), storage: new MemoryStorage() });
    await manager.playSource(album, "a");
    player.start({ key: "a", track: song("a") }, 1, 30);
    await flush();
    await manager.enqueue(["x", "y"]);
    const [x, y] = manager.store.state.userQueue;

    await manager.next();
    player.load(x!, 2);
    await flush();
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: x!.key, origin: "user" }, userQueue: [{ key: y!.key }] });
    await manager.next();
    expect(player.applies.at(-1)?.select?.key).toBe(y!.key);
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: y!.key, origin: "user" }, userQueue: [] });
    await manager.next();
    expect(player.applies.at(-1)?.select?.key).toBe("b");
    expect(player.applies.at(-1)?.items.map(({ key }) => key)).toEqual(["a", "b", "c"]);
    expect(manager.store.state.userQueue).toEqual([]);

    // Nothing has started since, so Previous steps back although "a" is past five seconds.
    await manager.previous();
    expect(player.applies.at(-1)?.select?.key).toBe("a");
    await manager.next();
    await manager.next();
    expect(player.applies.at(-1)?.select?.key).toBe("c");
    await manager.next();
    expect(selections(player)).toEqual(["a", x!.key, y!.key, "b", "a", "b", "c"]);

    player.start({ key: "c", track: song("c") }, 3, 30);
    await flush();
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: "c", origin: "source" }, source: { window: { cursor: { key: "c", offset: 2 } } } });
    await manager.previous();
    expect(player.restarts).toBe(1);
    manager.dispose();
  });

  it("steps through a source that is still starting, and plays from it", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: new FakeSources({ album: ["a", "c"], second: ["p", "q"] }), storage: new MemoryStorage() });
    await manager.playSource({ type: "album", albumId: "album" }, "a");
    player.start({ key: "a", track: song("a") }, 1);
    await flush();
    await manager.enqueue(["x"]);
    const x = manager.store.state.userQueue[0]!;

    await manager.playSource({ type: "album", albumId: "second" }, "p");
    await manager.next();
    expect(player.applies.at(-1)).toMatchObject({ select: { key: x.key }, items: [{ key: "p" }, { key: x.key }, { key: "q" }] });
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: x.key }, source: { ref: { albumId: "second" } } });
    player.start(x, 2);
    await flush();
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: x.key, origin: "user" }, userQueue: [], source: { ref: { albumId: "second" }, window: { cursor: { key: "p" } } } });

    await manager.playSource({ type: "album", albumId: "album" }, "a");
    await manager.next();
    expect(player.applies.at(-1)).toMatchObject({ select: { key: "c" }, items: [{ key: "a" }, { key: "c" }] });
    player.start({ key: "c", track: song("c") }, 3);
    await flush();
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: "c", origin: "source" }, source: { ref: { albumId: "album" }, window: { cursor: { key: "c", offset: 1 } } } });
    manager.dispose();
  });

  it("keeps queued tracks when a source starts, and plays them from the queue", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: factory, storage: new MemoryStorage() });
    await manager.enqueue(["queued"]);
    const queued = manager.store.state.userQueue[0]!;
    await manager.playSource({ type: "album", albumId: "album" }, "a");
    player.start({ key: "a", track: song("a") }, 1);
    await flush();
    expect(manager.store.state.userQueue[0]?.key).toBe(queued.key);
    player.start(queued, 2);
    await flush();
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: queued.key, origin: "user" }, userQueue: [] });
    manager.dispose();
  });

  it("queues songs before a queued occurrence, and moves queued occurrences among the rest", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: factory, storage: new MemoryStorage() });
    const queued = () => manager.store.state.userQueue.map(({ track }) => track.id);

    await manager.enqueue(["a", "d"]);
    const [a, d] = manager.store.state.userQueue;
    await manager.enqueue(["b", "c"], d!.key);
    expect(queued()).toEqual(["a", "b", "c", "d"]);
    // A key no longer queued puts them last.
    await manager.enqueue(["e"], "gone");
    expect(queued()).toEqual(["a", "b", "c", "d", "e"]);

    const [, b, c, , e] = manager.store.state.userQueue;
    await manager.moveQueued([e!.key, a!.key], c!.key);
    expect(queued()).toEqual(["b", "a", "e", "c", "d"]);
    // Dropped onto one of the rows that moves, they go before the next that stays.
    await manager.moveQueued([a!.key, e!.key], e!.key);
    expect(queued()).toEqual(["b", "a", "e", "c", "d"]);
    await manager.moveQueued([b!.key], null);
    expect(queued()).toEqual(["a", "e", "c", "d", "b"]);
    manager.dispose();
  });

  it("removes several queued occurrences in one edit", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: factory, storage: new MemoryStorage() });
    await manager.enqueue(["a", "b", "c", "d"]);
    await manager.playSource(album, "a");
    const [a, b, c, d] = manager.store.state.userQueue;
    const applies = player.applies.length;

    await manager.removeQueued([d!.key, b!.key, "gone"]);
    expect(manager.store.state.userQueue).toEqual([a, c]);
    expect(player.applies.slice(applies).map(({ items }) => items.map(({ track }) => track.id))).toEqual([["a", "a", "c", "c"]]);
    // Nothing of them is queued any more: there is nothing to tell the player.
    await manager.removeQueued([b!.key, "gone"]);
    expect(player.applies).toHaveLength(applies + 1);
    manager.dispose();
  });

  it("gives duplicate user songs unique occurrences and restarts Previous past five seconds", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: factory, storage: new MemoryStorage() });
    await manager.enqueue(["same", "same"]);
    expect(manager.store.state.userQueue[0]?.key).not.toBe(manager.store.state.userQueue[1]?.key);

    await manager.playSource({ type: "album", albumId: "album" }, "c");
    player.start({ key: "c", track: song("c") }, 1);
    await flush();
    // Where the track is now is asked of the player, which said it was at the start.
    player.playOn(6);
    await manager.previous();
    expect(player.restarts).toBe(1);
    expect(selections(player)).toEqual(["c"]);
    manager.dispose();
  });

  it("stores every published state, and the resume position only when playback is saved", async () => {
    vi.useFakeTimers();
    const player = new FakePlayer();
    const storage = new MemoryStorage();
    const manager = new QueueManager({ player, sources: factory, storage });
    await manager.playSource({ type: "album", albumId: "album" }, "a");
    expect(storage.saved).toMatchObject({ state: { nowPlaying: { key: "a" } }, resumePositionSeconds: 0 });
    player.start({ key: "a", track: song("a") }, 1, 7);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(storage.saved).toMatchObject({ state: { nowPlaying: { key: "a" } }, resumePositionSeconds: 7 });

    await manager.enqueue(["queued"]);
    await vi.advanceTimersByTimeAsync(0);
    expect(storage.saved?.state.userQueue.map(({ track }) => track.id)).toEqual(["queued"]);
    expect(storage.saved?.resumePositionSeconds).toBe(7);

    // Another occurrence starts from its own beginning.
    await manager.next();
    await vi.advanceTimersByTimeAsync(0);
    expect(storage.saved).toMatchObject({ state: { nowPlaying: { track: { id: "queued" } } }, resumePositionSeconds: 0 });
    manager.dispose();
  });

  it("saves only the resume position while a track plays, which no renderer hears of", async () => {
    vi.useFakeTimers();
    const player = new FakePlayer();
    const writes: Parameters<QueueTables["write"]>[0][] = [];
    const tables: QueueTables = {
      ids: async () => [],
      page: async () => [],
      preview: async () => null,
      load: async () => ({ state: null, userQueueTotal: 0, items: [], resumePositionSeconds: 0 }),
      write: async (change) => void writes.push(change),
      clear: async () => {},
    };
    const manager = new QueueManager({ player, sources: factory, storage: new DbQueueStorage(tables) });
    await manager.playSource(album, "a");
    player.start(occurrence("a"), 1);
    await vi.advanceTimersByTimeAsync(0);
    const written = writes.length;

    for (let second = 1; second <= 10; second++) {
      player.playOn(second);
      await vi.advanceTimersByTimeAsync(1_000);
    }

    expect(writes.length).toBeGreaterThan(written);
    for (const change of writes.slice(written)) expect(change).toEqual({ upsert: [], remove: [], state: null, resumePositionSeconds: expect.any(Number) });
    manager.dispose();
  });

  it("does not publish or persist queue edits that mpv rejects", async () => {
    const player = new FakePlayer();
    const storage = new MemoryStorage();
    const manager = new QueueManager({ player, sources: factory, storage });
    await manager.enqueue(["queued-a", "queued-b"]);
    await manager.playSource({ type: "album", albumId: "album" }, "a");
    player.start({ key: "a", track: song("a") }, 1);
    await flush();
    const before = structuredClone(manager.store.state.userQueue);
    player.applyError = new Error("mpv rejected queue");

    await expect(manager.enqueue(["queued-c"])).rejects.toThrow("mpv rejected queue");
    await expect(manager.removeQueued([before[0]!.key])).rejects.toThrow("mpv rejected queue");

    expect(manager.store.state.userQueue).toEqual(before);
    expect(storage.saved?.state.userQueue).toEqual(before);
    manager.dispose();
  });

  it("reads its source again when the library changes, and tells mpv only when its occurrences differ", async () => {
    vi.useFakeTimers();
    const player = new FakePlayer();
    const sources = new FakeSources({ album: ["a", "c"] });
    const manager = new QueueManager({ player, sources, storage: new MemoryStorage() });
    await manager.playSource(album, "a");
    player.start({ key: "a", track: song("a") }, 1);
    await vi.advanceTimersByTimeAsync(0);
    const applied = player.applies.length;

    sources.changed();
    await vi.advanceTimersByTimeAsync(300);
    expect(player.applies).toHaveLength(applied);

    // A burst of changes, as a sync makes them, is read once.
    sources.albums.album = ["b", "a", "c", "d"];
    sources.changed();
    sources.changed();
    await vi.advanceTimersByTimeAsync(300);
    expect(manager.store.state.source?.window).toMatchObject({ cursor: { key: "a", offset: 1 }, previous: [{ key: "b" }], next: [{ key: "c" }, { key: "d" }] });
    expect(player.applies).toHaveLength(applied + 1);
    expect(player.applies.at(-1)?.items.map(({ key }) => key)).toEqual(["b", "a", "c", "d"]);
    expect(player.applies.at(-1)?.select).toBeUndefined();

    // The occurrence playing leaves the source: it plays on, with a gap where it was.
    sources.albums.album = ["b", "c", "d"];
    sources.changed();
    await vi.advanceTimersByTimeAsync(300);
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: "a" }, source: { window: { cursor: { type: "gap", offset: 1 }, current: null, next: [{ key: "c" }, { key: "d" }] } } });
    expect(player.applies.at(-1)?.items.map(({ key }) => key)).toEqual(["b", "a", "c", "d"]);

    // And comes back, somewhere else: the cursor is on it again, so it is not in the queue twice.
    sources.albums.album = ["b", "c", "a", "d"];
    sources.changed();
    await vi.advanceTimersByTimeAsync(300);
    expect(manager.store.state.source?.window).toMatchObject({ cursor: { type: "item", key: "a", offset: 2 }, current: { key: "a" }, next: [{ key: "d" }] });
    expect(player.applies.at(-1)?.items.map(({ key }) => key)).toEqual(["b", "c", "a", "d"]);

    // A change still waiting to be read when the queue is disposed is not read.
    const reads = vi.spyOn(sources, "window");
    sources.changed();
    manager.dispose();
    await vi.advanceTimersByTimeAsync(300);
    expect(reads).not.toHaveBeenCalled();
  });

  it("plays a source asked for right after a step that has not run yet", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: new FakeSources({ album: ["a", "b", "c"], second: ["p", "q"] }), storage: new MemoryStorage() });
    await manager.playSource(album, "a");
    player.start({ key: "a", track: song("a") }, 1);
    await flush();

    // Both wait behind each other; the step must not cancel the request that follows it.
    const stepped = manager.next();
    const asked = manager.playSource({ type: "album", albumId: "second" }, "p");
    await Promise.all([stepped, asked]);

    expect(selections(player)).toEqual(["a", "b", "p"]);
    manager.dispose();
  });

  it("plays from a source that changed while it was starting", async () => {
    vi.useFakeTimers();
    const player = new FakePlayer();
    const sources = new FakeSources({ album: ["a", "c"], second: ["p", "q"] });
    const manager = new QueueManager({ player, sources, storage: new MemoryStorage() });
    await manager.playSource(album, "a");
    player.start({ key: "a", track: song("a") }, 1);
    await vi.advanceTimersByTimeAsync(0);

    await manager.playSource({ type: "album", albumId: "second" }, "p");
    sources.albums.second = ["o", "p", "q"];
    sources.changed();
    player.start({ key: "p", track: song("p") }, 2);
    await vi.advanceTimersByTimeAsync(300);

    expect(manager.store.state).toMatchObject({
      nowPlaying: { key: "p", origin: "source" },
      source: { ref: { albumId: "second" }, window: { cursor: { key: "p", offset: 1 }, previous: [{ key: "o" }], next: [{ key: "q" }] } },
    });
    expect(player.applies.at(-1)?.items.map(({ key }) => key)).toEqual(["o", "p", "q"]);
    manager.dispose();
  });

  it("serializes clearing after an in-flight save", async () => {
    let releaseSave!: () => void;
    let markSaveStarted!: () => void;
    const saveStarted = new Promise<void>((resolve) => {
      markSaveStarted = resolve;
    });
    const saveGate = new Promise<void>((resolve) => {
      releaseSave = resolve;
    });
    class DelayedStorage extends MemoryStorage {
      clearCalls = 0;
      override async save(state: QueueManagerState, resumePositionSeconds: number | null): Promise<void> {
        markSaveStarted();
        await saveGate;
        await super.save(state, resumePositionSeconds);
      }
      override async clear(): Promise<void> {
        this.clearCalls += 1;
        await super.clear();
      }
    }
    const storage = new DelayedStorage();
    const manager = new QueueManager({ player: new FakePlayer(), sources: factory, storage });
    const enqueue = manager.enqueue(["queued"]);
    await saveStarted;

    const clearing = manager.clear();
    await Promise.resolve();
    expect(storage.clearCalls).toBe(0);
    releaseSave();
    await enqueue;
    await clearing;

    expect(storage.clearCalls).toBe(1);
    expect(storage.saved).toBeNull();
    manager.dispose();
  });

  it("keeps saving the resume position while playback goes on", async () => {
    vi.useFakeTimers();
    const player = new FakePlayer();
    const storage = new MemoryStorage();
    const manager = new QueueManager({ player, sources: factory, storage });
    await manager.playSource({ type: "album", albumId: "album" }, "a");
    player.start({ key: "a", track: song("a") }, 1);
    await vi.advanceTimersByTimeAsync(0);

    // The player says nothing while the track plays on: the queue asks it where it is.
    for (let second = 1; second <= 12; second++) {
      player.playOn(second);
      await vi.advanceTimersByTimeAsync(1_000);
    }
    expect(storage.saved?.resumePositionSeconds).toBe(10);

    // Once paused, the position is saved once more, and then no longer asked for.
    player.report(occurrence("a"), 2, { status: "paused", paused: true, positionSeconds: 12.5 });
    await vi.advanceTimersByTimeAsync(5_000);
    expect(storage.saved?.resumePositionSeconds).toBe(12.5);
    const position = vi.spyOn(player, "position");
    await vi.advanceTimersByTimeAsync(20_000);
    expect(position).not.toHaveBeenCalled();
    manager.dispose();
  });

  it("stores where playback has got to when it closes, for the app to resume there", async () => {
    vi.useFakeTimers();
    const player = new FakePlayer();
    const storage = new MemoryStorage();
    const manager = new QueueManager({ player, sources: factory, storage });
    await manager.playSource(album, "a");
    player.start(occurrence("a"), 1);
    await vi.advanceTimersByTimeAsync(5_000);
    player.playOn(9);
    await vi.advanceTimersByTimeAsync(4_000);
    expect(storage.saved?.resumePositionSeconds).toBe(0);

    await manager.close();
    expect(storage.saved).toMatchObject({ state: { nowPlaying: { key: "a" } }, resumePositionSeconds: 9 });
    // Closed, it follows the player no more.
    player.start(occurrence("c"), 2);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(storage.saved).toMatchObject({ state: { nowPlaying: { key: "a" } }, resumePositionSeconds: 9 });
  });
  it("cancels a pending telemetry save when clearing", async () => {
    vi.useFakeTimers();
    const player = new FakePlayer();
    const storage = new MemoryStorage();
    const save = vi.spyOn(storage, "save");
    const manager = new QueueManager({ player, sources: factory, storage });
    await manager.playSource({ type: "album", albumId: "album" }, "a");
    player.start({ key: "a", track: song("a") }, 1);
    await vi.advanceTimersByTimeAsync(0);
    player.start({ key: "a", track: song("a") }, 2, 10);
    await vi.advanceTimersByTimeAsync(0);
    await manager.clear();
    const savesAfterClear = save.mock.calls.length;

    await vi.advanceTimersByTimeAsync(5_000);

    expect(save).toHaveBeenCalledTimes(savesAfterClear);
    expect(storage.saved).toBeNull();
    manager.dispose();
  });

  it("follows mpv into a track that is loading or has failed, so Next and Previous step from it", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: new FakeSources({ album: ["a", "b", "c", "d", "e"] }), storage: new MemoryStorage() });
    await manager.playSource(album, "a");
    player.start(occurrence("a"), 1);
    await flush();

    // "a" ended and mpv went on to "b", which has not started.
    player.load(occurrence("b"), 2);
    await flush();
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: "b", origin: "source" }, source: { window: { cursor: { key: "b", offset: 1 }, previous: [{ key: "a" }] } } });
    await manager.next();
    expect(player.applies.at(-1)?.select?.key).toBe("c");

    // "c" ended and mpv went on to "d", where playback broke off for a reason that is not the track's.
    player.start(occurrence("c"), 3, 30);
    player.fail(occurrence("d"), 4, false);
    await flush();
    expect(manager.store.state.nowPlaying?.key).toBe("d");
    expect(selections(player)).toEqual(["a", "c"]);
    await manager.next();
    expect(player.applies.at(-1)?.select?.key).toBe("e");
    player.fail(occurrence("e"), 5, false);
    await flush();
    await manager.previous();
    expect(player.applies.at(-1)?.select?.key).toBe("d");
    manager.dispose();
  });

  it("moves past a track that cannot be played, as Next would, and keeps playback paused when it was", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: new FakeSources({ album: ["a", "b", "c", "d"] }), storage: new MemoryStorage() });
    await manager.playSource(album, "a");
    player.start(occurrence("a"), 1);
    await flush();
    await manager.enqueue(["x"]);
    const x = manager.store.state.userQueue[0]!;

    // mpv went on to the queued track, which failed a second time.
    player.fail(x, 2);
    await flush();
    expect(player.applies.at(-1)).toMatchObject({ select: { key: "b", play: true }, items: [{ key: "a" }, { key: "b" }, { key: "c" }, { key: "d" }] });
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: "b", origin: "source" }, userQueue: [] });

    player.report(occurrence("b"), 3, { status: "paused", paused: true });
    await manager.next();
    player.fail(occurrence("c"), 4);
    await flush();
    expect(player.applies.at(-1)?.select).toMatchObject({ key: "d", play: false });
    manager.dispose();
  });

  it("stays on a failure after three unplayable tracks in a row, and when the track is not the cause", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: new FakeSources({ album: ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"] }), storage: new MemoryStorage() });
    let sequence = 0;
    const fail = async (key: string, trackFailed = true) => {
      player.fail(occurrence(key), ++sequence, trackFailed);
      await flush();
    };

    await manager.playSource(album, "a");
    await fail("a", false);
    expect(selections(player)).toEqual(["a"]);

    await fail("a");
    await fail("b");
    await fail("c");
    expect(selections(player)).toEqual(["a", "b", "c", "d"]);
    await fail("d");
    expect(selections(player)).toEqual(["a", "b", "c", "d"]);
    expect(manager.store.state.nowPlaying?.key).toBe("d");

    // The user's own step lets the queue move on again, and so does a track that plays.
    await manager.next();
    await fail("e");
    await fail("f");
    player.start(occurrence("g"), ++sequence);
    await flush();
    await fail("h");
    await fail("i");
    expect(selections(player)).toEqual(["a", "b", "c", "d", "e", "f", "g", "i", "j"]);
    manager.dispose();
  });

  it("stays on a track that fails after it has played, or long after it was started: the server is likelier the cause", async () => {
    vi.useFakeTimers();
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: new FakeSources({ album: ["a", "b", "c"] }), storage: new MemoryStorage() });
    await manager.playSource(album, "a");
    player.start(occurrence("a"), 1, 1800);
    await vi.advanceTimersByTimeAsync(0);

    // The stream breaks half an hour in.
    player.fail(occurrence("a"), 2);
    await vi.advanceTimersByTimeAsync(0);
    expect(selections(player)).toEqual(["a"]);
    expect(manager.store.state.nowPlaying?.key).toBe("a");

    // A track that takes a minute to fail did not fail for being a bad file.
    await manager.next();
    await vi.advanceTimersByTimeAsync(60_000);
    player.fail(occurrence("b"), 3);
    await vi.advanceTimersByTimeAsync(0);
    expect(selections(player)).toEqual(["a", "b"]);
    expect(manager.store.state.nowPlaying?.key).toBe("b");
    manager.dispose();
  });

  it("stays on the track restored at start when it cannot be loaded, with the place in it", async () => {
    const player = new FakePlayer();
    const storage = new MemoryStorage();
    storage.stored = {
      userQueueTotal: 0,
      nowPlaying: { key: "a", origin: "source", track: song("a") },
      userQueue: [],
      source: { ref: album, cursor: { type: "item", key: "a", offset: 0 } },
      resumePositionSeconds: 2530,
    };
    const manager = new QueueManager({ player, sources: new FakeSources({ album: ["a", "b", "c"] }), storage });
    await manager.restore();

    // The server is not there when the app starts.
    player.fail(occurrence("a"), 1);
    await flush();

    expect(selections(player)).toEqual(["a"]);
    expect(manager.store.state.nowPlaying?.key).toBe("a");
    // Nothing was selected after the restore, which asked for the track where it was left.
    expect(player.applies.filter(({ select }) => select).map(({ select }) => select?.positionSeconds)).toEqual([2530]);
    manager.dispose();
  });

  it("passes an unplayable track the way the user was going, and marks it until it plays", async () => {
    const player = new FakePlayer();
    const marked: string[][] = [];
    const manager = new QueueManager({
      player,
      sources: new FakeSources({ album: ["a", "b", "c", "d"] }),
      storage: new MemoryStorage(),
      onUnplayable: (tracks) => marked.push(tracks.map(({ id, skipped }) => `${id}:${skipped ? "skipped" : "stayed"}`)),
    });
    await manager.playSource(album, "d");
    player.start(occurrence("d"), 1);
    await flush();

    // Previous lands on a track that cannot be played: the queue goes on backwards, not back to "d".
    await manager.previous();
    player.fail(occurrence("c"), 2);
    await flush();
    expect(selections(player)).toEqual(["d", "c", "b"]);
    expect(marked.at(-1)).toEqual(["c:skipped"]);

    // From a track that plays, playback goes forwards again: the next failure is passed that way.
    player.start(occurrence("b"), 3);
    await flush();
    player.fail(occurrence("c"), 4);
    await flush();
    expect(selections(player)).toEqual(["d", "c", "b", "d"]);

    // At the start of the queue there is nothing before it to go on to: it stays, and is marked as such.
    player.start(occurrence("b"), 5);
    await flush();
    await manager.previous();
    player.fail(occurrence("a"), 6);
    await flush();
    expect(manager.store.state.nowPlaying?.key).toBe("a");
    expect(marked.at(-1)).toEqual(["c:skipped", "a:stayed"]);

    // A marked track that plays after all is no longer marked, and clearing the queue clears the rest.
    player.start(occurrence("a"), 7);
    await flush();
    expect(marked.at(-1)).toEqual(["c:skipped"]);
    await manager.clear();
    expect(marked.at(-1)).toEqual([]);
    manager.dispose();
  });

  it("stays on a failure at the end of the queue, also when a track is queued afterwards", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: new FakeSources({ album: ["a", "b"] }), storage: new MemoryStorage() });
    await manager.playSource(album, "a");
    player.start(occurrence("a"), 1);
    player.fail(occurrence("b"), 2);
    await flush();
    expect(manager.store.state.nowPlaying?.key).toBe("b");

    await manager.enqueue(["x"]);
    player.fail(occurrence("b"), 3);
    await flush();
    expect(selections(player)).toEqual(["a"]);
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: "b" }, userQueue: [{ track: { id: "x" } }] });

    await manager.next();
    expect(manager.store.state).toMatchObject({ nowPlaying: { track: { id: "x" }, origin: "user" }, userQueue: [] });
    manager.dispose();
  });

  it("keeps a loading track that a library change takes out of its source", async () => {
    vi.useFakeTimers();
    const player = new FakePlayer();
    const sources = new FakeSources({ album: ["a", "b", "c"] });
    const manager = new QueueManager({ player, sources, storage: new MemoryStorage() });
    await manager.playSource(album, "a");
    player.start(occurrence("a"), 1);
    await vi.advanceTimersByTimeAsync(0);

    await manager.next();
    sources.albums.album = ["a", "c"];
    sources.changed();
    await vi.advanceTimersByTimeAsync(300);
    expect(manager.store.state).toMatchObject({
      nowPlaying: { key: "b", origin: "source" },
      source: { window: { cursor: { type: "gap", offset: 1 }, previous: [{ key: "a" }], next: [{ key: "c" }] } },
    });
    expect(player.applies.at(-1)?.items.map(({ key }) => key)).toEqual(["a", "b", "c"]);

    player.start(occurrence("b"), 2);
    await vi.advanceTimersByTimeAsync(0);
    expect(manager.store.state.nowPlaying?.key).toBe("b");
    await manager.next();
    expect(player.applies.at(-1)?.select?.key).toBe("c");
    manager.dispose();
  });

  it("follows mpv into a track a library change has just taken out of the window", async () => {
    vi.useFakeTimers();
    const player = new FakePlayer();
    const sources = new FakeSources({ album: ["a", "b", "c"] });
    const manager = new QueueManager({ player, sources, storage: new MemoryStorage() });
    await manager.playSource(album, "a");
    player.start(occurrence("a"), 1);
    await vi.advanceTimersByTimeAsync(0);
    sources.albums.album = ["a", "c"];
    sources.changed();
    await vi.advanceTimersByTimeAsync(300);
    expect(manager.store.state.source?.window.next.map(({ key }) => key)).toEqual(["c"]);

    // mpv had started "b" before it heard of the change.
    player.load(occurrence("b"), 2);
    await vi.advanceTimersByTimeAsync(0);
    expect(manager.store.state).toMatchObject({
      nowPlaying: { key: "b", origin: "source" },
      source: { window: { cursor: { type: "gap", offset: 1 }, previous: [{ key: "a" }], next: [{ key: "c" }] } },
    });
    expect(player.applies.at(-1)).toMatchObject({ items: [{ key: "a" }, { key: "b" }, { key: "c" }] });
    expect(player.applies.at(-1)?.select).toBeUndefined();
    await manager.previous();
    expect(player.applies.at(-1)?.select?.key).toBe("a");
    manager.dispose();
  });

  it("is on a selection the player holds although it refused it", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: factory, storage: new MemoryStorage() });
    player.applyError = new Error("mpv is missing");
    player.holdsWhatItRefuses = true;

    await expect(manager.playSource(album, "a")).rejects.toThrow("mpv is missing");
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: "a", origin: "source" }, source: { ref: album, window: { next: [{ key: "c" }] } } });

    player.holdsWhatItRefuses = false;
    await expect(manager.next()).rejects.toThrow("mpv is missing");
    expect(manager.store.state.nowPlaying?.key).toBe("a");
    manager.dispose();
  });

  it("plays an occurrence of the queue, which the queued tracks passed over leave", async () => {
    const player = new FakePlayer();
    const manager = new QueueManager({ player, sources: new FakeSources({ album: ["a", "b", "c"] }), storage: new MemoryStorage() });
    await manager.playSource(album, "a");
    player.report(occurrence("a"), 1, { status: "paused", paused: true });
    await flush();
    await manager.enqueue(["x", "y", "z"]);
    const [, y, z] = manager.store.state.userQueue;

    await manager.select(y!.key);
    expect(player.applies.at(-1)).toMatchObject({ select: { key: y!.key, play: true }, items: [{ key: "a" }, { key: y!.key }, { key: z!.key }, { key: "b" }, { key: "c" }] });
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: y!.key, origin: "user" }, userQueue: [{ key: z!.key }], source: { window: { cursor: { key: "a" } } } });

    await manager.select("c");
    expect(player.applies.at(-1)).toMatchObject({ select: { key: "c" }, items: [{ key: "a" }, { key: "b" }, { key: "c" }] });
    expect(manager.store.state).toMatchObject({ nowPlaying: { key: "c", origin: "source" }, userQueue: [], source: { window: { cursor: { key: "c", offset: 2 } } } });

    await expect(manager.select("gone")).rejects.toThrow("not in the queue");
    expect(manager.store.state.nowPlaying?.key).toBe("c");
    manager.dispose();
  });

  it("clears the queue and what is stored of it even when the player refuses to stop", async () => {
    const player = new FakePlayer();
    const storage = new MemoryStorage();
    const manager = new QueueManager({ player, sources: factory, storage });
    await manager.playSource(album, "a");
    player.start(occurrence("a"), 1);
    await manager.enqueue(["queued"]);
    player.stopError = new Error("the player is busy");

    await expect(manager.clear()).rejects.toThrow("the player is busy");
    expect(manager.store.state).toEqual({ nowPlaying: null, userQueueTotal: 0, userQueue: [], source: null });
    expect(storage.saved).toBeNull();

    // The player plays on. It is no longer this queue's, so nothing of it comes back.
    player.start(occurrence("a"), 2, 10);
    player.load(occurrence("c"), 3);
    await flush();
    expect(manager.store.state).toEqual({ nowPlaying: null, userQueueTotal: 0, userQueue: [], source: null });
    expect(storage.saved).toBeNull();
    manager.dispose();
  });

  describe("shuffle", () => {
    const album: QueueSourceRef = { type: "album", albumId: "album" };
    const start = async (sources = new FakeSources({ album: ["a", "b", "c", "d"] })) => {
      const player = new FakePlayer();
      const storage = new MemoryStorage();
      const manager = new QueueManager({ player, sources, storage });
      return { player, storage, manager };
    };
    const keys = (items: readonly PlaybackItem[] | undefined) => items?.map(({ key }) => key);

    it("turns on around the track playing, without touching it, and off again", async () => {
      const { player, manager } = await start();
      await manager.playSource(album, "b");
      const applied = player.applies.length;

      await manager.setShuffle(true);
      const source = manager.store.state.source!;
      expect(manager.store.state.nowPlaying?.key).toBe("b");
      expect(source.ref.shuffle).toMatchObject({ first: "b" });
      expect(source.window).toMatchObject({ previous: [], cursor: { key: "b", offset: 0 } });
      expect(keys(source.window.next)).toEqual(["d", "c", "a"]);
      // mpv gets the new order and is told to play nothing else.
      expect(player.applies.slice(applied)).toEqual([{ items: expect.anything() }]);
      expect(keys(player.applies.at(-1)!.items)).toEqual(["b", "d", "c", "a"]);
      expect(selections(player)).toEqual(["b"]);

      await manager.setShuffle(false);
      expect(manager.store.state.source?.ref).toEqual(album);
      expect(manager.store.state.source?.window).toMatchObject({ cursor: { key: "b", offset: 1 } });
      expect(keys(manager.store.state.source?.window.previous)).toEqual(["a"]);
      expect(keys(manager.store.state.source?.window.next)).toEqual(["c", "d"]);
      expect(selections(player)).toEqual(["b"]);
      manager.dispose();
    });

    it("does nothing without a source, or when it is as asked", async () => {
      const { player, manager } = await start();
      await manager.setShuffle(true);
      expect(manager.store.state.source).toBeNull();

      await manager.playSource(album, "b");
      const applied = player.applies.length;
      await manager.setShuffle(false);
      expect(player.applies).toHaveLength(applied);
      await manager.setShuffle(true);
      const { ref } = manager.store.state.source!;
      await manager.setShuffle(true);
      expect(manager.store.state.source?.ref).toBe(ref);
      manager.dispose();
    });

    it("stays as it was when the player refuses the new order", async () => {
      const { player, manager } = await start();
      await manager.playSource(album, "b");
      const before = manager.store.state;

      player.applyError = new Error("refused");
      await expect(manager.setShuffle(true)).rejects.toThrow("refused");
      expect(manager.store.state).toEqual(before);
      manager.dispose();
    });

    it("keeps the user queue before the source, and steps through the shuffled order", async () => {
      const { player, manager } = await start();
      await manager.playSource(album, "b");
      await manager.enqueue(["queued"]);
      await manager.setShuffle(true);
      const queued = manager.store.state.userQueue[0]!;
      expect(keys(player.applies.at(-1)!.items)).toEqual(["b", queued.key, "d", "c", "a"]);

      await manager.next();
      expect(manager.store.state.nowPlaying).toMatchObject({ key: queued.key, origin: "user" });
      await manager.next();
      expect(manager.store.state.nowPlaying).toMatchObject({ key: "d", origin: "source" });
      await manager.previous();
      expect(manager.store.state.nowPlaying?.key).toBe("b");
      manager.dispose();
    });

    it("with a queued track playing, starts from the track it interrupted", async () => {
      const { manager } = await start();
      await manager.playSource(album, "b");
      await manager.enqueue(["queued"]);
      await manager.next();

      await manager.setShuffle(true);
      expect(manager.store.state.nowPlaying?.origin).toBe("user");
      expect(manager.store.state.source?.ref.shuffle).toMatchObject({ first: "b" });
      expect(keys(manager.store.state.source?.window.next)).toEqual(["d", "c", "a"]);
      manager.dispose();
    });

    it("plays a source shuffled from wherever the order starts", async () => {
      const { player, manager } = await start();
      await manager.shuffleSource(album);

      expect(selections(player)).toEqual(["d"]);
      expect(manager.store.state.source?.ref.shuffle).toMatchObject({ first: null });
      expect(manager.store.state.source?.window).toMatchObject({ cursor: { key: "d", offset: 0 }, previous: [] });
      expect(keys(manager.store.state.source?.window.next)).toEqual(["c", "b", "a"]);
      manager.dispose();
    });

    it("says so when there is nothing to shuffle", async () => {
      const { player, manager } = await start(new FakeSources({ album: [] }));
      await expect(manager.shuffleSource(album)).rejects.toThrow("nothing to play");
      expect(player.applies).toEqual([]);
      manager.dispose();
    });

    it("stays on when the user plays a track from a list, with a new order from that track", async () => {
      const { manager } = await start();
      await manager.shuffleSource(album);
      const { seed } = manager.store.state.source!.ref.shuffle!;

      await manager.playSource(album, "b");
      expect(manager.store.state.source?.ref.shuffle).toMatchObject({ first: "b" });
      expect(manager.store.state.source?.ref.shuffle?.seed).not.toBe(seed);
      expect(manager.store.state.source?.window).toMatchObject({ cursor: { key: "b", offset: 0 } });
      manager.dispose();
    });

    it("restores in the order it was stored in", async () => {
      const { manager, storage } = await start();
      await manager.playSource(album, "b");
      await manager.setShuffle(true);
      await manager.next();
      await flush();
      const { state } = storage.saved!;
      const { nowPlaying, userQueue, source } = state;

      const restoring = await start();
      restoring.storage.stored = { nowPlaying, userQueue, userQueueTotal: userQueue.length, source: { ref: source!.ref, cursor: source!.window.cursor }, resumePositionSeconds: 0 };
      await restoring.manager.restore();

      expect(restoring.manager.store.state.source?.ref).toEqual(source!.ref);
      expect(restoring.manager.store.state.source?.window).toEqual(source!.window);
      manager.dispose();
      restoring.manager.dispose();
    });
  });
});

describe("durable manual queue", () => {
  it("bounds playback and restore, retaining the tail through edits, deep selection, and automatic advancement", async () => {
    const runtime = ManagedRuntime.make(TestDatabase());
    const tables: QueueTables = {
      load: () => runtime.runPromise(QueueRepository.loadQueue),
      write: (change) => runtime.runPromise(QueueRepository.writeQueue(change)),
      clear: () => runtime.runPromise(QueueRepository.clearQueue),
      preview: (edit, total) => runtime.runPromise(QueueRepository.preview(edit, total)),
      ids: (offset, limit, field) => runtime.runPromise(QueueRepository.ids(offset, limit, field)),
      page: (offset, limit) => runtime.runPromise(QueueRepository.page(offset, limit)),
    };
    const player = new FakePlayer();
    const create = () => new QueueManager({ player, sources: factory, storage: new DbQueueStorage(tables) });
    let queue = create();
    try {
      await runtime.runPromise(seed({ songs: [apiSong("x", "album", { path: "private" }), apiSong("y", "album")] }));
      await queue.playSource(album, "a");
      const size = process.env.MUSWAG_LARGE_QUEUE ? 100_000 : 10_000;
      await queue.enqueue(Array.from({ length: size }, (_, i) => (i % 2 ? "y" : "x")));
      const view = queue.view();
      expect(view.userQueueTotal).toBe(size);
      expect(view.userQueue).toHaveLength(30);
      expect(view.userQueue[0]?.track).not.toHaveProperty("path");
      expect(player.applies.at(-1)?.items).toHaveLength(31);
      const tail = await queue.page(size - 32, 32, view.revision);
      expect(await queue.ids(size - 32, 32, view.revision, "key")).toEqual(tail.map((row) => row.key));
      expect(await queue.ids(size - 32, 32, view.revision, "song")).toEqual(tail.map((row) => row.track.id));
      expect(new Set(tail.map((row) => row.key)).size).toBe(32);
      expect(tail[0]?.track).not.toHaveProperty("path");
      const applies = player.applies.length;
      await queue.moveQueued([tail[30]!.key, tail[25]!.key], tail[2]!.key);
      expect(player.applies).toHaveLength(applies);
      await expect(queue.page(0, 20, view.revision)).rejects.toThrow("queue changed");
      expect((await queue.page(size - 30, 2, queue.view().revision)).map((item) => item.key)).toEqual([tail[25]!.key, tail[30]!.key]);
      player.playOn(31);
      await queue.close();
      queue = create();
      await queue.restore();
      expect(queue.view().userQueueTotal).toBe(size);
      expect(player.applies.at(-1)?.select).toEqual({ key: "a", play: false, positionSeconds: 31 });
      expect(player.applies.at(-1)?.items).toHaveLength(31);
      await queue.select(tail[0]!.key);
      expect(queue.view().userQueueTotal).toBe(31);
      expect(player.applies.at(-1)?.items.at(-1)?.key).not.toBe("c");
      await queue.previous();
      expect(queue.view().userQueueTotal).toBe(31);
      player.start(queue.store.state.userQueue[0]!, 1);
      await vi.waitFor(() => expect(player.applies.at(-1)?.items.at(-1)?.key).toBe("c"));
      expect(queue.view().userQueueTotal).toBe(30);
      await queue.enqueue(["x"]);
      expect(player.applies.at(-1)?.items.at(-1)?.key).not.toBe("c");
      const [last] = await queue.page(30, 1, queue.view().revision);
      await queue.removeQueued([last!.key]);
      expect(player.applies.at(-1)?.items.at(-1)?.key).toBe("c");
      const persisted = await tables.load();
      expect(persisted.userQueueTotal).toBe(30);
      expect(persisted.items.filter((row) => row.list === "user").map((row) => row.key)).toEqual(queue.view().userQueue.map((row) => row.key));
      await queue.select("c");
      expect((await tables.load()).userQueueTotal).toBe(0);
    } finally {
      queue.dispose();
      await runtime.dispose();
    }
  }, 30000);
});
