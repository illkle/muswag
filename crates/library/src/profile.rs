use crate::{Credentials, Library};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::{fs, path::Path};

const SCHEMA: &str = include_str!("schema.sql");
impl Library {
    /// An empty credentials table after sign out must never resurrect the old session.
    pub fn open(dir: &Path, legacy: Option<&Path>) -> Result<Self> {
        if !dir.try_exists()? {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.recursive(true).create(dir)?;
        }
        let mut db = Connection::open(dir.join("muswag.db"))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;",
        )?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: i32 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        ensure!(version <= 6, "This library requires a newer Muswag");
        if version == 0 {
            tx.execute_batch(SCHEMA)?;
            if let Some(path) = legacy
                && path.try_exists()?
            {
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
        if version < 5 {
            tx.execute_batch(
                "CREATE INDEX IF NOT EXISTS album_artist_order ON albums(sort_artist,released DESC,id);
                 CREATE INDEX IF NOT EXISTS album_added_order ON albums(added DESC,id);",
            )?;
            tx.pragma_update(None, "user_version", 5)?;
        }
        if version < 6 {
            tx.execute_batch(
                "CREATE TABLE album_coowners(
                    artist TEXT NOT NULL, album TEXT NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
                    PRIMARY KEY(artist,album)
                 ) WITHOUT ROWID;
                 CREATE INDEX coowners_by_album ON album_coowners(album);
                 INSERT OR IGNORE INTO album_coowners
                 SELECT c.value,a.id FROM albums a,json_each(a.data,'$.album_artist_ids') c;",
            )?;
            tx.pragma_update(None, "user_version", 6)?;
        }
        // A previous native build may still write this profile. Keep the
        // invalidation hooks in SQLite so they also run on those writes.
        // No table layout change or version bump that would prevent rollback.
        for table in ["albums", "artists", "songs"] {
            for event in ["insert", "update", "delete"] {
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
                crate::catalog::pending(&tx)?.is_empty(),
                "Resolve pending playlist edits before changing accounts"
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
        let tx = self.db.transaction()?;
        ensure!(
            crate::catalog::pending(&tx)? == expected,
            "Review the latest playlist edits before signing out"
        );
        clear(&tx)?;
        tx.execute("DELETE FROM credentials", [])?;
        self.search_keys = Default::default();
        tx.commit()?;
        crate::search::cleanup(&self.db);
        Ok(())
    }
    pub fn load<T: serde::de::DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        let value: Option<String> = self
            .db
            .query_row("SELECT value FROM state WHERE key=?", [key], |r| r.get(0))
            .optional()?;
        Ok(value
            .map(|v| serde_json::from_str(&v))
            .transpose()?
            .unwrap_or_default())
    }
    pub fn save(&self, key: &str, value: &impl serde::Serialize) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO state VALUES (?,?)",
            params![key, serde_json::to_string(value)?],
        )?;
        Ok(())
    }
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
    db.execute_batch("DELETE FROM playlists; DELETE FROM state; DELETE FROM edits;")?;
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
            6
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
