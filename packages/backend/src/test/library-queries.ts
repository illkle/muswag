import { LIBRARY_ORDERS, librarySortParts, toSongRow, type LibrarySort, type QueueSourceRef, type SourceWindow } from "@muswag/model";
import { Effect } from "effect";

import { PlaybackSources } from "../playback/sources.js";
import { apiSong } from "./index.js";

export const SIZE = { behind: 10, ahead: 30 };
export const windowAt = (ref: QueueSourceRef, key: string, size = SIZE) => PlaybackSources.sourceWindow(ref, { key, offset: null }, size).pipe(Effect.map((window) => window!));
export const idsOf = (items: SourceWindow["next"]) => items.map(({ track }) => track.id);
export const numberedId = (index: number) => String(index).padStart(2, "0");
export const SORTS: ReadonlyArray<LibrarySort> = ["title", "artist", "album", "title-desc", "artist-desc", "album-desc"];

/** A library whose orders all differ: artists and albums with case and accents, shared names, songs without disc or track numbers. */
export const LIBRARY = Array.from({ length: 25 }, (_, index) =>
  apiSong(`id-${numberedId(index)}`, `album-${index % 4}`, {
    title: ["Intro", "été", "Zebra", "apple", "Outro"][index % 5]!,
    artist: ["Beta", "alpha", "Älpha", "gamma"][index % 4 === 3 ? 3 : index % 3]!,
    album: ["One", "two", "One", "Ünder"][index % 4]!,
    ...(index % 6 !== 0 && { track: index % 5 }),
    ...(index % 7 !== 0 && { discNumber: 1 + (index % 2) }),
  }),
);
/** The ids of `LIBRARY` in an order, sorted here by the keys `toSongRow` makes, compared as JavaScript strings. */
export const libraryOrder = (sort: LibrarySort) => {
  const { by, descending } = librarySortParts(sort);
  const ids = LIBRARY.map(toSongRow)
    .sort((left, right) => {
      for (const column of LIBRARY_ORDERS[by]) {
        if (left[column] < right[column]) return -1;
        if (left[column] > right[column]) return 1;
      }
      return 0;
    })
    .map(({ id }) => id);
  return descending ? ids.reverse() : ids;
};
