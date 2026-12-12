import type { ArtistID3, DiscTitle, ItemDate, ItemGenre } from "./api/subsonic-api-schema.js";

/** Contracts for library reads, independent of how main stores, indexes and plays the music. */
export interface LibrarySong {
  readonly id: string;
  readonly title: string;
  readonly album: string | null;
  readonly albumId: string | null;
  readonly artist: string | null;
  readonly artistId: string | null;
  readonly artists: ReadonlyArray<ArtistID3> | null;
  readonly displayArtist: string | null;
  readonly discNumber: number | null;
  readonly track: number | null;
  readonly duration: number | null;
  readonly year: number | null;
  readonly playCount: number | null;
  readonly played: string | null;
  readonly starred: string | null;
  readonly userRating: number | null;
  readonly averageRating: number | null;
}

export interface LibraryAlbum {
  readonly id: string;
  readonly name: string;
  readonly artist: string | null;
  readonly artistId: string | null;
  readonly artists: ReadonlyArray<ArtistID3> | null;
  readonly displayArtist: string | null;
  readonly coverArt: string | null;
  readonly discTitles: ReadonlyArray<DiscTitle> | null;
  readonly duration: number;
  readonly songCount: number;
  readonly genre: string | null;
  readonly genres: ReadonlyArray<ItemGenre> | null;
  readonly year: number | null;
  readonly originalReleaseDate: ItemDate | null;
  readonly releaseDate: ItemDate | null;
  readonly playCount: number | null;
  readonly played: string | null;
  readonly starred: string | null;
  readonly userRating: number | null;
}

export interface LibraryArtist {
  readonly id: string;
  readonly name: string;
  readonly coverArt: string | null;
  readonly albumCount: number | null;
  readonly starred: string | null;
}

/** The same allowlist selects SQL columns and strips full playback rows before IPC. */
export const LIBRARY_SONG_FIELDS = [
  "id",
  "title",
  "album",
  "albumId",
  "artist",
  "artistId",
  "artists",
  "displayArtist",
  "discNumber",
  "track",
  "duration",
  "year",
  "playCount",
  "played",
  "starred",
  "userRating",
  "averageRating",
] as const satisfies readonly (keyof LibrarySong)[];

export const LIBRARY_ALBUM_FIELDS = [
  "id",
  "name",
  "artist",
  "artistId",
  "artists",
  "displayArtist",
  "coverArt",
  "discTitles",
  "duration",
  "songCount",
  "genre",
  "genres",
  "year",
  "originalReleaseDate",
  "releaseDate",
  "playCount",
  "played",
  "starred",
  "userRating",
] as const satisfies readonly (keyof LibraryAlbum)[];

export const LIBRARY_ARTIST_FIELDS = ["id", "name", "coverArt", "albumCount", "starred"] as const satisfies readonly (keyof LibraryArtist)[];

function projection<K extends string>(keys: readonly K[]) {
  return <T extends Record<K, unknown>>(source: T): Pick<T, K> => {
    const view = {} as Pick<T, K>;
    for (const key of keys) view[key] = source[key];
    return view;
  };
}

export const projectSong = projection(LIBRARY_SONG_FIELDS);
export const projectAlbum = projection(LIBRARY_ALBUM_FIELDS);
export const projectArtist = projection(LIBRARY_ARTIST_FIELDS);
