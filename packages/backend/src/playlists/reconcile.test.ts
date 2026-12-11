import { describe, expect, it } from "vitest";

import { matchCreations, rebase, remoteState } from "./reconcile.js";
import { updateArgs } from "./planner.js";
import { replay, songIds } from "./operations.js";
import type { PlaylistEntry, PlaylistRecord, PlaylistState, RemotePlaylist } from "@muswag/model";

function entries(...songIds: string[]): PlaylistEntry[] {
  return songIds.map((songId, index) => ({ id: `entry-${index}`, songId }));
}

function state(overrides: Partial<PlaylistState> = {}): PlaylistState {
  return {
    name: "Mix",
    comment: "",
    public: false,
    readonly: false,
    entries: entries("song-a", "song-b"),
    ...overrides,
  };
}

function local(base: PlaylistState, current: PlaylistState = base): PlaylistRecord {
  return { id: "local-1", serverId: "server-1", base, local: current, revision: 0 };
}

function remote(overrides: Partial<RemotePlaylist> = {}): RemotePlaylist {
  return {
    id: "server-1",
    name: "Mix",
    comment: "",
    public: false,
    readonly: false,
    songIds: ["song-a", "song-b"],
    ...overrides,
  };
}

describe("playlist reconciliation", () => {
  it("only adopts a uniquely matching server id in both directions", () => {
    const draft = { playlistId: "one", revision: 0, issue: null, confirmed: false, attempt: { type: "create" as const, state: state(), knownIds: ["old"] } };
    const rows = [
      remote({ id: "old" }),
      remote({ id: "candidate" }),
      remote({ id: "guest", readonly: true }),
      remote({ id: "already-linked" }),
      remote({ id: "different", songIds: ["song-b", "song-a"] }),
    ];
    const remotes = new Map(rows.map((row) => [row.id, row]));
    const claimed = new Set(["already-linked"]);
    expect(matchCreations([draft], remotes, claimed).matches.get("one")).toBe("candidate");
    expect(matchCreations([draft, { ...draft, playlistId: "two" }], remotes, claimed).matches.size).toBe(0);
  });

  it("merges independent edits, preserves additions, and never resurrects a removed occurrence", () => {
    const base = state();
    const result = rebase(
      local(base),
      remote({ songIds: ["song-b", "other"], comment: "remote" }),
      [
        { playlistId: "local-1", revision: 1, operation: { type: "details", patch: { name: "mine" } } },
        { playlistId: "local-1", revision: 2, operation: { type: "move", ids: ["entry-0"], before: null } },
        { playlistId: "local-1", revision: 3, operation: { type: "insert", entries: [{ id: "extra", songId: "added" }], before: "entry-0" } },
      ],
      undefined,
    );
    expect(result).toMatchObject({ record: { local: { name: "mine", comment: "remote", entries: [{ id: "entry-1" }, { songId: "other" }, { songId: "added" }] } } });
  });

  it("keeps duplicate identities and replays only the edits after an acknowledged write", () => {
    const base = state();
    const sent = state({ entries: entries("song-a", "song-b", "song-a") });
    const result = rebase(
      local(base, sent),
      remote({ songIds: songIds(sent) }),
      [
        { playlistId: "local-1", revision: 1, operation: { type: "insert", entries: [sent.entries[2]!], before: null } },
        { playlistId: "local-1", revision: 2, operation: { type: "remove", ids: ["entry-0"] } },
      ],
      { playlistId: "local-1", revision: 1, attempt: { type: "update", state: sent }, confirmed: false, issue: null },
    );
    expect(result).toMatchObject({ through: 1, record: { base: sent, local: { entries: [sent.entries[1], sent.entries[2]] } } });
  });

  it("pauses on a divergent remote after an uncertain append", () => {
    const base = state();
    const intended = state({ entries: entries("song-a", "song-b", "song-c") });
    expect(
      rebase(local(base, intended), remote({ songIds: ["song-a", "song-b", "song-c", "other"] }), [], {
        playlistId: "local-1",
        revision: 1,
        attempt: { type: "update", state: intended },
        confirmed: false,
        issue: null,
      }),
    ).toMatch(/paused/);
  });

  it("keeps occurrence ids for repeated songs when the server reorders them", () => {
    const old = state({ entries: entries("a", "b", "a") });
    const updated = remoteState(remote({ songIds: ["a", "a", "b", "a"] }), old);
    expect(updated.entries.slice(0, 3)).toEqual([old.entries[0], old.entries[2], old.entries[1]]);
    expect(new Set(updated.entries.map((e) => e.id)).size).toBe(4);
  });

  it("produces the desired sequence for 1000 deterministic pairs with repeats, empty lists and reorders", () => {
    let seed = 1234;
    const random = (max: number) => {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      return Math.floor((seed / 2 ** 32) * max);
    };
    const list = () => Array.from({ length: random(20) }, () => String(random(5)));
    for (let i = 0; i < 1000; i++) {
      const before = list(),
        after = list();
      const target = state({ entries: entries(...after) });
      const args = updateArgs(remote({ songIds: before }), target);
      for (const index of args.songIndexToRemove ?? []) before.splice(index, 1);
      before.push(...(args.songIdToAdd ?? []));
      expect(before).toEqual(after);
    }
  });

  it("replays a draft from scratch without mutating its initial state", () => {
    const initial = state();
    expect(
      replay(null, [{ operation: { type: "create", state: initial } }, { operation: { type: "remove", ids: ["entry-0"] } }, { operation: { type: "details", patch: { name: "edited" } } }]),
    ).toMatchObject({ name: "edited", entries: [initial.entries[1]] });
    expect(initial).toEqual(state());
  });
});
