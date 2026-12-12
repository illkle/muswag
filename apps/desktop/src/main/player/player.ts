import { Cause, Clock, Context, Deferred, Effect, Exit, Fiber, FiberHandle, Layer, Queue, Redacted, Result, Scope, Stream, SubscriptionRef } from "effect";
import type { PlaybackItem } from "@muswag/model";
import { initialSnapshot, type MpvInstallMethod, type PlayerCommand, type PlayerCredentials, type PlayerSnapshot, type Selection } from "#shared/commands/player";
import { playerPositionRow, playerRow, positionAt } from "#shared/state/player";
import { AppState } from "../app-state";
import { Binaries } from "./binary/binaries";
import { BinaryUnavailable, CommandFailed, describeFailure, EngineError, InternalError, SettingsFailed, safeCause, safeFailure, type PlayerFailure } from "./errors";
import { currentMedia, isSettled, withoutError, withPosition } from "./model";
import { applyQueue } from "./queue";
import { planQueue, planTransport, resumeSelection, type TransportCommand } from "./transitions/commands";
import { emptySession, loadTimeout, onSessionEvent, settled, type SessionState } from "./transitions/events";
import { endsPlayback, failed, reported } from "./transitions/failures";
import { booleanProperty, command, numberProperty, type MpvCommand } from "./mpv/protocol";
import { MpvSession, type SessionEvent, type SessionHandle } from "./mpv/session";
import { defaultSettings, makeSettingsWriter, SettingsStore, type Settings } from "./settings";
import { resolveStreamUrls } from "./stream-source";

/**
 * A backstop for loads that never finish. mpv itself gives up on a connection that stops sending data, so
 * this must outlast slow but progressing loads: a large tag at the start of a long file (embedded cover
 * art, say) can take a minute to download from a slow server before the first audio frame.
 */
const LOAD_TIMEOUT = "2 minutes";
const QUEUE_TIMEOUT = "15 seconds";
/** How long `position` waits for mpv before answering with where the state says playback is. Quitting gives saving it two seconds. */
const POSITION_READ_TIMEOUT = "1 second";

/** Where the player is in the occurrence `key`. */
export type PlayerPosition = { readonly key: string; readonly positionSeconds: number };

export interface PlayerService {
  /** Runs `command` after those sent before it. What it fails with is also the `error` of the state. */
  readonly execute: (command: PlayerCommand) => Effect.Effect<void, CommandFailed>;
  readonly setCredentials: (credentials: PlayerCredentials | null) => Effect.Effect<void, CommandFailed>;
  /**
   * Where the player is in the occurrence it holds, read from mpv while the track is loaded. The state
   * says where the track was at a moment, which is all renderers need; this is where it is now.
   */
  readonly position: Effect.Effect<PlayerPosition | null>;
  readonly snapshot: Effect.Effect<PlayerSnapshot>;
  readonly changes: Stream.Stream<PlayerSnapshot>;
  readonly shutdown: Effect.Effect<void>;
}
export class Player extends Context.Service<Player, PlayerService>()("@muswag/player/Player") {}

/** What the worker runs, one at a time. Opening a terminal is not among them: see `openInstallTerminal`. */
type Operation = Exclude<PlayerCommand, { readonly _tag: "OpenInstallTerminal" }> | { readonly _tag: "Credentials"; readonly credentials: PlayerCredentials | null };
const sameCredentials = (a: PlayerCredentials | null, b: PlayerCredentials | null) =>
  a === b || (a !== null && b !== null && a.url === b.url && a.username === b.username && a.salt === b.salt && Redacted.value(a.token) === Redacted.value(b.token));

type Request = { readonly operation: Operation; readonly reply: Deferred.Deferred<void, CommandFailed> };
/** Everything the worker fiber processes, one at a time, in arrival order. Sessions write their events here directly. */
type Message =
  | { readonly _tag: "Request"; readonly request: Request }
  | SessionEvent
  | { readonly _tag: "ReadPosition"; readonly reply: Deferred.Deferred<PlayerPosition | null> }
  | { readonly _tag: "EngineFailed"; readonly error: EngineError; readonly generation: number }
  | { readonly _tag: "LoadTimeout"; readonly token: number }
  | { readonly _tag: "SettingsWriteFailed" };

/** A running mpv session and the state that is only meaningful while it lives. */
interface Engine {
  readonly session: SessionHandle;
  readonly scope: Scope.Closeable;
  view: SessionState;
}

/**
 * The player is an actor: commands, mpv events and timers are posted to one mailbox and handled
 * sequentially by a single worker fiber, which is the only writer of the state below. Nothing cuts a
 * step short, so Stop and logout wait for the one in flight: milliseconds as a rule, and at most the
 * timeout of what mpv or the binary check was asked.
 */
export const PlayerLive = Layer.effect(
  Player,
  Effect.gen(function* () {
    const sessions = yield* MpvSession;
    const binaries = yield* Binaries;
    const store = yield* SettingsStore;
    const appState = yield* AppState;
    const owner = yield* Effect.scope;

    // Unbounded: sessions offer their events without waiting, and one that could not be taken would be lost.
    const mailbox = yield* Queue.unbounded<Message>();
    const post = (message: Message) => Queue.offerUnsafe(mailbox, message);

    const initial = initialSnapshot(crypto.randomUUID());
    const published = yield* SubscriptionRef.make(initial);
    let state = initial;
    yield* Effect.annotateLogsScoped({ component: "player", epoch: initial.stamp.epoch });

    let settings: Settings = defaultSettings;
    const settingsWriter = yield* makeSettingsWriter(
      store,
      Effect.sync(() => {
        post({ _tag: "SettingsWriteFailed" });
      }),
    );
    let credentials: PlayerCredentials | null = null;
    /** The queue window mirrored into mpv. */
    let items: readonly PlaybackItem[] = [];
    /** Whether mpv's playlist is being changed: a failure then leaves it in a state nobody knows. */
    let applying = false;
    /** Whether the current occurrence was already reloaded once after a playback error. */
    let retried = false;
    let engine: Engine | null = null;
    const loadDeadline = yield* FiberHandle.make<void>();
    /** Identifies the armed load deadline, so a timeout that was already posted can be recognised as stale. */
    let loadToken = 0;

    /** Set once the player takes no more commands: it is shutting down, or its worker failed. */
    let closing = false;
    let shutdownStarted = false;
    // The caller tracks its reply until it settles, even if shutdown interrupts the worker mid-request.
    const replies = new Set<Deferred.Deferred<void, CommandFailed>>();
    const positionReplies = new Set<Deferred.Deferred<PlayerPosition | null>>();

    // ---- State publication ----

    /** Publishes `next` to renderers. */
    const showRenderers = (next: PlayerSnapshot) =>
      Effect.sync(() => {
        appState.set("player", playerRow(next));
        appState.set("playerPosition", playerPositionRow(next));
      }).pipe(
        // Renderers would miss this state, but playback itself must not stop over it.
        Effect.catchCause((cause) => Effect.logError("Publishing the player state failed", cause)),
      );
    yield* showRenderers(initial);

    const publish = (next: PlayerSnapshot) =>
      Effect.suspend(() => {
        state = { ...next, stamp: { ...state.stamp, revision: state.stamp.revision + 1 } };
        // Published first, so whoever reacts to the change finds renderers' view up to date.
        return showRenderers(state).pipe(Effect.andThen(SubscriptionRef.set(published, state)));
      });
    /** `next` with the current track at `positionSeconds` as of now. */
    const positioned = (next: PlayerSnapshot, positionSeconds: number) => Effect.map(Clock.currentTimeMillis, (now) => withPosition(next, positionSeconds, now));
    /** Ends playback of the current track over `failure`, which becomes the state's error. mpv is closed, so Play starts anew. */
    const failPlayback = Effect.fn("Player.failPlayback")(function* (failure: PlayerFailure | EngineError) {
      const next = failed(state, failure, yield* Clock.currentTimeMillis);
      yield* closeEngine();
      yield* publish(next);
    });
    const updateSettings = (patch: Partial<Settings>) =>
      Effect.suspend(() => {
        settings = { ...settings, ...patch };
        return settingsWriter.schedule(settings);
      });
    /** Keeps the volume or the mute for the sessions to come. Nothing but the player changes them in mpv, so what it was told is what mpv has. */
    const commitAudio = Effect.fn("Player.commitAudio")(function* (patch: Partial<Pick<Settings, "volumePercent" | "muted">>) {
      yield* updateSettings(patch);
      yield* publish({ ...state, volumePercent: settings.volumePercent, muted: settings.muted });
    });

    // ---- Engine lifecycle ----

    const clearLoadDeadline = Effect.suspend(() => {
      loadToken++;
      return FiberHandle.clear(loadDeadline);
    });
    /** Fails playback if the current occurrence does not finish loading in time. */
    const armLoadDeadline = Effect.suspend(() => {
      const token = ++loadToken;
      return FiberHandle.run(
        loadDeadline,
        Effect.sleep(LOAD_TIMEOUT).pipe(
          Effect.andThen(
            Effect.sync(() => {
              post({ _tag: "LoadTimeout", token });
            }),
          ),
        ),
      );
    });
    const closeEngine = Effect.fn("Player.closeEngine")(function* () {
      yield* clearLoadDeadline;
      const closed = engine;
      engine = null;
      if (closed) yield* Scope.close(closed.scope, Exit.void);
    });
    const ensureEngine = Effect.fn("Player.ensureEngine")(function* () {
      if (engine) return engine;
      const { binary } = state;
      if (binary._tag !== "Ready") return yield* new BinaryUnavailable({ operation: "playback", message: binary._tag === "Unavailable" ? binary.message : "mpv is still being checked." });
      const scope = yield* Scope.fork(owner, "sequential");
      const session = yield* sessions.open(binary.path, mailbox).pipe(
        Scope.provide(scope),
        Effect.onError(() => Scope.close(scope, Exit.void)),
      );
      // Forked into the engine scope, so closing the engine deliberately never reports a failure.
      yield* session.failure.pipe(
        Effect.catch((error) =>
          Effect.sync(() => {
            post({ _tag: "EngineFailed", error, generation: session.generation });
          }),
        ),
        Effect.forkIn(scope),
      );
      const opened: Engine = { session, scope, view: emptySession };
      engine = opened;
      yield* session.execute(command("set_property", "volume", settings.volumePercent));
      yield* session.execute(command("set_property", "mute", settings.muted));
      return opened;
    });
    /** Performs `write`, then reads back what mpv actually applied; earlier property observations become stale. */
    const writeAndConfirm = Effect.fn("Player.writeAndConfirm")(function* <A>(active: Engine, write: MpvCommand<void>, read: MpvCommand<A>): Effect.fn.Return<A, EngineError> {
      yield* active.session.execute(write);
      const value = yield* active.session.execute(read);
      active.view = { ...active.view, propertyFence: active.session.sequence() };
      return value;
    });
    /** Where mpv is in the current track. Before playback starts it may not say, and then it is where the state says. */
    const readPosition = (active: Engine) =>
      Effect.gen(function* () {
        const estimate = positionAt(playerPositionRow(state), yield* Clock.currentTimeMillis);
        return yield* active.session.execute(numberProperty("time-pos")).pipe(
          Effect.catchIf(
            (error) => !error.uncertain,
            () => Effect.succeed(estimate),
          ),
        );
      });
    const publishAtPosition = Effect.fn("Player.publishAtPosition")(function* (active: Engine, next: PlayerSnapshot) {
      const position = yield* readPosition(active);
      yield* publish(yield* positioned(next, position));
    });

    // ---- Queue and playback ----

    const stop = Effect.fn("Player.stop")(function* () {
      yield* closeEngine();
      items = [];
      retried = false;
      // With nothing to play, nothing that went wrong while playing is left to act on.
      yield* publish({ ...state, playback: { _tag: "Idle" }, error: null });
    });
    /** The mailbox owns each entire mirror operation, including the read-back and deadline. */
    const apply = Effect.fn("Player.apply")(function* (next: readonly PlaybackItem[], selection: Selection | null, explicitSelection = false) {
      const plan = planQueue(state, engine?.view.correlation ?? null, next, selection, yield* Clock.currentTimeMillis);
      if (plan.action === "Stop") return yield* stop();
      if (plan.action === "Reject") return yield* plan.error;
      if (explicitSelection) retried = false;
      items = next;
      if (plan.action === "Hold") return;
      if (plan.action === "Load") {
        // Hold the selection even when loading it fails.
        applying = true;
        yield* publish(plan.snapshot);
      }

      const urls = yield* resolveStreamUrls(credentials, next);
      applying = true;
      const active = yield* ensureEngine();
      if (plan.action === "Load") yield* active.session.execute(command("set_property", "pause", plan.paused));
      const start = plan.action === "Load" ? plan.start : null;
      const correlation = yield* applyQueue(active.session, active.view.correlation, next, start, urls).pipe(
        Effect.timeoutOrElse({ duration: QUEUE_TIMEOUT, orElse: () => Effect.fail(new EngineError({ reason: "timeout", operation: "queue", uncertain: true })) }),
      );
      active.view = { ...active.view, correlation, awaiting: start ? correlation.currentId : active.view.awaiting };
      applying = false;
      if (start) yield* armLoadDeadline;
      if (plan.action === "Seek") {
        const position = yield* writeAndConfirm(active, command("seek", plan.position, "absolute+exact"), numberProperty("time-pos"));
        const paused = yield* writeAndConfirm(active, command("set_property", "pause", plan.paused), booleanProperty("pause"));
        yield* publish(yield* positioned(settled(state, active.view, paused, plan.media), position));
      }
    });
    const transport = Effect.fn("Player.transport")(function* (input: TransportCommand) {
      const plan = planTransport(state, input);
      if (plan.action === "Reject") return yield* plan.error;
      if (plan.action === "Ignore") return;
      if (plan.action === "Reload") return yield* apply(items, plan.selection, true);

      const active = engine;
      if (!active) return yield* new EngineError({ operation: input._tag, reason: "closed", uncertain: true });
      if (plan.action === "Seek") {
        const position = yield* writeAndConfirm(active, command("seek", plan.position, "absolute+exact"), numberProperty("time-pos"));
        return yield* publish(yield* positioned(state, position));
      }
      const confirmed = yield* writeAndConfirm(active, command("set_property", "pause", plan.paused), booleanProperty("pause"));
      const { playback } = plan;
      if (playback._tag === "Loading") yield* publish({ ...state, playback: { ...playback, targetPaused: confirmed } });
      else yield* publishAtPosition(active, settled(state, active.view, confirmed, playback.media));
    });
    const setVolume = Effect.fn("Player.setVolume")(function* (percent: number) {
      if (engine) yield* engine.session.execute(command("set_property", "volume", percent));
      yield* commitAudio({ volumePercent: percent });
    });
    const setMuted = Effect.fn("Player.setMuted")(function* (muted: boolean) {
      if (engine) yield* engine.session.execute(command("set_property", "mute", muted));
      yield* commitAudio({ muted });
    });

    // ---- Configuration ----

    const refreshBinary = Effect.fn("Player.refreshBinary")(function* () {
      yield* publish({ ...state, binary: { _tag: "Checking" } });
      const binary = yield* binaries.resolve(settings.manualPath, settings.cachedPath);
      // An error that asked for mpv to be set up has been answered.
      yield* publish({ ...(binary._tag === "Ready" && state.error?.fix === "mpv" ? withoutError(state) : state), binary });
      yield* updateSettings({ cachedPath: binary._tag === "Ready" ? binary.path : null });
    });
    const setBinaryPath = Effect.fn("Player.setBinaryPath")(function* (path: string | null) {
      const next = { ...settings, manualPath: path, cachedPath: null };
      yield* settingsWriter.save(next).pipe(Effect.mapError(() => new SettingsFailed({ operation: "path", message: "Unable to save the mpv path." })));
      settings = next;
      const selection = resumeSelection(state, yield* Clock.currentTimeMillis);
      yield* closeEngine();
      yield* refreshBinary();
      if (selection) yield* apply(items, selection);
    });
    const changeCredentials = Effect.fn("Player.changeCredentials")(function* (next: PlayerCredentials | null) {
      if (sameCredentials(credentials, next)) return;
      const selection = resumeSelection(state, yield* Clock.currentTimeMillis);
      credentials = next;
      if (credentials && state.error?.fix === "login") yield* publish(withoutError(state));
      // Stream URLs embed credentials, so a session built with the old ones must not survive.
      yield* closeEngine();
      if (!credentials) yield* stop();
      else if (selection) yield* apply(items, selection);
    });

    const handleCommand = (operation: Operation) =>
      Effect.suspend((): Effect.Effect<void, PlayerFailure | EngineError> => {
        switch (operation._tag) {
          case "ApplyQueue":
            return apply(operation.items, operation.select, operation.select !== null);
          case "Stop":
            return stop();
          case "Credentials":
            return changeCredentials(operation.credentials);
          case "Play":
          case "Pause":
          case "Restart":
            return transport({ _tag: operation._tag });
          case "Seek":
            return transport(operation);
          case "SetVolume":
            return setVolume(operation.percent);
          case "SetMuted":
            return setMuted(operation.muted);
          case "RefreshBinary":
            return refreshBinary();
          case "SetBinaryPath":
            return setBinaryPath(operation.path);
          case "ClearBinaryPath":
            return setBinaryPath(null);
          case "DismissError":
            return publish(withoutError(state));
        }
      });

    // ---- mpv events ----

    const handleEvent = Effect.fn("Player.handleEvent")(function* (message: SessionEvent) {
      const active = engine;
      if (!active) return;
      const step = onSessionEvent({ snapshot: state, session: active.view, retried }, message, yield* Clock.currentTimeMillis);
      active.view = step.session;
      retried = step.retried;
      switch (step.action) {
        case "None":
          return;
        case "Publish":
          return yield* publish(step.snapshot);
        case "StartLoad":
          yield* publish(step.snapshot);
          return yield* armLoadDeadline;
        case "ReadPosition":
          if (step.loaded) yield* clearLoadDeadline;
          return yield* publishAtPosition(active, step.snapshot);
        case "Fail":
          return yield* failPlayback(step.failure);
        case "Retry":
          yield* publish(step.snapshot);
          yield* Effect.logWarning("Reloading failed media", { occurrenceKey: step.selection.key });
          yield* closeEngine();
          return yield* apply(items, step.selection);
      }
    });
    const heldPosition = Effect.fn("Player.heldPosition")(function* () {
      const media = currentMedia(state);
      if (!media) return null;
      // Anything but a loaded track stands still where the state has it.
      return { key: media.item.key, positionSeconds: engine && isSettled(state.playback) ? yield* readPosition(engine) : media.positionSeconds };
    });

    // ---- Failure reporting ----

    /** Makes a failure the state's error, for the user to see. */
    const report = Effect.fn("Player.report")(function* (error: PlayerFailure | EngineError, operation: string) {
      yield* Effect.logWarning("Player operation failed", safeFailure(error));
      const ends = endsPlayback(error, operation, applying);
      applying = false;
      yield* ends ? failPlayback(error) : publish(reported(state, error));
      if (error._tag === "EngineError" && error.reason === "spawn") {
        // The resolved binary no longer runs: forget it and search again. What the search says is what there is to fix.
        yield* updateSettings({ cachedPath: null });
        yield* refreshBinary();
        if (state.binary._tag === "Unavailable") yield* publish({ ...state, error: { message: state.binary.message, fix: "mpv" } });
      }
    });

    // ---- Worker ----

    const runRequest = Effect.fn("Player.command")(function* (operation: Operation): Effect.fn.Return<void, CommandFailed> {
      const tag = operation._tag;
      yield* Effect.annotateCurrentSpan({ command: tag });
      const exit = yield* handleCommand(operation).pipe(Effect.annotateLogs({ command: tag }), Effect.exit);
      if (Exit.isSuccess(exit)) return yield* Effect.logInfo("Player command completed").pipe(Effect.annotateLogs({ command: tag, revision: state.stamp.revision }));
      const failure = Cause.findError(exit.cause);
      if (Result.isSuccess(failure)) {
        yield* report(failure.success, tag);
        return yield* new CommandFailed({ message: describeFailure(failure.success).message });
      }
      yield* Effect.logError("Player defect", { operation: tag, cause: safeCause(exit.cause) });
      const defect = new InternalError({ operation: tag, message: "An unexpected player error occurred." });
      applying = false;
      yield* failPlayback(defect);
      return yield* new CommandFailed({ message: defect.message });
    });
    const handleMessage = (message: Message): Effect.Effect<void> => {
      switch (message._tag) {
        case "Request":
          return runRequest(message.request.operation).pipe(
            Effect.exit,
            Effect.flatMap((exit) => Deferred.done(message.request.reply, exit)),
          );
        case "SessionEvent":
          return handleEvent(message).pipe(Effect.catch((error) => report(error, "event")));
        case "ReadPosition":
          return heldPosition().pipe(
            // mpv going away is reported as such; the position is only not known.
            Effect.orElseSucceed(() => null),
            Effect.flatMap((position) => Deferred.succeed(message.reply, position)),
          );
        case "EngineFailed":
          return engine?.session.generation === message.generation ? report(message.error, "engine") : Effect.void;
        case "LoadTimeout": {
          const failure = loadTimeout(state, loadToken, message.token);
          return failure ? failPlayback(failure) : Effect.void;
        }
        case "SettingsWriteFailed":
          return publish({ ...state, error: { message: "Playback preferences could not be saved.", fix: null } });
      }
    };
    const failPendingReplies = (message: string) =>
      Effect.gen(function* () {
        for (const reply of replies) yield* Deferred.fail(reply, new CommandFailed({ message }));
        replies.clear();
        for (const reply of positionReplies) yield* Deferred.succeed(reply, null);
        positionReplies.clear();
      });

    const initialize = Effect.fn("Player.initialize")(function* () {
      settings = yield* store.load.pipe(
        Effect.catch(() => publish({ ...state, error: { message: "Stored preferences could not be read; defaults are in use.", fix: null } }).pipe(Effect.as(defaultSettings))),
      );
      yield* publish({ ...state, volumePercent: settings.volumePercent, muted: settings.muted });
      yield* refreshBinary();
    });
    const worker = yield* initialize().pipe(
      Effect.andThen(Effect.forever(Queue.take(mailbox).pipe(Effect.flatMap(handleMessage)))),
      Effect.catchCause((cause) =>
        Effect.gen(function* () {
          yield* Effect.logError("Player worker failed", { cause: safeCause(cause) });
          yield* failPlayback(new InternalError({ operation: "worker", message: "The player stopped unexpectedly. Restart the application." }));
          closing = true;
          yield* failPendingReplies("The player is unavailable.");
        }),
      ),
      Effect.forkScoped,
    );

    // ---- Public API ----

    /**
     * Opening a terminal changes nothing of the player's, so it does not wait behind playback, which it
     * could hold up for seconds, nor become the player's error: the one who asked is told what went wrong.
     */
    const openInstallTerminal = (method: MpvInstallMethod) => binaries.openTerminal(method).pipe(Effect.mapError((error) => new CommandFailed({ message: error.message })));
    const submit = Effect.fn("Player.submit")(function* (operation: Operation) {
      if (closing) return yield* new CommandFailed({ message: "The player is unavailable." });
      const reply = yield* Deferred.make<void, CommandFailed>();
      replies.add(reply);
      return yield* Queue.offer(mailbox, { _tag: "Request", request: { operation, reply } }).pipe(Effect.andThen(Deferred.await(reply)), Effect.ensuring(Effect.sync(() => replies.delete(reply))));
    });
    /** Where the state says the held track has got to, worked out from when it was last read. */
    const estimatedPosition = Effect.map(Clock.currentTimeMillis, (now): PlayerPosition | null => {
      const media = currentMedia(state);
      return media ? { key: media.item.key, positionSeconds: positionAt(playerPositionRow(state), now) } : null;
    });
    const position = Effect.gen(function* () {
      if (closing) return null;
      const reply = yield* Deferred.make<PlayerPosition | null>();
      positionReplies.add(reply);
      return yield* Queue.offer(mailbox, { _tag: "ReadPosition", reply }).pipe(Effect.andThen(Deferred.await(reply)), Effect.ensuring(Effect.sync(() => positionReplies.delete(reply))));
    }).pipe(
      // Quitting waits for it, so an mpv slow to answer, or work ahead of the read, does not hold it up:
      // the position the state gives stands in, which is off by no more than mpv has drifted from the clock.
      Effect.timeoutOrElse({ duration: POSITION_READ_TIMEOUT, orElse: () => estimatedPosition }),
    );
    const shutdown = Effect.gen(function* () {
      if (shutdownStarted) return;
      shutdownStarted = true;
      closing = true;
      yield* Fiber.interrupt(worker);
      yield* failPendingReplies("The player is shutting down.");
      yield* closeEngine();
      yield* settingsWriter.flush;
      yield* publish({ ...state, playback: { _tag: "Idle" } });
    }).pipe(Effect.withSpan("Player.shutdown"));
    yield* Effect.addFinalizer(() => shutdown);

    return {
      execute: (command) => (command._tag === "OpenInstallTerminal" ? openInstallTerminal(command.method) : submit(command)),
      setCredentials: (next) => submit({ _tag: "Credentials", credentials: next }),
      position,
      snapshot: SubscriptionRef.get(published),
      changes: SubscriptionRef.changes(published),
      shutdown,
    } satisfies PlayerService;
  }),
);
