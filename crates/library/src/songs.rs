use crate::{Library, Record};
use rusqlite::{Error, OptionalExtension, Result, Row, params, types::Type};

use std::ops::Range;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

const FIELDS: &str = "id,data";
pub(super) fn song(row: &Row<'_>) -> Result<Record> {
    let data = row.get_ref(1)?.as_str()?;
    serde_json::from_str(data)
        .map_err(|e| Error::FromSqlConversionFailure(1, Type::Text, Box::new(e)))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SongField {
    #[default]
    Title,
    Artist,
    Album,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "String", into = "&'static str")]
pub struct SongOrder {
    pub field: SongField,
    pub descending: bool,
}

// Source windows in saved queues use a single string for field and direction.
impl From<String> for SongOrder {
    fn from(value: String) -> Self {
        Self::parse(&value)
    }
}

impl From<SongOrder> for &'static str {
    fn from(order: SongOrder) -> Self {
        match (order.field, order.descending) {
            (SongField::Title, false) => "title",
            (SongField::Title, true) => "title-desc",
            (SongField::Artist, false) => "artist",
            (SongField::Artist, true) => "artist-desc",
            (SongField::Album, false) => "album",
            (SongField::Album, true) => "album-desc",
        }
    }
}

impl SongOrder {
    pub fn select(self, field: SongField) -> Self {
        Self {
            field,
            descending: self.field == field && !self.descending,
        }
    }

    pub fn parse(sort: &str) -> Self {
        let field = match sort.trim_end_matches("-desc") {
            "artist" => SongField::Artist,
            "album" => SongField::Album,
            _ => SongField::Title,
        };
        Self {
            field,
            descending: sort.ends_with("-desc"),
        }
    }
    pub(crate) fn column(self) -> &'static str {
        match self.field {
            SongField::Title => "title_key",
            SongField::Artist => "artist_key",
            SongField::Album => "album_key",
        }
    }

    pub(crate) fn order_by(self, reverse: bool) -> String {
        let direction = if self.descending ^ reverse {
            "DESC"
        } else {
            "ASC"
        };
        format!("{} {direction}, id {direction}", self.column())
    }
}

impl Record {
    pub(crate) fn album_sort_key(&self) -> String {
        let num = |n: Option<usize>| n.map(|i| format!("{i:06}")).unwrap_or_default();
        format!(
            "{}\x01{}\x01{}\x01{}",
            sort_key(&self.album),
            self.album_id,
            num(self.disc),
            num(self.track)
        )
    }

    pub(crate) fn song_sort_key(&self, field: SongField) -> String {
        match field {
            SongField::Title => sort_key(&self.title),
            SongField::Artist => format!("{}\x01{}", sort_key(&self.artist), self.album_sort_key()),
            SongField::Album => self.album_sort_key(),
        }
    }
}

pub enum FromSong<'a> {
    Offset(u32),
    After(&'a str),
    Before(&'a str),
}

#[derive(Debug)]
pub struct SongPage {
    pub revision: i64,
    pub songs: Vec<Record>,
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
        let tx = self.db.transaction()?;
        let key = order.column();
        let reverse = matches!(start, FromSong::Before(_));
        let sort = order.order_by(reverse);
        let mut songs: Vec<Record> = match start {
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
        // The cursor and its revision must come from the same WAL snapshot.
        let revision = tx.query_row(
            "SELECT coalesce((SELECT CAST(value AS INTEGER) FROM state WHERE key='catalog_revision'),0)",
            [], |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(Some(SongPage {
            songs,
            total,
            revision,
        }))
    }

    /// Resolve a virtual selection in library order, including rows the UI never loaded.
    pub fn song_ids(&mut self, order: SongOrder, ranges: Vec<Range<u32>>) -> Result<Vec<String>> {
        self.selected_ids(
            &format!(
                "SELECT id FROM songs ORDER BY {} LIMIT ? OFFSET ?",
                order.order_by(false)
            ),
            ranges,
        )
    }

    pub fn album_ids(
        &mut self,
        order: crate::AlbumOrder,
        ranges: Vec<Range<u32>>,
    ) -> Result<Vec<String>> {
        self.selected_ids(
            &format!(
                "SELECT id FROM albums ORDER BY {},id LIMIT ? OFFSET ?",
                order.sort()
            ),
            ranges,
        )
    }

    fn selected_ids(&mut self, sql: &str, mut ranges: Vec<Range<u32>>) -> Result<Vec<String>> {
        ranges.retain(|r| !r.is_empty());
        ranges.sort_unstable_by_key(|r| r.start);
        let tx = self.db.transaction()?;
        let mut ids = Vec::new();
        let mut statement = tx.prepare_cached(sql)?;
        // A new OFFSET walks the index from the beginning. Stream across
        // small gaps instead, allocating strings only for selected rows.
        let mut remaining = ranges.as_slice();
        while let Some(first) = remaining.first() {
            let mut end = first.end;
            let mut n = 1;
            for next in &remaining[1..] {
                if next.start.saturating_sub(end) > 128 {
                    break;
                }
                end = end.max(next.end);
                n += 1;
            }
            let mut rows = statement.query(params![end - first.start, first.start])?;
            let mut selected = &remaining[..n];
            for index in first.start..end {
                let Some(row) = rows.next()? else { break };
                while selected[0].end <= index {
                    selected = &selected[1..];
                }
                if selected[0].start <= index {
                    ids.push(row.get(0)?);
                }
            }
            remaining = &remaining[n..];
        }
        drop(statement);
        tx.commit()?;
        Ok(ids)
    }

    /// Locate the exact occurrence after a catalog refresh, including tied sort keys.
    pub fn song_offset(&self, order: SongOrder, id: &str) -> Result<Option<usize>> {
        let column = order.column();
        let op = if order.descending { ">" } else { "<" };
        let sql = format!(
            "SELECT (SELECT count(*) FROM songs WHERE ({column},id) {op} (anchor.{column},anchor.id))
             FROM songs anchor WHERE anchor.id=?"
        );
        self.db
            .prepare_cached(&sql)?
            .query_row([id], |r| Ok(r.get::<_, u32>(0)? as usize))
            .optional()
    }

    pub fn song_position(&self, order: SongOrder, prefix: &str) -> Result<u32> {
        let mut boundary = sort_key(prefix);
        let op = if order.descending {
            boundary.push(char::MAX);
            ">"
        } else {
            "<"
        };
        self.db
            .prepare_cached(&format!(
                "SELECT count(*) FROM songs WHERE {} {op} ?",
                order.column()
            ))?
            .query_row([boundary], |row| row.get(0))
    }
}

// Match the desktop's NFKD keys, ECMAScript whitespace and UTF-16 private-use remapping.
pub(crate) fn sort_key(text: &str) -> String {
    if text.is_ascii() {
        return text.trim().to_ascii_lowercase();
    }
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

    fn fixture() -> (tempfile::TempDir, Library) {
        let root = tempfile::tempdir().unwrap();
        let db = Library::open(root.path(), None).unwrap();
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
            db.db
                .execute(
                    "INSERT INTO songs(id,data,album,artist,title_key,artist_key,album_key)
                 VALUES(?,?,'','',?,?,?)",
                    params![
                        id,
                        serde_json::to_string(&Record {
                            id: id.into(),
                            ..Default::default()
                        })
                        .unwrap(),
                        sort_key(title),
                        artist_key,
                        album_key
                    ],
                )
                .unwrap();
        }
        (root, db)
    }

    fn ids(page: SongPage) -> Vec<String> {
        page.songs.into_iter().map(|s| s.id).collect()
    }

    #[test]
    fn saved_song_sources_round_trip_without_changing_queue_format() {
        use crate::SourceRef;
        for (name, field, descending) in [
            ("title", SongField::Title, false),
            ("title-desc", SongField::Title, true),
            ("artist", SongField::Artist, false),
            ("artist-desc", SongField::Artist, true),
            ("album", SongField::Album, false),
            ("album-desc", SongField::Album, true),
        ] {
            let saved = serde_json::json!({"Songs":name});
            let source: SourceRef = serde_json::from_value(saved.clone()).unwrap();
            assert!(
                matches!(source, SourceRef::Songs(order) if order == SongOrder { field, descending })
            );
            assert_eq!(serde_json::to_value(source).unwrap(), saved);
        }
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
                    assert_eq!(db.song_offset(order, id).unwrap(), Some(i));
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
