import { IDLE_PLAYLIST_SYNC, type PlaylistSyncStatus } from "@muswag/model";
import { Cause, Context, Deferred, Effect, Exit, Fiber, Layer, Option, Queue, Stream, SubscriptionRef } from "effect";
import { SubsonicAPI } from "../api/subsonic-api.js";
import { Db } from "../db/database.js";
import { PlaylistEdits } from "./commands.js";
import { syncPass } from "./sync-pass.js";

const DEFAULT_DEBOUNCE_MS = 500;
const DEFAULT_INTERVAL_MS = 5 * 60_000;
const DEFAULT_RETRY_MS = 5_000;
const DEFAULT_MAX_RETRY_MS = 5 * 60_000;
const DEFAULT_FETCH_CONCURRENCY = 5;
/** A pass to run after `delayMs`, and the `sync` callers waiting for its outcome. */
type SyncRequest = { readonly full: boolean; readonly delayMs: number; readonly waiters: ReadonlyArray<Deferred.Deferred<PlaylistSyncStatus>> };

export interface PlaylistSyncManagerOptions {
  debounceMs?: number;
  intervalMs?: number;
  /** First retry delay after a failed pass. Doubles per consecutive failure up to `maxRetryMs`. */
  retryMs?: number;
  maxRetryMs?: number;
  /** Concurrent `getPlaylist` effects per pass. */
  fetchConcurrency?: number;
}

export interface PlaylistSyncManagerService {
  readonly status: Effect.Effect<PlaylistSyncStatus>;
  readonly changes: Stream.Stream<PlaylistSyncStatus>;
  /** Queues a full pass. Failures are reflected in the returned status. */
  readonly sync: Effect.Effect<PlaylistSyncStatus>;
}

export class PlaylistSyncManager extends Context.Service<PlaylistSyncManager, PlaylistSyncManagerService>()("@muswag/backend/PlaylistSyncManager") {}

export const PlaylistSyncManagerLive = (options: PlaylistSyncManagerOptions = {}) => Layer.effect(PlaylistSyncManager, makePlaylistSyncManager(options));

/** One pass for both requests: full if either asked for that, after the wait the later one asked for. */
const joinRequests = (earlier: SyncRequest, later: SyncRequest): SyncRequest => ({
  full: earlier.full || later.full,
  delayMs: later.delayMs,
  waiters: [...earlier.waiters, ...later.waiters],
});

const makePlaylistSyncManager = (options: PlaylistSyncManagerOptions) =>
  Effect.gen(function* () {
    const db = yield* Db;
    const api = yield* SubsonicAPI;
    const edits = yield* PlaylistEdits;
    const debounceMs = options.debounceMs ?? DEFAULT_DEBOUNCE_MS;
    const intervalMs = options.intervalMs ?? DEFAULT_INTERVAL_MS;
    const retryMs = options.retryMs ?? DEFAULT_RETRY_MS;
    const maxRetryMs = options.maxRetryMs ?? DEFAULT_MAX_RETRY_MS;
    const fetchConcurrency = options.fetchConcurrency ?? DEFAULT_FETCH_CONCURRENCY;
    const requests = yield* Queue.unbounded<SyncRequest>();
    const status = yield* SubscriptionRef.make<PlaylistSyncStatus>(IDLE_PLAYLIST_SYNC);
    let retryDelay = retryMs;
    /** Passes in a row that each asked for another. */
    let reruns = 0;

    const request = (full: boolean, delayMs: number) => Queue.offer(requests, { full, delayMs, waiters: [] }).pipe(Effect.asVoid);

    const runPass = (full: boolean) => syncPass(db, api, fetchConcurrency, full);

    // With nothing asked for, the interval starts a pass that picks up what changed on the server.
    const nextRequest =
      intervalMs > 0 ? Queue.take(requests).pipe(Effect.timeoutOption(intervalMs), Effect.map(Option.getOrElse((): SyncRequest => ({ full: false, delayMs: 0, waiters: [] })))) : Queue.take(requests);

    const cycle = Effect.gen(function* () {
      let next = yield* nextRequest;
      // A request that arrives during the wait joins the pass and restarts the wait with its own delay,
      // which debounces edits and lets a manual sync run at once.
      if (next.delayMs > 0) yield* SubscriptionRef.update(status, (previous) => ({ ...previous, state: "scheduled" as const }));
      while (next.delayMs > 0) {
        const more = yield* Queue.take(requests).pipe(Effect.timeoutOption(next.delayMs));
        if (Option.isNone(more)) break;
        next = joinRequests(next, more.value);
      }
      for (const more of yield* Queue.clear(requests)) next = joinRequests(next, more);

      yield* SubscriptionRef.update(status, (previous) => ({ ...previous, state: "syncing" as const, error: null }));
      const exit = yield* Effect.exit(runPass(next.full));
      if (Exit.isSuccess(exit)) {
        const { needsRerun } = exit.value;
        yield* SubscriptionRef.set(status, { state: "idle", error: null, lastSyncedAt: new Date().toISOString() });
        if (!needsRerun) {
          reruns = 0;
          retryDelay = retryMs;
        } else {
          // One more pass at once settles a change that crossed with one on the server. A pass that
          // keeps asking for another is slowed down as a failing one is, so it cannot hammer the server.
          yield* request(false, reruns === 0 ? 0 : retryDelay);
          if (reruns > 0) retryDelay = Math.min(retryDelay * 2, maxRetryMs);
          reruns += 1;
        }
      } else {
        const error = Cause.squash(exit.cause);
        yield* SubscriptionRef.update(status, (previous) => ({ ...previous, state: "error" as const, error: error instanceof Error ? error.message : String(error) }));
        yield* request(true, retryDelay);
        retryDelay = Math.min(retryDelay * 2, maxRetryMs);
      }

      // Read before the follow-up changes the public state: callers need the result of this pass.
      const result = yield* SubscriptionRef.get(status);
      for (const waiter of next.waiters) yield* Deferred.succeed(waiter, result);
    });

    // Startup pulls everything once.
    yield* request(true, 0);
    // Passes belong to the session: closing it, e.g. on logout, interrupts the one running.
    const loop = yield* Effect.forkScoped(Effect.forever(cycle));

    // Local edits come from the playlist commands; sync's own writes are not announced.
    yield* Effect.forkScoped(Stream.runForEach(edits.stream, () => request(false, debounceMs)));

    return {
      status: SubscriptionRef.get(status),
      changes: SubscriptionRef.changes(status),
      sync: Effect.gen(function* () {
        const result = yield* Deferred.make<PlaylistSyncStatus>();
        yield* Queue.offer(requests, { full: true, delayMs: 0, waiters: [result] });
        // A pass cut short by the session closing reports nothing, so its callers get the last status.
        const closed = Fiber.await(loop).pipe(
          Effect.andThen(SubscriptionRef.get(status)),
          Effect.map((last): PlaylistSyncStatus => ({ ...last, state: "idle" })),
        );
        return yield* Effect.raceFirst(Deferred.await(result), closed);
      }),
    } satisfies PlaylistSyncManagerService;
  });
