import { projectSong, type PlaybackItem, type SourceItem } from "@muswag/model";
import type { QueueItemView, QueueView } from "#shared/queue-state";
import type { QueueManagerState } from "./state";

export const itemView = ({ key, track }: PlaybackItem): QueueItemView => ({ key, track: projectSong(track) });
const sourceView = (item: SourceItem) => ({ ...itemView(item), offset: item.offset });

export function queueView({ nowPlaying, source, userQueue, userQueueTotal }: QueueManagerState, revision: number): QueueView {
  const window = source?.window;
  return {
    revision,
    userQueueTotal,
    nowPlaying: nowPlaying && { ...itemView(nowPlaying), origin: nowPlaying.origin },
    userQueue: userQueue.map(itemView),
    source:
      source && window
        ? {
            ref: source.ref,
            window: {
              cursor: window.cursor,
              hasMore: window.hasMore,
              previous: window.previous.map(sourceView),
              current: window.current && sourceView(window.current),
              next: window.next.map(sourceView),
            },
          }
        : null,
  };
}
