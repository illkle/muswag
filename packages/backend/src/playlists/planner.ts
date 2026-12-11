import type { PlaylistAttempt, PlaylistDetails, PlaylistRecord, PlaylistState, RemotePlaylist, UpdatePlaylistArgs } from "@muswag/model";
import { changedDetails, sameArray, songIds } from "./operations.js";

export function sameRemoteVersion(left: RemotePlaylist, right: RemotePlaylist): boolean {
  return (
    left.name === right.name &&
    left.comment === right.comment &&
    left.public === right.public &&
    left.readonly === right.readonly &&
    left.owner === right.owner &&
    left.changed === right.changed &&
    sameArray(left.songIds, right.songIds)
  );
}

/**
 * The indices of `previous` to remove to get `next`, highest first so that each removal leaves the
 * indices after it in place. Answers `null` when `next` is not `previous` with some songs left out.
 * Songs are matched from the start, so of a song that appears twice in a row the later copy is the one
 * removed.
 */
function removedSongIndices(previous: readonly string[], next: readonly string[]): number[] | null {
  if (next.length > previous.length) return null;
  const removed: number[] = [];
  let kept = 0;
  previous.forEach((songId, index) => {
    if (kept < next.length && songId === next[kept]) kept += 1;
    else removed.push(index);
  });
  return kept === next.length ? removed.reverse() : null;
}

/**
 * The entry changes that turn the server's `previous` songs into `next`. Subsonic removes songs by
 * their index in the list it has and appends added songs at the end, so a list that only grew at the
 * end or only lost songs is sent as just that. Anything else, such as a reorder, removes every song and
 * adds the whole new list back.
 */
function songListUpdate(previous: readonly string[], next: readonly string[]): Pick<UpdatePlaylistArgs, "songIdToAdd" | "songIndexToRemove"> {
  if (next.length > previous.length && sameArray(previous, next.slice(0, previous.length))) {
    return { songIdToAdd: next.slice(previous.length) };
  }
  const removed = removedSongIndices(previous, next);
  if (removed) return { songIndexToRemove: removed };
  return {
    songIndexToRemove: Array.from({ length: previous.length }, (_, index) => previous.length - index - 1),
    songIdToAdd: [...next],
  };
}

export type Plan = {
  id: string;
  revision: number;
  expected: RemotePlaylist | null;
  attempt: PlaylistAttempt;
};

export function updateArgs(remote: RemotePlaylist, state: PlaylistState): UpdatePlaylistArgs {
  const ids = songIds(state);
  return { playlistId: remote.id, ...changedDetails(remote, state), ...(!sameArray(remote.songIds, ids) && songListUpdate(remote.songIds, ids)) };
}

/** A create supplies only the name and songs. Send the remaining fields separately. */
export function creationDetails(created: { comment?: string | undefined; public?: boolean | undefined }, intended: PlaylistState): Partial<PlaylistDetails> {
  return {
    ...((created.comment ?? "") !== intended.comment && { comment: intended.comment }),
    ...(created.public !== intended.public && { public: intended.public }),
  };
}

export function plan(record: PlaylistRecord, expected: RemotePlaylist | null): Plan | null {
  const { id, revision, local } = record;
  if (!local) return expected ? { id, revision, expected, attempt: { type: "delete" } } : null;
  if (!expected) return { id, revision, expected, attempt: { type: "create", state: local, knownIds: [] } };
  if (Object.keys(changedDetails(expected, local)).length === 0 && sameArray(expected.songIds, songIds(local))) return null;
  return { id, revision, expected, attempt: { type: "update", state: local } };
}
