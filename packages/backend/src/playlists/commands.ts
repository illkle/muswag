import {
  playlistAttempts,
  playlists,
  type CreatePlaylistInput,
  type PlaylistEntry,
  type PlaylistRecord,
  type PlaylistState,
  type PlaylistDetails,
  type PlaylistOperation,
  type PlaylistResolution,
} from "@muswag/model";
import { eq } from "drizzle-orm";
import { Context, Data, Effect, Layer, PubSub, Stream } from "effect";

import { applyOperation, changedDetails } from "./operations.js";
import { acknowledge, append, createDraft, readRecord } from "./outbox.js";
import { LibraryChanges } from "../db/changes.js";
import { Db } from "../db/database.js";

export class PlaylistError extends Data.TaggedError("PlaylistError")<{ readonly message: string }> {}

/** Local playlist edits, so the sync manager can push them. */
export class PlaylistEdits extends Context.Service<
  PlaylistEdits,
  {
    readonly notify: Effect.Effect<void>;
    readonly stream: Stream.Stream<void>;
  }
>()("@muswag/backend/PlaylistEdits") {
  static readonly layer = Layer.effect(
    this,
    Effect.gen(function* () {
      const pubsub = yield* PubSub.unbounded<void>();
      return { notify: PubSub.publish(pubsub, undefined).pipe(Effect.asVoid), stream: Stream.fromPubSub(pubsub) };
    }),
  );
}

const fail = (message: string) => new PlaylistError({ message });

/** Runs validation that throws `PlaylistError`, failing with it instead. */
const attempt = <A>(f: () => A) => Effect.try({ try: f, catch: (error) => (error instanceof PlaylistError ? error : fail(String(error))) });

type WritablePlaylist = PlaylistRecord & { local: PlaylistState };

function requireWritable(playlist: PlaylistRecord | undefined, playlistId: string): WritablePlaylist {
  if (!playlist?.local) throw fail(`Playlist not found: ${playlistId}`);
  if (playlist.local.readonly) throw fail(`Playlist is read-only: ${playlistId}`);
  return playlist as WritablePlaylist;
}

function requireName(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) throw fail("Playlist name cannot be empty");
  return trimmed;
}

function validateEntries(entries: PlaylistEntry[], ids: readonly string[], before: string | null = null) {
  const known = new Set(entries.map((entry) => entry.id));
  const requireId = (id: string) => {
    if (!known.has(id)) throw fail(`Playlist entry not found: ${id}`);
  };
  for (const id of ids) requireId(id);
  if (before !== null) requireId(before);
}

function entriesFor(ids: readonly string[]) {
  const batch = crypto.randomUUID();
  return ids.map((songId, index) => ({ id: `local:${batch}:${index}`, songId }));
}

/** Publish a local view and its replayable operation atomically, then wake the session's sync worker. */
export class PlaylistCommands extends Context.Service<PlaylistCommands>()("@muswag/backend/PlaylistCommands", {
  make: Effect.gen(function* () {
    const db = yield* Db;
    const edits = yield* PlaylistEdits;
    const { write } = yield* LibraryChanges;

    const change = (id: string, build: (state: PlaylistState) => PlaylistOperation | null) =>
      write(
        Effect.gen(function* () {
          const current = yield* readRecord(db, id);
          const { local, revision } = yield* attempt(() => requireWritable(current, id));
          const op = yield* attempt(() => build(local));
          if (!op) return null;
          const next = applyOperation(local, op);
          if (op.type === "move" && next?.entries.every((entry, index) => entry.id === local.entries[index]?.id)) return null;
          yield* db
            .update(playlists)
            .set({ local: next, revision: revision + 1 })
            .where(eq(playlists.id, id));
          yield* append(db, id, revision + 1, op);
          return op;
        }),
      ).pipe(Effect.tap((op) => (op ? edits.notify : Effect.void)));

    const updateDetails = (id: string, patch: Partial<PlaylistDetails>) =>
      attempt(() => (patch.name === undefined ? patch : { ...patch, name: requireName(patch.name) })).pipe(
        Effect.flatMap((values) =>
          change(id, (state) => {
            const changes = changedDetails(state, { ...state, ...values });
            return Object.keys(changes).length ? { type: "details", patch: changes } : null;
          }),
        ),
        Effect.asVoid,
      );

    const removeEntries = (id: string, ids: readonly string[]) =>
      change(id, (state) => {
        if (!ids.length) return null;
        validateEntries(state.entries, ids);
        return { type: "remove", ids: [...ids] };
      }).pipe(Effect.asVoid);

    return {
      create: (input: CreatePlaylistInput) =>
        attempt(() => requireName(input.name)).pipe(
          Effect.flatMap((name) => write(createDraft(db, { name, comment: input.comment ?? "", public: input.public ?? false, readonly: false, entries: entriesFor(input.songIds ?? []) }))),
          Effect.tap(() => edits.notify),
        ),
      updateDetails,
      rename: (id: string, name: string) => updateDetails(id, { name }),
      setComment: (id: string, comment: string) => updateDetails(id, { comment }),
      setVisibility: (id: string, isPublic: boolean) => updateDetails(id, { public: isPublic }),
      addEntries: (id: string, songIds: readonly string[], before: string | null = null) =>
        change(id, (state) => {
          if (before !== null) validateEntries(state.entries, [], before);
          return songIds.length ? { type: "insert", entries: entriesFor(songIds), before } : null;
        }).pipe(Effect.map((op) => (op?.type === "insert" ? op.entries : []))),
      removeEntries,
      removeEntry: (id: string, entryId: string) => removeEntries(id, [entryId]),
      moveEntries: (id: string, ids: readonly string[], before: string | null) =>
        change(id, (state) => {
          validateEntries(state.entries, ids, before);
          if (!ids.length) return null;
          const moving = new Set(ids);
          const at = state.entries.findIndex((entry) => entry.id === before);
          // A drop onto the selection goes before the next unselected occurrence.
          const anchor = at < 0 ? null : (state.entries.slice(at).find((entry) => !moving.has(entry.id))?.id ?? null);
          return { type: "move", ids: [...ids], before: anchor };
        }).pipe(Effect.asVoid),
      delete: (id: string) => change(id, () => ({ type: "delete" })).pipe(Effect.asVoid),

      /** A stale dialog cannot discard a newer edit. */
      resolve: (id: string, revision: number, choice: PlaylistResolution) =>
        write(
          Effect.gen(function* () {
            const record = yield* readRecord(db, id);
            const [sent] = yield* db.select().from(playlistAttempts).where(eq(playlistAttempts.playlistId, id));
            if (!sent?.issue || !record || revision !== record.revision) return yield* fail("The playlist changed. Review it again.");
            if (choice === "retry") {
              if (!sent.attempt.refused) return yield* fail("This request may already have reached the server.");
              const condition = eq(playlistAttempts.playlistId, id);
              if (sent.attempt.type === "create" && record.serverId !== null) {
                // Resume read-back of a successful create. Only its follow-up patch was refused.
                const { refused: _refused, ...attempt } = sent.attempt;
                yield* db.update(playlistAttempts).set({ attempt, issue: null }).where(condition);
              } else yield* db.delete(playlistAttempts).where(condition);
              return;
            }
            if (choice === "copy") {
              if (!record.local) return yield* fail("This playlist was deleted.");
              const { name, comment, entries } = record.local;
              yield* createDraft(db, { name: name + " (copy)", comment, public: false, readonly: false, entries });
            }
            yield* acknowledge(db, id, revision);
            if (record.serverId && record.base) yield* db.update(playlists).set({ local: record.base, base: null }).where(eq(playlists.id, id));
            else yield* db.delete(playlists).where(eq(playlists.id, id));
          }),
        ).pipe(Effect.tap(() => edits.notify)),
    };
  }),
}) {
  static readonly layer = Layer.effect(this, this.make);
}
