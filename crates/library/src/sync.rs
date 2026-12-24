//! Download without a write lock, then publish the catalog and its scan token
//! together. A failed download or transaction leaves the last good view intact.
use crate::{Client, Library, Record, Snapshot, catalog::replace_playlists, songs::sort_key};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, params};
use std::collections::{HashMap, HashSet};

impl Library {
    /// A separate WAL connection keeps network requests and bulk SQL off the
    /// command worker. Only the short publication transaction takes a write lock.
    pub fn sync_connection(&self) -> Result<Self> {
        let path = self.db.path().context("Library has no backing file")?;
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;")?;
        Ok(Self {
            db,
            search_keys: Default::default(),
        })
    }

    /// Sync artists, albums and songs, and return whether any changed. Playlist
    /// refresh runs independently so it can fail without blocking the catalog.
    pub fn sync_from(&mut self, client: &Client, progress: impl Fn(String)) -> Result<bool> {
        let token = client.scan_token();
        let incremental = token.is_some() && self.load::<Option<String>>("server_scan")? == token;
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
        let (snapshot, unchanged) = client.download(baseline, &progress)?;
        progress("Saving library…".into());
        self.publish(
            &snapshot,
            incremental.then_some(&unchanged),
            token.as_deref(),
            None,
        )
    }

    pub fn replace(&mut self, catalog: &Snapshot) -> Result<()> {
        self.publish(catalog, None, None, Some(&catalog.playlists))?;
        Ok(())
    }

    fn publish(
        &mut self,
        catalog: &Snapshot,
        unchanged: Option<&HashSet<String>>,
        token: Option<&str>,
        playlists: Option<&[crate::Playlist]>,
    ) -> Result<bool> {
        let mut ids = HashSet::with_capacity(catalog.songs.len());
        ensure!(
            catalog.songs.iter().all(|song| ids.insert(&song.id)),
            "Duplicate track in library response"
        );
        let ids = serde_json::to_string(&ids)?;
        let albums = ids_json(&catalog.albums)?;
        let artists = ids_json(&catalog.artists)?;
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let retired = crate::search::cache_path(&tx)?;
        let previous = tx.total_changes();
        if let Some(unchanged) = unchanged {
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
                    .filter(|a| !unchanged.contains(&a.id))
                    .map(|a| a.id.clone()),
            );
            if !changed.is_empty() {
                tx.execute(
                    "DELETE FROM songs WHERE album IN (SELECT value FROM json_each(?1))
                         AND id NOT IN (SELECT value FROM json_each(?2))",
                    params![serde_json::to_string(&changed)?, ids],
                )?;
            }
        } else {
            tx.execute(
                "DELETE FROM songs WHERE id NOT IN (SELECT value FROM json_each(?))",
                [ids],
            )?;
        }
        tx.execute(
            "DELETE FROM albums WHERE id NOT IN (SELECT value FROM json_each(?))",
            [albums],
        )?;
        tx.execute(
            "DELETE FROM artists WHERE id NOT IN (SELECT value FROM json_each(?))",
            [artists],
        )?;
        upsert_songs(&tx, &catalog.songs)?;
        upsert_metadata(&tx, catalog)?;
        let changed = previous != tx.total_changes();
        // Logout clears state. Seed the first generation for the new account.
        if changed && retired.is_none() {
            tx.execute(
                "INSERT INTO state VALUES ('search_generation',random())",
                [],
            )?;
        }
        if let Some(playlists) = playlists {
            replace_playlists(&tx, playlists)?;
        }
        tx.execute(
            "INSERT INTO state VALUES ('server_scan',?)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE value<>excluded.value",
            [serde_json::to_string(&token)?],
        )?;
        tx.commit()?;
        if changed {
            self.search_keys = Default::default();
            crate::search::retire(retired);
        }
        Ok(changed)
    }
}

fn ids_json(rows: &[Record]) -> Result<String> {
    Ok(serde_json::to_string(
        &rows.iter().map(|r| &r.id).collect::<Vec<_>>(),
    )?)
}

fn upsert_songs(db: &Connection, songs: &[Record]) -> Result<()> {
    let mut add=db.prepare("INSERT INTO songs VALUES(?,?,?,?,?,?,?,?,?)
        ON CONFLICT(id) DO UPDATE SET data=excluded.data, album=excluded.album, artist=excluded.artist,
        disc=excluded.disc, track=excluded.track, title_key=excluded.title_key,
        artist_key=excluded.artist_key, album_key=excluded.album_key WHERE data<>excluded.data")?;
    let mut clear = db.prepare("DELETE FROM credits WHERE song=?")?;
    let mut credit = db.prepare("INSERT OR IGNORE INTO credits VALUES(?,?)")?;
    for s in songs {
        let num = |n: Option<usize>| n.map(|i| format!("{i:06}")).unwrap_or_default();
        let album = format!(
            "{}\x01{}\x01{}\x01{}",
            sort_key(&s.album),
            s.album_id,
            num(s.disc),
            num(s.track)
        );
        let artist = format!("{}\x01{album}", sort_key(&s.artist));
        if add.execute(params![
            s.id,
            serde_json::to_string(s)?,
            s.album_id,
            s.artist_id,
            s.disc.map(|i| i as i64),
            s.track.map(|i| i as i64),
            sort_key(&s.title),
            artist,
            album
        ])? != 0
        {
            clear.execute([&s.id])?;
            for id in &s.credits {
                credit.execute(params![id, s.id])?;
            }
        }
    }
    Ok(())
}

fn upsert_metadata(db: &Connection, catalog: &Snapshot) -> Result<()> {
    let mut album=db.prepare("INSERT INTO albums VALUES(?,?,?,?,?,?)
        ON CONFLICT(id) DO UPDATE SET data=excluded.data,artist=excluded.artist,sort_artist=excluded.sort_artist,
        released=excluded.released,added=excluded.added WHERE data<>excluded.data")?;
    let mut clear = db.prepare("DELETE FROM album_coowners WHERE album=?")?;
    let mut owner = db.prepare("INSERT OR IGNORE INTO album_coowners VALUES(?,?)")?;
    for a in &catalog.albums {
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
    let mut artist=db.prepare("INSERT INTO artists VALUES(?,?,?)
        ON CONFLICT(id) DO UPDATE SET data=excluded.data,name=excluded.name WHERE data<>excluded.data")?;
    for a in &catalog.artists {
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
        assert!(writer.publish(&catalog, None, Some("A"), None)?);
        let before = writer.db.total_changes();
        assert!(!writer.publish(&catalog, None, Some("A"), None)?);
        assert_eq!(writer.db.total_changes(), before);

        catalog.albums.pop();
        catalog.songs = vec![record("b", "two", "new"), record("e", "two", "new")];
        let unchanged = HashSet::from(["one".into()]);
        assert!(writer.publish(&catalog, Some(&unchanged), Some("A"), None)?);
        assert_eq!(db.album_song_ids("one")?, ["a"]);
        assert_eq!(db.album_song_ids("two")?, ["b", "e"]);
        assert!(db.album_info("three")?.is_none());
        assert_eq!(db.album_song_ids("")?, ["single"]);
        assert_eq!(db.artist("guest")?.len(), 2);
        assert_eq!(db.artist("new")?.len(), 2);
        assert_eq!(db.load::<String>("server_scan")?, "A");

        // A subsequent full read also prunes ungrouped songs.
        assert!(writer.publish(&catalog, None, None, None)?);
        assert!(db.album_song_ids("")?.is_empty());
        assert!(db.artist("guest")?.is_empty());
        assert_eq!(db.load::<Option<String>>("server_scan")?, None);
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
        db.publish(&first, None, Some("A"), Some(&first.playlists))?;
        db.db.execute_batch(
            "CREATE TRIGGER stop_sync BEFORE UPDATE ON state
             WHEN OLD.key='server_scan' BEGIN SELECT RAISE(ABORT,'disk error'); END;",
        )?;
        assert!(
            db.publish(&Snapshot::default(), None, Some("B"), None)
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
        db.publish(&first, None, Some("A"), Some(&first.playlists))?;
        db.stage(&Change {
            base: Some(original),
            local: Some(local.clone()),
            attempted: true,
        })?;
        db.replace_playlists(std::slice::from_ref(&other))?;
        // A catalog read started before the refresh cannot overwrite the new playlist.
        let mut writer = db.sync_connection()?;
        assert!(!writer.publish(&first, None, Some("A"), None)?);
        assert_eq!(db.playlists()?, [local, other]);
        assert!(db.pending()?[0].attempted);
        assert_eq!(db.album_song_ids("one")?, ["a"]);
        assert_eq!(db.load::<String>("server_scan")?, "A");
        Ok(())
    }
}
