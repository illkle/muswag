import { clonePlaybackItem } from "@muswag/model";
import type { Media, PlayerSnapshot, Selection } from "#shared/commands/player";
import { PlaybackFailed } from "../errors";
import { currentMedia, isCurrentEvent, isFiniteNonNegative, isHeldPaused, isSettled, withDuration, withPositionAt } from "../model";
import type { SessionEvent } from "../mpv/session";
import type { Correlation } from "../queue";

/** Only data, scoped to this mpv generation. A fresh process has no active playlist or pending selection. */
export type SessionState = {
  readonly correlation: Correlation | null;
  /** Ignore events for the outgoing occurrence until the requested start-file arrives. */
  readonly awaiting: number | null;
  /** A pause confirmed by a command supersedes prior observations. */
  readonly propertyFence: number;
  readonly seeking: boolean;
  readonly pausedForCache: boolean;
};

export const emptySession: SessionState = { correlation: null, awaiting: null, propertyFence: 0, seeking: false, pausedForCache: false };

export function settled(state: PlayerSnapshot, session: SessionState, paused: boolean, media: Media): PlayerSnapshot {
  return { ...state, playback: paused ? { _tag: "Paused", media } : { _tag: "Playing", media, buffering: session.seeking || session.pausedForCache } };
}

export type EventState = {
  readonly snapshot: PlayerSnapshot;
  readonly session: SessionState;
  /** Carries across the replacement session opened by an automatic retry. */
  readonly retried: boolean;
};

/** A single action runs to completion in the player's mailbox before the next event.
 * ReadPosition completes the snapshot with the actual mpv position before publishing it. */
type Step = EventState &
  ({ action: "None" | "Publish" | "StartLoad" } | { action: "ReadPosition"; loaded: boolean } | { action: "Retry"; selection: Selection } | { action: "Fail"; failure: PlaybackFailed });

export function onSessionEvent(state: EventState, message: SessionEvent, now: number): Step {
  const { snapshot, session, retried } = state;
  const { playback } = snapshot;
  const { correlation } = session;
  const { event } = message;
  const ignore: Step = { ...state, action: "None" };
  if (!correlation || message.generation !== correlation.generation) return ignore;

  if (event.type === "start-file") {
    if (session.awaiting !== null && session.awaiting !== event.entryId) return ignore;
    const entry = correlation.entries.find((row) => row.entryId === event.entryId);
    if (!entry) return ignore;
    // An explicit selection carries a starting position. A natural advance starts at zero.
    const selected = playback._tag === "Loading" && playback.media.item.key === entry.key ? playback.media : null;
    const media: Media = { item: clonePlaybackItem(entry), positionSeconds: selected?.positionSeconds ?? 0, positionAt: now, durationSeconds: null };
    return {
      action: "StartLoad",
      session: { ...session, awaiting: null, correlation: { ...correlation, currentId: entry.entryId } },
      retried: retried && currentMedia(snapshot)?.item.key === entry.key,
      snapshot: { ...snapshot, playback: { _tag: "Loading", media, targetPaused: isHeldPaused(playback) } },
    };
  }

  // Stalls belong to the session, even between files. Only an edge in their combined
  // value changes the playing clock. An unavailable property clears its flag.
  if (event.type === "property" && (event.name === "seeking" || event.name === "paused-for-cache")) {
    const key = event.name === "seeking" ? "seeking" : "pausedForCache";
    const next = { ...session, [key]: event.data === true };
    if (playback._tag !== "Playing" || playback.buffering === (next.seeking || next.pausedForCache)) return { ...ignore, session: next };
    return { ...state, action: "ReadPosition", loaded: false, session: next, snapshot: settled(snapshot, next, false, playback.media) };
  }

  if (session.awaiting !== null || !isCurrentEvent(message, correlation.generation, correlation.currentId)) return ignore;
  switch (event.type) {
    case "file-loaded":
      if (playback._tag !== "Loading") return ignore;
      return { ...state, action: "ReadPosition", loaded: true, snapshot: settled({ ...snapshot, error: null }, session, playback.targetPaused, playback.media) };
    case "property":
      if (playback._tag === "Idle") return ignore;
      if (event.name === "duration" && isFiniteNonNegative(event.data)) return { ...state, action: "Publish", snapshot: withDuration(snapshot, event.data) };
      if (event.name === "pause" && message.sequence > session.propertyFence && typeof event.data === "boolean" && isSettled(playback) && event.data !== (playback._tag === "Paused")) {
        return { ...state, action: "ReadPosition", loaded: false, snapshot: settled(snapshot, session, event.data, playback.media) };
      }
      return ignore;
    case "end-file": {
      const media = currentMedia(withPositionAt(snapshot, now));
      // mpv advances on its own until it exhausts the mirrored window.
      if (event.reason === "eof" && media && correlation.entries.at(-1)?.entryId === event.entryId) {
        return { ...state, action: "Publish", snapshot: { ...snapshot, playback: { _tag: "Ended", media: { ...media, positionSeconds: media.durationSeconds ?? media.positionSeconds } } } };
      }
      if (event.reason !== "error") return ignore;
      if (!media || retried) return { ...state, action: "Fail", failure: new PlaybackFailed({ operation: "playback", message: "The track could not be played after retrying." }) };
      return {
        ...state,
        action: "Retry",
        retried: true,
        selection: { key: media.item.key, positionSeconds: media.positionSeconds, play: !isHeldPaused(playback) },
        snapshot: { ...snapshot, playback: { _tag: "Recovering", media } },
      };
    }
  }
}

export function loadTimeout(state: PlayerSnapshot, armedToken: number, receivedToken: number): PlaybackFailed | null {
  return receivedToken === armedToken && state.playback._tag === "Loading" ? new PlaybackFailed({ operation: "load", message: "The track did not finish loading." }) : null;
}
