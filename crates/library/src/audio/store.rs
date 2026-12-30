use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Copy, Default)]
pub(super) struct Version {
    size: Option<i64>,
    duration: Option<f64>,
}

impl Version {
    fn changed(self, other: Self) -> bool {
        // Different endpoints can round the duration to whole seconds.
        self.size.zip(other.size).is_some_and(|(a, b)| a != b)
            || self
                .duration
                .zip(other.duration)
                .is_some_and(|(a, b)| (a - b).abs() > 1.)
    }
}

pub(super) struct Cached {
    pub file: File,
    pub bytes: u64,
    pub stale: bool,
}

struct Download {
    file: File,
    key: String,
    version: Version,
    reserved: u64,
    cursor: u64,
}

// The index is disposable and independent of the catalog and its migrations.
// Only complete recordings go into SQLite. Temporary files also consume budget.
pub(super) struct Store {
    dir: PathBuf,
    db: Connection,
    catalog: Option<Connection>,
    limit: u64,
    clock: i64,
    pending: HashMap<u128, Download>,
    orphans: usize,
    pub protected: Vec<String>,
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Files still present after a best-effort cleanup.
#[derive(Debug)]
pub struct PendingRemoval(pub usize);

impl std::fmt::Display for PendingRemoval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} audio cache file(s) could not be removed", self.0)
    }
}

impl std::error::Error for PendingRemoval {}

fn removed_all(pending: usize) -> Result<()> {
    ensure!(pending == 0, PendingRemoval(pending));
    Ok(())
}

// A Windows reader can deny deletion while the rest of the cache remains
// accessible. Try every entry and count the ones still on disk.
fn remove_orphans(dir: &Path, keep: &HashSet<PathBuf>) -> io::Result<usize> {
    let mut pending = 0;
    for item in fs::read_dir(dir)? {
        let removed = item.and_then(|item| {
            let path = item.path();
            if !keep.contains(&path) && !item.file_type()?.is_dir() {
                remove(&path)?;
            }
            Ok(())
        });
        pending += usize::from(removed.is_err());
    }
    Ok(pending)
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
        #[cfg(windows)]
        let root = root.canonicalize()?;
        let mut db = Connection::open(root.join("audio.sqlite"))?;
        let tx = db.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS audio (
            key TEXT PRIMARY KEY, bytes INTEGER NOT NULL, played INTEGER NOT NULL
        ); CREATE INDEX IF NOT EXISTS recency ON audio(played)",
        )?;
        // Preserve recordings and listen order from the precomputed visualizer.
        // reconcile() removes obsolete .bands files along with other orphans.
        if tx.column_exists(None, "audio", "bands")? {
            tx.execute_batch("ALTER TABLE audio DROP COLUMN bands")?;
        }
        // A saved recording uses the same file. Pinning only changes which
        // bytes count against automatic eviction, never the audio itself.
        if !tx.column_exists(None, "audio", "pinned")? {
            tx.execute_batch("ALTER TABLE audio ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0")?;
        }
        if !tx.column_exists(None, "audio", "source_size")? {
            tx.execute_batch(
                "ALTER TABLE audio ADD COLUMN source_size INTEGER;
                 ALTER TABLE audio ADD COLUMN duration REAL;
                 ALTER TABLE audio ADD COLUMN alternate INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        tx.commit()?;
        // Playback must also work without a catalog (or during a catalog write).
        let catalog =
            Connection::open_with_flags(root.join("muswag.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)
                .and_then(|db| {
                    db.busy_timeout(Duration::ZERO)?;
                    Ok(db)
                })
                .ok();
        let clock = db.query_row("SELECT COALESCE(max(played),0) FROM audio", [], |r| {
            r.get(0)
        })?;
        let mut store = Self {
            dir,
            db,
            catalog,
            clock,
            limit: 0,
            pending: HashMap::new(),
            orphans: 0,
            protected: Vec::new(),
        };
        store.reconcile()?;
        Ok(store)
    }

    fn path(&self, key: &str, suffix: &str) -> PathBuf {
        self.dir.join(format!("{key}.{suffix}"))
    }

    fn media(&self, key: &str, alternate: bool) -> PathBuf {
        self.path(key, if alternate { "alt.media" } else { "media" })
    }

    pub fn version(&self, id: &str) -> Version {
        let Some(db) = &self.catalog else {
            return Version::default();
        };
        db.prepare_cached(
            "SELECT json_extract(data,'$.size'),json_extract(data,'$.duration') FROM songs WHERE id=?1
             UNION ALL SELECT json_extract(data,'$.size'),json_extract(data,'$.duration')
             FROM favorite_info WHERE kind='song' AND id=?1 LIMIT 1"
        ).and_then(|mut stmt| stmt.query_row([id], |r| Ok(Version {
            size: r.get::<_,Option<i64>>(0)?.filter(|n| *n>0),
            duration: r.get::<_,Option<f64>>(1)?.filter(|n| *n>0. && n.is_finite()),
        }))).unwrap_or_default()
    }

    fn reconcile(&mut self) -> Result<()> {
        let mut keep = HashSet::new();
        let tx = self.db.unchecked_transaction()?;
        let mut stmt = tx.prepare("SELECT key,bytes,alternate FROM audio")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, bool>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        for (key, bytes, alternate) in rows {
            let audio = self.media(&key, alternate);
            if key.len() != 32
                || !key.bytes().all(|c| c.is_ascii_hexdigit())
                || bytes == 0
                || size(&audio) != Some(bytes)
            {
                tx.prepare_cached("DELETE FROM audio WHERE key=?1")?
                    .execute([&key])?;
                continue;
            }
            keep.insert(audio);
        }
        tx.commit()?;
        // Remove orphans before evicting even the least recently played entry.
        keep.extend(self.pending.values().map(|d| self.path(&d.key, "part")));
        // A locked orphan must not disable the entire store on launch.
        // Rebuild 'keep' on each retry in case a new download reused a name.
        self.orphans = remove_orphans(&self.dir, &keep)?;
        Ok(())
    }

    pub fn enabled(&self) -> bool {
        self.limit != 0
    }

    pub fn set_pinned(&self, key: &str, pinned: bool) -> Result<bool> {
        let found = self.db.execute(
            "UPDATE audio SET pinned=?2 WHERE key=?1",
            params![key, pinned],
        )? != 0;
        if !pinned {
            self.make_room(0, i64::MAX, None)?;
        }
        Ok(found)
    }

    pub fn clear(&mut self) -> Result<()> {
        self.pending.clear();
        self.limit = 0;
        let index = self.db.execute("DELETE FROM audio", []);
        self.orphans = remove_orphans(&self.dir, &HashSet::new())?;
        index?;
        removed_all(self.orphans)
    }

    /// The disposable index itself may be unavailable at sign-out.
    pub fn clear_unavailable(root: &Path) -> Result<()> {
        let dir = root.join("audio");
        if dir.try_exists()? {
            ensure!(
                fs::symlink_metadata(&dir)?.is_dir(),
                "Invalid audio directory"
            );
            removed_all(remove_orphans(&dir, &HashSet::new())?)?;
        }
        Ok(())
    }

    pub fn resize(&mut self, limit: u64) -> Result<()> {
        if limit == 0 {
            // Stop serving automatic recordings immediately, even when an
            // external reader temporarily prevents physically deleting one.
            self.limit = 0;
            self.pending.clear();
            self.db.execute("DELETE FROM audio WHERE pinned=0", [])?;
            self.reconcile()?;
            return removed_all(self.orphans);
        }
        let shrinking = limit < self.limit && self.accounted_bytes()? > limit;
        if shrinking {
            // Preserve a growing foreground recording when it still fits.
            // A smaller budget should not force an unnecessary reconnect.
            let current = self.protected.first();
            self.pending
                .retain(|_, d| current == Some(&d.key) && d.reserved <= limit);
        }
        self.limit = limit;
        if shrinking || self.orphans != 0 {
            self.reconcile()?;
        }
        removed_all(self.orphans + self.trim(0, i64::MAX, None)?)
    }

    fn accounted_bytes(&self) -> Result<u64> {
        let used: u64 = self.db.query_row(
            "SELECT COALESCE(sum(bytes),0) FROM audio WHERE pinned=0",
            [],
            |row| row.get::<_, i64>(0),
        )? as u64;
        Ok(used + self.pending.values().map(|d| d.reserved).sum::<u64>())
    }

    fn make_room(&self, extra: u64, priority: i64, keep: Option<&str>) -> Result<()> {
        removed_all(self.trim(extra, priority, keep)?)
    }

    fn trim(&self, extra: u64, priority: i64, keep: Option<&str>) -> Result<usize> {
        ensure!(extra <= self.limit, "Track exceeds cache capacity");
        let mut over = self.accounted_bytes()?.saturating_sub(self.limit - extra);
        // Keep the most recent listen ahead of speculative prefetch. Older
        // tracks can still make room for the next track in a full cache.
        if over == 0 {
            return Ok(0);
        }
        let speculative = priority == 0;
        let ceiling = if speculative {
            (self.clock - 1).max(0)
        } else {
            priority
        };
        // Plan first. A prefetch that cannot fit must not partially empty
        // the cache or evict another member of the playback window.
        let mut victims = Vec::new();
        let mut stmt = self.db.prepare(
            "SELECT key,bytes,alternate FROM audio WHERE pinned=0 AND played<=?1 ORDER BY played,rowid",
        )?;
        let rows = stmt.query_map([ceiling], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)? as u64,
                r.get::<_, bool>(2)?,
            ))
        })?;
        for row in rows {
            let (key, bytes, alternate) = row?;
            if speculative && self.protected.contains(&key)
                || keep == Some(&key)
                || keep.is_some() && self.pending.values().any(|d| d.key == key)
            {
                continue;
            }
            victims.push((key, alternate));
            over = over.saturating_sub(bytes);
            if over == 0 {
                break;
            }
        }
        ensure!(over == 0, "Insufficient cache space");
        drop(stmt);
        let tx = self.db.unchecked_transaction()?;
        let mut pending = 0;
        for (key, alternate) in victims {
            if let Err(e) = self.evict(&key, alternate) {
                if !e.is::<io::Error>() {
                    tx.commit()?;
                    return Err(e);
                }
                pending += 1;
            }
        }
        // A later filesystem error cannot roll back files already removed.
        tx.commit()?;
        Ok(pending)
    }

    pub fn invalidate(&self, key: &str) -> Result<()> {
        // A player failure alone must never delete a user-saved file.
        if let Some(alternate) = self
            .db
            .query_row(
                "SELECT alternate FROM audio WHERE key=?1 AND pinned=0",
                [key],
                |r| r.get(0),
            )
            .optional()?
        {
            self.evict(key, alternate)?;
        }
        Ok(())
    }

    fn evict(&self, key: &str, alternate: bool) -> Result<()> {
        remove(&self.media(key, alternate))?;
        self.db
            .prepare_cached("DELETE FROM audio WHERE key=?1")?
            .execute([key])?;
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

    pub fn lookup(&self, key: &str, version: Version) -> Result<Option<Cached>> {
        let Some((bytes, alternate, pinned, saved)) = self
            .db
            .prepare_cached(
                "SELECT bytes,alternate,pinned,source_size,duration FROM audio WHERE key=?1",
            )?
            .query_row([key], |r| {
                Ok((
                    r.get::<_, i64>(0)? as u64,
                    r.get::<_, bool>(1)?,
                    r.get::<_, bool>(2)?,
                    Version {
                        size: r.get(3)?,
                        duration: r.get(4)?,
                    },
                ))
            })
            .optional()?
        else {
            return Ok(None);
        };
        let path = self.media(key, alternate);
        if size(&path) != Some(bytes) {
            self.evict(key, alternate)?;
            return Ok(None);
        }
        let file = File::open(path)?;
        let changed = saved.changed(version);
        if !changed
            && (saved.size.is_none() && version.size.is_some()
                || saved.duration.is_none() && version.duration.is_some())
        {
            // Adopt previously unknown metadata without invalidating old
            // profiles, or requiring an online connection on upgrade.
            let _ = self.db.execute(
                "UPDATE audio SET source_size=coalesce(source_size,?1),duration=coalesce(duration,?2)
                 WHERE key=?3", params![version.size, version.duration, key]);
        }
        Ok(Some(Cached {
            file,
            bytes,
            stale: !pinned && changed,
        }))
    }

    pub fn start(
        &mut self,
        token: u128,
        key: &str,
        bytes: Option<u64>,
        played: i64,
        version: Version,
    ) -> Result<File> {
        ensure!(
            self.limit > 0 && !self.pending.values().any(|d| d.key == key),
            "Unavailable"
        );
        let reserved = bytes.unwrap_or(0);
        self.make_room(reserved, played, Some(key))?;
        let path = self.path(key, "part");
        let file = File::create(&path)?;
        let reader = File::open(&path).inspect_err(|_| {
            let _ = remove(&path);
        })?;
        self.pending.insert(
            token,
            Download {
                file,
                key: key.to_owned(),
                version,
                reserved,
                cursor: 0,
            },
        );
        Ok(reader)
    }

    pub fn write(&mut self, token: u128, offset: u64, data: &[u8], played: i64) -> Result<()> {
        let Some(d) = self.pending.get(&token) else {
            anyhow::bail!("Cancelled")
        };
        let written = offset + data.len() as u64;
        if written > d.reserved {
            // Chunked responses have no up-front length.
            let extra = (written - d.reserved)
                .max(256 * 1024)
                .min(self.limit.saturating_sub(d.reserved));
            ensure!(d.reserved + extra >= written, "Too large");
            self.make_room(extra, played, Some(&d.key))?;
            self.pending.get_mut(&token).unwrap().reserved += extra;
        }
        let d = self.pending.get_mut(&token).unwrap();
        if d.cursor != offset {
            d.file.seek(SeekFrom::Start(offset))?;
        }
        d.file.write_all(data)?;
        d.cursor = written;
        Ok(())
    }

    pub fn finish(&mut self, token: u128, length: Option<u64>, played: i64) -> Result<bool> {
        let Some(d) = self.pending.remove(&token) else {
            return Ok(false);
        };
        let part = self.path(&d.key, "part");
        drop(d.file);
        let Some(length) = length.filter(|&n| n > 0 && size(&part) == Some(n)) else {
            remove(&part)?;
            return Ok(false);
        };
        // A crash before the SQLite commit must leave the previous complete
        // file readable. Alternate paths and let reconcile remove any orphan.
        let previous = self
            .db
            .query_row(
                "SELECT alternate,pinned FROM audio WHERE key=?1",
                [&d.key],
                |r| Ok((r.get::<_, bool>(0)?, r.get::<_, bool>(1)?)),
            )
            .optional()
            .inspect_err(|_| {
                let _ = remove(&part);
            })?;
        if matches!(previous, Some((_, true))) {
            remove(&part)?;
            return Ok(false);
        }
        let alternate = matches!(previous, Some((false, _)));
        let media = self.media(&d.key, alternate);
        if let Err(e) = fs::rename(&part, &media) {
            remove(&part)?;
            return Err(e.into());
        }
        if let Err(e) = self.db.execute(
            "INSERT INTO audio(key,bytes,played,source_size,duration,alternate) VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(key) DO UPDATE SET bytes=excluded.bytes,played=max(played,excluded.played),
             source_size=excluded.source_size,duration=excluded.duration,alternate=excluded.alternate",
            params![d.key, length as i64, played, d.version.size, d.version.duration, alternate],
        ) {
            remove(&media)?;
            return Err(e.into());
        }
        if previous.is_some() {
            let _ = remove(&self.media(&d.key, !alternate));
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn insert(store: &mut Store, key: &str, played: bool) -> Result<()> {
        let priority = if played { store.listen(key)? } else { 0 };
        store.start(1, key, Some(10), priority, Default::default())?;
        store.write(1, 0, &[42; 10], priority)?;
        assert!(store.finish(1, Some(10), priority)?);
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn locked_files_do_not_block_other_evictions_or_disable_the_store() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        // Deny FILE_SHARE_DELETE, as another app scanning a download might.
        let hold = |path| File::options().read(true).share_mode(3).open(path);
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path())?;
        let [a, b, c, saved] = ["a", "b", "c", "d"].map(|s| s.repeat(32));
        store.resize(50)?;
        for key in [&a, &b, &c, &saved] {
            insert(&mut store, key, true)?;
        }
        store.set_pinned(&saved, true)?;
        let locked = hold(store.media(&a, false))?;
        let error = store.resize(10).unwrap_err();
        assert_eq!(error.downcast::<PendingRemoval>()?.0, 1);
        assert!(!store.media(&b, false).exists());
        assert!(store.media(&c, false).exists());
        let error = store.resize(0).unwrap_err();
        assert_eq!(error.downcast::<PendingRemoval>()?.0, 1);
        assert!(!store.enabled());
        assert!(store.lookup(&a, Default::default())?.is_none());
        assert!(!store.media(&c, false).exists());
        assert!(store.media(&saved, false).exists());
        drop(locked);
        store.resize(0)?;
        assert!(!store.media(&a, false).exists());
        assert!(store.media(&saved, false).exists());

        let orphan = store.path(&a, "part");
        fs::write(&orphan, [0; 4])?;
        let locked = hold(orphan.clone())?;
        drop(store);
        let mut store = Store::open(dir.path())?;
        assert!(store.resize(50).is_err());
        assert!(store.enabled());
        assert!(store.lookup(&saved, Default::default())?.is_some());
        assert!(store.clear().is_err());
        assert!(!store.media(&saved, false).exists());
        assert!(store.lookup(&saved, Default::default())?.is_none());
        drop(locked);
        store.clear()?;
        assert!(!orphan.exists());
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn sign_out_forgets_locked_audio_and_retry_preserves_new_downloads() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path())?;
        let [a, b, c] = ["a", "b", "c"].map(|s| s.repeat(32));
        store.resize(50)?;
        insert(&mut store, &a, true)?;
        insert(&mut store, &b, true)?;
        let locked = File::options()
            .read(true)
            .share_mode(3)
            .open(store.media(&a, false))?;
        assert!(store.clear().is_err());
        assert_eq!(store.accounted_bytes()?, 0);
        assert!(store.lookup(&a, Default::default())?.is_none());
        assert!(!store.media(&b, false).exists());
        assert!(store.resize(50).is_err());
        insert(&mut store, &c, true)?;
        drop(locked);
        store.resize(50)?;
        assert!(!store.media(&a, false).exists());
        assert!(store.lookup(&c, Default::default())?.is_some());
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
        store.start(2, &"e".repeat(32), Some(5), 0, Default::default())?;
        drop(store);

        let mut store = Store::open(dir.path())?;
        store.resize(35)?;
        assert_eq!(fs::read_dir(&store.dir)?.count(), 3);
        assert!(store.lookup(&d, Default::default())?.is_none());
        assert!(store.lookup(&a, Default::default())?.is_some());
        assert!(!store.path(&a, "bands").exists());
        store.resize(25)?;
        assert!(store.lookup(&c, Default::default())?.is_none());
        assert!(store.lookup(&b, Default::default())?.is_some());
        store.resize(15)?;
        assert!(store.lookup(&b, Default::default())?.is_none());
        assert!(store.lookup(&a, Default::default())?.is_some());
        store.resize(0)?;
        assert_eq!(fs::read_dir(&store.dir)?.count(), 0);
        Ok(())
    }

    #[test]
    fn legacy_recording_adopts_metadata_and_survives_failed_replacement() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let key = "a".repeat(32);
        fs::create_dir(dir.path().join("audio"))?;
        let original = dir.path().join("audio").join(format!("{key}.media"));
        fs::write(&original, b"old")?;
        let db = Connection::open(dir.path().join("audio.sqlite"))?;
        db.execute_batch("CREATE TABLE audio(key TEXT PRIMARY KEY,bytes INTEGER NOT NULL,played INTEGER NOT NULL)")?;
        db.execute("INSERT INTO audio VALUES(?1,3,7)", [&key])?;
        drop(db);
        let mut s = Store::open(dir.path())?;
        let version = Version {
            size: Some(50),
            duration: Some(120.),
        };
        assert!(!s.lookup(&key, version)?.unwrap().stale);
        let new = Version {
            size: Some(70),
            ..version
        };
        assert!(s.lookup(&key, new)?.unwrap().stale);
        // Both versions consume budget until the pointer changes.
        s.resize(5)?;
        assert!(s.start(1, &key, Some(3), i64::MAX, new).is_err());
        assert_eq!(fs::read(&original)?, b"old");
        s.resize(6)?;
        s.db.execute_batch(
            "CREATE TEMP TRIGGER fail_write BEFORE UPDATE ON audio
            BEGIN SELECT RAISE(FAIL,'index unavailable'); END;",
        )?;
        s.start(1, &key, Some(3), i64::MAX, new)?;
        s.write(1, 0, b"new", i64::MAX)?;
        assert!(s.finish(1, Some(3), 0).is_err());
        assert_eq!(fs::read(&original)?, b"old");
        // A crash between moving a new file and committing it leaves an orphan.
        fs::write(s.media(&key, true), b"bad")?;
        drop(s);
        let mut s = Store::open(dir.path())?;
        assert!(s.lookup(&key, new)?.unwrap().stale);
        assert!(!s.media(&key, true).exists());
        s.resize(6)?;
        s.start(2, &key, Some(3), 0, new)?;
        s.write(2, 0, b"new", 0)?;
        assert!(s.finish(2, Some(3), 0)?);
        assert_eq!(fs::read(s.media(&key, true))?, b"new");
        assert!(!original.exists());
        assert_eq!(
            s.db.query_row("SELECT played FROM audio", [], |r| r.get::<_, i64>(0))?,
            7
        );
        s.resize(0)?;
        assert_eq!(fs::read_dir(s.dir)?.count(), 0);
        Ok(())
    }

    #[test]
    fn partial_writes_and_prefetch_respect_budget() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut s = Store::open(dir.path())?;
        let key = "a".repeat(32);
        s.resize(20)?;
        insert(&mut s, &key, true)?;
        assert!(
            s.start(2, "huge", Some(21), i64::MAX, Default::default())
                .is_err()
        );
        assert!(s.start(3, "next", Some(11), 0, Default::default()).is_err());
        assert!(s.lookup(&key, Default::default())?.is_some());
        s.start(4, "first", Some(10), 0, Default::default())?;
        s.write(4, 0, &[1; 5], 0)?;
        assert!(
            s.start(5, "next", Some(11), i64::MAX, Default::default())
                .is_err()
        );
        s.resize(10)?;
        assert!(!s.finish(4, Some(10), 0)?);
        assert!(s.lookup(&key, Default::default())?.is_some());
        s.start(6, "unknown", None, i64::MAX, Default::default())?;
        s.write(6, 0, &[0; 10], i64::MAX)?;
        assert!(s.write(6, 10, &[0], i64::MAX).is_err());
        assert!(!s.finish(6, None, 0)?);
        assert_eq!(fs::read_dir(&s.dir)?.count(), 0);
        Ok(())
    }
}
