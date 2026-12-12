import { describe, expect, it } from "@effect/vitest";
import { queueItems, queueState, songRow } from "@muswag/model";
import { Effect } from "effect";
import { LibraryChanges } from "../db/changes.js";
import { Db } from "../db/database.js";
import { TestDatabase } from "../test/index.js";
import { QueueRepository } from "./repository.js";

const track = songRow({ id: "a", title: "A" });
const ref = { type: "album", albumId: "album" } as const;

describe("QueueRepository queue storage", () => {
  it.effect("saves playback and position independently without announcing library changes", () =>
    Effect.gen(function* () {
      const announced: string[] = [];
      (yield* LibraryChanges).subscribe((changes) => announced.push(...changes.map(({ table }) => table)));
      const nowPlaying = { key: "now", track, origin: "user" } as const;
      const source = { ref, cursor: { type: "gap", offset: 2 } } as const;
      yield* QueueRepository.writeQueue({ state: { nowPlaying, source }, resumePositionSeconds: 12 });
      yield* QueueRepository.writeQueue({ state: null, resumePositionSeconds: 30.5 });
      expect(yield* QueueRepository.loadQueue).toEqual({ nowPlaying, source, userQueue: [], userQueueTotal: 0, resumePositionSeconds: 30.5 });

      yield* QueueRepository.writeQueue({ state: { nowPlaying: null, source }, resumePositionSeconds: null });
      expect(yield* QueueRepository.loadQueue).toMatchObject({ nowPlaying: null, source, resumePositionSeconds: 30.5 });
      expect(yield* (yield* Db).select().from(queueItems)).toEqual([]);
      yield* QueueRepository.clearQueue;
      expect(yield* QueueRepository.loadQueue).toBeNull();
      expect(announced).toEqual([]);
    }).pipe(Effect.provide(TestDatabase())),
  );

  it.effect("restores an older source window by key and keeps only the playing and manual tracks on save", () =>
    Effect.gen(function* () {
      const db = yield* Db;
      const source = { ref, cursor: { type: "item", offset: 1, key: "b" } } as const;
      const legacy = { ...source, hasMore: true };
      yield* db.insert(queueState).values({ id: 1, nowPlayingKey: "b", nowPlayingOrigin: "source", source: legacy });
      yield* db.insert(queueItems).values([
        { key: "a", position: 0, list: "source", track },
        { key: "b", position: 1, list: "source", track },
        { key: "queued", position: 100, list: "user", track },
      ]);
      const restored = yield* QueueRepository.loadQueue;
      expect(restored).toEqual({ nowPlaying: { key: "b", origin: "source", track }, source, userQueue: [{ key: "queued", track }], userQueueTotal: 1, resumePositionSeconds: 0 });
      yield* QueueRepository.writeQueue({ state: restored, resumePositionSeconds: null });
      expect(yield* db.select({ key: queueItems.key, list: queueItems.list }).from(queueItems).orderBy(queueItems.key)).toEqual([
        { key: "b", list: "now" },
        { key: "queued", list: "user" },
      ]);
      expect(yield* QueueRepository.loadQueue).toEqual(restored);
    }).pipe(Effect.provide(TestDatabase())),
  );
});
