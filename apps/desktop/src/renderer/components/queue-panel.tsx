import { QueueIcon } from "@phosphor-icons/react";
import { unshuffledSource, type QueueSourceRef } from "@muswag/model";
import { createStore, useSelector } from "@tanstack/react-store";
import { useCallback, useMemo, useState } from "react";

import { compactColumns } from "#/components/track-list/columns";
import { songDragOf, TrackList } from "#/components/track-list/track-list";
import { TrackMenuAddItems } from "#/components/track-list/track-menu";
import { NO_PAGE, occurrenceKey, pageFor, queueRows, type QueuePage } from "#/components/queue-panel-rows";
import type { QueueItemView } from "#shared/queue-state";
import { Button } from "#/components/ui/button";
import { ContextMenuItem, ContextMenuSeparator } from "#/components/ui/context-menu";
import { useMainRead } from "#/data/main-read";
import { LibraryActions } from "#/library/actions";
import { failureNotice } from "#/lib/notify";
import { useSongDrop, type SongDrag } from "#/lib/song-drag";
import { cn } from "#/lib/utils";
import { QueueActions, useQueueManagerState, useQueuePage } from "#/queue/queue";
import { TOP_HEIGHT } from "#/styles";

const STORAGE_KEY = "muswag-queue-panel-open";

/** Whether the panel is showing. A preference of this window rather than app state, so it stays in the renderer. */
const panelOpen = createStore(localStorage.getItem(STORAGE_KEY) === "true");

function togglePanel() {
  panelOpen.setState((open) => !open);
  localStorage.setItem(STORAGE_KEY, String(panelOpen.state));
}

/** What to call the album, playlist, artist or library the queue is playing through. */
function useSourceName(ref: QueueSourceRef | null): string | null {
  const named = ref !== null && ref.type !== "library" ? ref : null;
  const nameQuery = useMainRead({
    // A new shuffle of the source is called the same.
    queryKey: ["queue-source-name", named && unshuffledSource(named)],
    tables: ["albums", "artists", "playlists"],
    read: () => (named ? LibraryActions.sourceName(named) : Promise.resolve(null)),
  });

  if (ref?.type === "library") return "your library";
  return nameQuery.data ?? null;
}

/** What the queue is called in `SongDrag.rows`. */
const QUEUE_LIST = "queue";

/** A move uses occurrence keys, including duplicates. A drop from anywhere else copies the songs. */
function dropInQueue(drag: SongDrag, anchor: Promise<string | null> = Promise.resolve(null)) {
  const placed = anchor.then(async (beforeKey) => {
    if (drag.rows?.list === QUEUE_LIST) await QueueActions.moveQueued(await drag.rows.keys(), beforeKey);
    else await QueueActions.enqueue(await drag.songIds(), beforeKey);
  });
  void placed.catch(failureNotice("The songs could not be added to the queue."));
}

function useQueueItems() {
  const queue = useQueueManagerState();
  const sourceName = useSourceName(queue.source?.ref ?? null);
  const [page, setPage] = useState(NO_PAGE);
  const { data, isError, refetch } = useQueuePage(page.offset, page.limit);
  // Adjacent pages overlap. Keep those tracks on screen while the next page loads, but never across a reorder.
  const [last, setLast] = useState<{ page: QueuePage; entries: readonly QueueItemView[]; revision: number }>();
  if (page.limit > 0 && data && (last?.page !== page || last.revision !== queue.revision)) setLast({ page, entries: data, revision: queue.revision });
  const fallback = !data && page.limit > 0 && last?.revision === queue.revision ? last : undefined;
  const displayed = fallback?.page ?? page;
  const entries = fallback?.entries ?? data;
  const show = useCallback(
    (start: number, end: number) => {
      const next = pageFor(queue, start, end);
      setPage((current) => (current.offset === next.offset && current.limit === next.limit ? current : next));
    },
    [queue],
  );
  const items = useMemo(() => queueRows(queue, sourceName, displayed, entries, show), [queue, sourceName, displayed, entries, show]);
  return { ...items, isError, retry: () => void refetch() };
}

/** Shows or hides the queue panel. */
export function QueuePanelToggle() {
  const open = useSelector(panelOpen);
  // With the panel closed, songs dropped on its button go to the end of the queue.
  const drop = useSongDrop(dropInQueue, { disabled: open });

  return (
    <Button
      size="icon-sm"
      variant="ghost"
      onClick={togglePanel}
      aria-label={open ? "Hide queue" : "Show queue"}
      aria-expanded={open}
      title="Queue"
      className={cn(drop.over && "bg-muted ring-2 ring-brand ring-inset")}
      {...drop.props}
    >
      <QueueIcon weight={open ? "fill" : "regular"} className="size-4" />
    </Button>
  );
}

/** The playback queue as a column on the right of the window. */
export function QueuePanel() {
  const open = useSelector(panelOpen);
  return open ? <QueuePanelContent /> : null;
}

function QueuePanelContent() {
  const { rows, playingKey, queued, isError, retry } = useQueueItems();
  const emptyDrop = useSongDrop(dropInQueue);

  return (
    <aside aria-label="Queue" className="scrollbar-area relative h-(--main-height) w-72 shrink-0 animate-in border-l bg-sidebar text-sidebar-foreground duration-200 fade-in-0 slide-in-from-right-4">
      {/* Kept clear for the window controls, which sit over this corner on Windows. The list scrolls away under it. */}
      <div className="app-drag-region absolute top-0 z-10 h-(--top-height) w-full bg-sidebar [-webkit-mask-image:linear-gradient(to_bottom,black_0%,transparent_100%)]" />

      {isError ? (
        <div role="alert" className="absolute inset-x-2 top-(--top-height) z-10 flex items-center justify-between gap-2 rounded-lg border bg-sidebar p-2 text-xs">
          Could not load queued tracks.
          <Button size="sm" variant="outline" onClick={retry}>
            Retry
          </Button>
        </div>
      ) : null}
      {rows.count === 0 ? (
        <div {...emptyDrop.props} className={cn("h-full px-4 pt-(--top-height) text-xs text-sidebar-foreground/60", emptyDrop.over && "bg-muted/50 ring-2 ring-brand ring-inset")}>
          {emptyDrop.over ? "Drop to add to the queue." : "Nothing is playing."}
        </div>
      ) : (
        <TrackList
          rows={rows}
          columns={compactColumns}
          playingKey={playingKey}
          onActivate={(item) => void QueueActions.select(occurrenceKey(item.key)).catch(failureNotice("The track could not be played."))}
          // Rows the user queued move when they are dragged within the queue, as long as nothing else is dragged with them.
          dragOf={(selection) => {
            const moving = selection.movable;
            return { ...songDragOf(selection), ...(moving?.count === selection.count ? { rows: { list: QUEUE_LIST, keys: moving.keys } } : {}) };
          }}
          drop={{
            list: QUEUE_LIST,
            gapAt: (index, after) => Math.min(Math.max(after ? index + 1 : index, queued.start), queued.end),
            onDrop: (drag, gap) => dropInQueue(drag, queued.keyBefore(gap)),
          }}
          className="scrollbar-slim"
          topPadding={TOP_HEIGHT}
          bottomPadding={8}
          menu={(selection) => {
            const queued = selection.movable;

            return (
              <>
                <TrackMenuAddItems selection={selection} />
                <ContextMenuSeparator />
                <ContextMenuItem
                  disabled={!queued?.count}
                  onClick={() =>
                    void queued
                      ?.keys()
                      .then(QueueActions.removeQueued)
                      .catch(failureNotice(`The ${queued?.count === 1 ? "track" : "tracks"} could not be removed from the queue.`))
                  }
                >
                  Remove from queue
                </ContextMenuItem>
              </>
            );
          }}
        />
      )}
    </aside>
  );
}
