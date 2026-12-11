import type { PlaylistDetails, PlaylistEntry, PlaylistOperation, PlaylistState } from "@muswag/model";

/** Rebase by occurrence. Remote removals win. If the insertion anchor disappeared, append. */
function insert(entries: PlaylistEntry[], added: PlaylistEntry[], before: string | null) {
  const at = before === null ? -1 : entries.findIndex((entry) => entry.id === before);
  return at < 0 ? entries.concat(added) : entries.slice(0, at).concat(added, entries.slice(at));
}

export function applyOperation(state: PlaylistState | null, op: PlaylistOperation): PlaylistState | null {
  if (op.type === "create") return op.state;
  if (!state || op.type === "delete") return null;
  switch (op.type) {
    case "details":
      return { ...state, ...op.patch };
    case "insert":
      return { ...state, entries: insert(state.entries, op.entries, op.before) };
    case "remove": {
      const removed = new Set(op.ids);
      return { ...state, entries: state.entries.filter((entry) => !removed.has(entry.id)) };
    }
    case "move": {
      const moving = new Set(op.ids);
      const kept: PlaylistEntry[] = [];
      const moved: PlaylistEntry[] = [];
      for (const entry of state.entries) (moving.has(entry.id) ? moved : kept).push(entry);
      return { ...state, entries: insert(kept, moved, op.before) };
    }
  }
}

export function replay(base: PlaylistState | null, edits: readonly { operation: PlaylistOperation }[]) {
  return edits.reduce((state, edit) => applyOperation(state, edit.operation), base);
}

export function changedDetails(before: PlaylistDetails, after: PlaylistDetails): Partial<PlaylistDetails> {
  return {
    ...(before.name !== after.name && { name: after.name }),
    ...(before.comment !== after.comment && { comment: after.comment }),
    ...(before.public !== after.public && { public: after.public }),
  };
}

export const songIds = (state: PlaylistState) => state.entries.map((entry) => entry.songId);
export function sameArray<T>(a: readonly T[], b: readonly T[]) {
  return a.length === b.length && a.every((value, index) => value === b[index]);
}
