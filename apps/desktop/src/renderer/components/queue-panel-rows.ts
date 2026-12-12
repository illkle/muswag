import type { QueueItemView, QueueView } from "#shared/queue-state";
import type { TrackItem, TrackRows, TrackSelection } from "#/components/track-list/types";
import { spansHave, spansSize, type Span } from "#/components/track-list/selection";
import { readQueueIds } from "#/queue/queue";

const PAGE_SIZE = 128;
const READ_LIMIT = 512;

const row = (section: string, entry: QueueItemView): TrackItem => ({ type: "track", key: `${section}:${entry.key}`, song: entry.track });
/** A section prefix keeps an occurrence in the source distinct from itself in another section. */
export const occurrenceKey = (key: string) => key.slice(key.indexOf(":") + 1);

export type QueuePage = { offset: number; limit: number };
export const NO_PAGE: QueuePage = { offset: 0, limit: 0 };

/** The first tracks already arrive with the queue. Read beyond them in pages, including some room to scroll. */
export function pageFor(queue: QueueView, start: number, end: number): QueuePage {
  const preceding = queue.nowPlaying ? 1 : 0;
  const from = Math.max(queue.userQueue.length, start - preceding);
  const to = Math.min(queue.userQueueTotal, end - preceding);
  if (from >= to) return NO_PAGE;
  const offset = Math.floor(from / PAGE_SIZE) * PAGE_SIZE;
  const limit = Math.min(queue.userQueueTotal - offset, READ_LIMIT, Math.max(2 * PAGE_SIZE, to - offset));
  return { offset, limit };
}

/** Only the visible manual page, playback head and source window are materialized. Positions count
 * tracks, but the drop indicator uses grid indices, including the headings. */
export function queueRows(queue: QueueView, sourceName: string | null, page: QueuePage, entries: readonly QueueItemView[] | undefined, show: TrackRows["show"]) {
  const before = queue.nowPlaying ? 1 : 0;
  const after = before + queue.userQueueTotal;
  const source = queue.source?.window.next ?? [];
  const count = after + source.length;
  const labels: Array<NonNullable<TrackRows["labels"]>[number]> = [];
  const held = new Map<number, TrackItem>();
  if (queue.nowPlaying) {
    labels.push({ before: 0, item: { type: "heading", key: "now", title: "Now playing" } });
    held.set(0, row("now", queue.nowPlaying));
  }
  if (queue.userQueueTotal) {
    labels.push({ before, item: { type: "heading", key: "user", title: "Next in queue" } });
    queue.userQueue.forEach((entry, index) => held.set(before + index, row("user", entry)));
    entries?.forEach((entry, index) => held.set(before + page.offset + index, row("user", entry)));
  }
  const start = before + labels.length;
  const end = start + queue.userQueueTotal;
  if (source.length) {
    const title = (sourceName ? `Next from ${sourceName}` : "Next up") + (queue.source?.ref.shuffle ? " · shuffled" : "");
    labels.push({ before: after, item: { type: "heading", key: "source", title } });
    source.forEach((entry, index) => held.set(after + index, row("source", entry)));
  }
  if (queue.source?.window.hasMore) labels.push({ before: count, item: { type: "note", key: "source-more", label: "More tracks load as playback continues." } });

  // Read only on activation of a menu or drop. Keep the revision captured by the gesture, so an
  // intervening reorder can never make an unseen position resolve to a different occurrence.
  async function resolve(spans: readonly Span[], field: "song" | "key") {
    const ids: string[] = [];
    for (const span of spans) {
      let position = span.start;
      while (position < span.end) {
        const loaded = held.get(position);
        if (loaded) {
          ids.push(field === "song" ? loaded.song.id : occurrenceKey(loaded.key));
          position++;
          continue;
        }
        const limit = Math.min(READ_LIMIT, span.end - position, after - position);
        if (limit <= 0 || position < before) throw new Error("The queue changed. Select the tracks again.");
        const batch = await readQueueIds(position - before, limit, queue.revision, field);
        if (batch.length !== limit) throw new Error("The queue changed. Select the tracks again.");
        ids.push(...batch);
        position += limit;
      }
    }
    return ids;
  }
  const songIds = (spans: readonly Span[]) => resolve(spans, "song");
  const selection = (spans: readonly Span[]): TrackSelection => {
    const manual = spans.flatMap((span) => {
      const start = Math.max(before, span.start);
      const end = Math.min(after, span.end);
      return start < end ? [{ start, end }] : [];
    });
    const items: TrackItem[] = [];
    for (const [position, item] of held) if (spansHave(spans, position)) items.push(item);
    return { items, count: spansSize(spans), songIds: () => songIds(spans), movable: { count: spansSize(manual), keys: () => resolve(manual, "key") } };
  };
  const rows: TrackRows = { count, labels, revision: queue.revision, at: (position) => held.get(position), show, songIds, selection };
  const keyBefore = async (gap: number) => {
    if (gap === end) return null;
    const position = before + gap - start;
    return (await resolve([{ start: position, end: position + 1 }], "key"))[0]!;
  };
  return { rows, playingKey: queue.nowPlaying ? held.get(0)!.key : null, queued: { start, end, keyBefore } };
}
