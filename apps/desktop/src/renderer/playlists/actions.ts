import { appCommand } from "#/data/app-command";
import { invalidateTables } from "#/data/main-read";
import type { CreatePlaylistInput, PlaylistDetails, PlaylistResolution, PlaylistEntry, PlaylistRecord } from "@muswag/model";

/**
 * Playlist edits run in main, which saves them locally and syncs them to the server. Each resolves
 * once the playlists have been read again, so the UI can read the change right away.
 */
const synced = async <T>(write: Promise<T>): Promise<T> => {
  const value = await write;
  await invalidateTables(["playlists"]);
  return value;
};

export const PlaylistActions = {
  create: (input: CreatePlaylistInput): Promise<PlaylistRecord> => synced(appCommand("playlists:create", input)),

  updateDetails: (id: string, patch: Partial<PlaylistDetails>) => synced(appCommand("playlists:updateDetails", id, patch)),
  resolve: (id: string, revision: number, choice: PlaylistResolution) => synced(appCommand("playlists:resolve", id, revision, choice)),

  addSongs: (playlistId: string, songIds: readonly string[], beforeEntryId: string | null = null): Promise<PlaylistEntry[]> =>
    synced(appCommand("playlists:addEntries", playlistId, [...songIds], beforeEntryId)),

  /** Removes entries as one edit. */
  removeEntries: (playlistId: string, entryIds: readonly string[]): Promise<void> => synced(appCommand("playlists:removeEntries", playlistId, [...entryIds])),

  /** Moves entries, in playlist order, before the entry `beforeEntryId`, or to the end. */
  moveEntries: (playlistId: string, entryIds: readonly string[], beforeEntryId: string | null): Promise<void> => synced(appCommand("playlists:moveEntries", playlistId, [...entryIds], beforeEntryId)),

  remove: (playlistId: string): Promise<void> => synced(appCommand("playlists:delete", playlistId)),

  syncNow: () => appCommand("playlists:sync"),
};
