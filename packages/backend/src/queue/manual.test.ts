import { expect, it } from "@effect/vitest";
import { queueItems, songRow } from "@muswag/model";
import { Effect } from "effect";
import { Db } from "../db/database.js";
import { apiSong, seed, TestDatabase } from "../test/index.js";
import { QueueRepository, QUEUE_AHEAD, type ManualMutation } from "./repository.js";

const commit = (manual: ManualMutation) => QueueRepository.writeQueue({ manual, upsert: [], remove: [], state: null, resumePositionSeconds: null });
const ranks = Db.use((db) => db.select({ key: queueItems.key, position: queueItems.position }).from(queueItems).orderBy(queueItems.position));

it.effect("redistributes exhausted gaps and moves a selection onto itself without changing duplicate identities", () =>
  Effect.gen(function* () {
    yield* seed({ songs: [apiSong("x", "album")] });
    const track = songRow({ id: "x", title: "Old snapshot" });
    const expected = Array.from({ length: 140 }, (_, i) => String(i));
    yield* QueueRepository.writeQueue({ upsert: expected.map((key, position) => ({ key, position, list: "user", track })), remove: [], state: null, resumePositionSeconds: null });
    for (let i = 0; i < 55; i++) {
      const plan = yield* QueueRepository.preview({ type: "insert", songIds: ["x", "missing", "x"], before: "0" }, expected.length);
      if (plan?.mutation.type !== "insert") throw new Error("Missing insert");
      const additions = plan.mutation.entries.map((row) => row.key);
      expect(additions).toHaveLength(2);
      expected.splice(expected.indexOf("0"), 0, ...additions);
      yield* commit(plan.mutation);
      expect(plan.head.map((row) => row.key)).toEqual(expected.slice(0, QUEUE_AHEAD));
    }
    const moving = yield* QueueRepository.preview({ type: "move", keys: ["139", "0", "0", "missing", "2"], before: "2" }, expected.length);
    expected.splice(expected.indexOf("0"), 3, "1", "0", "2", expected.pop()!);
    yield* commit(moving!.mutation);
    const ordered = yield* ranks;
    expect(ordered.map((row) => row.key)).toEqual(expected);
    expect(new Set(ordered.map((row) => row.position)).size).toBe(expected.length);
    expect((yield* QueueRepository.page(expected.indexOf("139"), 1))[0]?.track.title).toBe("Old snapshot");
    const next = yield* QueueRepository.preview({ type: "consume", key: expected[0]! }, expected.length);
    yield* commit(next!.mutation);
    expect(yield* ranks).toEqual(ordered.slice(1));
    expect(next!.head).toEqual(yield* QueueRepository.page(0, QUEUE_AHEAD));
  }).pipe(Effect.provide(TestDatabase())),
);

it.effect("leaves all batches and the resume position untouched when a bulk insert fails partway through", () =>
  Effect.gen(function* () {
    yield* seed({ songs: [apiSong("x", "album")] });
    const plan = yield* QueueRepository.preview({ type: "insert", before: null, songIds: Array<string>(405).fill("x") }, 0);
    if (plan?.mutation.type !== "insert") throw new Error("Missing insert");
    const entries = [...plan.mutation.entries, plan.mutation.entries[0]!];
    const result = yield* Effect.exit(QueueRepository.writeQueue({ manual: { ...plan.mutation, entries }, upsert: [], remove: [], state: null, resumePositionSeconds: 60 }));
    expect(result._tag).toBe("Failure");
    expect(yield* QueueRepository.loadQueue).toEqual({ items: [], state: null, userQueueTotal: 0, resumePositionSeconds: 0 });
  }).pipe(Effect.provide(TestDatabase())),
);
