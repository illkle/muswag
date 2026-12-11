import type { PlaylistDetails, PlaylistEntry, PlaylistRecord, PlaylistState, RemotePlaylist } from "@muswag/model";
import type { AttemptRow, Edit } from "./outbox.js";
import { changedDetails, replay, sameArray, songIds } from "./operations.js";

/** Subsonic has no occurrence ids. Pair equal songs in order, never recycling a removed id for a new occurrence. */
export function remoteState(remote: RemotePlaylist, previous: PlaylistState | null): PlaylistState {
  const { id: _id, songIds: ids, ...details } = remote;
  if (previous && sameArray(ids, songIds(previous))) return { ...details, entries: previous.entries };
  const bySong = new Map<string, PlaylistEntry[]>();
  for (const entry of previous?.entries ?? []) {
    const group = bySong.get(entry.songId) ?? [];
    group.push(entry);
    bySong.set(entry.songId, group);
  }
  for (const group of bySong.values()) group.reverse();
  const batch = crypto.randomUUID();
  return { ...details, entries: ids.map((songId, index) => bySong.get(songId)?.pop() ?? { id: `remote:${batch}:${index}`, songId }) };
}

/** Only an unclaimed, newly listed, writable playlist with the exact ordered contents can be an echo. */
export function matchCreations(attempts: readonly AttemptRow[], remotes: ReadonlyMap<string, RemotePlaylist>, claimed: ReadonlySet<string>) {
  const matches = new Map<string, string>();
  const possible = new Set<string>();
  const ambiguous = new Set<string>();
  for (const { playlistId, attempt } of attempts) {
    if (attempt.type !== "create") continue;
    const known = new Set(attempt.knownIds);
    const ids = songIds(attempt.state);
    const candidates: string[] = [];
    for (const row of remotes.values()) {
      if (known.has(row.id) || claimed.has(row.id) || row.readonly || row.name !== attempt.state.name || !sameArray(row.songIds, ids)) continue;
      candidates.push(row.id);
      if (possible.has(row.id)) ambiguous.add(row.id);
      possible.add(row.id);
    }
    if (candidates.length === 1) matches.set(playlistId, candidates[0]!);
  }
  // Two interrupted drafts may have the same name and contents. Neither may claim the other's id.
  for (const [localId, serverId] of matches) if (ambiguous.has(serverId)) matches.delete(localId);
  return { matches, possible };
}

type Rebased = {
  record: PlaylistRecord;
  /** Operations through this revision are reflected in base, except any remaining metadata patch. */
  through: number;
  remaining: Partial<PlaylistDetails>;
};

export function rebase(record: PlaylistRecord, remote: RemotePlaylist, edits: readonly Edit[], sent: AttemptRow | undefined): Rebased | string {
  if (remote.readonly && (edits.length || sent)) return "This playlist became read-only on the server.";
  let previous = record.base;
  let through = -1;
  let remaining: Partial<PlaylistDetails> = {};
  if (sent) {
    const { attempt, confirmed } = sent;
    if (attempt.type === "delete") {
      if (confirmed) return "The server still lists this playlist after confirming its deletion.";
      if (previous && (!sameArray(songIds(previous), remote.songIds) || Object.keys(changedDetails(previous, remote)).length)) return "The playlist changed while deletion was pending.";
    } else {
      const intended = attempt.state;
      if (confirmed && (attempt.type === "create" || previous?.public !== intended.public) && remote.public !== intended.public)
        return "The server did not apply the requested visibility. Check who can see this playlist.";
      if (confirmed && (attempt.type === "create" || previous?.name !== intended.name) && remote.name !== intended.name)
        return "The server returned a different playlist name. Check the server version before continuing.";
      const expectedIds = songIds(intended);
      const writesEntries = attempt.type === "create" || !previous || !sameArray(songIds(previous), expectedIds);
      const landed = sameArray(remote.songIds, expectedIds);
      if (writesEntries && !landed && (confirmed || !previous || !sameArray(remote.songIds, songIds(previous)))) {
        return "The server returned a different track list after a write. Automatic changes are paused.";
      }
      if (!writesEntries || landed) {
        // Reuse the submitted occurrence ids for an echo. Newer edits may already refer to them.
        if (landed) previous = intended;
        through = sent.revision;
        if (!confirmed) {
          const patch = attempt.type === "create" ? { comment: intended.comment, public: intended.public } : changedDetails(record.base!, intended);
          remaining = changedDetails(remote, { ...remote, ...patch });
        }
      }
    }
  }
  const base = remoteState(remote, previous);
  const local = replay(
    { ...base, ...remaining },
    edits.filter((edit) => edit.revision > through),
  );
  return { record: { ...record, serverId: remote.id, base, local }, through, remaining };
}
