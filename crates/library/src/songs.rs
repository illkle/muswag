use crate::Library;
use rusqlite::{Error, OptionalExtension, Result, Row, params, types::Type};
use serde::Deserialize;
use std::ops::Range;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Credit {
    pub id: String,
    pub name: String,
}

/// Fields used in the song list, search and queue. Stream paths never enter the view.
#[derive(Debug, Clone, PartialEq)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub artist: Option<String>,
    pub artist_id: Option<String>,
    pub artists: Vec<Credit>,
    pub display_artist: Option<String>,
    pub disc_number: Option<i64>,
    pub track: Option<i64>,
    pub duration: Option<f64>,
    pub year: Option<i64>,
    pub play_count: Option<f64>,
    pub played: Option<String>,
    pub starred: Option<String>,
    pub user_rating: Option<f64>,
    pub average_rating: Option<f64>,
}

const FIELDS: &str = "id, title, album, albumId, artist, artistId, artists, displayArtist,
    discNumber, track, duration, year, playCount, played, starred, userRating, averageRating";

fn song(row: &Row<'_>) -> Result<Song> {
    let artists = row
        .get::<_, Option<String>>(6)?
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(|e| Error::FromSqlConversionFailure(6, Type::Text, Box::new(e)))?
        .unwrap_or_default();
    Ok(Song {
        id: row.get(0)?,
        title: row.get(1)?,
        album: row.get(2)?,
        album_id: row.get(3)?,
        artist: row.get(4)?,
        artist_id: row.get(5)?,
        artists,
        display_artist: row.get(7)?,
        disc_number: row.get(8)?,
        track: row.get(9)?,
        duration: row.get(10)?,
        year: row.get(11)?,
        play_count: row.get(12)?,
        played: row.get(13)?,
        starred: row.get(14)?,
        user_rating: row.get(15)?,
        average_rating: row.get(16)?,
    })
}

#[derive(Clone, Copy, Debug)]
pub enum SongField {
    Title,
    Artist,
    Album,
}

#[derive(Clone, Copy, Debug)]
pub struct SongOrder {
    pub field: SongField,
    pub descending: bool,
}

impl SongOrder {
    fn column(self) -> &'static str {
        match self.field {
            SongField::Title => "titleSortKey",
            SongField::Artist => "artistOrderKey",
            SongField::Album => "albumOrderKey",
        }
    }

    fn order_by(self, reverse: bool) -> String {
        let direction = if self.descending ^ reverse {
            "DESC"
        } else {
            "ASC"
        };
        format!("{} {direction}, id {direction}", self.column())
    }
}

pub enum FromSong<'a> {
    Offset(u32),
    After(&'a str),
    Before(&'a str),
}

#[derive(Debug)]
pub struct SongPage {
    pub songs: Vec<Song>,
    pub total: Option<u32>,
}

impl Library {
    /// A vanished cursor returns None. An existing cursor at the boundary returns an empty page.
    pub fn song_page(
        &mut self,
        order: SongOrder,
        start: FromSong<'_>,
        limit: u32,
        count: bool,
    ) -> Result<Option<SongPage>> {
        let tx = self.0.transaction()?;
        let key = order.column();
        let reverse = matches!(start, FromSong::Before(_));
        let sort = order.order_by(reverse);
        let mut songs: Vec<Song> = match start {
            FromSong::Offset(offset) => {
                let sql = format!("SELECT {FIELDS} FROM songs ORDER BY {sort} LIMIT ? OFFSET ?");
                tx.prepare_cached(&sql)?
                    .query_map(params![limit, offset], song)?
                    .collect::<Result<_>>()?
            }
            FromSong::After(id) | FromSong::Before(id) => {
                let Some(anchor) = tx
                    .prepare_cached(&format!("SELECT {key} FROM songs WHERE id=?"))?
                    .query_row([id], |row| row.get::<_, String>(0))
                    .optional()?
                else {
                    return Ok(None);
                };
                // Seek through the composite index. Reading backwards keeps the closest predecessors.
                let op = if order.descending ^ reverse { "<" } else { ">" };
                let sql = format!(
                    "SELECT {FIELDS} FROM songs WHERE ({key},id) {op} (?,?) ORDER BY {sort} LIMIT ?"
                );
                tx.prepare_cached(&sql)?
                    .query_map(params![anchor, id, limit], song)?
                    .collect::<Result<_>>()?
            }
        };
        if reverse {
            songs.reverse()
        }
        let total = count
            .then(|| tx.query_row("SELECT count(*) FROM songs", [], |row| row.get(0)))
            .transpose()?;
        tx.commit()?;
        Ok(Some(SongPage { songs, total }))
    }

    /// Resolve a virtual selection in library order, including rows the UI never loaded.
    pub fn song_ids(
        &mut self,
        order: SongOrder,
        mut ranges: Vec<Range<u32>>,
    ) -> Result<Vec<String>> {
        ranges.sort_unstable_by_key(|r| r.start);
        let tx = self.0.transaction()?;
        let mut ids = Vec::new();
        let mut statement = tx.prepare_cached(&format!(
            "SELECT id FROM songs ORDER BY {} LIMIT ? OFFSET ?",
            order.order_by(false)
        ))?;
        let mut covered = 0;
        for range in ranges {
            let start = range.start.max(covered);
            if start >= range.end {
                continue;
            }
            for id in
                statement.query_map(params![range.end - start, start], |r| r.get::<_, String>(0))?
            {
                ids.push(id?);
            }
            covered = range.end;
        }
        drop(statement);
        tx.commit()?;
        Ok(ids)
    }

    pub fn song_position(&self, order: SongOrder, prefix: &str) -> Result<u32> {
        let mut boundary = sort_key(prefix);
        let op = if order.descending {
            boundary.push(char::MAX);
            ">"
        } else {
            "<"
        };
        self.0
            .prepare_cached(&format!(
                "SELECT count(*) FROM songs WHERE {} {op} ?",
                order.column()
            ))?
            .query_row([boundary], |row| row.get(0))
    }
}

// Match the desktop's NFKD keys, ECMAScript whitespace and UTF-16 private-use remapping.
fn sort_key(text: &str) -> String {
    let folded = text
        .nfkd()
        .filter(|&ch| !is_combining_mark(ch))
        .collect::<String>()
        .to_lowercase();
    folded
        .trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
        .chars()
        .map(|c| match c {
            '\u{e000}'..='\u{ffff}' => char::from_u32(0xf0000 + c as u32 - 0xd800).unwrap(),
            _ => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FirstLaunch;

    fn fixture() -> (tempfile::TempDir, Library) {
        let root = tempfile::tempdir().unwrap();
        let db = Library::open_profile(&root.path().join("native"), FirstLaunch::New).unwrap();
        // Insert tied keys out of order so the secondary id sort matters.
        for (id, title, artist, album) in [
            ("2", "Banana", "Zed", "Moon"),
            ("1", "apple", "Zed", "Moon"),
            ("4", "Élan", "Ábba", "Ünder"),
            ("3", "cherry", "Ábba", "Ünder"),
            ("5", "zebra", "Beatles", "Abbey Road"),
        ] {
            let album_key = format!("{}\x01", sort_key(album));
            let artist_key = format!("{}\x01{album_key}", sort_key(artist));
            db.0.execute(
                "INSERT INTO songs(id,title,isDir,titleSortKey,artistOrderKey,albumOrderKey)
                 VALUES(?,?,0,?,?,?)",
                params![id, title, sort_key(title), artist_key, album_key],
            )
            .unwrap();
        }
        (root, db)
    }

    fn ids(page: SongPage) -> Vec<String> {
        page.songs.into_iter().map(|s| s.id).collect()
    }

    #[test]
    fn cursor_pages_and_overlapping_selections_follow_the_visible_order() {
        let (_root, mut db) = fixture();
        for (field, mut expected) in [
            (SongField::Title, ["1", "2", "3", "4", "5"]),
            (SongField::Artist, ["3", "4", "5", "1", "2"]),
            (SongField::Album, ["5", "1", "2", "3", "4"]),
        ] {
            for descending in [false, true] {
                if descending {
                    expected.reverse();
                }
                let order = SongOrder { field, descending };
                let page = db
                    .song_page(order, FromSong::Offset(1), 2, true)
                    .unwrap()
                    .unwrap();
                assert_eq!(page.total, Some(5));
                assert_eq!(ids(page), expected[1..3]);
                for (i, id) in expected.iter().enumerate() {
                    let before = db
                        .song_page(order, FromSong::Before(id), 2, false)
                        .unwrap()
                        .unwrap();
                    assert_eq!(before.total, None);
                    assert_eq!(ids(before), expected[i.saturating_sub(2)..i]);
                    let after = db
                        .song_page(order, FromSong::After(id), 2, false)
                        .unwrap()
                        .unwrap();
                    assert_eq!(ids(after), expected[i + 1..(i + 3).min(5)]);
                }
                assert!(
                    db.song_page(order, FromSong::After("gone"), 2, true)
                        .unwrap()
                        .is_none()
                );
                assert_eq!(
                    db.song_ids(order, vec![4..10, 1..3, 0..2, 2..2]).unwrap(),
                    [expected[0], expected[1], expected[2], expected[4]]
                );
            }
        }
    }

    #[test]
    fn typeahead_finds_the_first_match_or_insertion_point() {
        let (_root, db) = fixture();
        for (field, prefix, ascending, descending) in [
            (SongField::Title, "", 0, 0),
            (SongField::Title, "\u{feff}BANANA ", 1, 3),
            (SongField::Title, "d", 3, 2),
            (SongField::Title, "É", 3, 1),
            (SongField::Title, "zz", 5, 0),
            (SongField::Artist, "abba", 0, 3),
            (SongField::Artist, "beatles", 2, 2),
            (SongField::Album, "under", 3, 0),
        ] {
            for (down, expected) in [(false, ascending), (true, descending)] {
                let order = SongOrder {
                    field,
                    descending: down,
                };
                assert_eq!(db.song_position(order, prefix).unwrap(), expected);
            }
        }
        assert!(sort_key("\u{e000}") > sort_key("🙂"));
    }
}
