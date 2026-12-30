use crate::{Hit, Library, Playlist};
use anyhow::Result;
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

mod index;
mod query;
mod text;
pub(crate) use index::{Cache, cache_path, cleanup, retire};

const LIMIT: usize = 20;
const MAX_WORDS: usize = 32;
const MAX_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchLimit {
    Words(usize),
    Bytes(usize),
}
fn exceeded(q: &str) -> Option<SearchLimit> {
    if q.len() > MAX_BYTES {
        Some(SearchLimit::Bytes(MAX_BYTES))
    } else if q.split_whitespace().count() > MAX_WORDS {
        Some(SearchLimit::Words(MAX_WORDS))
    } else {
        None
    }
}
/// Explain an empty result using the same normalized text as the index.
pub fn search_limit(query: &str) -> Option<SearchLimit> {
    exceeded(&text::phrase(query))
}
fn valid_query(q: &str) -> bool {
    !q.is_empty() && exceeded(q).is_none()
}

impl Library {
    /// A separate connection for interactive searches. It never writes or migrates the profile.
    pub fn search_reader(&self) -> Result<Self> {
        let path = self
            .db
            .path()
            .ok_or_else(|| anyhow::anyhow!("Search requires a file-backed profile"))?;
        Self::open_reader(Path::new(path))
    }

    fn open_reader(path: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        Ok(Self {
            db,
            publication: Default::default(),
            search_keys: Default::default(),
        })
    }

    /// Build in a short-lived process without opening a session or running
    /// profile migrations. Only the derived index is writable.
    pub fn build_search_index(path: &Path) -> Result<()> {
        Self::open_reader(path)?.with_catalog(|db, path, _| {
            if let Some(path) = path {
                index::load_disk(db, path)?;
            }
            Ok(())
        })
    }

    /// The desktop can delegate a cold build. Always check the resulting
    /// files locally, falling back to an in-process build if necessary.
    pub fn prepare_search_with(&mut self, build: impl FnOnce(&Path)) {
        if let Ok(Some(path)) = cache_path(&self.db)
            && !path.join("meta.json").is_file()
            && let Some(db) = self.db.path()
        {
            build(Path::new(db));
            // A sync or logout may have retired this worker during the build.
            if cache_path(&self.db).ok().flatten().as_ref() != Some(&path) {
                return;
            }
        }
        self.prepare_search();
    }

    pub fn prepare_search(&mut self) {
        let _ = self.with_catalog(|db, path, cache| cache.prepare(db, path));
    }

    // Hydrate Tantivy rowids under the same SQLite snapshot used to select
    // the generation. A sync may publish a new generation while we build.
    fn with_catalog<T>(
        &mut self,
        f: impl FnOnce(&Connection, Option<&Path>, &mut Cache) -> Result<T>,
    ) -> Result<T> {
        let snapshot = self.db.unchecked_transaction()?;
        let path = cache_path(&snapshot)?;
        let result = f(&snapshot, path.as_deref(), &mut self.search_keys);
        drop(snapshot);
        if path != cache_path(&self.db)? {
            self.search_keys = Cache::default();
            retire(path);
            anyhow::bail!("Catalog changed during search");
        }
        result
    }

    pub fn search(&mut self, query: &str) -> Result<Vec<Hit>> {
        self.search_with_playlists(query, &self.playlists()?)
    }

    pub fn search_with_playlists(
        &mut self,
        query: &str,
        playlists: &[Playlist],
    ) -> Result<Vec<Hit>> {
        let needle = text::phrase(query);
        if !valid_query(&needle) {
            return Ok(vec![]);
        }
        self.with_catalog(|db, path, cache| {
            cache.prepare(db, path)?;
            cache.find(db, playlists, query, &needle)
        })
    }
}

#[cfg(test)]
mod tests;
