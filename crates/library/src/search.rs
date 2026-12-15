use crate::{
    Hit, Kind, Library, Playlist, Record,
    songs::{song, sort_key},
};
use anyhow::Result;
use memchr::memmem::Finder;
use rusqlite::{Connection, OpenFlags};
use std::collections::BinaryHeap;

const LIMIT: usize = 20;

#[derive(Default)]
pub(crate) struct Cache {
    loading: Option<std::thread::JoinHandle<Result<Index>>>,
    ready: Option<Index>,
}

impl Cache {
    fn get(&mut self, db: &Connection) -> Result<&Index> {
        if let Some(task) = self.loading.take() {
            self.ready = task.join().ok().and_then(Result::ok);
        }
        // A failed background read is recoverable on the main DB connection.
        if self.ready.is_none() {
            self.ready = Some(Index::load(db)?);
        }
        Ok(self.ready.as_ref().unwrap())
    }
}

// Column order in the flat buffer is title, artist. Store offsets instead of
// allocating separate strings for every track. Rowids live only until replace().
#[derive(Default)]
struct Index {
    text: String,
    entries: Vec<Entry>,
}

struct Entry {
    kind: Kind,
    rowid: i64,
    start: usize,
    artist: usize,
    end: usize,
}

impl Index {
    fn push(&mut self, kind: Kind, rowid: i64, title: &str, artist: &str) {
        let start = self.text.len();
        self.text.push_str(title);
        self.text.push_str(artist);
        self.entries.push(Entry {
            kind,
            rowid,
            start,
            artist: start + title.len(),
            end: self.text.len(),
        });
    }

    fn load(db: &Connection) -> Result<Self> {
        let mut index = Self::default();
        for (kind, sql) in [
            (
                Kind::Artist,
                "SELECT rowid, name, json_extract(data,'$.artist') FROM artists ORDER BY rowid",
            ),
            (
                Kind::Album,
                "SELECT rowid, json_extract(data,'$.title'), sort_artist FROM albums ORDER BY rowid",
            ),
            (
                Kind::Song,
                "SELECT rowid, title_key, artist_key FROM songs ORDER BY rowid",
            ),
        ] {
            let mut query = db.prepare(sql)?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let title = row.get_ref(1)?.as_str()?;
                let artist = row.get_ref(2)?.as_str()?;
                match kind {
                    Kind::Artist => index.push(kind, row.get(0)?, title, &sort_key(artist)),
                    Kind::Album => index.push(kind, row.get(0)?, &sort_key(title), artist),
                    // The artist sort key appends the album sort key after a separator.
                    Kind::Song => index.push(
                        kind,
                        row.get(0)?,
                        title,
                        artist.split_once('\x01').map_or(artist, |v| v.0),
                    ),
                    Kind::Playlist => unreachable!(),
                }
            }
        }
        Ok(index)
    }
}

struct Query<'a> {
    text: &'a str,
    phrase: Finder<'a>,
    words: Vec<Finder<'a>>,
}

impl<'a> Query<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            phrase: Finder::new(text),
            words: text
                .split_whitespace()
                .map(|w| Finder::new(w.as_bytes()))
                .collect(),
        }
    }

    fn rank(&self, title: &str, artist: &str, worst: (u8, usize)) -> Option<(u8, usize)> {
        // Later rows lose ties. Once the heap is full, skip increasingly
        // expensive checks as soon as the remaining ranks cannot improve it.
        let weight = if title == self.text {
            0
        } else if (1, title.len()) >= worst {
            return None;
        } else if title.starts_with(self.text) {
            1
        } else if (2, title.len()) >= worst {
            return None;
        } else if self.phrase.find(title.as_bytes()).is_some() {
            2
        } else if (3, title.len()) >= worst {
            return None;
        } else if self.phrase.find(artist.as_bytes()).is_some() {
            3
        } else if (4, title.len()) >= worst {
            return None;
        } else if self.words.len() > 1
            && self.words.iter().all(|word| {
                word.find(title.as_bytes()).is_some() || word.find(artist.as_bytes()).is_some()
            })
        {
            4
        } else {
            if (5, title.len()) >= worst || title.len() < self.text.len() {
                return None;
            }
            let mut chars = title.chars();
            if !self.text.chars().all(|c| chars.any(|a| a == c)) {
                return None;
            }
            5
        };
        Some((weight, title.len()))
    }
}

impl Library {
    /// Read a snapshot on a separate connection so navigation and playback
    /// remain responsive. Replacing the catalog drops even an unfinished load.
    pub fn prepare_search(&mut self) {
        if self.search_keys.ready.is_some() || self.search_keys.loading.is_some() {
            return;
        }
        let Some(path) = self.db.path().map(str::to_owned) else {
            return;
        };
        self.search_keys.loading = std::thread::Builder::new()
            .name("search".into())
            .spawn(move || {
                let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                let tx = db.transaction()?;
                Index::load(&tx)
            })
            .ok();
    }

    pub fn search(&mut self, query: &str) -> Result<Vec<Hit>> {
        self.search_with_playlists(query, &self.playlists()?)
    }

    pub fn search_with_playlists(
        &mut self,
        query: &str,
        playlists: &[Playlist],
    ) -> Result<Vec<Hit>> {
        let needle = sort_key(query);
        if needle.is_empty() {
            return Ok(vec![]);
        }
        let query = Query::new(&needle);
        let index = self.search_keys.get(&self.db)?;
        // The ordinal breaks ties exactly like the previous stable full sort.
        let mut best = BinaryHeap::with_capacity(LIMIT);
        let mut worst = (u8::MAX, usize::MAX);
        let mut consider = |i, title: &str, artist: &str| {
            if let Some(rank) = query.rank(title, artist, worst) {
                let candidate = (rank, i);
                if best.len() < LIMIT {
                    best.push(candidate);
                } else if let Some(mut worst) = best.peek_mut()
                    && candidate < *worst
                {
                    *worst = candidate;
                }
                if best.len() == LIMIT {
                    worst = best.peek().unwrap().0;
                }
            }
        };
        for (i, p) in playlists.iter().enumerate() {
            consider(i, &sort_key(&p.name), "");
        }
        for (i, e) in index.entries.iter().enumerate() {
            consider(
                i + playlists.len(),
                &index.text[e.start..e.artist],
                &index.text[e.artist..e.end],
            );
        }
        let mut hits = Vec::with_capacity(best.len());
        for (_, i) in best.into_sorted_vec() {
            if let Some(p) = playlists.get(i) {
                hits.push(Hit {
                    kind: Kind::Playlist,
                    record: Record {
                        id: p.id.clone(),
                        title: p.name.clone(),
                        count: p.songs.len(),
                        ..Default::default()
                    },
                });
                continue;
            }
            let e = &index.entries[i - playlists.len()];
            let table = match e.kind {
                Kind::Song => "songs",
                Kind::Album => "albums",
                Kind::Artist => "artists",
                Kind::Playlist => unreachable!(),
            };
            let record = self
                .db
                .prepare_cached(&format!("SELECT id,data FROM {table} WHERE rowid=?"))?
                .query_row([e.rowid], song)?;
            hits.push(Hit {
                kind: e.kind,
                record,
            });
        }
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Snapshot;

    fn track(id: &str, title: &str, artist: &str) -> Record {
        Record {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            ..Default::default()
        }
    }

    #[test]
    fn ranked_results_preserve_stable_ties_and_all_match_types() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path(), None)?;
        let mut songs: Vec<_> = (0..35)
            .map(|i| track(&i.to_string(), "Rising sun", "Artist"))
            .collect();
        songs.extend([
            track("exact", "Sún", ""),
            track("prefix", "Sunrise", ""),
            track("words", "Blue", "Moon"),
            track("fuzzy", "Sail under night", ""),
            track("unicode", "青い夜", ""),
        ]);
        let data = Snapshot {
            songs,
            albums: vec![track("album", "Sun", "Artist")],
            artists: vec![track("artist", "Sun", "")],
            playlists: vec![Playlist {
                id: "playlist".into(),
                name: "Sun".into(),
                ..Default::default()
            }],
        };
        db.replace(&data)?;
        db.prepare_search();
        let hits = db.search(" SUN ")?;
        let ids = hits
            .iter()
            .map(|h| h.record.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids.len(), LIMIT);
        assert_eq!(
            &ids[..6],
            ["playlist", "artist", "album", "exact", "prefix", "0"]
        );
        assert_eq!(ids[19], "14");
        for (text, id) in [
            ("moon blue", "words"),
            ("moon", "words"),
            ("sln", "fuzzy"),
            ("青夜", "unicode"),
        ] {
            assert!(db.search(text)?.iter().any(|h| h.record.id == id));
        }
        Ok(())
    }

    #[test]
    fn replacing_catalog_during_background_load_discards_old_rowids() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path(), None)?;
        db.replace(&Snapshot {
            songs: vec![track("one", "Before", "")],
            ..Default::default()
        })?;
        db.prepare_search();
        db.replace(&Snapshot {
            songs: vec![track("two", "After", "")],
            ..Default::default()
        })?;
        assert!(db.search("before")?.is_empty());
        assert_eq!(db.search("after")?[0].record.id, "two");
        Ok(())
    }
}
