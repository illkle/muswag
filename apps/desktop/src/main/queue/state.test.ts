import { songRow } from "@muswag/model";
import { describe, expect, it } from "vitest";

import { emptyQueueState, queueStateAt, startTarget, type QueueManagerState } from "./state";
import { getQueueCanStart } from "#shared/queue-state";

const item = (key: string) => ({ key, track: songRow({ id: key, title: key }) });
const sourceItem = (key: string, offset: number) => ({ ...item(key), offset });
const ref = { type: "album" as const, albumId: "album" };

describe("queueStateAt", () => {
  const state: QueueManagerState = {
    nowPlaying: { ...item("b"), origin: "source" },
    userQueueTotal: 3,
    userQueue: [item("user:1"), item("user:2"), item("user:3")],
    source: {
      ref,
      window: { cursor: { type: "item", key: "b", offset: 1 }, previous: [sourceItem("a", 0)], current: sourceItem("b", 1), next: [sourceItem("c", 2), sourceItem("d", 3)], hasMore: true },
    },
  };

  it("moves on in the source past the whole user queue, and back in it past none", () => {
    expect(queueStateAt(state, "d")).toEqual({
      nowPlaying: { ...item("d"), origin: "source" },
      userQueueTotal: 0,
      userQueue: [],
      source: {
        ref,
        window: { cursor: { type: "item", key: "d", offset: 3 }, previous: [sourceItem("a", 0), sourceItem("b", 1), sourceItem("c", 2)], current: sourceItem("d", 3), next: [], hasMore: true },
      },
    });
    expect(queueStateAt(state, "a")).toMatchObject({
      nowPlaying: { key: "a", origin: "source" },
      userQueue: state.userQueue,
      source: { window: { cursor: { key: "a", offset: 0 }, previous: [], next: [{ key: "b" }, { key: "c" }, { key: "d" }] } },
    });
  });

  it("steps back from a queued track into the source it interrupted, keeping the rest of the queue", () => {
    const interrupted: QueueManagerState = { ...state, nowPlaying: { ...item("user:1"), origin: "user" }, userQueueTotal: 2, userQueue: state.userQueue.slice(1) };
    expect(queueStateAt(interrupted, "b")).toEqual({ ...state, userQueueTotal: 2, userQueue: [item("user:2"), item("user:3")] });
  });

  it("starts with the occurrence playing, or else with the next one", () => {
    expect(startTarget(state)?.key).toBe("b");
    expect(startTarget({ ...state, nowPlaying: null })?.key).toBe("user:1");
    expect(startTarget({ ...state, nowPlaying: null, userQueue: [] })?.key).toBe("c");
    expect(getQueueCanStart({ nowPlaying: null, userQueue: [item("user:1")], source: null })).toBe(true);
    expect(getQueueCanStart(emptyQueueState())).toBe(false);
  });

  it("stays on the occurrence playing, and knows no other key", () => {
    expect(queueStateAt(state, "b")).toEqual(state);
    expect(queueStateAt(state, "gone")).toBeUndefined();
    expect(queueStateAt(emptyQueueState(), "b")).toBeUndefined();
  });
});
