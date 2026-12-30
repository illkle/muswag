//! Download without a write lock, then publish the catalog and its scan token
//! together. A failed download or transaction leaves the last good view intact.
use crate::{Client, Library, Record, Snapshot, catalog::replace_playlists, songs::sort_key};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, params};
use std::collections::{HashMap, HashSet};

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Only the album detail pass knows its final count before it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogProgress {
    Artists,
    Albums(usize),
    Songs(usize),
    AlbumTracks { completed: usize, total: usize },
    Saving,
}

impl std::fmt::Display for CatalogProgress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Artists => f.write_str("Reading artists…"),
            Self::Albums(count) => write!(f, "Reading albums… {count}"),
            Self::Songs(count) => write!(f, "Reading songs… {count}"),
            Self::AlbumTracks { completed, total } => {
                write!(f, "Reading albums… {completed}/{total}")
            }
            Self::Saving => f.write_str("Saving library…"),
        }
    }
}

/// Which absence claims a catalog read can make. Only a complete song
/// enumeration can establish that a standalone track has disappeared.
pub(crate) enum ScanCoverage {
    AllSongs,
    AlbumDelta { unchanged: HashSet<String> },
    AlbumFallback,
}

impl ScanCoverage {
    pub(crate) fn replaces_album(&self, id: &str) -> bool {
        match self {
            Self::AllSongs | Self::AlbumFallback => true,
            Self::AlbumDelta { unchanged } => !unchanged.contains(id),
        }
    }

    fn saved_token<'a>(&self, token: Option<&'a str>) -> Option<&'a str> {
        match self {
            Self::AllSongs | Self::AlbumDelta { .. } => token,
            // Retry song enumeration even if the server scan hasn't changed.
            Self::AlbumFallback => None,
        }
    }
}

// Request start time in microseconds, monotonic even across clock adjustments.
static LAST_START: AtomicI64 = AtomicI64::new(0);
pub(crate) fn init_clock(db: &Connection) -> Result<()> {
    let last = db.query_row(
        "SELECT max(coalesce((SELECT max(requested_at) FROM album_updates),0),
                    coalesce((SELECT max(requested_at) FROM artist_pages),0))",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    LAST_START.fetch_max(last, Ordering::Relaxed);
    Ok(())
}
pub(crate) fn request_time() -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as i64;
    let prev = LAST_START
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |last| {
            Some(now.max(last + 1))
        })
        .unwrap();
    now.max(prev + 1)
}

impl Library {
    /// Shared by this profile's sync connections. The command loop can try
    /// this lock before dispatching writes and continue servicing WAL reads
    /// and playback during a bulk commit. Never hold it for network I/O.
    pub fn publication_lock(&self) -> std::sync::Arc<std::sync::Mutex<crate::Publication>> {
        self.publication.clone()
    }

    /// A separate WAL connection keeps network requests and bulk SQL off the
    /// command worker. Only the short publication transaction takes a write lock.
    pub fn sync_connection(&self) -> Result<Self> {
        let path = self.db.path().context("Library has no backing file")?;
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;")?;
        Ok(Self {
            db,
            publication: self.publication.clone(),
            search_keys: Default::default(),
        })
    }

    /// Sync artists, albums and songs, and return whether any changed. Playlist
    /// refresh runs independently so it can fail without blocking the catalog.
    pub fn sync_from(&mut self, client: &Client, progress: impl Fn(String)) -> Result<bool> {
        self.sync_catalog(client, false, progress)
    }

    /// Force a fresh song enumeration when repairing a previously incomplete catalog.
    pub fn sync_catalog(
        &mut self,
        client: &Client,
        force: bool,
        progress: impl Fn(String),
    ) -> Result<bool> {
        self.sync_catalog_with_progress(client, force, |stage| progress(stage.to_string()))
    }

    pub fn sync_catalog_with_progress(
        &mut self,
        client: &Client,
        force: bool,
        progress: impl Fn(CatalogProgress),
    ) -> Result<bool> {
        let started = request_time();
        let token = client.scan_token();
        let incremental =
            !force && token.is_some() && self.load::<Option<String>>("server_scan")? == token;
        let baseline = if incremental {
            Some(
                self.db
                    .prepare("SELECT id,data FROM albums")?
                    .query_map([], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?
                    .collect::<rusqlite::Result<HashMap<_, _>>>()?,
            )
        } else {
            None
        };
        let (snapshot, coverage) = client.download(baseline, &progress)?;
        progress(CatalogProgress::Saving);
        self.publish(&snapshot, coverage, token.as_deref(), None, started)
    }

    pub fn replace(&mut self, catalog: &Snapshot) -> Result<()> {
        self.publish(
            catalog,
            ScanCoverage::AllSongs,
            None,
            Some(&catalog.playlists),
            request_time(),
        )?;
        Ok(())
    }

    fn publish(
        &mut self,
        catalog: &Snapshot,
        coverage: ScanCoverage,
        token: Option<&str>,
        playlists: Option<&[crate::Playlist]>,
        started: i64,
    ) -> Result<bool> {
        let mut ids = HashSet::with_capacity(catalog.songs.len());
        ensure!(
            catalog.songs.iter().all(|song| ids.insert(&song.id)),
            "Duplicate track in library response"
        );
        let ids = serde_json::to_string(&ids)?;
        let albums = ids_json(&catalog.albums)?;
        let artists = ids_json(&catalog.artists)?;
        let publication = self.publication.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(!publication.closed, "Library session closed");
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let protected = tx
            .prepare("SELECT id FROM album_updates WHERE requested_at>?")?
            .query_map([started], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?;
        if protected.contains("") {
            return Ok(false);
        }
        let protected_songs = if protected.is_empty() {
            HashSet::new()
        } else {
            tx.prepare(
                "SELECT id FROM songs WHERE album IN (SELECT id FROM album_updates WHERE requested_at>?1)
                 UNION ALL SELECT id FROM song_deletions WHERE requested_at>?1",
            )?
            .query_map([started], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?
        };
        let retired = crate::search::cache_path(&tx)?;
        let previous = tx.total_changes();
        if !matches!(coverage, ScanCoverage::AllSongs) {
            // Restrict deletion to albums that disappeared or whose complete
            // replacement track list was fetched. Preserve standalone songs.
            let mut changed = tx
                .prepare("SELECT id FROM albums WHERE id NOT IN (SELECT value FROM json_each(?))")?
                .query_map([&albums], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            changed.extend(
                catalog
                    .albums
                    .iter()
                    .filter(|a| coverage.replaces_album(&a.id))
                    .map(|a| a.id.clone()),
            );
            if !changed.is_empty() {
                tx.execute(
                    "DELETE FROM songs WHERE album IN (SELECT value FROM json_each(?1))
                         AND id NOT IN (SELECT value FROM json_each(?2))
                         AND album NOT IN (SELECT id FROM album_updates WHERE requested_at>?3)",
                    params![serde_json::to_string(&changed)?, ids, started],
                )?;
            }
        } else {
            tx.execute(
                "DELETE FROM songs WHERE id NOT IN (SELECT value FROM json_each(?))
                 AND album NOT IN (SELECT id FROM album_updates WHERE requested_at>?)",
                params![ids, started],
            )?;
        }
        tx.execute(
            "DELETE FROM albums WHERE id NOT IN (SELECT value FROM json_each(?))
             AND id NOT IN (SELECT id FROM album_updates WHERE requested_at>?)",
            params![albums, started],
        )?;
        tx.execute(
            "DELETE FROM artists WHERE id NOT IN (SELECT value FROM json_each(?))",
            [artists],
        )?;
        let keep_song =
            |s: &&Record| !protected.contains(&s.album_id) && !protected_songs.contains(&s.id);
        upsert_songs(&tx, catalog.songs.iter().filter(keep_song))?;
        upsert_metadata(
            &tx,
            catalog.albums.iter().filter(|a| !protected.contains(&a.id)),
            &catalog.artists,
        )?;
        // An older scan can assign a protected or deleted track to a different
        // album. That album's count must match the tracks we actually kept.
        if !protected_songs.is_empty() {
            let partial: HashSet<_> = catalog
                .songs
                .iter()
                .filter(|s| protected_songs.contains(&s.id) && !protected.contains(&s.album_id))
                .map(|s| &s.album_id)
                .collect();
            for id in partial {
                repair_album(&tx, id)?;
            }
        }
        let changed = previous != tx.total_changes();
        if changed {
            invalidate_catalog(&tx)?;
            tx.execute(
                "DELETE FROM refresh_times WHERE resource LIKE 'album/%'
                AND NOT EXISTS(SELECT 1 FROM albums WHERE id=substr(resource,7))",
                [],
            )?;
        }
        tx.execute(
            "DELETE FROM album_updates WHERE id<>'' AND requested_at<=?",
            [started],
        )?;
        tx.execute(
            "DELETE FROM song_deletions WHERE requested_at<=?",
            [started],
        )?;
        tx.execute(
            "INSERT INTO album_updates VALUES('',?)
             ON CONFLICT(id) DO UPDATE SET requested_at=excluded.requested_at WHERE requested_at<>excluded.requested_at",
            [started],
        )?;
        crate::personal::catalog_counts(&tx, catalog, &protected, &protected_songs)?;
        if let Some(playlists) = playlists {
            replace_playlists(&tx, playlists)?;
        }
        // The new catalog replaces older artist discoveries. Leave pages that
        // were opened during the scan intact, including their cache timers.
        let expired = tx.execute(
            "DELETE FROM refresh_times WHERE resource IN (
                SELECT 'artist/'||id FROM artist_pages WHERE requested_at<=? AND extras<>'[]')",
            [started],
        )?;
        tx.execute("DELETE FROM artist_pages WHERE requested_at<=?", [started])?;
        let pruned = crate::personal::prune_info(&tx)?.any;
        tx.execute(
            "INSERT INTO state VALUES ('server_scan',?)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE value<>excluded.value",
            [serde_json::to_string(&coverage.saved_token(token))?],
        )?;
        let search_changed = changed && retired != crate::search::cache_path(&tx)?;
        tx.commit()?;
        drop(publication);
        if search_changed {
            self.search_keys = Default::default();
            crate::search::retire(retired);
        }
        Ok(changed || pruned || expired > 0)
    }
}

pub(crate) fn invalidate_catalog(db: &Connection) -> Result<()> {
    // Logout clears state. The first catalog write may be a single album.
    db.execute_batch(
        "INSERT OR IGNORE INTO state VALUES ('search_generation',random());
         DELETE FROM state WHERE key='songs_snapshot';
         INSERT INTO state VALUES('catalog_revision',1)
             ON CONFLICT(key) DO UPDATE SET value=value+1;",
    )?;
    Ok(())
}

fn ids_json(rows: &[Record]) -> Result<String> {
    Ok(serde_json::to_string(
        &rows.iter().map(|r| &r.id).collect::<Vec<_>>(),
    )?)
}

// A track moved to another album. Keep the old album's summary consistent
// and force a detail refresh on the next open, even with a long page TTL.
fn repair_album(db: &Connection, id: &str) -> Result<()> {
    db.execute(
        "UPDATE albums SET data=json_set(data,
            '$.count',(SELECT count(*) FROM songs WHERE album=?1),
            '$.duration',coalesce((SELECT sum(json_extract(data,'$.duration')) FROM songs WHERE album=?1),0))
         WHERE id=?1",
        [id],
    )?;
    db.execute("DELETE FROM refresh_times WHERE resource='album/'||?", [id])?;
    Ok(())
}

pub(crate) struct AlbumChange {
    pub changed: bool,
    pub moved_from: Vec<String>,
}

/// Called inside the transaction that publishes annotations and the page timer.
/// None means the entire reply is obsolete, including its hearts and counts.
pub(crate) fn replace_album(
    db: &Connection,
    album: &Record,
    songs: &[Record],
    started: i64,
) -> Result<Option<AlbumChange>> {
    let id = &album.id;
    let ids = ids_json(songs)?;
    if db
        .prepare(
            "SELECT 1 FROM album_updates WHERE id IN ('',?1) AND requested_at>?2
         UNION ALL SELECT 1 FROM json_each(?3) j
             CROSS JOIN songs s ON s.id=j.value CROSS JOIN album_updates a ON a.id=s.album
             WHERE a.requested_at>?2
         UNION ALL SELECT 1 FROM json_each(?3) j
             CROSS JOIN song_deletions d ON d.id=j.value WHERE d.requested_at>?2",
        )?
        .exists(params![id, started, ids])?
    {
        return Ok(None);
    }
    let moved_from = db
        .prepare(
            "SELECT DISTINCT s.album FROM json_each(?1) j CROSS JOIN songs s
         ON s.id=j.value WHERE s.album NOT IN ('',?2)",
        )?
        .query_map(params![ids, id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut stamp = db.prepare("INSERT OR REPLACE INTO album_updates VALUES(?,?)")?;
    stamp.execute(params![id, started])?;
    for old in &moved_from {
        stamp.execute(params![old, started])?;
    }
    db.execute(
        "INSERT OR REPLACE INTO song_deletions
         SELECT id,? FROM songs WHERE album=? AND id NOT IN (SELECT value FROM json_each(?))",
        params![started, id, ids],
    )?;
    db.execute(
        "DELETE FROM song_deletions WHERE id IN (SELECT value FROM json_each(?))",
        [&ids],
    )?;
    let before = db.total_changes();
    db.execute(
        "DELETE FROM songs WHERE album=? AND id NOT IN (SELECT value FROM json_each(?))",
        params![id, ids],
    )?;
    upsert_songs(db, songs)?;
    upsert_metadata(db, std::iter::once(album), &[])?;
    for old in &moved_from {
        repair_album(db, old)?;
    }
    Ok(Some(AlbumChange {
        changed: db.total_changes() != before,
        moved_from,
    }))
}

fn upsert_songs<'a>(db: &Connection, songs: impl IntoIterator<Item = &'a Record>) -> Result<()> {
    // Amortize SQLite's statement journal for the search triggers. RETURNING
    // limits credit maintenance to records actually inserted or changed.
    let mut clear = db.prepare("DELETE FROM credits WHERE song=?")?;
    let mut credit = db.prepare("INSERT OR IGNORE INTO credits VALUES(?,?)")?;
    let mut songs = songs.into_iter();
    const BATCH: usize = 64;
    let mut batch = Vec::with_capacity(BATCH);
    loop {
        batch.clear();
        batch.extend(songs.by_ref().take(BATCH));
        if batch.is_empty() {
            break;
        }
        let values = vec!["(?,?,?,?,?,?,?,?,?)"; batch.len()].join(",");
        let mut add = db.prepare_cached(&format!(
            "INSERT INTO songs VALUES {values}
             ON CONFLICT(id) DO UPDATE SET data=excluded.data, album=excluded.album, artist=excluded.artist,
             disc=excluded.disc, track=excluded.track, title_key=excluded.title_key,
             artist_key=excluded.artist_key, album_key=excluded.album_key WHERE data<>excluded.data
             RETURNING id"
        ))?;
        let mut credits = HashMap::with_capacity(batch.len());
        for (i, s) in batch.iter().enumerate() {
            let album = s.album_sort_key();
            let artist = format!("{}\x01{album}", sort_key(&s.artist));
            let args = params![
                s.id,
                serde_json::to_string(s)?,
                s.album_id,
                s.artist_id,
                s.disc.map(|i| i as i64),
                s.track.map(|i| i as i64),
                sort_key(&s.title),
                artist,
                album
            ];
            for (j, value) in args.iter().enumerate() {
                add.raw_bind_parameter(i * args.len() + j + 1, value)?;
            }
            credits.insert(s.id.as_str(), &s.credits);
        }
        let mut rows = add.raw_query();
        while let Some(row) = rows.next()? {
            let song = row.get_ref(0)?.as_str()?;
            clear.execute([song])?;
            for id in credits[song] {
                credit.execute([id.as_str(), song])?;
            }
        }
    }
    Ok(())
}

fn upsert_metadata<'a>(
    db: &Connection,
    albums: impl IntoIterator<Item = &'a Record>,
    artists: &[Record],
) -> Result<()> {
    let mut album = db.prepare(
        "INSERT INTO albums VALUES(?,?,?,?,?,?)
        ON CONFLICT(id) DO UPDATE SET data=excluded.data,artist=excluded.artist,sort_artist=excluded.sort_artist,
        released=excluded.released,added=excluded.added WHERE data<>excluded.data",
    )?;
    let mut clear = db.prepare("DELETE FROM album_coowners WHERE album=?")?;
    let mut owner = db.prepare("INSERT OR IGNORE INTO album_coowners VALUES(?,?)")?;
    for a in albums {
        if album.execute(params![
            a.id,
            serde_json::to_string(a)?,
            a.artist_id,
            sort_key(&a.artist),
            a.release,
            a.added
        ])? != 0
        {
            clear.execute([&a.id])?;
            for id in &a.album_artist_ids {
                owner.execute([id, &a.id])?;
            }
        }
    }
    let mut artist = db.prepare(
        "INSERT INTO artists VALUES(?,?,?)
        ON CONFLICT(id) DO UPDATE SET data=excluded.data,name=excluded.name WHERE data<>excluded.data",
    )?;
    for a in artists {
        artist.execute(params![a.id, serde_json::to_string(a)?, sort_key(&a.title)])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Change, Playlist};

    fn record(id: &str, album: &str, artist: &str) -> Record {
        Record {
            id: id.into(),
            album_id: album.into(),
            credits: vec![artist.into()],
            ..Default::default()
        }
    }

    #[test]
    fn song_batches_replace_only_the_changed_credits_across_boundaries() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Library::open(dir.path(), None)?;
        let mut catalog = Snapshot {
            songs: (0..130)
                .map(|i| record(&format!("{i:03}"), "a", "original"))
                .collect(),
            ..Default::default()
        };
        db.replace(&catalog)?;
        for i in [0, 63, 64, 129] {
            catalog.songs[i].credits = vec!["guest".into()];
        }
        db.replace(&catalog)?;
        let guest = db.artist("guest")?;
        assert_eq!(
            guest.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["000", "063", "064", "129"]
        );
        assert_eq!(db.artist("original")?.len(), 126);
        Ok(())
    }

    #[test]
    fn older_scan_keeps_newer_album_including_its_timer_and_updates_the_rest() -> Result<()> {
        use crate::personal::{Resource, Update};
        for coverage in [
            ScanCoverage::AllSongs,
            ScanCoverage::AlbumDelta {
                unchanged: HashSet::new(),
            },
            ScanCoverage::AlbumFallback,
        ] {
            let dir = tempfile::tempdir()?;
            let mut db = Library::open(dir.path(), None)?;
            let mut writer = db.sync_connection()?;
            let start = request_time();
            for id in ["a", "new-release"] {
                let r = Resource::Album(id.to_owned());
                let mut detail = Update::default();
                detail.requested_at = request_time();
                detail.album(
                    id,
                    &serde_json::json!({
                        "id":id,"name":"Fresh","songCount":1,
                        "song":[{"id":format!("fresh-{id}")}]
                    }),
                )?;
                db.apply_personal(&r, detail, 101)?;
            }
            let catalog = Snapshot {
                albums: vec![record("a", "", ""), record("b", "", "")],
                songs: vec![record("old", "a", ""), record("other", "b", "")],
                ..Default::default()
            };
            assert!(writer.publish(&catalog, coverage, Some("scan"), None, start)?);
            assert_eq!(db.album_info("a")?.unwrap().title, "Fresh");
            assert_eq!(db.album_song_ids("a")?, ["fresh-a"]);
            assert_eq!(db.album_song_ids("new-release")?, ["fresh-new-release"]);
            assert_eq!(db.album_song_ids("b")?, ["other"]);
            assert!(db.fresh(&Resource::Album("a".into()), 1, 160)?);
            assert!(!db.fresh(&Resource::Album("a".into()), 1, 161)?);
        }
        Ok(())
    }

    fn detail(id: &str, songs: &[&str]) -> Result<crate::personal::Update> {
        let mut reply = crate::personal::Update::default();
        reply.requested_at = request_time();
        reply.album(id, &serde_json::json!({
            "id": id, "songCount": songs.len(),
            "song": songs.iter().map(|s| serde_json::json!({"id":s, "duration":36})).collect::<Vec<_>>()
        }))?;
        Ok(reply)
    }

    #[test]
    fn older_album_cannot_steal_a_newer_track_even_if_the_track_is_later_removed() -> Result<()> {
        use crate::personal::{Media, Resource, Update};
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path(), None)?;
        let mut writer = db.sync_connection()?;
        let a = Resource::Album("a".into());
        let b = Resource::Album("b".into());
        let mut old = Update::default();
        old.requested_at = request_time();
        old.album(
            "a",
            &serde_json::json!({"id":"a", "songCount":2,"song":[
            {"id":"s","starred":"2026","playCount":9}, {"id":"extra"}]}),
        )?;
        let late = detail("a", &["s"])?;
        writer.apply_personal(&b, detail("b", &["s"])?, 1)?;
        assert!(db.apply_personal(&a, old, 2)?.outdated);
        assert!(db.album_info("a")?.is_none());
        assert_eq!(db.album_song_ids("b")?, ["s"]);
        assert!(!db.fresh(&a, 1, 3)?);
        assert!(db.fresh(&b, 1, 3)?);
        assert!(db.counts()?.is_empty());
        assert!(!db.is_starred(Media::Song, "s")?);
        let start = request_time();
        writer.apply_personal(&b, detail("b", &[])?, 3)?;
        drop(db);
        let mut db = Library::open(root.path(), None)?;
        assert!(db.apply_personal(&a, late, 4)?.outdated);
        let stale = Snapshot {
            albums: vec![Record {
                id: "a".into(),
                count: 1,
                ..Default::default()
            }],
            songs: vec![record("s", "a", "")],
            ..Default::default()
        };
        writer.publish(&stale, ScanCoverage::AllSongs, None, None, start)?;
        assert!(db.tracks(["s"])?.is_empty());
        assert_eq!(db.album_info("a")?.unwrap().count, 0);
        db.apply_personal(&a, detail("a", &["s"])?, 5)?;
        assert_eq!(db.album_song_ids("a")?, ["s"]);
        Ok(())
    }

    #[test]
    fn moving_a_track_invalidates_the_old_album_and_corrects_its_summary() -> Result<()> {
        use crate::personal::Resource;
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path(), None)?;
        let a = Resource::Album("a".into());
        let b = Resource::Album("b".into());
        db.apply_personal(&a, detail("a", &["s", "kept"])?, 1)?;
        let old = detail("a", &["s", "kept"])?;
        let applied = db.apply_personal(&b, detail("b", &["s"])?, 2)?;
        assert_eq!(applied.moved_from, ["a"]);
        assert!(db.apply_personal(&a, old, 3)?.outdated);
        assert_eq!(db.album_song_ids("b")?, ["s"]);
        assert_eq!(db.album_song_ids("a")?, ["kept"]);
        let previous = db.album_info("a")?.unwrap();
        assert_eq!((previous.count, previous.duration), (1, 36.));
        assert!(!db.fresh(&a, 1, 3)?);
        assert!(db.fresh(&b, 1, 3)?);
        Ok(())
    }

    #[test]
    fn a_newer_scan_replaces_artist_discoveries_and_prevents_ghost_albums() -> Result<()> {
        use crate::personal::{Resource, Update};
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path(), None)?;
        let mut writer = db.sync_connection()?;
        let artist = Resource::Artist("artist".into());
        let reply = || -> Result<Update> {
            let mut u = Update::default();
            u.requested_at = request_time();
            u.artist(
                "artist",
                &serde_json::json!({"id":"artist","album":[
                    {"id":"a","artistId":"artist","name":"Discovered","songCount":1}
                ]}),
            )?;
            Ok(u)
        };
        let start = request_time();
        db.apply_personal(&artist, reply()?, 100)?;
        let mut catalog = Snapshot {
            artists: vec![record("artist", "", "")],
            ..Default::default()
        };
        writer.publish(&catalog, ScanCoverage::AllSongs, None, None, start)?;
        assert_eq!(db.artist_albums("artist")?.0[0].title, "Discovered");
        assert!(db.fresh(&artist, 1, 101)?);
        let late = reply()?;
        catalog.albums.push(Record {
            id: "a".into(),
            artist_id: "artist".into(),
            title: "Catalog".into(),
            ..Default::default()
        });
        writer.replace(&catalog)?;
        assert!(db.artist_extras("artist")?.is_empty());
        assert_eq!(db.artist_albums("artist")?.0[0].title, "Catalog");
        assert!(!db.fresh(&artist, 1, 102)?);
        catalog.albums.clear();
        writer.replace(&catalog)?;
        drop(db);
        let mut db = Library::open(root.path(), None)?;
        assert!(db.apply_personal(&artist, late, 103)?.outdated);
        assert!(db.artist_albums("artist")?.0.is_empty());
        assert!(db.album_info("a")?.is_none());
        assert!(!db.fresh(&artist, 1, 104)?);
        Ok(())
    }

    #[test]
    fn delta_replaces_changed_albums_and_removes_missing_ones() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Library::open(root.path(), None)?;
        let mut writer = db.sync_connection()?;
        let mut catalog = Snapshot {
            albums: ["one", "two", "three"].map(|id| record(id, "", "")).into(),
            songs: vec![
                record("a", "one", "guest"),
                record("b", "two", "guest"),
                record("c", "two", "guest"),
                record("d", "three", "guest"),
                record("single", "", "guest"),
            ],
            ..Default::default()
        };
        assert!(writer.publish(&catalog, ScanCoverage::AllSongs, Some("A"), None, 1)?);
        let before = writer.db.total_changes();
        assert!(!writer.publish(&catalog, ScanCoverage::AllSongs, Some("A"), None, 1)?);
        assert_eq!(writer.db.total_changes(), before);

        catalog.albums.pop();
        catalog.songs = vec![record("b", "two", "new"), record("e", "two", "new")];
        let unchanged = HashSet::from(["one".into()]);
        assert!(writer.publish(
            &catalog,
            ScanCoverage::AlbumDelta { unchanged },
            Some("A"),
            None,
            1
        )?);
        assert_eq!(db.album_song_ids("one")?, ["a"]);
        assert_eq!(db.album_song_ids("two")?, ["b", "e"]);
        assert!(db.album_info("three")?.is_none());
        assert_eq!(db.album_song_ids("")?, ["single"]);
        assert_eq!(db.artist("guest")?.len(), 2);
        assert_eq!(db.artist("new")?.len(), 2);
        assert_eq!(db.load::<String>("server_scan")?, "A");

        // A subsequent full read also prunes ungrouped songs.
        assert!(writer.publish(&catalog, ScanCoverage::AllSongs, None, None, 3)?);
        assert!(db.album_song_ids("")?.is_empty());
        assert!(db.artist("guest")?.is_empty());
        assert_eq!(db.load::<Option<String>>("server_scan")?, None);
        Ok(())
    }

    #[test]
    fn album_fallback_and_an_empty_delta_keep_singles_but_only_the_delta_keeps_the_token()
    -> Result<()> {
        for (coverage, expected) in [
            (ScanCoverage::AlbumFallback, None),
            (
                ScanCoverage::AlbumDelta {
                    unchanged: HashSet::new(),
                },
                Some("A"),
            ),
        ] {
            let root = tempfile::tempdir()?;
            let mut db = Library::open(root.path(), None)?;
            let mut catalog = Snapshot {
                albums: vec![record("album", "", "")],
                songs: vec![record("old", "album", ""), record("single", "", "")],
                ..Default::default()
            };
            db.publish(&catalog, ScanCoverage::AllSongs, Some("A"), None, 1)?;
            catalog.songs = vec![record("new", "album", "")];
            db.publish(&catalog, coverage, Some("A"), None, 2)?;
            assert_eq!(db.album_song_ids("album")?, ["new"]);
            assert_eq!(db.album_song_ids("")?, ["single"]);
            assert_eq!(
                db.load::<Option<String>>("server_scan")?.as_deref(),
                expected
            );
        }
        Ok(())
    }

    #[test]
    fn failed_publication_rolls_back_songs_and_scan_token() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path(), None)?;
        let first = Snapshot {
            songs: vec![record("a", "one", "artist")],
            ..Default::default()
        };
        db.publish(
            &first,
            ScanCoverage::AllSongs,
            Some("A"),
            Some(&first.playlists),
            1,
        )?;
        db.db.execute_batch(
            "CREATE TRIGGER stop_sync BEFORE UPDATE ON state
             WHEN OLD.key='server_scan' BEGIN SELECT RAISE(ABORT,'disk error'); END;",
        )?;
        assert!(
            db.publish(
                &Snapshot::default(),
                ScanCoverage::AllSongs,
                Some("B"),
                None,
                2
            )
            .is_err()
        );
        assert_eq!(db.album_song_ids("one")?, ["a"]);
        assert_eq!(db.load::<String>("server_scan")?, "A");
        Ok(())
    }

    #[test]
    fn playlist_only_refresh_keeps_pending_edits_and_song_baseline() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path(), None)?;
        let original = Playlist {
            id: "p".into(),
            name: "Original".into(),
            ..Default::default()
        };
        let local = Playlist {
            name: "Local".into(),
            ..original.clone()
        };
        let other = Playlist {
            id: "q".into(),
            name: "Other".into(),
            ..Default::default()
        };
        let first = Snapshot {
            playlists: vec![original.clone()],
            songs: vec![record("a", "one", "artist")],
            ..Default::default()
        };
        db.publish(
            &first,
            ScanCoverage::AllSongs,
            Some("A"),
            Some(&first.playlists),
            1,
        )?;
        db.stage(&Change {
            base: Some(original),
            local: Some(local.clone()),
            attempted: true,
        })?;
        db.replace_playlists(std::slice::from_ref(&other))?;
        // A catalog read started before the refresh cannot overwrite the new playlist.
        let mut writer = db.sync_connection()?;
        assert!(!writer.publish(&first, ScanCoverage::AllSongs, Some("A"), None, 1)?);
        assert_eq!(db.playlists()?, [local, other]);
        assert!(db.pending()?[0].attempted);
        assert_eq!(db.album_song_ids("one")?, ["a"]);
        assert_eq!(db.load::<String>("server_scan")?, "A");
        Ok(())
    }
}
