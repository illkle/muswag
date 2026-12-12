import { albums, songs } from "@muswag/model";
import { and, not, sql } from "drizzle-orm";

/**
 * Whether `billed`, a credit in `artists` of an album, is a main artist of it. `artistId` on an album holds
 * only the first of those, and `artists` also those featured on its songs, so the others are the ones
 * `displayArtist` names as well, which Navidrome joins with " • ".
 */
export const isMainArtist = sql`instr(' • ' || ${albums.displayArtist} || ' • ', ' • ' || json_extract(billed.value, '$.name') || ' • ') > 0`;

/** The albums that are `artistId`'s own. A set of ids read once, so that a query joining songs finds their songs by album and does not take apart an album for each song. */
export const ownAlbum = (artistId: string) =>
  sql`${albums.id} IN (
    SELECT ${albums.id} FROM ${albums} WHERE ${albums.artistId} = ${artistId}
    UNION
    SELECT ${albums.id} FROM ${albums}, json_each(${albums.artists}) AS billed WHERE json_extract(billed.value, '$.id') = ${artistId} AND ${isMainArtist}
  )`;

/**
 * The songs that credit `artistId` on albums that are not its own. The credits are JSON on each song,
 * so this reads every song, which SQLite does far faster than a page. Only the songs whose credits hold
 * the id as JSON writes it, quoted, are taken apart: the few that might credit it. JSON.stringify wrote
 * the column, and writes the id the same way here.
 */
export const creditedOnOthers = (artistId: string) =>
  and(
    sql`instr(${songs.artists}, ${JSON.stringify(artistId)}) > 0`,
    sql`EXISTS (SELECT 1 FROM json_each(${songs.artists}) AS credit WHERE json_extract(credit.value, '$.id') = ${artistId})`,
    not(ownAlbum(artistId)),
  );
