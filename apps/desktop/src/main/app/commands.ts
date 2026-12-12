import { Db, SongQueries, AlbumQueries, ArtistQueries, PlaybackSources, PlaylistQueries, SearchQueries, PlaylistCommands, SessionManager } from "@muswag/backend";
import type { Song } from "@muswag/model";
import { Cause, Effect, Exit, Schema } from "effect";

import { AppCommandArgs, type AppCommandName, type AppCommandReply, type AppCommandResults } from "#shared/commands/app";
import { APP_COMMAND_CHANNEL } from "#shared/ipc";
import type { UpdateChannel } from "#shared/state/app-update";
import type { Theme } from "#shared/theme";
import type { AppIpc } from "../app-page";
import type { PlayerHandle } from "../player/ipc";
import type { SyncSettingsStore } from "../sync-settings";
import type { QueueManager } from "../queue/queue-manager";
import type { LibrarySearch } from "../search/library-search";

type Handlers = { [K in AppCommandName]: (...args: (typeof AppCommandArgs)[K]["Type"]) => Effect.Effect<AppCommandResults[K], unknown> };

/** Checking for an update of the app and installing it (`app-updater.ts`). */
export interface AppUpdates {
  readonly check: () => Promise<void>;
  readonly install: () => void;
  readonly setChannel: (channel: UpdateChannel) => Promise<void>;
}

/**
 * Answers `app:command` from renderers for as long as the scope lasts: decodes each command against
 * `AppCommandArgs`, runs it, and replies with its result or failure as data.
 */
export const serveAppCommands = (options: {
  readonly ipcMain: AppIpc;
  readonly queue: QueueManager;
  readonly player: Pick<PlayerHandle, "execute" | "locate">;
  readonly updates: AppUpdates;
  readonly syncSettings: SyncSettingsStore;
  readonly songsByIds: (ids: readonly string[]) => Promise<Song[]>;
  readonly search: LibrarySearch["search"];
  /** Draws the windows' native parts in a theme (`window.ts`). */
  readonly setTheme: (theme: Theme) => void;
}) =>
  Effect.gen(function* () {
    const session = yield* SessionManager;
    const commands = yield* PlaylistCommands;
    const db = yield* Db;
    const run = Effect.runPromiseWith(yield* Effect.context<never>());
    const { queue, player, updates } = options;

    /** Songs in the order of `ids`, skipping any that are gone. */
    const songsInOrder = async (ids: readonly string[]): Promise<Song[]> => {
      const byId = new Map((await options.songsByIds([...new Set(ids)])).map((song) => [song.id, song]));
      return ids.flatMap((id) => byId.get(id) ?? []);
    };

    // Ending a session must work even when playback cannot be stopped cleanly.
    const clearQueue = Effect.tryPromise(() => queue.clear()).pipe(Effect.catch((cause) => Effect.logWarning("Failed to stop playback and clear the queue", cause)));

    const handlers: Handlers = {
      // Logging in as someone else deletes what the database holds of the account before; the queue goes with it.
      "session:login": (credentials, discardPending) => session.login(credentials, { discardPending, beforeDataIsDeleted: clearQueue }),
      "session:logout": (discardPending) => session.logout({ discardPending, beforeDataIsDeleted: clearQueue }),
      "library:sync": () => session.use((active) => active.library.sync),
      "library:lastScan": () => session.use((active) => active.library.lastScan),
      "library:setSyncSettings": (settings) => Effect.promise(() => options.syncSettings.set(settings)),
      "library:refresh": (target) => session.use((active) => active.library.refresh(target)),
      "library:artistAppearances": (artistId) => ArtistQueries.artistAppearances(artistId).pipe(Effect.provideService(Db, db)),
      "library:songPage": (sort, request, withTotal) => SongQueries.songPage(sort, request, withTotal).pipe(Effect.provideService(Db, db)),
      "library:songIds": (sort, ranges) => SongQueries.songIds(sort, ranges).pipe(Effect.provideService(Db, db)),
      "library:songPosition": (sort, text) => SongQueries.songPosition(sort, text).pipe(Effect.provideService(Db, db)),
      "library:albumPage": (sort, request, withTotal) => AlbumQueries.albumPage(sort, request, withTotal).pipe(Effect.provideService(Db, db)),
      "library:artistIndex": () => ArtistQueries.artistIndex().pipe(Effect.provideService(Db, db)),
      "library:albumCoverArts": (ids) => AlbumQueries.albumCoverArts(ids).pipe(Effect.provideService(Db, db)),
      "library:albumSongIds": (ids) => AlbumQueries.albumSongIds(ids).pipe(Effect.provideService(Db, db)),
      "library:album": (id) => AlbumQueries.album(id).pipe(Effect.provideService(Db, db)),
      "library:artist": (id) => ArtistQueries.artist(id).pipe(Effect.provideService(Db, db)),
      "library:discography": (id) => ArtistQueries.discography(id).pipe(Effect.provideService(Db, db)),
      "library:albumsByIds": (ids) => AlbumQueries.albumsByIds(ids).pipe(Effect.provideService(Db, db)),
      "library:sourceName": (ref) => PlaybackSources.sourceName(ref).pipe(Effect.provideService(Db, db)),
      "playlists:list": () => PlaylistQueries.playlists().pipe(Effect.provideService(Db, db)),
      "playlists:get": (id) => PlaylistQueries.playlist(id).pipe(Effect.provideService(Db, db)),
      // The worker finds the rows, and their current contents are read here.
      "library:search": (query, limit) =>
        Effect.tryPromise(() => options.search(query, limit)).pipe(Effect.flatMap((hits) => (hits ? SearchQueries.searchResults(hits).pipe(Effect.provideService(Db, db)) : Effect.succeed(null)))),
      "playlists:create": (input) => session.edit(commands.create(input)).pipe(Effect.map(({ id }) => ({ id }))),
      "playlists:updateDetails": (id, patch) => session.edit(commands.updateDetails(id, patch)),
      "playlists:resolve": (id, revision, choice) => session.edit(commands.resolve(id, revision, choice)),
      "playlists:conflicts": () => PlaylistQueries.playlistConflicts().pipe(Effect.provideService(Db, db)),
      "playlists:songIds": (id) => PlaylistQueries.playlistSongIds(id).pipe(Effect.provideService(Db, db)),
      "playlists:addEntries": (id, songIds, beforeEntryId) => session.edit(commands.addEntries(id, songIds, beforeEntryId)),
      "playlists:removeEntries": (id, entryIds) => session.edit(commands.removeEntries(id, entryIds)),
      "playlists:moveEntries": (id, entryIds, beforeEntryId) => session.edit(commands.moveEntries(id, entryIds, beforeEntryId)),
      "playlists:delete": (id) => session.edit(commands.delete(id)),
      "playlists:sync": () => session.use((active) => active.playlists.sync),
      "queue:playSource": (ref, key) => Effect.promise(() => queue.playSource({ ...ref }, key)),
      "queue:shuffleSource": (ref) => Effect.promise(() => queue.shuffleSource({ ...ref })),
      "queue:setShuffle": (on) => Effect.promise(() => queue.setShuffle(on)),
      "queue:select": (key) => Effect.promise(() => queue.select(key)),
      "queue:play": () => Effect.promise(() => queue.play()),
      "queue:enqueue": (songIds, beforeKey) => Effect.promise(() => songsInOrder(songIds).then((tracks) => queue.enqueue(tracks, beforeKey))),
      "queue:moveQueued": (keys, beforeKey) => Effect.promise(() => queue.moveQueued(keys, beforeKey)),
      "queue:removeQueued": (keys) => Effect.promise(() => queue.removeQueued(keys)),
      "queue:next": () => Effect.promise(() => queue.next()),
      "queue:previous": () => Effect.promise(() => queue.previous()),
      "player:execute": (command) => Effect.promise(() => player.execute(command)),
      "player:locate": () => Effect.promise(() => player.locate()),
      "appUpdate:check": () => Effect.promise(() => updates.check()),
      "appUpdate:install": () => Effect.sync(() => updates.install()),
      "appUpdate:setChannel": (channel) => Effect.promise(() => updates.setChannel(channel)),
      "window:setTheme": (theme) => Effect.sync(() => options.setTheme(theme)),
    };

    const execute = <K extends AppCommandName>(name: K, input: unknown): Effect.Effect<AppCommandReply<K>> =>
      Schema.decodeUnknownEffect(AppCommandArgs[name])(input).pipe(
        Effect.mapError(() => ({ _tag: "InvalidCommand", message: `Invalid arguments for ${name}` })),
        Effect.flatMap((args) => (handlers[name] as (...args: ReadonlyArray<unknown>) => Effect.Effect<AppCommandResults[K], unknown>)(...(args as ReadonlyArray<unknown>))),
        Effect.exit,
        Effect.flatMap((exit) => {
          if (Exit.isSuccess(exit)) return Effect.succeed<AppCommandReply<K>>({ ok: true, value: exit.value });
          const error = Cause.squash(exit.cause) as { _tag?: unknown; message?: unknown };
          return Effect.logError(`Command ${name} failed`, exit.cause).pipe(
            Effect.as<AppCommandReply<K>>({
              ok: false,
              error: { tag: typeof error?._tag === "string" ? error._tag : "Error", message: typeof error?.message === "string" ? error.message : String(error) },
            }),
          );
        }),
      );

    yield* Effect.acquireRelease(
      Effect.sync(() => {
        options.ipcMain.handle(APP_COMMAND_CHANNEL, (_event, name: unknown, args: unknown) => {
          if (typeof name !== "string" || !Object.hasOwn(AppCommandArgs, name)) return { ok: false, error: { tag: "InvalidCommand", message: `Unknown command ${String(name)}` } };
          return run(execute(name as AppCommandName, args));
        });
      }),
      () =>
        Effect.sync(() => {
          options.ipcMain.removeHandler(APP_COMMAND_CHANNEL);
        }),
    );
  });
