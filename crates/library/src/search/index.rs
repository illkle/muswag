use super::{
    query,
    text::{initials, join_words, tokens},
};
use crate::{
    Hit, Kind, Playlist, Record,
    songs::{song, sort_key},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tantivy::{
    Index, ReloadPolicy, Searcher, TantivyDocument,
    directory::RamDirectory,
    schema::{FAST, Field, IndexRecordOption, Schema, TextFieldIndexing, TextOptions},
};

pub(super) const ROW: &str = "row";
pub(super) const PARENT: &str = "parent";
pub(super) const ALBUM: i64 = 0;
pub(super) const ARTIST: i64 = 1;
pub(super) const SONG: i64 = 2;
pub(super) const PLAYLIST: i64 = 3;

const INDEX_PREFIX: &str = "search-v3-";

pub(crate) fn cache_path(db: &Connection) -> Result<Option<PathBuf>> {
    let generation: Option<i64> = db
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM state WHERE key='search_generation'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(generation
        .zip(db.path())
        .map(|(key, path)| Path::new(path).with_file_name(format!("{INDEX_PREFIX}{key}"))))
}

pub(crate) fn retire(path: Option<PathBuf>) {
    if let Some(path) = path {
        let _ = fs::remove_dir_all(path);
    }
}

fn build_lock(dir: &Path) -> std::io::Result<fs::File> {
    fs::File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dir.join("search.lock"))
}

// An interrupted process cannot drop its TempDir. Never sweep a live writer's
// staging directory or a newer generation committed by another connection.
pub(crate) fn cleanup(db: &Connection) {
    let Some(dir) = db.path().and_then(|path| Path::new(path).parent()) else {
        return;
    };
    let Ok(lock) = build_lock(dir) else { return };
    if lock.try_lock().is_err() {
        return;
    }
    let Ok(current) = cache_path(db) else { return };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let staged = name
            .strip_prefix(".search-")
            .is_some_and(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_alphanumeric()));
        let index = ["search-v1-", "search-v2-", INDEX_PREFIX]
            .iter()
            .any(|prefix| {
                name.strip_prefix(prefix)
                    .is_some_and(|s| s.parse::<i64>().is_ok())
            });
        if (staged || index)
            && current.as_ref() != Some(&entry.path())
            && entry.file_type().is_ok_and(|t| t.is_dir())
        {
            let path = entry.path();
            // A similarly named user directory (for example .search-backup)
            // should never be mistaken for an interrupted build.
            if path.join(".managed.json").is_file() || path.join(".tantivy-writer.lock").is_file() {
                retire(Some(path));
            } else {
                let _ = fs::remove_dir(path); // only succeeds if empty
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Cache {
    catalog: Option<(PathBuf, Searcher)>,
    playlists: Option<(Vec<String>, Searcher)>,
}

impl Cache {
    pub(super) fn prepare(&mut self, db: &Connection, path: Option<&Path>) -> Result<()> {
        if let Some(path) = path {
            if self.catalog.as_ref().is_none_or(|(p, _)| p != path) {
                self.catalog = Some((path.to_owned(), load(db, path)?));
            }
        } else {
            self.catalog = None;
        }
        Ok(())
    }

    pub(super) fn find(
        &mut self,
        db: &Connection,
        lists: &[Playlist],
        input: &str,
        needle: &str,
    ) -> Result<Vec<Hit>> {
        let (schema, fields) = schema();
        // Only playlist names and their positions are indexed. Counts and ids
        // always come from the current playlist snapshot.
        if lists.is_empty() {
            self.playlists = None;
        } else if self
            .playlists
            .as_ref()
            .is_none_or(|(names, _)| !names.iter().eq(lists.iter().map(|p| &p.name)))
        {
            let mut writer = Index::builder()
                .schema(schema)
                .single_segment_index_writer(RamDirectory::create(), 1_000_000)?;
            for (i, p) in lists.iter().enumerate() {
                writer.add_document(fields.document(i as i64 * 4 + PLAYLIST, &p.name))?;
            }
            self.playlists = Some((
                lists.iter().map(|p| p.name.clone()).collect(),
                open_index(writer.finalize()?)?,
            ));
        }
        let readers = [
            self.catalog.as_ref().map(|(_, s)| s),
            self.playlists.as_ref().map(|(_, s)| s),
        ];
        let keys = query::search(&fields, readers, input, needle)?;
        keys.into_iter()
            .map(|key| {
                let rowid = key.div_euclid(4);
                let (kind, table) = match key.rem_euclid(4) {
                    ALBUM => (Kind::Album, "albums"),
                    ARTIST => (Kind::Artist, "artists"),
                    SONG => (Kind::Song, "songs"),
                    _ => {
                        let p = lists
                            .get(rowid as usize)
                            .context("Invalid playlist search key")?;
                        return Ok(Hit {
                            kind: Kind::Playlist,
                            record: Record {
                                id: p.id.clone(),
                                title: p.name.clone(),
                                count: p.songs.len(),
                                ..Default::default()
                            },
                        });
                    }
                };
                let record = db
                    .prepare_cached(&format!("SELECT id,data FROM {table} WHERE rowid=?"))?
                    .query_row([rowid], song)?;
                Ok(Hit { kind, record })
            })
            .collect()
    }
}

pub(super) struct Fields {
    pub full: Field,
    pub initials: Field,
    pub title: Field,
    pub credits: Field,
    pub extra: Field,
    row: Field,
    parent: Field,
}

fn schema() -> (Schema, Fields) {
    let mut b = Schema::builder();
    // ConstScoreQuery doesn't use BM25's per-document field lengths.
    let keyword = TextOptions::default().set_indexing_options(
        TextFieldIndexing::default()
            .set_tokenizer("raw")
            .set_index_option(IndexRecordOption::Basic)
            .set_fieldnorms(false),
    );
    let fields = Fields {
        full: b.add_text_field("full_title", keyword.clone()),
        initials: b.add_text_field("initials", keyword.clone()),
        title: b.add_text_field("title", keyword.clone()),
        credits: b.add_text_field("credits", keyword.clone()),
        extra: b.add_text_field("album_and_year", keyword),
        row: b.add_i64_field(ROW, FAST),
        parent: b.add_i64_field(PARENT, FAST),
    };
    (b.build(), fields)
}

fn open_index(index: Index) -> Result<Searcher> {
    ensure!(index.schema() == schema().0, "Search schema changed");
    let reader = index
        .reader_builder()
        .reload_policy(ReloadPolicy::Manual)
        .try_into()?;
    let searcher = reader.searcher();
    for segment in searcher.segment_readers() {
        let keys = segment.fast_fields().i64(ROW)?;
        ensure!(
            keys.get_cardinality().is_full() && keys.num_docs() == segment.max_doc(),
            "Invalid search keys"
        );
        segment.fast_fields().i64(PARENT)?;
    }
    Ok(searcher)
}

fn load(db: &Connection, path: &Path) -> Result<Searcher> {
    load_disk(db, path).or_else(|_| {
        // A read-only profile or full disk should not disable local search.
        let (schema, fields) = schema();
        let index = Index::create_in_ram(schema);
        fields.write(db, &index)?;
        open_index(index)
    })
}

pub(super) fn load_disk(db: &Connection, path: &Path) -> Result<Searcher> {
    let open = || open_index(Index::open_in_dir(path)?);
    if path.exists()
        && let Ok(cache) = open()
    {
        return Ok(cache);
    }

    let guard = build_lock(path.parent().context("Missing profile")?)?;
    guard.lock()?;
    if let Ok(cache) = open() {
        return Ok(cache);
    }
    // Recheck under the lock before replacing an incompatible cache.
    if path.exists() {
        fs::remove_dir_all(path)?;
    }
    let stage = tempfile::Builder::new()
        .prefix(".search-")
        .tempdir_in(path.parent().context("Missing profile")?)?;
    let (schema, fields) = schema();
    let index = Index::create_in_dir(stage.path(), schema)?;
    fields.write(db, &index)?;
    drop(index);
    // Readers only see committed files.
    fs::rename(stage.path(), path)?;
    open()
}

impl Fields {
    fn document(&self, key: i64, name: &str) -> TantivyDocument {
        let mut doc = TantivyDocument::default();
        doc.add_i64(self.row, key);
        let title = sort_key(name);
        let full = join_words(&title);
        doc.add_text(self.full, &full);
        if let Some(short) = initials(&full) {
            doc.add_text(self.initials, short);
        }
        if full != title && !title.contains(char::is_whitespace) {
            doc.add_text(self.full, full.replace(' ', ""));
        }
        tokens(&title, |term| doc.add_text(self.title, term));
        doc
    }

    fn write(&self, db: &Connection, index: &Index) -> Result<()> {
        let mut writer = index.writer_with_num_threads::<TantivyDocument>(1, 20_000_000)?;
        let albums =
            "SELECT rowid,json_extract(data,'$.title'),sort_artist,substr(released,1,4),NULL
                      FROM albums ORDER BY rowid";
        let artists = "SELECT rowid,name,'','',NULL FROM artists ORDER BY rowid";
        let songs = "SELECT s.rowid,s.title_key,s.artist_key,
                            coalesce(substr(json_extract(s.data,'$.release'),1,4),''),a.rowid
                     FROM songs s LEFT JOIN albums a ON a.id=s.album ORDER BY s.rowid";
        for (tag, sql) in [(ALBUM, albums), (ARTIST, artists), (SONG, songs)] {
            let mut stmt = db.prepare(sql)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let rowid: i64 = row.get(0)?;
                let mut doc = self.document(rowid * 4 + tag, row.get_ref(1)?.as_str()?);
                if let Some(parent) = row.get::<_, Option<i64>>(4)? {
                    doc.add_i64(self.parent, parent);
                }
                // artist_key ends in album id, track and disc. Only index display text.
                let mut parts = row.get_ref(2)?.as_str()?.split('\x01');
                for (field, value) in [
                    (self.credits, parts.next().unwrap_or_default()),
                    (self.extra, parts.next().unwrap_or_default()),
                    (self.extra, row.get_ref(3)?.as_str()?),
                ] {
                    tokens(value, |term| doc.add_text(field, term));
                }
                writer.add_document(doc)?;
            }
        }
        writer.commit()?;
        writer.wait_merging_threads()?;
        Ok(())
    }
}
