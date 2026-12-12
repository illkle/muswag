import type { ManualEdit, ManualPlan, ManualMutation, QueueRepository } from "@muswag/backend";
import type { NowPlaying, PlaybackItem, QueueItemRow, QueueSourceRef, QueueStateRow, SourceCursor } from "@muswag/model";
import type { QueueManagerState } from "./state";
import { queueItemRows, queueStateFromRows, queueStateRow } from "./queue-rows";

export type StoredQueue = {
  nowPlaying: NowPlaying | null;
  userQueue: readonly PlaybackItem[];
  userQueueTotal: number;
  source: { ref: QueueSourceRef; cursor: SourceCursor } | null;
  resumePositionSeconds: number;
};

type ManualQueue = {
  ids(offset: number, limit: number, field: "key" | "song"): Promise<readonly string[]>;
  page(offset: number, limit: number): Promise<readonly PlaybackItem[]>;
  preview(edit: ManualEdit, total: number): Promise<ManualPlan | null>;
};

export interface QueueStorage extends ManualQueue {
  load(): Promise<StoredQueue | null>;
  save(state: QueueManagerState, resumePositionSeconds: number | null, manual?: ManualMutation): Promise<void>;
  clear(): Promise<void>;
}

export interface QueueTables extends ManualQueue {
  load(): Promise<{ state: QueueStateRow | null; items: readonly QueueItemRow[]; userQueueTotal: number; resumePositionSeconds: number }>;
  write(change: Parameters<typeof QueueRepository.writeQueue>[0]): Promise<unknown>;
  clear(): Promise<unknown>;
}

/** Diff only the bounded source and current occurrence. Manual operations are applied in the
 * same SQLite transaction. A position tick against the last committed snapshot skips both. */
export class DbQueueStorage implements QueueStorage {
  private snapshot: QueueManagerState | null = null;
  private items = new Map<string, string>();
  private state: QueueStateRow | null = null;
  private resumePositionSeconds = 0;
  private loaded = false;

  constructor(private readonly tables: QueueTables) {}

  ids(offset: number, limit: number, field: "key" | "song") {
    return this.tables.ids(offset, limit, field);
  }
  page(offset: number, limit: number) {
    return this.tables.page(offset, limit);
  }
  preview(edit: ManualEdit, total: number) {
    return this.tables.preview(edit, total);
  }

  async load(): Promise<StoredQueue | null> {
    const { state, items, userQueueTotal, resumePositionSeconds } = await this.tables.load();
    this.snapshot = null;
    this.items = new Map(items.filter((row) => row.list !== "user").map((row) => [row.key, JSON.stringify(row)]));
    this.state = state;
    this.resumePositionSeconds = resumePositionSeconds;
    this.loaded = true;
    if (!state) return null;
    const { nowPlaying, userQueue } = queueStateFromRows(state, items, userQueueTotal);
    return { nowPlaying, userQueue, userQueueTotal, source: state.source ? { ref: state.source.ref, cursor: state.source.cursor } : null, resumePositionSeconds };
  }

  async save(queue: QueueManagerState, resumePositionSeconds: number | null, manual?: ManualMutation): Promise<void> {
    if (!this.loaded) await this.load();
    const position = resumePositionSeconds === this.resumePositionSeconds ? null : resumePositionSeconds;
    try {
      if (queue === this.snapshot && !manual) {
        if (position === null) return;
        await this.tables.write({ upsert: [], remove: [], state: null, resumePositionSeconds: position });
      } else {
        const rows = queueItemRows(queue);
        const next = new Map(rows.map((row) => [row.key, JSON.stringify(row)]));
        const upsert = rows.filter((row) => this.items.get(row.key) !== next.get(row.key));
        const remove = [...this.items.keys()].filter((key) => !next.has(key));
        const state = queueStateRow(queue);
        const changed = JSON.stringify(state) !== JSON.stringify(this.state);
        if (manual || upsert.length || remove.length || changed || position !== null)
          await this.tables.write({ upsert, remove, state: changed ? state : null, resumePositionSeconds: position, ...(manual && { manual }) });
        this.snapshot = queue;
        this.items = next;
        this.state = state;
      }
      this.resumePositionSeconds = position ?? this.resumePositionSeconds;
    } catch (cause) {
      this.loaded = false;
      throw cause;
    }
  }

  async clear(): Promise<void> {
    this.snapshot = null;
    this.loaded = false;
    this.items.clear();
    await this.tables.clear();
  }
}
