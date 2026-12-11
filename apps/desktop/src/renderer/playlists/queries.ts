import { appCommand } from "#/data/app-command";
import { appState } from "#/data/app-state";
import { useMainRead } from "#/data/main-read";
import type { PlaylistRow } from "#/playlists/rows";
import { IDLE_PLAYLIST_SYNC, type LibrarySong, type PlaylistEntry, type PlaylistSyncStatus } from "@muswag/model";
import { useSelector } from "@tanstack/react-store";
import { useMemo } from "react";

export type { PlaylistSummary } from "@muswag/model";

const EMPTY_ENTRIES: readonly PlaylistEntry[] = [];
const NO_SONGS: ReadonlyArray<LibrarySong> = [];

export const readPlaylistSongIds = (id: string) => appCommand("playlists:songIds", id);
const tables = ["playlists", "playlist_attempts", "playlist_operations"] as const;

export const usePlaylistConflicts = () => useMainRead({ queryKey: ["playlist-conflicts"], tables, read: () => appCommand("playlists:conflicts") });

export function usePlaylists() {
  const query = useMainRead({ queryKey: ["playlists"], tables, read: () => appCommand("playlists:list") });
  const playlists = useMemo(() => [...(query.data ?? [])].sort((a, b) => a.name.localeCompare(b.name)), [query.data]);
  return { ...query, playlists };
}

export function usePlaylist(playlistId: string) {
  // The playlist with its songs, read again whenever either changes. An edit keeps what was read until the new read is in.
  const query = useMainRead({ queryKey: ["playlist", playlistId], tables: ["playlists", "songs"], read: () => appCommand("playlists:get", playlistId) });
  const record = query.data?.playlist ?? null;
  const songs = query.data?.songs ?? NO_SONGS;

  const state = record?.local ?? null;
  const entries = state?.entries ?? EMPTY_ENTRIES;

  const rows = useMemo((): PlaylistRow[] => {
    const byId = new Map(songs.map((song) => [song.id, song]));
    return entries.map(({ id, songId }) => ({ entryId: id, songId, song: byId.get(songId) ?? null }));
  }, [entries, songs]);

  return {
    record,
    state,
    rows,
    isLoading: query.isPending,
    isError: query.isError,
  };
}

/** The playlist sync main is running, whoever started it. */
export const usePlaylistSyncStatus = (): PlaylistSyncStatus => useSelector(appState.playlistSync, (status) => status ?? IDLE_PLAYLIST_SYNC);
