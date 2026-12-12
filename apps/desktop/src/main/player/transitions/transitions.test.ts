import { songRow } from "@muswag/model";
import { describe, expect, it } from "vitest";

import { initialSnapshot, type PlayerSnapshot } from "#shared/commands/player";
import { playerPositionRow, positionAt } from "#shared/state/player";
import { EngineError, InvalidCommand, PlaybackFailed } from "../errors";
import { withPosition } from "../model";
import type { MpvEvent } from "../mpv/protocol";
import type { SessionEvent } from "../mpv/session";
import { planQueue, planTransport, resumeSelection } from "./commands";
import { emptySession, loadTimeout, onSessionEvent, type EventState } from "./events";
import { endsPlayback, failed, reported } from "./failures";

const track = songRow({ id: "same", title: "Repeated song" });
const items = [
  { key: "first", track },
  { key: "second", track },
];
const correlation = { generation: 5, entries: items.map((item, index) => ({ ...item, entryId: index + 1, startSeconds: 0 })), currentId: 1 };
const media = { item: items[0]!, positionSeconds: 10, positionAt: 1_000, durationSeconds: 120 };
const playing: PlayerSnapshot = { ...initialSnapshot("epoch"), playback: { _tag: "Playing", buffering: false, media } };
const initial: EventState = { snapshot: playing, session: { ...emptySession, correlation, propertyFence: 7 }, retried: false };
const stamp = (event: MpvEvent, entryId: number | null = 1, generation = 5, sequence = 8): SessionEvent => ({ _tag: "SessionEvent", entryId, generation, sequence, event });
const pause: MpvEvent = { type: "property", name: "pause", data: true };
const error: MpvEvent = { type: "end-file", entryId: 1, reason: "error" };

describe("playback transitions", () => {
  it("discards a stale generation, a stale pause observation, and events about a previous occurrence", () => {
    for (const stale of [stamp({ type: "start-file", entryId: 2 }, 2, 4), stamp(pause, 1, 5, 7), stamp(pause, 2), stamp({ type: "end-file", entryId: 2, reason: "error" }, 2)]) {
      const step = onSessionEvent(initial, stale, 2_000);
      expect(step.action).toBe("None");
      expect(step.snapshot).toBe(initial.snapshot);
      expect(step.session).toBe(initial.session);
    }
    expect(onSessionEvent(initial, stamp(pause), 2_000).snapshot.playback._tag).toBe("Paused");
  });

  it("waits for the selected occurrence even when the previous file finishes loading", () => {
    const selected = { key: "second", play: false, positionSeconds: 13 };
    const plan = planQueue(playing, correlation, items, selected, 2_000);
    if (plan.action !== "Load") throw new Error("Expected to load the second occurrence");
    expect(plan.start).toEqual(selected);
    const loading: EventState = { ...initial, snapshot: plan.snapshot, session: { ...initial.session, awaiting: 2, correlation: { ...correlation, currentId: 2 } } };
    for (const stale of [stamp({ type: "file-loaded" }), stamp({ type: "file-loaded" }, 2), stamp({ type: "start-file", entryId: 1 })]) {
      expect(onSessionEvent(loading, stale, 3_000)).toMatchObject({ action: "None", session: { awaiting: 2 } });
    }
    const start = onSessionEvent(loading, stamp({ type: "start-file", entryId: 2 }, 2), 4_000);
    expect(start.action).toBe("StartLoad");
    expect(loadTimeout(start.snapshot, 3, 2)).toBeNull();
    expect(loadTimeout(start.snapshot, 3, 3)).toBeInstanceOf(PlaybackFailed);
    const loaded = onSessionEvent(start, stamp({ type: "file-loaded" }, 2), 5_000);
    expect(loaded).toMatchObject({ action: "ReadPosition", loaded: true, snapshot: { playback: { _tag: "Paused", media: { item: { key: "second" }, positionSeconds: 13 } } } });
    expect(loadTimeout(loaded.snapshot, 3, 3)).toBeNull();
  });

  it("retries at the last audible position and gives the next occurrence its own retry", () => {
    const retry = onSessionEvent(initial, stamp(error), 3_500);
    expect(retry).toMatchObject({ action: "Retry", retried: true, selection: { key: "first", positionSeconds: 12.5, play: true } });
    const duringRetry = { ...initial, retried: retry.retried };
    expect(onSessionEvent(duringRetry, stamp(error), 4_000).action).toBe("Fail");
    expect(onSessionEvent(duringRetry, stamp({ type: "end-file", entryId: 1, reason: "eof" }), 5_000).action).toBe("None");
    const advanced = onSessionEvent(duringRetry, stamp({ type: "start-file", entryId: 2 }, 2), 5_000);
    expect(advanced).toMatchObject({ action: "StartLoad", retried: false, snapshot: { playback: { media: { positionSeconds: 0, item: { key: "second" } } } } });
    const loaded = onSessionEvent(advanced, stamp({ type: "file-loaded" }, 2), 6_000);
    const end = onSessionEvent(loaded, stamp({ type: "end-file", entryId: 2, reason: "eof" }, 2), 8_000);
    expect(end.snapshot.playback._tag).toBe("Ended");
    expect(planTransport(end.snapshot, { _tag: "Play" })).toEqual({ action: "Reload", selection: { key: "second", play: true, positionSeconds: 0 } });
  });

  it("bounds seeks and preserves pause intent through engine replacement and restart", () => {
    expect(planTransport(playing, { _tag: "Seek", seconds: 321 })).toEqual({ action: "Seek", position: 120 });
    expect(planQueue(playing, correlation, items, { key: "first", play: false, positionSeconds: 321 }, 3_000)).toMatchObject({ action: "Seek", position: 120, paused: true });
    const paused: PlayerSnapshot = { ...playing, playback: { _tag: "Paused", media } };
    expect(planTransport(paused, { _tag: "Restart" })).toEqual({ action: "Reload", selection: { key: "first", play: false, positionSeconds: 0 } });
    expect(resumeSelection(paused, 30_000)).toEqual({ key: "first", positionSeconds: 10, play: false });
    expect(resumeSelection(playing, 30_000)).toEqual({ key: "first", positionSeconds: 39, play: true });
    const loading: PlayerSnapshot = { ...playing, playback: { _tag: "Loading", media, targetPaused: false } };
    expect(resumeSelection(loading, 30_000)).toEqual({ key: "first", positionSeconds: 10, play: true });
    expect(planTransport(loading, { _tag: "Seek", seconds: 1 }).action).toBe("Reject");
  });

  it("distinguishes refusals from failures that invalidate the session", () => {
    const error = new EngineError({ operation: "seek", reason: "rejected", uncertain: false });
    expect(endsPlayback(error, "Seek", false)).toBe(false);
    expect(endsPlayback(error, "ApplyQueue", true)).toBe(true);
    expect(endsPlayback(error, "engine", false)).toBe(true);
    expect(endsPlayback(new EngineError({ operation: "seek", reason: "timeout", uncertain: true }), "Seek", false)).toBe(true);
    const broken = failed(playing, error, 9_000);
    expect(broken).toMatchObject({ playback: { _tag: "Failed", reason: "player", media: { positionSeconds: 18 } }, error: { fix: "retry" } });
    expect(reported(broken, new InvalidCommand({ operation: "seek", message: "No track" })).error).toBe(broken.error);
    expect(planTransport(broken, { _tag: "Play" })).toEqual({ action: "Reload", selection: { key: "first", play: true, positionSeconds: 18 } });
  });

  it("tracks the audible clock through 10,000 seeded pause, stall and stale events", () => {
    let seed = 739;
    const random = (max: number) => {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      return Math.floor((seed / 2 ** 32) * max);
    };
    // Keep an independent sum of audible milliseconds, with no duration cap.
    let state: EventState = { ...initial, snapshot: { ...playing, playback: { _tag: "Playing", media: { ...media, durationSeconds: null }, buffering: false } } };
    let now = media.positionAt;
    let audibleMs = media.positionSeconds * 1000;
    const flags = { pause: false, seeking: false, "paused-for-cache": false };
    const names = ["pause", "seeking", "paused-for-cache"] as const;
    for (let i = 0; i < 10000; i++) {
      const delta = random(1000);
      if (!flags.pause && !flags.seeking && !flags["paused-for-cache"]) audibleMs += delta;
      now += delta;
      const name = names[random(names.length)]!;
      const data = random(2) === 1;
      const stale = random(4) === 0;
      const before = state.snapshot;
      const step = onSessionEvent(state, stamp({ type: "property", name, data }, 1, stale ? 4 : 5, i + 10), now);
      if (!stale) flags[name] = data;
      // Use the previous clock as mpv's fallback when a position read is unavailable.
      state = { session: step.session, retried: step.retried, snapshot: step.action === "ReadPosition" ? withPosition(step.snapshot, positionAt(playerPositionRow(before), now), now) : step.snapshot };
      const position = playerPositionRow(state.snapshot);
      expect(position.advancing).toBe(!flags.pause && !flags.seeking && !flags["paused-for-cache"]);
      expect(positionAt(position, now)).toBeCloseTo(audibleMs / 1000, 7);
    }
  });
});
