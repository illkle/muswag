import { describe, expect, it } from "@effect/vitest";
import { artistOccurrenceKey } from "@muswag/model";
import { Effect } from "effect";

import { apiAlbum, apiSong, seed, TestDatabase } from "../test/index.js";
import { windowAt, idsOf } from "../test/library-queries.js";
import { ArtistQueries } from "./artists.js";

const layer = TestDatabase();

describe("ArtistQueries", () => {
  it.effect("finds the artists with an album of their own, once each, by name with numbers by their value, and the rest apart", () =>
    Effect.gen(function* () {
      yield* seed({
        albums: [apiAlbum("one", { artistId: "a" }), apiAlbum("two", { artistId: "a" }), apiAlbum("three", { artistId: "b" }), apiAlbum("four", { artistId: "c" }), apiAlbum("various")],
        artists: [
          { id: "a", name: "band 10" },
          { id: "b", name: "Band 9" },
          { id: "c", name: "Ärzte" },
          { id: "credited", name: "Credited only" },
          { id: "another", name: "another credit" },
        ],
      });

      const listed = yield* ArtistQueries.artistIndex();
      expect(listed.withAlbums.map(({ id }) => id)).toEqual(["c", "b", "a"]);
      expect(listed.withAlbums[0]).not.toHaveProperty("coverArtPath");
      expect(listed.featured.map(({ id }) => id)).toEqual(["another", "credited"]);
    }).pipe(Effect.provide(layer)),
  );

  it.effect("reads an artist's albums newest first and their songs in the order the artist plays in", () =>
    Effect.gen(function* () {
      yield* seed({
        albums: [
          apiAlbum("old", { artistId: "artist", year: 1990 }),
          apiAlbum("undated", { artistId: "artist" }),
          apiAlbum("new", { artistId: "artist", year: 2020 }),
          apiAlbum("theirs", { artistId: "else" }),
        ],
        artists: [{ id: "artist", name: "Artist" }],
        songs: [apiSong("old-1", "old", { track: 1 }), apiSong("new-2", "new", { track: 2 }), apiSong("undated-1", "undated"), apiSong("new-1", "new", { track: 1 }), apiSong("else-1", "theirs")],
      });

      const discography = yield* ArtistQueries.discography("artist");
      expect(discography.albums.map(({ id }) => id)).toEqual(["new", "old", "undated"]);
      expect(discography.songs.map(({ id }) => id)).toEqual(["new-1", "new-2", "old-1", "undated-1"]);
      expect(discography.appearsOn).toEqual([]);
      // What playback goes through is the same order.
      const window = yield* windowAt({ type: "artist", artistId: "artist" }, artistOccurrenceKey("artist", "new-1"));
      expect(idsOf(window.next)).toEqual(["new-2", "old-1", "undated-1"]);

      const artist = yield* ArtistQueries.artist("artist");
      expect(artist.artist).toMatchObject({ id: "artist", name: "Artist" });
      expect(artist.albums.map(({ id }) => id)).toEqual(["new", "old", "undated"]);
      expect((yield* ArtistQueries.artist("credited")).artist).toBeNull();
    }).pipe(Effect.provide(layer)),
  );
});

describe("ArtistQueries.discography of an artist on others' albums", () => {
  it.effect("lists the others' albums after its own with only the songs that credit it, and plays through them in that order", () =>
    Effect.gen(function* () {
      const guest = { id: "guest", name: "The Guest" };
      const host = { id: "host", name: "Host" };
      yield* seed({
        albums: [apiAlbum("own", { artistId: "guest" }), apiAlbum("old", { artistId: "host", year: 1990 }), apiAlbum("new", { artistId: "host", year: 2020 })],
        songs: [
          apiSong("own-1", "own", { artists: [guest] }),
          apiSong("old-2", "old", { track: 2, artists: [host, guest] }),
          apiSong("old-1", "old", { track: 1, artists: [host] }),
          apiSong("new-1", "new", { artists: [guest] }),
        ],
      });

      const discography = yield* ArtistQueries.discography("guest");
      expect(discography.songs.map(({ id }) => id)).toEqual(["own-1"]);
      expect(discography.appearsOn.map(({ id }) => id)).toEqual(["new-1", "old-2"]);
      const window = yield* windowAt({ type: "artist", artistId: "guest" }, artistOccurrenceKey("guest", "own-1"));
      expect(idsOf(window.next)).toEqual(["new-1", "old-2"]);
    }).pipe(Effect.provide(layer)),
  );
});

describe("ArtistQueries of an album with several main artists", () => {
  it.effect("counts the album as the own of every artist it names, and not of those only featured on it", () =>
    Effect.gen(function* () {
      const first = { id: "first", name: "First" };
      const second = { id: "second", name: "Toxi$" };
      // A part of a main artist's name, which is not that name.
      const guest = { id: "guest", name: "Toxi" };
      yield* seed({
        albums: [apiAlbum("shared", { artistId: "first", artist: "First • Toxi$", displayArtist: "First • Toxi$", artists: [first, second, guest] })],
        artists: [first, second, guest],
        songs: [apiSong("shared-1", "shared", { track: 1, artists: [first] }), apiSong("shared-2", "shared", { track: 2, artists: [second, guest] })],
      });

      expect((yield* ArtistQueries.artist("second")).albums.map(({ id }) => id)).toEqual(["shared"]);
      expect(yield* ArtistQueries.artistAppearances("second")).toEqual({ albumIds: [], name: null });
      const discography = yield* ArtistQueries.discography("second");
      expect(discography.songs.map(({ id }) => id)).toEqual(["shared-1", "shared-2"]);
      expect(discography.appearsOn).toEqual([]);
      const window = yield* windowAt({ type: "artist", artistId: "second" }, artistOccurrenceKey("second", "shared-1"));
      expect(idsOf(window.next)).toEqual(["shared-2"]);

      const index = yield* ArtistQueries.artistIndex();
      expect(index.withAlbums.map(({ id }) => id)).toEqual(["first", "second"]);
      expect(index.featured.map(({ id }) => id)).toEqual(["guest"]);

      expect((yield* ArtistQueries.artist("guest")).albums).toEqual([]);
      expect(yield* ArtistQueries.artistAppearances("guest")).toEqual({ albumIds: ["shared"], name: "Toxi" });
    }).pipe(Effect.provide(layer)),
  );
});

describe("ArtistQueries.artistAppearances", () => {
  it.effect("finds the other artists' albums with a song that credits the artist, and the name a credit gives it", () =>
    Effect.gen(function* () {
      const guest = { id: "guest", name: "The Guest" };
      const host = { id: "host", name: "Host" };
      yield* seed({
        albums: [apiAlbum("own", { artistId: "guest" }), apiAlbum("featured", { artistId: "host" }), apiAlbum("various"), apiAlbum("without")],
        songs: [
          apiSong("own-1", "own", { artists: [guest] }),
          apiSong("featured-1", "featured", { artists: [host, guest] }),
          apiSong("featured-2", "featured", { artists: [guest] }),
          apiSong("various-1", "various", { artists: [guest] }),
          apiSong("without-1", "without", { artists: [host] }),
          apiSong("uncredited", "without"),
          apiSong("no-album", "gone", { artists: [guest] }),
        ],
      });

      const appearances = yield* ArtistQueries.artistAppearances("guest");
      expect([...appearances.albumIds].sort()).toEqual(["featured", "various"]);
      expect(appearances.name).toBe("The Guest");
      expect(yield* ArtistQueries.artistAppearances("nobody")).toEqual({ albumIds: [], name: null });
    }).pipe(Effect.provide(layer)),
  );
  it.effect("finds the artist by an id JSON escapes, and not by a name that is its id", () =>
    Effect.gen(function* () {
      const odd = { id: 'say "hi"\\ ünï', name: "Odd" };
      yield* seed({
        albums: [apiAlbum("featured", { artistId: "host" }), apiAlbum("named")],
        songs: [apiSong("featured-1", "featured", { artists: [{ id: "host", name: "Host" }, odd] }), apiSong("named-1", "named", { artists: [{ id: "someone", name: odd.id }] })],
      });

      expect(yield* ArtistQueries.artistAppearances(odd.id)).toEqual({ albumIds: ["featured"], name: "Odd" });
    }).pipe(Effect.provide(layer)),
  );
});
