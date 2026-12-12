import { queueItems as items, songs, type PlaybackItem } from "@muswag/model";
import { and, asc, desc, eq, gt, gte, inArray, lt, lte, sql } from "drizzle-orm";
import { Effect } from "effect";
import type { Database } from "../db/database.js";
import { inIds } from "../library/projections.js";
import { chunks, STATEMENT_ROWS } from "../db/upsert.js";

/** Only these upcoming manual occurrences need full tracks in main and mpv. */
export const QUEUE_AHEAD = 30;
const GAP = 1_048_576;
// Bulk operations can involve 100,000 rows. Let main service audio and IPC between batches.
const yieldToMain = Effect.promise(() => new Promise<void>((resolve) => setImmediate(resolve)));
const manual = eq(items.list, "user");
const order = asc(items.position);
const keysIn = (keys: readonly string[]) => inIds(items.key, keys);
// For edits by key, disqualify the list index with unary +. Otherwise SQLite can scan
// every occurrence in rank order, even to move or delete a single key near the end.
const byKey = sql`+${items.list} = 'user'`;

type Reads = Pick<Database, "select" | "$count">;
type Writer = Reads & Pick<Database, "insert" | "delete" | "run">;
type Placement = { before: string | null };
export type ManualEdit =
  | { type: "insert"; songIds: readonly string[]; before: string | null }
  | { type: "move"; keys: readonly string[]; before: string | null }
  | { type: "remove"; keys: readonly string[] }
  | { type: "consume"; key: string };
type Addition = { key: string; songId: string };
export type ManualMutation =
  | ({ type: "insert"; entries: readonly Addition[] } & Placement)
  | ({ type: "move"; keys: readonly string[] } & Placement)
  | { type: "remove"; keys: readonly string[] }
  | { type: "consume"; position: number }
  | { type: "clear" };

export type ManualPlan = {
  head: readonly PlaybackItem[];
  total: number;
  mutation: ManualMutation;
  selected?: PlaybackItem;
};

const playback = ({ key, track }: PlaybackItem): PlaybackItem => ({ key, track });
export const manualPage = (db: Reads, offset: number, limit: number) => db.select({ key: items.key, track: items.track }).from(items).where(manual).orderBy(order).limit(limit).offset(offset);
/** Dragging or removing a selection only needs the IDs, including those outside the viewport. */
export const manualIds = (db: Reads, offset: number, limit: number, field: "key" | "song") =>
  db
    .select({ id: field === "key" ? items.key : sql<string>`json_extract(${items.track}, '$.id')` })
    .from(items)
    .where(manual)
    .orderBy(order)
    .limit(limit)
    .offset(offset)
    .pipe(Effect.map((rows) => rows.map((row) => row.id)));

const rank = (db: Reads, key: string) =>
  db
    .select({ position: items.position })
    .from(items)
    .where(and(manual, eq(items.key, key)))
    .pipe(Effect.map(([row]) => row?.position));

function tracksFor(db: Reads, entries: readonly Addition[]) {
  return Effect.gen(function* () {
    if (!entries.length) return [];
    const rows = yield* db
      .select()
      .from(songs)
      .where(inArray(songs.id, [...new Set(entries.map((entry) => entry.songId))]));
    const byId = new Map(rows.map((row) => [row.id, row]));
    return entries.map(({ key, songId }): PlaybackItem => {
      const track = byId.get(songId);
      if (!track) throw new Error("A queued song left the library. Retry the edit.");
      return { key, track };
    });
  });
}

/** Read the proposed head before touching mpv. Only the queue manager writes this list, serially.
 * No transaction or database lock is held while the engine accepts or refuses the change. */
export function previewManual(db: Reads, edit: ManualEdit, total: number) {
  return Effect.gen(function* (): Effect.fn.Return<ManualPlan | null, Effect.Error<ReturnType<typeof manualPage>>> {
    if (edit.type === "consume") {
      const [row] = yield* db
        .select()
        .from(items)
        .where(and(manual, eq(items.key, edit.key)));
      if (!row) return null;
      const through = and(manual, lte(items.position, row.position));
      const consumed = yield* db.$count(items, through);
      const head = yield* db
        .select({ key: items.key, track: items.track })
        .from(items)
        .where(and(manual, gt(items.position, row.position)))
        .orderBy(order)
        .limit(QUEUE_AHEAD);
      return { selected: playback(row), head, total: total - consumed, mutation: { type: "consume", position: row.position } };
    }
    const before = edit.type === "remove" ? null : edit.before;
    const anchor = before === null ? undefined : yield* rank(db, before);
    const excluded = edit.type === "insert" ? undefined : sql`NOT (${keysIn(edit.keys)})`;
    const kept = yield* db.select().from(items).where(and(manual, excluded)).orderBy(order).limit(QUEUE_AHEAD);
    const index = anchor === undefined ? -1 : kept.findIndex((row) => row.position >= anchor);
    const at = index < 0 ? kept.length : index;
    const head = kept.map(playback);
    if (edit.type === "insert") {
      const present = yield* db.select({ id: songs.id }).from(songs).where(inIds(songs.id, edit.songIds));
      const ids = new Set(present.map((row) => row.id));
      const batch = crypto.randomUUID();
      const entries = edit.songIds.filter((id) => ids.has(id)).map((songId, i) => ({ key: `user:${batch}:${i}`, songId }));
      if (!entries.length) return null;
      head.splice(at, 0, ...(yield* tracksFor(db, entries.slice(0, QUEUE_AHEAD - at))));
      return { head: head.slice(0, QUEUE_AHEAD), total: total + entries.length, mutation: { type: "insert", before, entries } };
    }
    const matched = and(byKey, keysIn(edit.keys));
    if (edit.type === "remove") {
      const removed = yield* db.$count(items, matched);
      return removed ? { head, total: total - removed, mutation: edit } : null;
    }
    const moving = yield* db.select({ key: items.key }).from(items).where(matched).orderBy(order);
    if (!moving.length) return null;
    const keys = moving.map((row) => row.key);
    if (at < QUEUE_AHEAD) {
      const first = yield* db
        .select()
        .from(items)
        .where(keysIn(keys.slice(0, QUEUE_AHEAD - at)))
        .orderBy(order);
      head.splice(at, 0, ...first.map(playback));
    }
    return { head: head.slice(0, QUEUE_AHEAD), total, mutation: { type: "move", keys, before } };
  });
}

type Rank = { key: string; position: number };
/** Space out new rows. When a gap fills, redistribute a growing neighborhood to the right.
 * Removing the head never changes any surviving rank. */
function placement(db: Reads, mutation: Extract<ManualMutation, { type: "insert" | "move" }>) {
  return Effect.gen(function* () {
    const count = mutation.type === "insert" ? mutation.entries.length : mutation.keys.length;
    const anchor = mutation.before === null ? undefined : yield* rank(db, mutation.before);
    const kept = and(manual, mutation.type === "move" ? sql`NOT (${keysIn(mutation.keys)})` : undefined);
    const [left] = yield* db
      .select({ position: items.position })
      .from(items)
      .where(and(kept, anchor === undefined ? undefined : lt(items.position, anchor)))
      .orderBy(desc(items.position))
      .limit(1);
    const start = left?.position ?? 0;
    for (let size = 1; ; size = Math.max(64, size * 2)) {
      const right: Rank[] =
        anchor === undefined
          ? []
          : yield* db
              .select({ key: items.key, position: items.position })
              .from(items)
              .where(and(kept, gte(items.position, anchor)))
              .orderBy(order)
              .limit(size);
      const boundary = right.length === size ? right.pop() : undefined;
      const step = boundary ? Math.floor((boundary.position - start) / (count + right.length + 1)) : GAP;
      if (step < 1) continue;
      const at = (index: number) => start + (index + 1) * step;
      if (!Number.isSafeInteger(at(count + right.length))) throw new Error("Queue ordering capacity exceeded.");
      return { at, shift: right.map(({ key }, i) => ({ key, position: at(count + i) })) };
    }
  });
}

export function applyManual(db: Writer, mutation: ManualMutation) {
  return Effect.gen(function* () {
    switch (mutation.type) {
      case "clear":
        yield* db.delete(items).where(manual);
        return;
      case "consume":
        yield* db.delete(items).where(and(manual, lte(items.position, mutation.position)));
        return;
      case "remove":
        yield* db.delete(items).where(and(byKey, keysIn(mutation.keys)));
        return;
    }
    const { at, shift } = yield* placement(db, mutation);
    if (mutation.type === "move") {
      mutation.keys.forEach((key, i) => shift.push({ key, position: at(i) }));
    } else {
      let i = 0;
      for (const entries of chunks(mutation.entries, STATEMENT_ROWS)) {
        if (i > 0 && i % (10 * STATEMENT_ROWS) === 0) yield* yieldToMain;
        const tracks = yield* tracksFor(db, entries);
        yield* db.insert(items).values(tracks.map(({ key, track }) => ({ key, track, list: "user" as const, position: at(i++) })));
      }
    }
    for (const [index, batch] of chunks(shift, STATEMENT_ROWS).entries()) {
      if (index > 0 && index % 10 === 0) yield* yieldToMain;
      yield* db.run(sql`UPDATE queue_items SET position=json_extract(m.value,'$.position')
        FROM json_each(${JSON.stringify(batch)}) AS m
        WHERE queue_items.key=json_extract(m.value,'$.key') AND +queue_items.list='user'`);
    }
  });
}
