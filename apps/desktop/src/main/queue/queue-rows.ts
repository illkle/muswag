import type { QueueItemRow, QueueStateRow, SourceItem, SourceWindow } from "@muswag/model";
import { sourceWindowItems, emptyQueueState, windowAround, type QueueManagerState } from "./state";

/** The bounded source window. Manual entries are persisted separately by operation. The one playing gets a row of its own only when it is in neither list. */
export function queueItemRows(state: QueueManagerState): QueueItemRow[] {
  const rows = state.source ? sourceWindowItems(state.source.window).map((item): QueueItemRow => ({ key: item.key, list: "source", position: item.offset, track: item.track })) : [];
  const playing = state.nowPlaying;
  if (playing && !rows.some(({ key }) => key === playing.key)) rows.push({ key: playing.key, list: "now", position: 0, track: playing.track });
  return rows;
}

/** The single state row that stores `state`. */
export function queueStateRow(state: QueueManagerState): QueueStateRow {
  const source = state.source;
  return {
    id: 1,
    nowPlayingKey: state.nowPlaying?.key ?? null,
    nowPlayingOrigin: state.nowPlaying?.origin ?? null,
    source: source ? { ref: source.ref, cursor: source.window.cursor, hasMore: source.window.hasMore } : null,
  };
}

/** The queue that `state` and `items` store. */
export function queueStateFromRows(state: QueueStateRow | null | undefined, items: readonly QueueItemRow[], userQueueTotal: number): QueueManagerState {
  if (!state) return emptyQueueState();
  const ordered = [...items].sort((left, right) => left.position - right.position);
  const playing = state.nowPlayingKey === null ? undefined : items.find(({ key }) => key === state.nowPlayingKey);
  return {
    nowPlaying: playing && state.nowPlayingOrigin ? { key: playing.key, track: playing.track, origin: state.nowPlayingOrigin } : null,
    userQueueTotal,
    userQueue: ordered.filter(({ list }) => list === "user").map(({ key, track }) => ({ key, track })),
    source: state.source ? { ref: state.source.ref, window: windowFromRows(state.source, ordered) } : null,
  };
}

function windowFromRows(source: NonNullable<QueueStateRow["source"]>, ordered: readonly QueueItemRow[]): SourceWindow {
  const items = ordered.filter(({ list }) => list === "source").map(({ key, track, position }): SourceItem => ({ key, track, offset: position }));
  return windowAround(source.cursor, items, source.hasMore);
}
