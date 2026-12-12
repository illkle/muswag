import { rm } from "node:fs/promises";
import { join } from "node:path";

import { BackendLive, LibraryChanges, QueueRepository, PlaybackSources, SessionManager, type CoverOwner, type Db } from "@muswag/backend";
import * as NodeServices from "@effect/platform-node/NodeServices";
import { Cause, Effect, Exit, Fiber, Layer, ManagedRuntime, Scope, Stream } from "effect";
import { FetchHttpClient } from "effect/http";

import { syncAfterMs } from "#shared/state/sync-settings";
import type { Theme } from "#shared/theme";

import type { AppIpc } from "../app-page";
import type { AppStateHub } from "../app-state";
import type { PlayerHandle } from "../player/ipc";
import { libraryChangedEvent, type Renderers } from "../renderers";
import { createQueue } from "../queue";
import { readSongIds } from "../queue/read-song-ids";
import { startLibrarySearch } from "../search/library-search";
import type { SourceDb } from "../queue/source";
import type { SyncSettingsStore } from "../sync-settings";
import { serveAppCommands, type AppUpdates } from "./commands";
import { coverDirectoryOf, MiniFsLive } from "./platform";
import { makePlayerCredentialsSync, publishSession } from "./session";

export interface AppOptions {
  readonly databasePath: string;
  readonly userDataPath: string;
  readonly ipcMain: AppIpc;
  readonly player: PlayerHandle;
  readonly updates: AppUpdates;
  /** When the library syncs on its own. */
  readonly syncSettings: SyncSettingsStore;
  /** Draws the windows' native parts in the theme the user picked in a renderer. */
  readonly setTheme: (theme: Theme) => void;
  /** Where renderers see the session, the sync status and the queue. */
  readonly appState: AppStateHub;
  /** The renderers that have connected, which hear of changes to the library. */
  readonly renderers: Renderers;
  /** The search worker's script (`search/search-worker.ts`), which runs apart from main's. */
  readonly searchWorkerPath: string;
  readonly songIdsWorkerPath: string;
}

/** How often main looks whether the library is due a sync. */
const SYNC_CHECK_INTERVAL = "5 minutes";

/**
 * Main's side of the app: the library database and the changes to it, the session with its sync
 * services, playlist commands and the playback queue, reachable from renderers through `app:command`.
 */
const makeApp = (options: AppOptions) =>
  Effect.gen(function* () {
    const session = yield* SessionManager;
    const changes = yield* LibraryChanges;
    const run = Effect.runPromiseWith(yield* Effect.context<Db | LibraryChanges>());

    // Renderers hear which tables changed, and read again what they show.
    yield* Effect.acquireRelease(
      Effect.sync(() => changes.subscribe((written) => options.renderers.send("library:changed", libraryChangedEvent(written)))),
      (unsubscribe) => Effect.sync(unsubscribe),
    );

    const library: SourceDb = {
      sourceWindow: (ref, at, size, songIds) => run(PlaybackSources.sourceWindow(ref, at, size, songIds)),
      songIds: () => readSongIds(options.songIdsWorkerPath, options.databasePath),
      subscribe: (listener) => changes.subscribe(listener),
    };
    const queue = yield* Effect.acquireRelease(
      Effect.sync(() =>
        createQueue({
          player: options.player,
          library,
          tables: {
            preview: (edit, total) => run(QueueRepository.preview(edit, total)),
            ids: (offset, limit, field) => run(QueueRepository.ids(offset, limit, field)),
            page: (offset, limit) => run(QueueRepository.page(offset, limit)),
            load: () => run(QueueRepository.loadQueue),
            write: (change) => run(QueueRepository.writeQueue(change)),
            clear: () => run(QueueRepository.clearQueue),
          },
          onUnplayable: (tracks) => options.appState.set("unplayable", tracks),
        }),
      ),
      (manager) => Effect.sync(() => manager.dispose()),
    );
    // Only the projected playback window crosses IPC.
    options.appState.set("queue", queue.view());
    yield* Effect.acquireRelease(
      Effect.sync(() => queue.store.subscribe(() => options.appState.set("queue", queue.view()))),
      (subscription) => Effect.sync(() => subscription.unsubscribe()),
    );

    const syncPlayerCredentials = makePlayerCredentialsSync(session, options.player);
    yield* publishSession(session, options.appState, syncPlayerCredentials);

    // Reserve the first slot in the queue before serving commands. A fast edit must never
    // race restoration, even if the player is still accepting the session credentials.
    const sessionReady = yield* session.restore.pipe(Effect.andThen(syncPlayerCredentials), Effect.forkScoped);
    const restored = queue.restore(run(Fiber.join(sessionReady)));
    yield* Effect.promise(() => restored).pipe(
      Effect.catchCause((cause) => Effect.logError("Startup restoration failed", cause)),
      Effect.forkScoped,
    );

    const search = yield* Effect.acquireRelease(
      Effect.sync(() => startLibrarySearch({ databasePath: options.databasePath, workerPath: options.searchWorkerPath, subscribe: (listener) => changes.subscribe(listener) })),
      (search) => Effect.promise(() => search.dispose()),
    );

    yield* serveAppCommands({
      ipcMain: options.ipcMain,
      queue,
      player: options.player,
      updates: options.updates,
      syncSettings: options.syncSettings,
      setTheme: options.setTheme,
      search: search.search,
    });

    // A session syncs as it starts, and while it lasts, once its last sync is older than the settings
    // allow. Each sync is waited for apart: logging out interrupts it, which must not stop the checks.
    const syncIfDue = session.use((active) => active.library.syncIfStale(syncAfterMs(options.syncSettings.get().syncAfter))).pipe(Effect.ignore, Effect.forkDetach, Effect.asVoid);
    yield* session.changes.pipe(
      Stream.filter((snapshot) => snapshot._tag === "LoggedIn"),
      Stream.runForEach(() => syncIfDue),
      Effect.forkScoped,
    );
    yield* Effect.sleep(SYNC_CHECK_INTERVAL).pipe(Effect.andThen(syncIfDue), Effect.forever, Effect.forkScoped);
    return { queue };
  });

/** What SQLite says of a file that is not a database, is damaged, or was left by a build with another schema. */
const UNUSABLE_FILE = /already exists|no such (table|column)|duplicate column|not a database|malformed|unsupported file format/i;

/** The library database could not be opened or brought up to date. Its message is what SQLite said. */
export class LibraryDatabaseError extends Error {
  /**
   * Whether deleting the file would help. It would not for a database that is locked by another
   * process, or cannot be read or written where it is: that one may be perfectly good.
   */
  readonly resettable: boolean;

  constructor(
    readonly databasePath: string,
    cause: unknown,
  ) {
    super(rootMessage(cause), { cause });
    this.name = "LibraryDatabaseError";
    this.resettable = UNUSABLE_FILE.test(this.message);
  }
}

/** The message at the bottom of a chain of causes: the layers above it only say which statement failed. */
const rootMessage = (error: unknown): string => {
  const failure = Cause.isCause(error) ? Cause.squash(error) : error;
  const inner = (failure as { readonly cause?: unknown } | null)?.cause;
  if (inner !== undefined && inner !== null) return rootMessage(inner);
  return failure instanceof Error ? failure.message : String(failure);
};

/**
 * Starts main's side of the app once the database is migrated and the session is being restored.
 * Rejects with a `LibraryDatabaseError` when the database is what failed.
 */
export async function startApp(options: AppOptions) {
  const platform = Layer.mergeAll(NodeServices.layer, FetchHttpClient.layer, MiniFsLive(options.userDataPath));
  const backend = ManagedRuntime.make(BackendLive({ filename: options.databasePath, coverSaveLocation: coverDirectoryOf(options.databasePath, options.userDataPath) }).pipe(Layer.provide(platform)));
  try {
    // Building the backend opens and migrates the database; nothing else in it reaches outside the process.
    await backend.runPromise(Effect.void);
  } catch (cause) {
    await backend.dispose();
    throw new LibraryDatabaseError(options.databasePath, cause);
  }

  const scope = Effect.runSync(Scope.make());
  const dispose = async () => {
    await Effect.runPromise(Scope.close(scope, Exit.void));
    await backend.dispose();
  };
  const { queue } = await backend.runPromise(makeApp(options).pipe(Scope.provide(scope))).catch(async (cause: unknown) => {
    await dispose();
    throw cause;
  });

  return {
    /** The file of a cover, relative to the app data directory: `CoverManager.ensure` of the session. Rejects without one. */
    coverPath: (owner: CoverOwner) => backend.runPromise(SessionManager.use((session) => session.use((active) => active.covers.ensure(owner)))),
    /** Stores where playback has got to and stops the queue following the player: the first step of quitting, see `QueueManager.close`. */
    closeQueue: () => queue.close(),
    dispose,
  };
}

/**
 * Deletes the library database and the covers downloaded for it. Both are copies of what the server
 * has; the stored login and the playlist changes not yet sent go with them.
 */
export async function resetLibrary({ databasePath, userDataPath }: Pick<AppOptions, "databasePath" | "userDataPath">): Promise<void> {
  await Promise.all([
    ...[databasePath, `${databasePath}-wal`, `${databasePath}-shm`].map((file) => rm(file, { force: true })),
    rm(join(userDataPath, coverDirectoryOf(databasePath, userDataPath)), { recursive: true, force: true }),
  ]);
}
