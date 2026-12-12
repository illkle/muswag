import {
  albumOccurrenceKey,
  albums,
  artistOccurrenceKey,
  libraryOccurrenceKey,
  playlistOccurrenceKey,
  playlists,
  songs,
  type LibrarySort,
  type QueueSourceRef,
  type SourceItem,
  type SourceShuffle,
  type Song,
} from "@muswag/model";
import { eq } from "drizzle-orm";
import { Effect } from "effect";

import type { Database } from "../db/database.js";
import { ownAlbum, creditedOnOthers } from "../library/credits.js";
import { albumSongOrder, artistAlbumOrder, beside, ordered, placeOf } from "../library/ordering.js";
import { inIds } from "../library/projections.js";
import { shuffleOrder, type SongIdList } from "./shuffle-order.js";

// A source is read as a whole in one transaction: where its cursor is and the occurrences around it
// come from the same contents, so they always agree.

type Reads = Pick<Database, "select" | "$count">;
const found = (index: number) => (index < 0 ? null : index);

/** `items` in the order of `shuffle`, which starts from the one `keyOf` says is its first; as they are without one. */
const arranged = <T>(items: ReadonlyArray<T>, shuffle: SourceShuffle | undefined, keyOf: (item: T) => string): ReadonlyArray<T> => {
  if (!shuffle) return items;
  const first = found(items.findIndex((item) => keyOf(item) === shuffle.first));
  const order = shuffleOrder(shuffle.seed, items.length, first);
  return items.map((_, position) => items[order.at(position)]!);
};

/** Albums and discographies are small enough to read as a whole. */
function trackList(rows: ReadonlyArray<Song>, shuffle: SourceShuffle | undefined, key: string | null, keyOf: (song: Song) => string) {
  const items = arranged(rows, shuffle, keyOf).map((track, offset): SourceItem => ({ key: keyOf(track), offset, track }));
  return {
    length: items.length,
    offset: found(items.findIndex((item) => item.key === key)),
    read: (start: number, end: number) => Effect.succeed(items.slice(start, end)),
  };
}

const openAlbum = (db: Reads, albumId: string, shuffle: SourceShuffle | undefined, key: string | null) =>
  db
    .select()
    .from(songs)
    .where(eq(songs.albumId, albumId))
    .orderBy(...albumSongOrder())
    .pipe(Effect.map((rows) => trackList(rows, shuffle, key, (song) => albumOccurrenceKey(albumId, song.id))));

/**
 * The songs of an artist's albums, album after album, then its songs on others' albums, which is how
 * the artists page lists them. A discography is small enough to read whole.
 */
const openArtist = (db: Reads, artistId: string, shuffle: SourceShuffle | undefined, key: string | null) =>
  Effect.forEach([ownAlbum(artistId), creditedOnOthers(artistId)], (where) =>
    db
      .select({ track: songs })
      .from(songs)
      .innerJoin(albums, eq(albums.id, songs.albumId))
      .where(where)
      .orderBy(...artistAlbumOrder(), ...albumSongOrder()),
  ).pipe(
    Effect.map((reads) =>
      trackList(
        reads.flat().map(({ track }) => track),
        shuffle,
        key,
        (song) => artistOccurrenceKey(artistId, song.id),
      ),
    ),
  );

/** A playlist's entries in order. An entry whose song the library does not have keeps its offset but is left out of what is read. */
const openPlaylist = (db: Reads, playlistId: string, shuffle: SourceShuffle | undefined, key: string | null) =>
  db
    .select({ local: playlists.local })
    .from(playlists)
    .where(eq(playlists.id, playlistId))
    .pipe(
      Effect.map(([record]) => {
        const entries = arranged(record?.local?.entries ?? [], shuffle, ({ id }) => playlistOccurrenceKey(playlistId, id));
        return {
          length: entries.length,
          offset: found(entries.findIndex(({ id }) => playlistOccurrenceKey(playlistId, id) === key)),
          read: (start: number, end: number) => {
            const slice = entries.slice(start, end);
            return db
              .select()
              .from(songs)
              .where(
                inIds(
                  songs.id,
                  slice.map(({ songId }) => songId),
                ),
              )
              .pipe(
                Effect.map((rows) => {
                  const byId = new Map(rows.map((song) => [song.id, song]));
                  return slice.flatMap((entry, index): SourceItem[] => {
                    const track = byId.get(entry.songId);
                    return track ? [{ key: playlistOccurrenceKey(playlistId, entry.id), offset: start + index, track }] : [];
                  });
                }),
              );
          },
        };
      }),
    );

/**
 * Every song of the library in one of its orders. The library is too large to load, so the database
 * does the ordering, and a song is found by counting those before it.
 */
const openLibrary = (db: Reads, sort: LibrarySort, key: string | null) =>
  Effect.gen(function* () {
    const prefix = libraryOccurrenceKey("");
    const place = key?.startsWith(prefix) ? yield* placeOf(db, sort, key.slice(prefix.length)) : undefined;
    return {
      length: yield* db.$count(songs),
      offset: place ? yield* db.$count(songs, beside(sort, "before", place)) : null,
      read: (start: number, end: number) =>
        db
          .select()
          .from(songs)
          .orderBy(...ordered(sort))
          .limit(end - start)
          .offset(start)
          .pipe(Effect.map((rows) => rows.map((track, index): SourceItem => ({ key: libraryOccurrenceKey(track.id), offset: start + index, track })))),
    };
  });

/**
 * Every song of the library in the order of `shuffle`, over the ids in `songIds`, which is what makes
 * it fast: a random order has no index, and `OFFSET` walks the one it uses for every song read.
 */
const openShuffledLibrary = (db: Reads, shuffle: SourceShuffle, songIds: SongIdList, key: string | null) => {
  const prefix = libraryOccurrenceKey("");
  const placeOfKey = (occurrence: string | null) => found(occurrence?.startsWith(prefix) ? songIds.indexOf(occurrence.slice(prefix.length)) : -1);
  const order = shuffleOrder(shuffle.seed, songIds.length, placeOfKey(shuffle.first));
  const place = placeOfKey(key);
  return Effect.succeed({
    length: songIds.length,
    offset: place === null ? null : order.indexOf(place),
    read: (start: number, end: number) => {
      const ids = Array.from({ length: Math.max(0, Math.min(end, songIds.length) - start) }, (_, index) => songIds.at(order.at(start + index)));
      return db
        .select()
        .from(songs)
        .where(inIds(songs.id, ids))
        .pipe(
          Effect.map((rows) => {
            const byId = new Map(rows.map((song) => [song.id, song]));
            // The ids can be behind the library by a moment: a song that has left it is left out, as a playlist's are.
            return ids.flatMap((id, index): SourceItem[] => {
              const track = byId.get(id);
              return track ? [{ key: libraryOccurrenceKey(id), offset: start + index, track }] : [];
            });
          }),
        );
    },
  });
};

export const openSource = (db: Reads, ref: QueueSourceRef, key: string | null, songIds: SongIdList | undefined) => {
  switch (ref.type) {
    case "album":
      return openAlbum(db, ref.albumId, ref.shuffle, key);
    case "artist":
      return openArtist(db, ref.artistId, ref.shuffle, key);
    case "playlist":
      return openPlaylist(db, ref.playlistId, ref.shuffle, key);
    case "library":
      if (!ref.shuffle) return openLibrary(db, ref.sort, key);
      return songIds ? openShuffledLibrary(db, ref.shuffle, songIds, key) : Effect.die(new Error("A shuffled library needs the ids of its songs."));
  }
};
