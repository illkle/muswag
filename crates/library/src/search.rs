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
    ready: Option<Index>,
}

impl Cache {
    fn get(&mut self, db: &Connection) -> Result<&Index> {
        if self.ready.is_none() {
            let snapshot = db.unchecked_transaction()?;
            self.ready = Some(Index::load(&snapshot)?);
        }
        Ok(self.ready.as_ref().unwrap())
    }
}

// Column order in the flat buffer is title, artist, album and year. Store offsets instead of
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
    extra: usize,
    end: usize,
}

impl Index {
    fn push(&mut self, kind: Kind, rowid: i64, title: &str, artist: &str, album: &str, year: &str) {
        let start = self.text.len();
        self.text.push_str(title);
        self.text.push_str(artist);
        let extra = self.text.len();
        self.text.push_str(album);
        if !year.is_empty() {
            self.text.push(' ');
            self.text.push_str(year);
        }
        self.entries.push(Entry {
            extra,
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
                "SELECT rowid, json_extract(data,'$.title'), sort_artist,substr(released,1,4) FROM albums ORDER BY rowid",
            ),
            (
                Kind::Song,
                "SELECT rowid, title_key, artist_key,coalesce(substr(json_extract(data,'$.release'),1,4),'') FROM songs ORDER BY rowid",
            ),
        ] {
            let mut query = db.prepare(sql)?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let title = row.get_ref(1)?.as_str()?;
                let artist = row.get_ref(2)?.as_str()?;
                let rowid = row.get(0)?;
                match kind {
                    Kind::Artist => index.push(kind, rowid, title, &sort_key(artist), "", ""),
                    Kind::Album => index.push(
                        kind,
                        rowid,
                        &sort_key(title),
                        artist,
                        "",
                        row.get_ref(3)?.as_str()?,
                    ),
                    Kind::Song => {
                        // Only the first two parts are user-visible. The suffix contains IDs and track numbers.
                        let mut parts = artist.split('\x01');
                        index.push(
                            kind,
                            rowid,
                            title,
                            parts.next().unwrap_or_default(),
                            parts.next().unwrap_or_default(),
                            row.get_ref(3)?.as_str()?,
                        );
                    }
                    Kind::Playlist => unreachable!(),
                }
            }
        }
        Ok(index)
    }
}

// At the same match quality, show collections and artists before individual
// songs. Include this in the heap cutoff so short tracks can't crowd out albums.
type Rank = (u8, bool, usize);

struct Query<'a> {
    text: &'a str,
    phrase: Finder<'a>,
    words: Vec<Finder<'a>>,
    typo: bool,
}

impl<'a> Query<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            typo: text.chars().nth(4).is_some() && !text.contains(char::is_whitespace),
            phrase: Finder::new(text),
            words: text
                .split_whitespace()
                .map(|w| Finder::new(w.as_bytes()))
                .collect(),
        }
    }

    fn rank(
        &self,
        title: &str,
        artist: &str,
        extra: &str,
        kind: Kind,
        worst: Rank,
    ) -> Option<Rank> {
        let rank = |weight| (weight, kind == Kind::Song, title.len());
        // Later rows lose ties. Once the heap is full, skip increasingly
        // expensive checks as soon as the remaining ranks cannot improve it.
        let weight = if title == self.text {
            0
        } else if rank(1) >= worst {
            return None;
        } else if title.starts_with(self.text) {
            1
        } else if rank(2) >= worst {
            return None;
        } else if self.phrase.find(title.as_bytes()).is_some() {
            2
        } else if rank(3) >= worst {
            return None;
        } else if self.phrase.find(artist.as_bytes()).is_some() {
            3
        } else if rank(4) >= worst {
            return None;
        } else if !extra.is_empty() && self.phrase.find(extra.as_bytes()).is_some()
            || self.words.len() > 1
                && self.words.iter().all(|word| {
                    word.find(title.as_bytes()).is_some()
                        || word.find(artist.as_bytes()).is_some()
                        || word.find(extra.as_bytes()).is_some()
                })
        {
            4
        } else if rank(5) >= worst {
            return None;
        } else if self.typo
            && [title, artist].iter().any(|field| {
                field
                    .split_whitespace()
                    .any(|word| one_typo(word, self.text))
            })
        {
            5
        } else {
            if rank(6) >= worst {
                return None;
            }
            let mut chars = title.chars();
            if !self.text.chars().all(|c| chars.any(|a| a == c)) {
                return None;
            }
            6
        };
        Some(rank(weight))
    }
}

// Single substitution, insertion, deletion or adjacent transposition. Compare
// remaining UTF-8 slices directly instead of building a matrix for every song.
fn one_typo(word: &str, query: &str) -> bool {
    if word.len().abs_diff(query.len()) > 4 {
        return false;
    }
    let (mut a, mut b) = (word.chars(), query.chars());
    loop {
        let (wa, qb) = (a.as_str(), b.as_str());
        let (x, y) = (a.next(), b.next());
        if x == y {
            if x.is_none() {
                return true;
            }
            continue;
        }
        let (left, right) = (a.as_str(), b.as_str());
        return left == right
            || left == qb
            || right == wa
            || (a.next() == y && b.next() == x && a.as_str() == b.as_str());
    }
}

impl Library {
    /// A separate connection for interactive searches. It never writes or migrates the profile.
    pub fn search_reader(&self) -> Result<Self> {
        let path = self
            .db
            .path()
            .ok_or_else(|| anyhow::anyhow!("Search requires a file-backed profile"))?;
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        Ok(Self {
            db,
            search_keys: Default::default(),
        })
    }

    /// Warm the index on the caller's dedicated search thread. A failed
    /// warm-up leaves it empty so the next interactive query can retry.
    pub fn prepare_search(&mut self) {
        let _ = self.search_keys.get(&self.db);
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
        let mut worst = (u8::MAX, true, usize::MAX);
        let mut consider = |i, kind, title: &str, artist: &str, extra: &str| {
            if let Some(rank) = query.rank(title, artist, extra, kind, worst) {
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
            consider(i, Kind::Playlist, &sort_key(&p.name), "", "");
        }
        for (i, e) in index.entries.iter().enumerate() {
            consider(
                i + playlists.len(),
                e.kind,
                &index.text[e.start..e.artist],
                &index.text[e.artist..e.extra],
                &index.text[e.extra..e.end],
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
    fn albums_outrank_shorter_songs_before_the_result_limit() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path(), None)?;
        let mut songs: Vec<_> = (0..LIMIT)
            .map(|i| track(&i.to_string(), "Sunrise", "Air"))
            .collect();
        songs.push(track("exact", "Sun", "Air"));
        db.replace(&Snapshot {
            songs,
            albums: vec![track("album", "Sun over the mountains", "Air")],
            ..Default::default()
        })?;
        let hits = db.search("sun")?;
        assert_eq!(hits[0].record.id, "exact");
        assert_eq!(hits[1].record.id, "album");
        assert_eq!(hits[2].record.id, "0");
        assert_eq!(db.search("air")?[0].record.id, "album");
        Ok(())
    }

    #[test]
    fn search_mixes_album_artist_year_and_tolerates_typos() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path(), None)?;
        let mut song = track("1", "Everything", "Radiohead");
        song.album = "Kid A".into();
        song.album_id = "hidden-identifier".into();
        song.release = "2000-10-02".into();
        db.replace(&Snapshot {
            songs: vec![song],
            ..Default::default()
        })?;
        let mut reader = db.search_reader()?;
        for query in [
            "kid everything 2000",
            "2000",
            "radiohed",
            "everyhting",
            "everythingg",
            "everythang",
        ] {
            assert_eq!(reader.search(query)?.len(), 1, "{query}");
        }
        assert!(reader.search("hidden-identifier")?.is_empty());
        assert!(one_typo("кинотеатр", "кионтеатр"));
        assert!(!one_typo("hello", "heelp"));
        Ok(())
    }

    #[test]
    fn replacing_catalog_discards_cached_rowids() -> Result<()> {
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
