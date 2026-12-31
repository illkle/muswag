use crate::{Credentials, Library};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::{fs, path::Path};

const SCHEMA: &str = include_str!("schema.sql");

#[must_use = "keep the profile locked for the lifetime of the session"]
pub struct SessionLock(fs::File);

impl Drop for SessionLock {
    fn drop(&mut self) {
        // A concurrent fork can retain a duplicate until exec. Waiting for
        // the last descriptor to close could reject an immediate retry.
        let _ = self.0.unlock();
    }
}

fn ensure_profile(dir: &Path) -> Result<()> {
    if !dir.try_exists()? {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(dir)?;
    }
    Ok(())
}

impl Library {
    /// Acquire before opening any database, migrating it or pruning caches.
    /// Keep the file alive until all session-owned resources have been dropped.
    pub fn lock_session(dir: &Path) -> Result<SessionLock> {
        ensure_profile(dir)?;
        let file = fs::File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(dir.join("session.lock"))
            .context("Cannot open the library lock")?;
        match file.try_lock() {
            Ok(()) => Ok(SessionLock(file)),
            Err(fs::TryLockError::WouldBlock) => anyhow::bail!(
                "Muswag is already running with this library. Close the other window and try again."
            ),
            Err(fs::TryLockError::Error(e)) => Err(e).context("Cannot lock the library"),
        }
    }

    /// An empty credentials table after sign out must never resurrect the old session.
    pub fn open(dir: &Path, legacy: Option<&Path>) -> Result<Self> {
        ensure_profile(dir)?;
        // Give SQLite a verbatim absolute path on Windows. The database
        // can fit in MAX_PATH while its journal and WAL sidecars don't.
        #[cfg(windows)]
        let dir = dir.canonicalize()?;
        let mut db = Connection::open(dir.join("muswag.db"))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;",
        )?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: i32 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        ensure!(version <= 12, "This library requires a newer Muswag");
        if version == 0 {
            tx.execute_batch(SCHEMA)?;
            if let Some(path) = legacy
                && path.try_exists()?
            {
                #[cfg(windows)]
                let path = path.canonicalize()?;
                let old = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .context("Cannot open the previous login")?;
                if old.table_exists(None, "credentials")?
                    && old
                        .prepare("SELECT * FROM credentials")?
                        .column_names()
                        .any(|n| n == "token")
                    && let Some(auth) = read_auth(&old)?
                {
                    save_auth(&tx, &auth)?;
                }
            }
        }
        if version < 2 {
            tx.execute_batch(include_str!("indexes.sql"))?;
            tx.pragma_update(None, "user_version", 2)?;
        }
        if version < 3 {
            tx.execute_batch("CREATE INDEX IF NOT EXISTS credit_song_lookup ON credits(song);")?;
            tx.pragma_update(None, "user_version", 3)?;
        }
        if version < 4 {
            upgrade_album_credits(&tx)?;
            tx.pragma_update(None, "user_version", 4)?;
        }
        if version < 9 {
            upgrade_personal_data(&tx)?;
            tx.pragma_update(None, "user_version", 9)?;
        }
        if version < 10 {
            // Previous releases could mark an album-only fallback as a full scan.
            // Re-enumerate songs once on the next sync to recover standalone tracks.
            tx.execute_batch(
                "DELETE FROM state WHERE key='server_scan';
                 DROP TRIGGER IF EXISTS search_songs_update;
                 DROP TRIGGER IF EXISTS search_albums_update;
                 DROP TRIGGER IF EXISTS search_artists_update;",
            )?;
            tx.execute_batch(include_str!("search/triggers.sql"))?;
            tx.pragma_update(None, "user_version", 10)?;
        }
        if version < 11 {
            tx.execute_batch(include_str!("diagnostics.sql"))?;
            tx.pragma_update(None, "user_version", 11)?;
        }
        if version < 12 {
            tx.execute_batch(include_str!("diagnostic_counts.sql"))?;
            crate::personal::trim_log(&tx)?;
            tx.pragma_update(None, "user_version", 12)?;
        }
        // Older clients saved playlist edits without a timestamp. Start the
        // reminder delay once and preserve both the journal and rowid order.
        tx.execute(
            "UPDATE edits SET data=json_set(data,'$.queued_at',json(?1))
             WHERE json_extract(data,'$.queued_at') IS NULL",
            [serde_json::to_string(&std::time::SystemTime::now())?],
        )?;
        crate::sync::init_clock(&tx)?;
        // Both full scans and album refreshes write the catalog. Invalidate
        // the search index in the same transaction, on every connection.
        for table in ["albums", "artists", "songs"] {
            for event in ["insert", "delete"] {
                tx.execute_batch(&format!(
                    "CREATE TRIGGER IF NOT EXISTS search_{table}_{event}
                     AFTER {event} ON {table} BEGIN
                         UPDATE state SET value=random() WHERE key='search_generation';
                     END;"
                ))?;
            }
        }
        tx.execute(
            "INSERT OR IGNORE INTO state VALUES ('search_generation',random())",
            [],
        )?;
        tx.commit()?;
        crate::search::cleanup(&db);
        Ok(Self {
            db,
            publication: Default::default(),
            search_keys: Default::default(),
        })
    }
    pub fn credentials(&self) -> Result<Option<Credentials>> {
        read_auth(&self.db)
    }

    pub fn login(&mut self, auth: &Credentials) -> Result<()> {
        let tx = self.db.transaction()?;
        let switching =
            read_auth(&tx)?.is_some_and(|a| a.url != auth.url || a.username != auth.username);
        if switching {
            ensure!(
                crate::catalog::pending(&tx)?.is_empty()
                    && crate::personal::pending(&tx)?.is_empty(),
                "Resolve pending changes before changing accounts"
            );
            clear(&tx)?;
            self.search_keys = Default::default();
        }
        save_auth(&tx, auth)?;
        tx.commit()?;
        if switching {
            crate::search::cleanup(&self.db);
        }
        Ok(())
    }
    pub fn logout(&mut self) -> Result<()> {
        self.logout_reviewed(&[])
    }
    pub fn logout_reviewed(&mut self, expected: &[crate::Change]) -> Result<()> {
        self.logout_all(expected, &Default::default())
    }
    pub fn logout_all(
        &mut self,
        expected: &[crate::Change],
        personal: &crate::personal::Pending,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        ensure!(
            &crate::personal::pending(&tx)? == personal,
            "Pending favorites changed. Review them and try again."
        );
        ensure!(
            crate::catalog::pending(&tx)? == expected,
            "Pending playlist edits changed. Review them and try again."
        );
        clear(&tx)?;
        tx.execute("DELETE FROM credentials", [])?;
        self.search_keys = Default::default();
        tx.commit()?;
        crate::search::cleanup(&self.db);
        Ok(())
    }
    pub fn load<T: serde::de::DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        let mut stmt = self
            .db
            .prepare_cached("SELECT value FROM state WHERE key=?")?;
        let mut rows = stmt.query([key])?;
        let Some(row) = rows.next()? else {
            return Ok(T::default());
        };
        serde_json::from_str(row.get_ref(0)?.as_str()?)
            .with_context(|| format!("Cannot read saved library state ({key})"))
    }
    pub fn save(&self, key: &str, value: &(impl serde::Serialize + ?Sized)) -> Result<()> {
        self.db
            .prepare_cached("INSERT OR REPLACE INTO state VALUES (?,?)")?
            .execute(params![key, serde_json::to_string(value)?])?;
        Ok(())
    }
}

// Master used versions 5 and 6 for album indexes. Preview profiles used 5
// through 8 for personal data. Check both sets of tables in one transaction.
fn upgrade_personal_data(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE INDEX IF NOT EXISTS album_artist_order ON albums(sort_artist,released DESC,id);
         CREATE INDEX IF NOT EXISTS album_added_order ON albums(added DESC,id);",
    )?;
    if !db.table_exists(None, "album_coowners")? {
        db.execute_batch(
            "CREATE TABLE album_coowners(
                artist TEXT NOT NULL, album TEXT NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
                PRIMARY KEY(artist,album)
             ) WITHOUT ROWID;
             CREATE INDEX coowners_by_album ON album_coowners(album);
             INSERT OR IGNORE INTO album_coowners
             SELECT c.value,a.id FROM albums a,json_each(a.data,'$.album_artist_ids') c;",
        )?;
    }
    // Preview profiles used different names for the two clocks. Request
    // order is monotonic in microseconds. Page freshness uses wall time.
    if db
        .prepare("SELECT 1 FROM pragma_table_info('album_updates') WHERE name='updated_at'")?
        .exists([])?
    {
        db.execute_batch("ALTER TABLE album_updates RENAME COLUMN updated_at TO requested_at;")?;
    }
    if db
        .prepare("SELECT 1 FROM pragma_table_info('refresh_times') WHERE name='refreshed'")?
        .exists([])?
    {
        db.execute_batch("ALTER TABLE refresh_times RENAME COLUMN refreshed TO updated_at;")?;
    }
    db.execute_batch(include_str!("personal.sql"))?;
    db.execute_batch(include_str!("favorite_index.sql"))?;
    db.execute_batch(include_str!("favorite_queue.sql"))?;
    if db.table_exists(None, "queue_favorites")? {
        db.execute_batch(
            "INSERT OR IGNORE INTO queue_source SELECT * FROM queue_favorites;
             DROP TABLE queue_favorites;",
        )?;
    }
    Ok(())
}

// Older profiles kept only the formatted artist line. Recover unambiguous
// links offline and let the next full sync replace lossy legacy metadata.
fn upgrade_album_credits(db: &Connection) -> Result<()> {
    let mut albums = db
        .prepare("SELECT id,data FROM albums WHERE json_array_length(data,'$.credit_names') > 0")?;
    let mut update = db.prepare("UPDATE albums SET data=? WHERE id=? AND data<>?1")?;
    for row in albums.query_map([], crate::songs::song)? {
        let mut album = row?;
        let display = if album.credit_names.contains(&album.artist) {
            album.artist.clone()
        } else {
            album.artist.replace(", ", " • ")
        };
        album.resolve_credits(crate::Kind::Album, &display);
        update.execute(params![serde_json::to_string(&album)?, album.id])?;
    }
    db.execute("DELETE FROM state WHERE key='server_scan'", [])?;
    Ok(())
}

fn clear(db: &Connection) -> Result<()> {
    crate::catalog::clear_catalog(db)?;
    db.execute_batch(
        "DELETE FROM playlists; DELETE FROM edits;
        DELETE FROM favorites; DELETE FROM favorite_edits; DELETE FROM play_stats;
        DELETE FROM listen_diagnostics; DELETE FROM listen_error_counts;
        DELETE FROM listens; DELETE FROM refresh_times;
        DELETE FROM favorite_changes; DELETE FROM queue_source; DELETE FROM album_updates;
        DELETE FROM song_deletions; DELETE FROM artist_pages;
        DELETE FROM favorite_order; DELETE FROM favorite_info; DELETE FROM state;",
    )?;
    Ok(())
}
fn read_auth(db: &Connection) -> Result<Option<Credentials>> {
    Ok(db
        .query_row(
            "SELECT url,username,salt,token FROM credentials WHERE id=1 AND token<>'' AND salt<>''",
            [],
            |row| {
                Ok(Credentials {
                    url: row.get(0)?,
                    username: row.get(1)?,
                    salt: row.get(2)?,
                    token: row.get(3)?,
                })
            },
        )
        .optional()?)
}
fn save_auth(db: &Connection, a: &Credentials) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO credentials VALUES(1,?,?,?,?)",
        params![a.url, a.username, a.salt, a.token],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn long_profile_paths_work_with_sidecars_search_and_audio() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("я".repeat(90)).join("a".repeat(150));
        let _lock = Library::lock_session(&root)?;
        {
            let library = Library::open(&root, None)?;
            library.save("value", &42)?;
            assert_eq!(library.search_reader()?.load::<u32>("value")?, 42);
            library.sync_connection()?.save("value", &43)?;
            Library::build_search_index(&root.join("muswag.db"))?;
            let cache = crate::audio::AudioCache::open(&root)?;
            cache.resize(1024)?;
            assert!(root.join("audio.sqlite").exists());
        }
        let library = Library::open(&root, None)?;
        assert_eq!(library.load::<u32>("value")?, 43);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn closing_a_session_releases_the_lock_even_while_a_child_is_starting() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let first = Library::lock_session(dir.path())?;
        // A fork in another thread shares the open file description until exec.
        let inherited = first.0.try_clone()?;
        assert!(Library::lock_session(dir.path()).is_err());
        drop(first);
        let second = Library::lock_session(dir.path())?;
        drop(inherited);
        assert!(Library::lock_session(dir.path()).is_err());
        drop(second);
        let _third = Library::lock_session(dir.path())?;
        Ok(())
    }

    #[test]
    fn version_one_upgrade_preserves_the_catalog_and_pending_edits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("muswag.db");
        let db = Connection::open(&path)?;
        db.execute_batch(SCHEMA)?;
        db.execute_batch(
            "PRAGMA user_version=1;
            INSERT INTO songs VALUES('s','{}','album','artist',1,1,'t','a','b');
            INSERT INTO edits VALUES('pending','{}');",
        )?;
        drop(db);
        let old = dir.path().join("legacy.db");
        let legacy = Connection::open(&old)?;
        legacy.execute_batch(
            "CREATE TABLE credentials(id,url,username,salt,token);
            INSERT INTO credentials VALUES(1,'https://example.test','me','salt','token');",
        )?;
        let db = Library::open(dir.path(), Some(&old))?;
        assert!(db.credentials()?.is_none());
        assert_eq!(
            db.db
                .pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0))?,
            12
        );
        assert!(
            db.db
                .prepare("SELECT 1 FROM edits WHERE id='pending'")?
                .exists([])?
        );
        assert!(
            db.db
                .prepare("SELECT 1 FROM songs INDEXED BY song_artist_lookup WHERE artist='artist'")?
                .exists([])?
        );
        db.db
            .prepare("SELECT song FROM credits INDEXED BY credit_song_lookup WHERE song='s'")?;
        drop(db);
        Library::open(dir.path(), None)?;
        Ok(())
    }
    #[test]
    fn version_five_indexes_existing_coowners_and_tracks_changes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Library::open(dir.path(), None)?;
        let mut catalog = crate::Snapshot {
            albums: vec![crate::Record {
                id: "joint".into(),
                artist_id: "main".into(),
                album_artist_ids: vec!["partner".into(), "partner".into()],
                ..Default::default()
            }],
            ..Default::default()
        };
        db.replace(&catalog)?;
        db.db
            .execute_batch("DROP TABLE album_coowners; PRAGMA user_version=5;")?;
        drop(db);
        let mut db = Library::open(dir.path(), None)?;
        assert_eq!(db.artist_albums("partner")?.1, 1);
        catalog.albums[0].album_artist_ids = vec!["new".into()];
        db.replace(&catalog)?;
        assert_eq!(db.artist_albums("partner")?.1, 0);
        assert_eq!(db.artist_albums("new")?.1, 1);
        db.replace(&crate::Snapshot::default())?;
        assert!(!db.db.prepare("SELECT 1 FROM album_coowners")?.exists([])?);
        Ok(())
    }

    #[test]
    fn version_four_adds_indexes_for_paged_album_sorts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Library::open(dir.path(), None)?;
        db.db.execute_batch(
            "DROP TABLE album_coowners; DROP INDEX album_artist_order; DROP INDEX album_added_order; PRAGMA user_version=4;",
        )?;
        drop(db);
        let db = Library::open(dir.path(), None)?;
        for (order, index) in [
            (crate::AlbumOrder::Artist, "album_artist_order"),
            (crate::AlbumOrder::Added, "album_added_order"),
        ] {
            let sql = format!("EXPLAIN QUERY PLAN {}", order.page_sql());
            let plan = db
                .db
                .prepare(&sql)?
                .query_map([100, 20000], |r| r.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .join(" ");
            assert!(
                plan.contains(index) && !plan.contains("TEMP B-TREE"),
                "{plan}"
            );
        }
        Ok(())
    }

    #[test]
    fn version_three_recovers_offline_album_links_and_requests_a_full_refresh() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Library::open(dir.path(), None)?;
        let old = crate::Record {
            id: "solo".into(),
            artist_id: "y".into(),
            artist: "Yanix".into(),
            credits: vec!["l".into(), "y".into(), "g".into()],
            credit_names: vec!["ЛСП".into(), "Yanix".into(), "Guest".into()],
            ..Default::default()
        };
        let joint = crate::Record {
            id: "joint".into(),
            artist: "Yanix, ЛСП".into(),
            ..old.clone()
        };
        db.replace(&crate::Snapshot {
            albums: vec![old, joint],
            ..Default::default()
        })?;
        db.save("server_scan", &"old")?;
        db.db
            .execute_batch("DROP TABLE album_coowners; PRAGMA user_version=3;")?;
        drop(db);
        let db = Library::open(dir.path(), None)?;
        assert_eq!(db.album_info("solo")?.unwrap().credits, ["y"]);
        assert_eq!(db.album_info("joint")?.unwrap().credits, ["y", "l"]);
        assert_eq!(db.artist_albums("l")?.1, 1);
        assert_eq!(db.artist_albums("g")?.1, 0);
        assert_eq!(db.load::<Option<String>>("server_scan")?, None);
        db.save("server_scan", &"new")?;
        drop(db);
        assert_eq!(
            Library::open(dir.path(), None)?.load::<String>("server_scan")?,
            "new"
        );
        Ok(())
    }

    #[test]
    fn released_v6_keeps_coowners_account_edits_and_sort_order() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let conn = Connection::open(dir.path().join("muswag.db"))?;
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(include_str!("indexes.sql"))?;
        conn.execute_batch(
            r#"PRAGMA user_version=6;
            CREATE INDEX credit_song_lookup ON credits(song);
            CREATE INDEX album_artist_order ON albums(sort_artist,released DESC,id);
            CREATE INDEX album_added_order ON albums(added DESC,id);
            CREATE TABLE album_coowners(
                artist TEXT NOT NULL, album TEXT NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
                PRIMARY KEY(artist,album)
            ) WITHOUT ROWID;
            CREATE INDEX coowners_by_album ON album_coowners(album);
            INSERT INTO state VALUES('queue_live','{"serial":0,"cursor":0,"custom_order":false,"shuffled":false,"source_name":"Songs","window":{"source":{"Songs":"album-desc"},"start":0,"has_more":true}}');"#,
        )?;
        let fixture = Credentials::new("http://127.0.0.1:1", "fixture", "fixture")?;
        save_auth(&conn, &fixture)?;
        let album = crate::Record {
            id: "a".into(),
            artist_id: "artist".into(),
            ..Default::default()
        };
        conn.execute(
            "INSERT INTO albums VALUES('a',?,'artist','artist','','')",
            [serde_json::to_string(&album)?],
        )?;
        conn.execute("INSERT INTO album_coowners VALUES('guest','a')", [])?;
        let pending = crate::Change {
            base: None,
            local: Some(crate::Playlist {
                id: "draft".into(),
                name: "Pending".into(),
                songs: vec!["s".into()],
                ..Default::default()
            }),
            attempted: false,
        };
        conn.execute(
            "INSERT INTO edits VALUES('draft',?)",
            [serde_json::to_string(&pending)?],
        )?;
        drop(conn);
        for _ in 0..2 {
            let db = Library::open(dir.path(), None)?;
            assert_eq!(db.credentials()?.unwrap().username, "fixture");
            assert_eq!(db.pending()?, std::slice::from_ref(&pending));
            assert_eq!(db.artist_albums("guest")?.1, 1);
            let w = db.load_queue()?.window.unwrap();
            assert!(
                matches!(w.source,crate::SourceRef::Songs(order) if order==crate::SongOrder::parse("album-desc"))
            );
            assert_eq!(w.snapshot(), 0);
            assert!(db.stars()?.is_empty());
            assert!(db.personal_pending()?.is_empty());
        }
        Ok(())
    }

    #[test]
    fn preview_queues_keep_their_frozen_ids_and_pending_changes() -> Result<()> {
        use serde_json::json;
        for (version, name, old, expected) in [
            (
                7,
                "Favorites",
                json!({"FavoriteSnapshot":7}),
                json!("Favorites"),
            ),
            (8, "Favorites", json!({"Snapshot":7}), json!("Favorites")),
            (
                8,
                "Songs",
                json!({"Snapshot":7}),
                json!({"Songs":"artist-desc"}),
            ),
            (
                8,
                "Mix",
                json!({"FrozenPlaylist":["mix",7]}),
                json!({"Playlist":"mix"}),
            ),
        ] {
            let dir = tempfile::tempdir()?;
            let conn = Connection::open(dir.path().join("muswag.db"))?;
            conn.execute_batch(SCHEMA)?;
            conn.execute_batch(include_str!("personal.sql"))?;
            conn.execute_batch(include_str!("favorite_index.sql"))?;
            conn.execute_batch(
                "ALTER TABLE refresh_times RENAME COLUMN updated_at TO refreshed;
                 INSERT INTO refresh_times VALUES('favorites',123);",
            )?;
            if version == 8 {
                conn.execute_batch(
                    "CREATE TABLE album_updates(id TEXT PRIMARY KEY,updated_at INTEGER NOT NULL);
                     CREATE INDEX album_update_times ON album_updates(updated_at);
                     INSERT INTO album_updates VALUES('a',1000);",
                )?;
            }
            conn.pragma_update(None, "user_version", version)?;
            let table = if version == 7 {
                "queue_favorites"
            } else {
                "queue_source"
            };
            conn.execute_batch(&format!("CREATE TABLE {table}(snapshot INTEGER,position INTEGER,id TEXT NOT NULL,
                PRIMARY KEY(snapshot,position)) WITHOUT ROWID;
                INSERT INTO {table} VALUES(7,0,'a'),(7,1,'b');
                INSERT INTO favorite_edits(kind,id,wanted,changed) VALUES('song','pending',1,'2026');
                INSERT INTO listens(song,album,started,seconds,delivery) VALUES('a','album',1,32,'pending');"))?;
            let queue = json!({"serial":0,"cursor":0,"custom_order":false,"shuffled":false,"source_name":name,
                "window":{"source":old,"start":0,"has_more":true}});
            conn.execute(
                "INSERT INTO state VALUES('queue_live',?)",
                [queue.to_string()],
            )?;
            conn.execute(
                "INSERT INTO state VALUES('songs_snapshot',?)",
                [json!([7, "artist-desc"]).to_string()],
            )?;
            let extras = [crate::Record {
                id: "new".into(),
                ..Default::default()
            }];
            conn.execute(
                "INSERT INTO state VALUES('artist_albums/artist',?)",
                [serde_json::to_string(&extras)?],
            )?;
            drop(conn);
            for _ in 0..2 {
                let db = Library::open(dir.path(), None)?;
                let w = db.load_queue()?.window.unwrap();
                assert_eq!(serde_json::to_value(&w.source)?, expected);
                assert_eq!(db.queued_source(w.snapshot(), 0..10)?, ["a", "b"]);
                let pending = db.personal_pending()?;
                assert_eq!((pending.edits, db.queued_listens()?), (1, 1));
                assert_eq!(db.artist_extras("artist")?[0].id, "new");
                assert!(db.fresh(&crate::personal::Resource::Favorites, 1, 124)?);
                if version == 8 {
                    assert!(
                        db.db
                            .prepare(
                                "SELECT 1 FROM album_updates WHERE id='a' AND requested_at=1000"
                            )?
                            .exists([])?
                    );
                }
                assert!(!db.db.table_exists(None, "queue_favorites")?);
            }
        }
        Ok(())
    }

    #[test]
    fn v6_queue_freezes_the_visible_order_before_reconciliation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let conn = Connection::open(dir.path().join("muswag.db"))?;
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(include_str!("personal.sql"))?;
        conn.execute_batch(include_str!("favorite_index.sql"))?;
        conn.execute_batch(r#"PRAGMA user_version=6;
            INSERT INTO favorites VALUES('song','a','2024'),('song','b','2023');
            INSERT INTO state VALUES('queue_live','{"serial":0,"cursor":0,"custom_order":false,"shuffled":false,"source_name":"Favorites","window":{"source":"Favorites","start":0,"has_more":true}}');"#)?;
        drop(conn);
        let db = Library::open(dir.path(), None)?;
        db.want_star(crate::personal::Media::Song, "a", false)?;
        let w = db.load_queue()?.window.unwrap();
        assert!(matches!(w.source, crate::SourceRef::Favorites));
        assert_eq!(db.queued_source(w.snapshot(), 0..10)?, ["a", "b"]);
        Ok(())
    }

    #[test]
    fn v5_migration_indexes_the_visible_favorites_and_keeps_pending_intent() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let conn = Connection::open(dir.path().join("muswag.db"))?;
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(include_str!("personal.sql"))?;
        conn.execute_batch("PRAGMA user_version=5;
            INSERT INTO favorites VALUES('song','a','2024'),('song','b','2023');
            INSERT INTO favorite_edits(kind,id,wanted,changed) VALUES('song','a',0,'2025'),('song','c',1,'2026');")?;
        drop(conn);
        let db = Library::open(dir.path(), None)?;
        let song = crate::personal::Media::Song;
        assert_eq!(db.favorite_range(song, 0..10)?, ["c", "b"]);
        assert_eq!(db.favorite_page(song, 0, 10)?.1, 2);
        assert_eq!(db.personal_pending()?.edits, 2);
        Ok(())
    }

    #[test]
    fn imports_only_signed_login_once_even_after_logout() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("old.db");
        let old = Connection::open(&path)?;
        old.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE credentials(id,url,username,salt,token);
        INSERT INTO credentials VALUES(1,'https://example.test','me','salt','token');
        CREATE TABLE songs(id); INSERT INTO songs VALUES(42); CREATE TABLE playlist_operations(id); INSERT INTO playlist_operations VALUES(1);")?;
        let open = || Library::open(dir.path(), Some(&path));
        let mut db = open()?;
        assert_eq!(db.credentials()?.unwrap().username, "me");
        assert!(!db.db.prepare("SELECT 1 FROM songs")?.exists([])?);
        assert!(!db.db.table_exists(None, "playlist_operations")?);
        db.logout()?;
        drop(db);
        assert!(open()?.credentials()?.is_none());
        assert_eq!(read_auth(&old)?.unwrap().token, "token");
        Ok(())
    }
}
