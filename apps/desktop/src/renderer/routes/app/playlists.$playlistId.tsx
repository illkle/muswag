import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { PencilSimpleIcon, PlayIcon, PlaylistIcon, TrashIcon, WarningIcon } from "@phosphor-icons/react";
import { useMemo, useState } from "react";

import { DETAIL_BOTTOM_PADDING, DETAIL_TOP_PADDING, DetailHeader } from "#/components/detail-header";
import { ShuffleButton } from "#/components/shuffle-button";
import { PageState } from "#/components/page-state";
import { PlaylistArt } from "#/components/playlist/playlist-art";
import { PlaylistEditDialog } from "#/components/playlist/playlist-edit-dialog";
import { PlaylistDeleteDialog } from "#/components/playlist/playlist-delete-dialog";
import { QueueActions, usePlayingKey } from "#/queue/queue";
import { PlaylistActions } from "#/playlists/actions";
import { totalDuration } from "#/playlists/rows";
import { usePlaylist } from "#/playlists/queries";
import { usePlaylistSongsRefresh } from "#/library/page-refresh";
import { libraryColumns } from "#/components/track-list/columns";
import { songDragOf, TrackList } from "#/components/track-list/track-list";
import { TrackMenuAddItems } from "#/components/track-list/track-menu";
import type { TrackListItem, TrackSelection } from "#/components/track-list/types";
import { Button } from "#/components/ui/button";
import { ContextMenuItem, ContextMenuSeparator } from "#/components/ui/context-menu";
import { formatDuration, formatMetaLine } from "#/lib/format";
import { failureNotice } from "#/lib/notify";
import { dragDetail, startSongDrag, type SongDrag } from "#/lib/song-drag";
import { cn } from "#/lib/utils";
import { songRow, playlistOccurrenceKey } from "@muswag/model";

export const Route = createFileRoute("/app/playlists/$playlistId")({
  component: RouteComponent,
});

function PlaylistScreen({ playlistId }: { playlistId: string }) {
  const navigate = useNavigate();
  const { record, state, rows, isLoading, isError } = usePlaylist(playlistId);
  usePlaylistSongsRefresh(record?.serverId ?? null);
  const playingKey = usePlayingKey((ref) => ref.type === "playlist" && ref.playlistId === playlistId);
  const [editOpen, setEditOpen] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  /** Deleting this playlist has been confirmed. The page is left once it is gone, and until then shows nothing rather than that it is missing. */
  const [leaving, setLeaving] = useState(false);

  const firstPlayableEntryId = useMemo(() => rows.find(({ song }) => song)?.entryId ?? null, [rows]);
  /** The first four albums the playlist draws on, for its artwork. */
  const artAlbumIds = useMemo(() => [...new Set(rows.flatMap(({ song }) => (song?.albumId ? [song.albumId] : [])))].slice(0, 4), [rows]);

  const items = useMemo(
    (): TrackListItem[] =>
      rows.map(({ entryId, songId, song }) => ({
        type: "track",
        key: playlistOccurrenceKey(playlistId, entryId),
        // Unavailable entries still need a row, so stand in a minimal song carrying the raw id.
        song: song ?? songRow({ id: songId, title: songId }),
        unavailable: !song,
      })),
    [playlistId, rows],
  );

  if (isLoading) return <PageState tone="quiet" title="Loading playlist…" />;
  if (isError) return <PageState tone="error" icon={<WarningIcon />} title="Playlist unavailable" description="The playlist could not be read from the local database." />;
  if (!state) return leaving ? null : <PageState icon={<PlaylistIcon />} title="Playlist not found" description="It may have been deleted on another device." />;

  const missingCount = rows.filter(({ song }) => !song).length;
  const canEdit = !state.readonly;
  const playlistMeta = formatMetaLine([
    `${rows.length} song${rows.length === 1 ? "" : "s"}`,
    formatDuration(totalDuration(rows)),
    state.readonly && state.owner ? `by ${state.owner}` : null,
    state.readonly ? "read-only" : null,
  ]);

  const playFrom = (key: string) => void QueueActions.playSource({ type: "playlist", playlistId }, key).catch(failureNotice("The playlist could not be played."));

  /** The entries of the selected rows, in playlist order. */
  const entryIdsOf = (selection: TrackSelection) => {
    const keys = new Set(selection.items.map(({ key }) => key));
    return rows.flatMap(({ entryId }) => (keys.has(playlistOccurrenceKey(playlistId, entryId)) ? [entryId] : []));
  };
  // What the playlist is called in `SongDrag.rows`: its own rows dropped back in it move.
  const list = `playlist:${playlistId}`;
  /** Puts dragged songs before the entry `beforeEntryId`, or at the end: the playlist's own entries move there, and anything else is added there. */
  const dropAt = (drag: SongDrag, beforeEntryId: string | null) => {
    const placed =
      drag.rows?.list === list
        ? drag.rows.keys().then((keys) => PlaylistActions.moveEntries(playlistId, keys, beforeEntryId))
        : drag.songIds().then((songIds) => PlaylistActions.addSongs(playlistId, songIds, beforeEntryId));
    void placed.catch(failureNotice("The songs could not be put in the playlist."));
  };

  const removeSelected = (selection: TrackSelection) => {
    const entryIds = entryIdsOf(selection);
    // The row may be far from the header and the menu is closed, so a failure is a notice.
    void PlaylistActions.removeEntries(playlistId, entryIds).catch(failureNotice(`The ${entryIds.length === 1 ? "song" : "songs"} could not be removed from the playlist.`));
  };

  return (
    <section className="flex h-full w-full flex-col">
      <div className="min-h-0 flex-1">
        <TrackList
          items={items}
          columns={libraryColumns}
          playingKey={playingKey}
          showHeader
          onActivate={(item) => {
            if (!item.unavailable) playFrom(item.key);
          }}
          {...(canEdit
            ? {
                dragOf: (selection: TrackSelection) => ({ ...songDragOf(selection), rows: { list, keys: async () => entryIdsOf(selection) } }),
                drop: {
                  list,
                  // Not into itself.
                  accepts: (drag: SongDrag) => drag.playlistId !== playlistId,
                  gapAt: (index: number, after: boolean) => (after ? index + 1 : index),
                  onDrop: (drag: SongDrag, gap: number) => dropAt(drag, rows[gap]?.entryId ?? null),
                },
              }
            : {})}
          menu={(selection) => (
            <>
              <TrackMenuAddItems selection={selection} />
              {canEdit ? (
                <>
                  <ContextMenuSeparator />
                  <ContextMenuItem variant="destructive" onClick={() => removeSelected(selection)}>
                    Remove from playlist
                  </ContextMenuItem>
                </>
              ) : null}
            </>
          )}
          scrollId={"playlist-" + playlistId}
          topPadding={DETAIL_TOP_PADDING}
          bottomPadding={DETAIL_BOTTOM_PADDING}
          topContent={
            <DetailHeader
              title={state.name}
              art={
                // Dragging the artwork drags the playlist as the sidebar does.
                <div
                  draggable={rows.length > 0}
                  className={cn(rows.length > 0 && "cursor-grab")}
                  onDragStart={(event) =>
                    startSongDrag(event, { label: state.name, detail: dragDetail.playlist(rows.length), playlistId, songIds: () => Promise.resolve(rows.map(({ songId }) => songId)) })
                  }
                >
                  <PlaylistArt albumIds={artAlbumIds} />
                </div>
              }
            >
              <p className="text-sm text-muted-foreground">{playlistMeta}</p>
              {state.comment ? <p className="line-clamp-2 text-sm text-muted-foreground">{state.comment}</p> : null}
              {rows.length === 0 ? <p className="text-sm text-muted-foreground">Add songs from any album or the songs list.</p> : null}
              {missingCount > 0 ? (
                <p className="text-xs text-muted-foreground">
                  {missingCount} {missingCount === 1 ? "song is" : "songs are"} not in your synced library and will be skipped.
                </p>
              ) : null}

              <div className="mt-2 flex items-center gap-1">
                <Button
                  className="h-10 w-32 gap-2 text-base"
                  disabled={!firstPlayableEntryId}
                  onClick={() => firstPlayableEntryId && playFrom(playlistOccurrenceKey(playlistId, firstPlayableEntryId))}
                >
                  <PlayIcon weight="fill" className="size-5" />
                  Play
                </Button>
                <ShuffleButton source={{ type: "playlist", playlistId }} disabled={!firstPlayableEntryId} />
                {canEdit ? (
                  <>
                    <Button variant="ghost" size="icon-sm" aria-label="Edit playlist" onClick={() => setEditOpen(true)}>
                      <PencilSimpleIcon />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      aria-label="Delete playlist"
                      className="text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
                      onClick={() => setDeleteOpen(true)}
                    >
                      <TrashIcon />
                    </Button>
                  </>
                ) : null}
              </div>
            </DetailHeader>
          }
        />
      </div>

      <PlaylistEditDialog playlistId={playlistId} details={state} open={editOpen} onOpenChange={setEditOpen} />

      <PlaylistDeleteDialog
        open={deleteOpen}
        onOpenChange={setDeleteOpen}
        playlistName={state.name}
        onConfirm={async () => {
          setLeaving(true);
          try {
            await PlaylistActions.remove(playlistId);
          } catch (error) {
            setLeaving(false);
            throw error;
          }
        }}
        // Replaces the page of the playlist, which going back would otherwise return to.
        onDeleted={() => void navigate({ to: "/app/albums", replace: true })}
      />
    </section>
  );
}

function RouteComponent() {
  const { playlistId } = Route.useParams();
  return <PlaylistScreen playlistId={playlistId} />;
}
