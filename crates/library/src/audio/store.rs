use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

struct Download {
    file: File,
    key: String,
    reserved: u64,
    written: u64,
}

// The index is disposable and independent of the catalog and its migrations.
// Only complete recordings go into SQLite. Temporary files also consume budget.
pub(super) struct Store {
    dir: PathBuf,
    db: Connection,
    limit: u64,
    clock: i64,
    pending: HashMap<u128, Download>,
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn size(path: &Path) -> Option<u64> {
    fs::symlink_metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
}

impl Store {
    pub fn open(root: &Path) -> Result<Self> {
        let dir = root.join("audio");
        fs::create_dir_all(&dir)?;
        let db = Connection::open(root.join("audio.sqlite"))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS audio (
            key TEXT PRIMARY KEY, bytes INTEGER NOT NULL, played INTEGER NOT NULL
        ); CREATE INDEX IF NOT EXISTS recency ON audio(played)",
        )?;
        // Preserve recordings and listen order from the precomputed visualizer.
        // reconcile() removes obsolete .bands files along with other orphans.
        if db.column_exists(None, "audio", "bands")? {
            db.execute_batch("ALTER TABLE audio DROP COLUMN bands")?;
        }
        let clock = db.query_row("SELECT COALESCE(max(played),0) FROM audio", [], |r| {
            r.get(0)
        })?;
        let mut store = Self {
            dir,
            db,
            clock,
            limit: 0,
            pending: HashMap::new(),
        };
        store.reconcile()?;
        Ok(store)
    }

    fn path(&self, key: &str, suffix: &str) -> PathBuf {
        self.dir.join(format!("{key}.{suffix}"))
    }

    fn reconcile(&mut self) -> Result<()> {
        let mut keep = HashSet::new();
        let mut stmt = self.db.prepare("SELECT key,bytes FROM audio")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        for (key, bytes) in rows {
            let audio = self.path(&key, "media");
            if key.len() != 32
                || !key.bytes().all(|c| c.is_ascii_hexdigit())
                || bytes == 0
                || size(&audio) != Some(bytes)
            {
                self.db.execute("DELETE FROM audio WHERE key=?1", [&key])?;
                continue;
            }
            keep.insert(audio);
        }
        // Remove orphans before evicting even the least recently played entry.
        keep.extend(self.pending.values().map(|d| self.path(&d.key, "part")));
        for item in fs::read_dir(&self.dir)? {
            let item = item?;
            if !item.file_type()?.is_dir() && !keep.contains(&item.path()) {
                remove(&item.path())?;
            }
        }
        Ok(())
    }

    pub fn resize(&mut self, limit: u64) -> Result<()> {
        if limit < self.limit {
            self.pending.clear();
            self.reconcile()?;
        }
        self.limit = limit;
        self.make_room(0, i64::MAX)
    }

    fn make_room(&self, extra: u64, priority: i64) -> Result<()> {
        let held: u64 = self.pending.values().map(|d| d.reserved).sum();
        ensure!(
            extra <= self.limit.saturating_sub(held),
            "Track exceeds cache capacity"
        );
        let used: u64 =
            self.db
                .query_row("SELECT COALESCE(sum(bytes),0) FROM audio", [], |row| {
                    row.get::<_, i64>(0)
                })? as u64;
        let mut over = (used + held + extra).saturating_sub(self.limit);
        // Keep the most recent listen ahead of speculative prefetch. Older
        // tracks can still make room for the next track in a full cache.
        let priority = if priority == 0 {
            (self.clock - 1).max(0)
        } else {
            priority
        };
        while over > 0 {
            let (key, bytes): (String, u64) = self.db.query_row(
                "SELECT key,bytes FROM audio WHERE played<=?1 ORDER BY played,rowid LIMIT 1",
                [priority],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)),
            )?;
            self.evict(&key)?;
            over = over.saturating_sub(bytes);
        }
        Ok(())
    }

    pub fn evict(&self, key: &str) -> Result<()> {
        remove(&self.path(key, "media"))?;
        self.db.execute("DELETE FROM audio WHERE key=?1", [key])?;
        Ok(())
    }

    pub fn listen(&mut self, key: &str) -> Result<i64> {
        self.clock += 1;
        self.db.execute(
            "UPDATE audio SET played=?1 WHERE key=?2",
            params![self.clock, key],
        )?;
        Ok(self.clock)
    }

    pub fn lookup(&self, key: &str) -> Result<Option<File>> {
        let Some(bytes) = self
            .db
            .query_row("SELECT bytes FROM audio WHERE key=?1", [key], |r| {
                r.get::<_, i64>(0).map(|size| size as u64)
            })
            .optional()?
        else {
            return Ok(None);
        };
        let path = self.path(key, "media");
        if size(&path) != Some(bytes) {
            self.evict(key)?;
            return Ok(None);
        }
        Ok(Some(File::open(path)?))
    }

    pub fn start(&mut self, token: u128, key: &str, bytes: Option<u64>, played: i64) -> Result<()> {
        ensure!(
            self.limit > 0 && !self.pending.values().any(|d| d.key == key),
            "Unavailable"
        );
        let reserved = bytes.unwrap_or(0);
        self.make_room(reserved, played)?;
        let file = File::create(self.path(key, "part"))?;
        self.pending.insert(
            token,
            Download {
                file,
                key: key.to_owned(),
                reserved,
                written: 0,
            },
        );
        Ok(())
    }

    pub fn append(&mut self, token: u128, data: &[u8], played: i64) -> Result<()> {
        let Some(d) = self.pending.get(&token) else {
            anyhow::bail!("Cancelled")
        };
        let written = d.written + data.len() as u64;
        if written > d.reserved {
            // Chunked responses have no up-front length.
            let extra = (written - d.reserved)
                .max(256 * 1024)
                .min(self.limit.saturating_sub(d.reserved));
            ensure!(d.reserved + extra >= written, "Too large");
            self.make_room(extra, played)?;
            self.pending.get_mut(&token).unwrap().reserved += extra;
        }
        let d = self.pending.get_mut(&token).unwrap();
        d.file.write_all(data)?;
        d.written = written;
        Ok(())
    }

    pub fn finish(&mut self, token: u128, complete: bool, played: i64) -> Result<bool> {
        let Some(d) = self.pending.remove(&token) else {
            return Ok(false);
        };
        let part = self.path(&d.key, "part");
        drop(d.file);
        if !complete || d.written == 0 {
            remove(&part)?;
            return Ok(false);
        }
        let media = self.path(&d.key, "media");
        if let Err(e) = fs::rename(&part, &media) {
            remove(&part)?;
            return Err(e.into());
        }
        if let Err(e) = self.db.execute(
            "INSERT INTO audio(key,bytes,played) VALUES (?1,?2,?3)",
            params![d.key, d.written as i64, played],
        ) {
            remove(&media)?;
            return Err(e.into());
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn insert(store: &mut Store, key: &str, played: bool) -> Result<()> {
        let priority = if played { store.listen(key)? } else { 0 };
        store.start(1, key, Some(10), priority)?;
        store.append(1, &[42; 10], priority)?;
        assert!(store.finish(1, true, priority)?);
        Ok(())
    }

    #[test]
    fn restores_listen_order_and_cleans_orphans_before_eviction() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path())?;
        let [a, b, c, d] = ["a", "b", "c", "d"].map(|s| s.repeat(32));
        store.resize(50)?;
        insert(&mut store, &a, true)?;
        store
            .db
            .execute_batch("ALTER TABLE audio ADD COLUMN bands INTEGER NOT NULL DEFAULT 5")?;
        fs::write(store.path(&a, "bands"), [1; 5])?;
        insert(&mut store, &b, true)?;
        insert(&mut store, &c, false)?;
        insert(&mut store, &d, true)?;
        store.listen(&a)?;
        fs::remove_file(store.path(&d, "media"))?;
        fs::write(store.dir.join("orphan"), [0; 100])?;
        store.start(2, &"e".repeat(32), Some(5), 0)?;
        drop(store);

        let mut store = Store::open(dir.path())?;
        store.resize(35)?;
        assert_eq!(fs::read_dir(&store.dir)?.count(), 3);
        assert!(store.lookup(&d)?.is_none());
        assert!(store.lookup(&a)?.is_some());
        assert!(!store.path(&a, "bands").exists());
        store.resize(25)?;
        assert!(store.lookup(&c)?.is_none());
        assert!(store.lookup(&b)?.is_some());
        store.resize(15)?;
        assert!(store.lookup(&b)?.is_none());
        assert!(store.lookup(&a)?.is_some());
        store.resize(0)?;
        assert_eq!(fs::read_dir(&store.dir)?.count(), 0);
        Ok(())
    }

    #[test]
    fn partial_writes_and_prefetch_respect_budget() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut s = Store::open(dir.path())?;
        let key = "a".repeat(32);
        s.resize(20)?;
        insert(&mut s, &key, true)?;
        assert!(s.start(2, "huge", Some(21), i64::MAX).is_err());
        assert!(s.start(3, "next", Some(11), 0).is_err());
        assert!(s.lookup(&key)?.is_some());
        s.start(4, "first", Some(10), 0)?;
        s.append(4, &[1; 5], 0)?;
        assert!(s.start(5, "next", Some(11), i64::MAX).is_err());
        s.resize(10)?;
        assert!(!s.finish(4, true, 0)?);
        assert!(s.lookup(&key)?.is_some());
        s.start(6, "unknown", None, i64::MAX)?;
        s.append(6, &[0; 10], i64::MAX)?;
        assert!(s.append(6, &[0], i64::MAX).is_err());
        assert!(!s.finish(6, false, 0)?);
        assert_eq!(fs::read_dir(&s.dir)?.count(), 0);
        Ok(())
    }
}
