import { describe, expect, it } from "@effect/vitest";
import { songRow } from "@muswag/model";
import { Effect } from "effect";
import { LibraryChanges } from "../db/changes.js";
import { TestDatabase } from "../test/index.js";
import { QueueRepository } from "./repository.js";

const layer = TestDatabase();
describe("QueueRepository queue storage", () => {
  it.effect("stores the queue and where it resumes, which announces nothing", () =>
    Effect.gen(function* () {
      const announced: string[] = [];
      (yield* LibraryChanges).subscribe((changes) => announced.push(...changes.map(({ table }) => table)));
      const track = songRow({ id: "a", title: "A" });

      yield* QueueRepository.writeQueue({
        upsert: [{ key: "now", list: "now", position: 0, track }],
        remove: [],
        state: { id: 1, nowPlayingKey: "now", nowPlayingOrigin: "user", source: null },
        resumePositionSeconds: 12,
      });
      expect(yield* QueueRepository.loadQueue).toMatchObject({ state: { nowPlayingKey: "now" }, items: [{ key: "now" }], resumePositionSeconds: 12 });

      yield* QueueRepository.writeQueue({ upsert: [], remove: [], state: null, resumePositionSeconds: 30.5 });
      expect((yield* QueueRepository.loadQueue).resumePositionSeconds).toBe(30.5);

      // A change of the queue alone leaves the position where it was.
      yield* QueueRepository.writeQueue({ upsert: [{ key: "next", list: "user", position: 0, track }], remove: [], state: null, resumePositionSeconds: null });
      const stored = yield* QueueRepository.loadQueue;
      expect([stored.items.map(({ key }) => key).sort(), stored.resumePositionSeconds]).toEqual([["next", "now"], 30.5]);

      yield* QueueRepository.clearQueue;
      expect(yield* QueueRepository.loadQueue).toEqual({ state: null, items: [], userQueueTotal: 0, resumePositionSeconds: 0 });
      expect(announced).toEqual([]);
    }).pipe(Effect.provide(layer)),
  );
});
