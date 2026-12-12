import type { PlaybackItem } from "@muswag/model";
import type { Media, Playback, PlayerSnapshot, Selection } from "#shared/commands/player";
import { InvalidCommand } from "../errors";
import { currentMedia, isHeldPaused, isSettled, withPositionAt } from "../model";
import { currentEntry, retainsCurrent, type Correlation } from "../queue";

type QueuePlan =
  | { action: "Stop" | "Hold" | "Mirror" }
  | { action: "Reject"; error: InvalidCommand }
  | { action: "Load"; snapshot: PlayerSnapshot; paused: boolean; start: Selection | null }
  | { action: "Seek"; media: Media; paused: boolean; position: number };

/** Hold edits while the engine is gone. Mirror edits in place when mpv still holds the current occurrence.
 * A new selection may reuse a settled track, or an unfinished load at exactly the requested position. */
export function planQueue(state: PlayerSnapshot, correlation: Correlation | null, next: readonly PlaybackItem[], selection: Selection | null, now: number): QueuePlan {
  if (!next.length) return { action: "Stop" };
  const held = currentMedia(state);
  if (!selection) {
    const retained = correlation ? retainsCurrent(correlation, next) : !held || next.some((item) => item.key === held.item.key);
    if (!retained) return { action: "Reject", error: new InvalidCommand({ operation: "queue", message: "Select a track when replacing the current occurrence." }) };
    return { action: correlation ? "Mirror" : "Hold" };
  }
  const item = next.find((item) => item.key === selection.key);
  if (!item) return { action: "Reject", error: new InvalidCommand({ operation: "queue", message: "The selected track is not in the queue." }) };
  const { playback } = state;
  const same = held?.item.key === item.key && correlation && currentEntry(correlation)?.key === item.key && retainsCurrent(correlation, next);
  const paused = !selection.play;
  if (same && isSettled(playback)) {
    return { action: "Seek", paused, media: { ...playback.media, item }, position: Math.min(selection.positionSeconds, playback.media.durationSeconds ?? Infinity) };
  }
  const opened = same && playback._tag === "Loading" && playback.media.positionSeconds === selection.positionSeconds ? playback.media : null;
  const media: Media = { item, positionSeconds: selection.positionSeconds, positionAt: now, durationSeconds: opened?.durationSeconds ?? null };
  return {
    action: "Load",
    paused,
    start: opened ? null : selection,
    snapshot: { ...state, error: held?.item.key === item.key ? state.error : null, playback: { _tag: "Loading", media, targetPaused: paused } },
  };
}

type TransportPlan =
  | { action: "Ignore" }
  | { action: "Reject"; error: InvalidCommand }
  | { action: "SetPaused"; paused: boolean; playback: Extract<Playback, { _tag: "Playing" | "Paused" | "Loading" }> }
  | { action: "Reload"; selection: Selection }
  | { action: "Seek"; position: number };

export type TransportCommand = { _tag: "Play" | "Pause" | "Restart" } | { _tag: "Seek"; seconds: number };

export function planTransport(state: PlayerSnapshot, command: TransportCommand): TransportPlan {
  const { playback } = state;
  const reject = (operation: string, message: string): TransportPlan => ({ action: "Reject", error: new InvalidCommand({ operation, message }) });
  if (command._tag === "Seek") {
    if (!isSettled(playback)) return reject("seek", "Wait until the track has loaded.");
    return { action: "Seek", position: Math.min(command.seconds, playback.media.durationSeconds ?? Infinity) };
  }
  const canPause = playback._tag === "Loading" || isSettled(playback);
  if (command._tag === "Pause" || (command._tag === "Play" && canPause)) {
    if (playback._tag === "Ended") return { action: "Ignore" };
    if (!canPause) return reject("pause", "Select a playable track first.");
    return { action: "SetPaused", paused: command._tag === "Pause", playback };
  }
  if (playback._tag === "Idle") return reject(command._tag === "Play" ? "play" : "restart", "Select a track first.");
  // Play resumes failures at their last position. Restart preserves the pause intent.
  return {
    action: "Reload",
    selection: {
      key: playback.media.item.key,
      positionSeconds: command._tag === "Restart" || playback._tag === "Ended" ? 0 : playback.media.positionSeconds,
      play: command._tag === "Play" || !isHeldPaused(playback),
    },
  };
}

/** Reopening the engine preserves a load's intended pause state. A failed track reopens paused. */
export function resumeSelection(state: PlayerSnapshot, now: number): Selection | null {
  const media = currentMedia(withPositionAt(state, now));
  if (!media) return null;
  const play = state.playback._tag === "Playing" || (state.playback._tag === "Loading" && !state.playback.targetPaused);
  return { key: media.item.key, positionSeconds: media.positionSeconds, play };
}
