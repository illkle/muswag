import { TestDatabase } from "@muswag/backend/testing";
import { songRow } from "@muswag/model";
import { ManagedRuntime } from "effect";
import { expect, it } from "vitest";
import { createQueueStorage } from "./db-queue-storage";
import { emptyQueueState } from "./state";

it("retries a failed save, skips identical saves and resets after clearing", async () => {
  const runtime = ManagedRuntime.make(TestDatabase());
  let attempts = 0;
  const storage = createQueueStorage((effect) => {
    if (++attempts === 1) return Promise.reject(new Error("write failed"));
    return runtime.runPromise(effect);
  });
  const queue = { ...emptyQueueState(), nowPlaying: { key: "now", track: songRow({ id: "song", title: "Song" }), origin: "user" as const } };
  try {
    await expect(storage.save(queue, 12)).rejects.toThrow("write failed");
    await storage.save(queue, 12);
    await storage.save(queue, 12);
    expect(attempts).toBe(2);
    expect(await storage.load()).toMatchObject({ nowPlaying: queue.nowPlaying, resumePositionSeconds: 12 });
    await storage.save(queue, 12);
    await storage.clear();
    await storage.save(queue, 12);
    expect(await storage.load()).toMatchObject({ nowPlaying: queue.nowPlaying, resumePositionSeconds: 12 });
  } finally {
    await runtime.dispose();
  }
});
