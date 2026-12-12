import {
  playlists,
  SubsonicApiError,
  type CreatePlaylistArgs,
  type CreatePlaylistInput,
  type DeletePlaylistArgs,
  type GetPlaylistArgs,
  type PlaylistRecord,
  type PlaylistResolution,
  type PlaylistSyncStatus,
  type PlaylistWithSongs,
  type UpdatePlaylistArgs,
} from "@muswag/model";
import { Clock, Effect, Layer, ManagedRuntime, Stream } from "effect";

import { SubsonicAPI, type SubsonicApiService } from "../api/subsonic-api.js";
import { PlaylistQueries } from "../playlists/queries.js";
import { DatabaseLive, Db, write } from "../db/database.js";
import { rowOf, seed, TestDatabase } from "./index.js";
import { PlaylistCommands, PlaylistEdits } from "../playlists/commands.js";
import { PlaylistSyncManager, PlaylistSyncManagerLive, type PlaylistSyncManagerOptions } from "../playlists/sync-manager.js";

type FakePlaylist = {
  id: string;
  name: string;
  comment: string;
  public: boolean;
  songIds: string[];
  owner?: string;
  changed?: string;
};

export function apiPlaylist(playlist: FakePlaylist): PlaylistWithSongs {
  const { changed, ...rest } = playlist;
  return {
    ...rest,
    songCount: playlist.songIds.length,
    duration: playlist.songIds.length * 60,
    created: "2026-07-10T00:00:00.000Z",
    changed: changed ?? "2026-07-10T00:00:00.000Z",
    entry: playlist.songIds.map((id) => ({ id, title: id, isDir: false })),
  };
}

export class FakePlaylistApi {
  readonly username = "alice";
  readonly playlists = new Map<string, FakePlaylist>();
  readonly getPlaylistCalls: string[] = [];
  readonly updatePlaylistCalls: UpdatePlaylistArgs[] = [];
  getPlaylistsCalls = 0;
  readonly getPlaylistsCallTimes: number[] = [];
  createError: Error | undefined;
  createPlaylistStarted: (() => void) | undefined;
  createPlaylistGate: Promise<void> | undefined;
  listError: Error | undefined;
  getPlaylistStarted: (() => void) | undefined;
  getPlaylistGate: Promise<void> | undefined;
  getPlaylistHook: ((id: string, callNumber: number) => void) | undefined;
  /** The Subsonic error code the server answers a change to the playlist of this name with. */
  readonly refusals = new Map<string, number>();
  nextId = 1;

  private refusal(method: string, name: string | undefined) {
    const code = name === undefined ? undefined : this.refusals.get(name);
    return code === undefined ? undefined : new SubsonicApiError({ method, code, message: `server said ${code}` });
  }

  getPlaylists = Clock.currentTimeMillis.pipe(
    Effect.flatMap((now) => {
      this.getPlaylistsCalls += 1;
      this.getPlaylistsCallTimes.push(now);
      if (this.listError) return Effect.fail(this.listError);
      return Effect.succeed({
        status: "ok" as const,
        version: "1.16.1",
        playlists: { playlist: [...this.playlists.values()].map((playlist) => apiPlaylist(playlist)) },
      });
    }),
  );

  getPlaylist({ id }: GetPlaylistArgs) {
    return Effect.promise(async () => {
      this.getPlaylistCalls.push(id);
      this.getPlaylistStarted?.();
      await this.getPlaylistGate;
      this.getPlaylistHook?.(id, this.getPlaylistCalls.length);
      const playlist = this.playlists.get(id);
      if (!playlist) throw new Error(`Missing playlist: ${id}`);
      return { status: "ok" as const, version: "1.16.1", playlist: apiPlaylist(playlist) };
    });
  }

  createPlaylist(args: CreatePlaylistArgs): ReturnType<SubsonicApiService["createPlaylist"]> {
    const refusal = this.refusal("createPlaylist", args.name);
    if (refusal) return Effect.fail(refusal);
    return Effect.promise(async () => {
      if (this.createError) throw this.createError;
      this.createPlaylistStarted?.();
      await this.createPlaylistGate;
      const id = `server-${this.nextId++}`;
      const playlist = {
        id,
        name: args.name ?? "Untitled",
        comment: "",
        public: false,
        songIds: args.songId ?? [],
      };
      this.playlists.set(id, playlist);
      return { status: "ok" as const, version: "1.16.1", playlist: apiPlaylist(playlist) };
    });
  }

  updatePlaylist(args: UpdatePlaylistArgs) {
    const refusal = this.refusal("updatePlaylist", args.name);
    if (refusal) return Effect.fail(refusal);
    return Effect.sync(() => {
      this.updatePlaylistCalls.push(args);
      const playlist = this.playlists.get(args.playlistId);
      if (!playlist) throw new Error(`Missing playlist: ${args.playlistId}`);
      for (const index of args.songIndexToRemove ?? []) {
        playlist.songIds.splice(index, 1);
      }
      playlist.songIds.push(...(args.songIdToAdd ?? []));
      if (args.name !== undefined) playlist.name = args.name;
      if (args.comment !== undefined) playlist.comment = args.comment;
      if (args.public !== undefined) playlist.public = args.public;
      return { status: "ok" as const, version: "1.16.1" };
    });
  }

  deletePlaylist({ id }: DeletePlaylistArgs) {
    const refusal = this.refusal("deletePlaylist", this.playlists.get(id)?.name);
    if (refusal) return Effect.fail(refusal);
    return Effect.sync(() => {
      this.playlists.delete(id);
      return { status: "ok" as const, version: "1.16.1" };
    });
  }
}

export const databaseLayer = (filename?: string) => PlaylistCommands.layer.pipe(Layer.provideMerge(PlaylistEdits.layer), Layer.provideMerge(filename ? DatabaseLive(filename) : TestDatabase()));

/** The database and playlist commands, which outlive any one manager like they outlive a session. */
export async function createDb(records: PlaylistRecord[] = [], filename?: string) {
  const runtime = ManagedRuntime.make(databaseLayer(filename));
  const run = <A, E>(effect: Effect.Effect<A, E, Layer.Success<ReturnType<typeof databaseLayer>>>) => runtime.runPromise(effect);
  const commands = await run(PlaylistCommands);
  if (records.length > 0) await run(seed({ playlists: records }));
  return {
    runtime,
    conflicts: () => run(PlaylistQueries.playlistConflicts()),
    resolve: (id: string, revision: number, choice: PlaylistResolution) => run(commands.resolve(id, revision, choice)),
    create: (input: CreatePlaylistInput) => run(commands.create(input)),
    rename: (id: string, name: string) => run(commands.rename(id, name)),
    addEntry: (id: string, songId: string) => run(commands.addEntries(id, [songId])).then(([entry]) => entry!),
    removeEntry: (id: string, entryId: string) => run(commands.removeEntry(id, entryId)),
    moveEntries: (id: string, entryIds: readonly string[], beforeEntryId: string | null) => run(commands.moveEntries(id, entryIds, beforeEntryId)),
    delete: (id: string) => run(commands.delete(id)),
    get: (id: string) => run(rowOf(playlists, id)),
    all: () => run(Db.use((db) => db.select().from(playlists))),
    clear: () => run(Db.use((db) => write(db.delete(playlists)))),
  };
}

type TestDb = Awaited<ReturnType<typeof createDb>>;

function managerLayer(db: TestDb, api: FakePlaylistApi, options: PlaylistSyncManagerOptions = {}) {
  return PlaylistSyncManagerLive({
    intervalMs: 0,
    debounceMs: 10_000,
    retryMs: 10_000,
    ...options,
  }).pipe(Layer.provide(Layer.mergeAll(Layer.effectContext(db.runtime.contextEffect), Layer.succeed(SubsonicAPI, api as unknown as SubsonicApiService))));
}

export function createManager(db: TestDb, api: FakePlaylistApi, options: PlaylistSyncManagerOptions = {}) {
  const runtime = ManagedRuntime.make(managerLayer(db, api, options));
  const service = runtime.runSync(PlaylistSyncManager);

  return {
    getStatus: () => runtime.runSync(service.status),
    /** The statuses `select` lets through, starting with the current one. Fails if they take over a second. */
    statuses: (select: (changes: Stream.Stream<PlaylistSyncStatus>) => Stream.Stream<PlaylistSyncStatus>) =>
      runtime.runPromise(
        Stream.runCollect(select(service.changes)).pipe(
          Effect.timeoutOrElse({
            duration: 1_000,
            orElse: () => Effect.flatMap(service.status, (status) => Effect.die(new Error(`Timed out waiting for playlist sync: ${JSON.stringify(status)}`))),
          }),
        ),
      ),
    // Callers outlive the session in the app; inside this runtime, disposing it would interrupt them.
    sync: () => Effect.runPromise(service.sync),
    destroy: () => runtime.dispose(),
  };
}

export async function waitForCompletedSync(manager: ReturnType<typeof createManager>): Promise<void> {
  await manager.statuses((changes) =>
    changes.pipe(
      Stream.filter((status) => status.lastSyncedAt !== null),
      Stream.take(1),
    ),
  );
}

/** The status is published before the pass chain finishes unwinding; this waits for the rest. */
export function settle(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}
