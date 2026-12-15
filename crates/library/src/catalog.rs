use crate::{
    Change, Library, Playlist, Snapshot,
    api::text,
    songs::{song, sort_key},
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, Params, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: String,
    pub credits: Vec<String>,
    #[serde(default)]
    pub credit_names: Vec<String>,
    pub album: String,
    pub album_id: String,
    pub cover: String,
    pub duration: f64,
    pub genre: String,
    pub release: String,
    pub added: String,
    pub track: Option<usize>,
    pub disc: Option<usize>,
    pub count: usize,
}
impl Record {
    pub(crate) fn parse(v: &Value) -> Result<Self> {
        let id = text(v, "id");
        ensure!(!id.is_empty(), "Missing item ID");
        let mut title = text(v, "title");
        if title.is_empty() {
            title = text(v, "name");
        }
        let credits = v["artists"]
            .as_array()
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let names = credits.iter().map(|a| text(a, "name")).collect::<Vec<_>>();
        let display = text(v, "displayArtist");
        let artist =
            if !display.is_empty() && display.split(" • ").all(|n| names.iter().any(|a| a == n)) {
                display.replace(" • ", ", ")
            } else if !names.is_empty() {
                names.join(", ")
            } else if !display.is_empty() {
                display
            } else {
                text(v, "artist")
            };
        let date = &v["originalReleaseDate"];
        let mut release = text(date, "year");
        if release.is_empty() {
            release = text(v, "year");
        }
        for key in ["month", "day"] {
            if let Some(n) = date[key].as_u64() {
                release.push_str(&format!("-{n:02}"))
            } else {
                break;
            }
        }
        let number = |k: &str| v[k].as_u64().map(|n| n as usize);
        Ok(Self {
            id,
            title,
            artist,
            artist_id: text(v, "artistId"),
            credit_names: names,
            credits: credits.iter().map(|a| text(a, "id")).collect(),
            album: text(v, "album"),
            album_id: text(v, "albumId"),
            cover: text(v, "coverArt"),
            genre: text(v, "genre"),
            duration: v["duration"].as_f64().unwrap_or_default(),
            track: number("track"),
            disc: number("discNumber"),
            release,
            added: text(v, "created"),
            count: number("songCount").unwrap_or_default(),
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Song,
    Album,
    Artist,
    Playlist,
}
pub struct Hit {
    pub kind: Kind,
    pub record: Record,
}
fn read(db: &Connection, sql: &str, args: impl Params) -> Result<Vec<Record>> {
    Ok(db
        .prepare_cached(sql)?
        .query_map(args, song)?
        .collect::<rusqlite::Result<_>>()?)
}
fn values<T: serde::de::DeserializeOwned>(db: &Connection, sql: &str) -> Result<Vec<T>> {
    db.prepare(sql)?
        .query_map([], |r| r.get::<_, String>(0))?
        .map(|v| Ok(serde_json::from_str(&v?)?))
        .collect()
}
fn replace_playlists(db: &Connection, playlists: &[Playlist]) -> Result<()> {
    db.execute("DELETE FROM playlists", [])?;
    let mut add = db.prepare("INSERT INTO playlists VALUES (?,?)")?;
    for p in playlists {
        add.execute(params![p.id, serde_json::to_string(p)?])?;
    }
    Ok(())
}
// Removing songs one by one would scan credits for every cascading
// delete. Both callers replace the entire catalog in a transaction.
pub(crate) fn clear_catalog(db: &Connection) -> Result<()> {
    db.execute_batch(
        "DELETE FROM credits; DELETE FROM songs; DELETE FROM albums; DELETE FROM artists;",
    )?;
    Ok(())
}
impl Library {
    /// A failed or partial download must not empty the offline library.
    pub fn replace(&mut self, catalog: &Snapshot) -> Result<()> {
        let tx = self.db.transaction()?;
        clear_catalog(&tx)?;
        {
            let mut add = tx.prepare("INSERT INTO songs VALUES(?,?,?,?,?,?,?,?,?)")?;
            let mut credit = tx.prepare("INSERT OR IGNORE INTO credits VALUES(?,?)")?;
            for s in &catalog.songs {
                let num = |n: Option<usize>| n.map(|i| format!("{i:06}")).unwrap_or_default();
                let album = format!(
                    "{}\x01{}\x01{}\x01{}",
                    sort_key(&s.album),
                    s.album_id,
                    num(s.disc),
                    num(s.track)
                );
                let artist = format!("{}\x01{album}", sort_key(&s.artist));
                add.execute(params![
                    s.id,
                    serde_json::to_string(s)?,
                    s.album_id,
                    s.artist_id,
                    s.disc.map(|i| i as i64),
                    s.track.map(|i| i as i64),
                    sort_key(&s.title),
                    artist,
                    album
                ])?;
                for id in &s.credits {
                    credit.execute(params![id, s.id])?;
                }
            }
        }
        {
            let mut album = tx.prepare("INSERT INTO albums VALUES(?,?,?,?,?,?)")?;
            for a in &catalog.albums {
                album.execute(params![
                    a.id,
                    serde_json::to_string(a)?,
                    a.artist_id,
                    sort_key(&a.artist),
                    a.release,
                    a.added
                ])?;
            }
            let mut artist = tx.prepare("INSERT OR REPLACE INTO artists VALUES(?,?,?)")?;
            for a in &catalog.artists {
                artist.execute(params![a.id, serde_json::to_string(a)?, sort_key(&a.title)])?;
            }
        }
        replace_playlists(&tx, &catalog.playlists)?;
        tx.commit()?;
        self.search_keys = None;
        Ok(())
    }
    pub fn albums(&self, order: &str, offset: usize, limit: usize) -> Result<(Vec<Record>, usize)> {
        let sort = match order {
            "year" => "released='',released",
            "artist" => "sort_artist,released DESC",
            "artist-desc" => "sort_artist DESC,released DESC",
            "added" => "added DESC",
            _ => "released DESC",
        };
        let items = read(
            &self.db,
            &format!("SELECT id,data FROM albums ORDER BY {sort},id LIMIT ? OFFSET ?"),
            params![limit as i64, offset as i64],
        )?;
        Ok((
            items,
            self.db
                .query_row("SELECT count(*) FROM albums", [], |r| r.get::<_, i64>(0))?
                as usize,
        ))
    }
    pub fn album_art(&self) -> Result<std::collections::HashMap<String, String>> {
        let mut query = self
            .db
            .prepare("SELECT id,json_extract(data,'$.cover') FROM albums")?;
        Ok(query
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn artists(&self) -> Result<Vec<Record>> {
        read(&self.db, "SELECT id,data FROM artists ORDER BY name,id", [])
    }
    pub fn album_info(&self, id: &str) -> Result<Option<Record>> {
        Ok(read(&self.db, "SELECT id,data FROM albums WHERE id=?", [id])?.pop())
    }
    pub fn album_song_ids(&self, id: &str) -> Result<Vec<String>> {
        let mut query = self
            .db
            .prepare_cached("SELECT id FROM songs WHERE album=? ORDER BY disc,track,id")?;
        Ok(query
            .query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn album(&self, id: &str) -> Result<(Option<Record>, Vec<Record>)> {
        Ok((
            self.album_info(id)?,
            read(
                &self.db,
                "SELECT id,data FROM songs WHERE album=? ORDER BY disc,track,id",
                [id],
            )?,
        ))
    }
    pub fn artist(&self, id: &str) -> Result<Vec<Record>> {
        read(
            &self.db,
            "SELECT s.id,s.data FROM songs s LEFT JOIN albums a ON a.id=s.album
        WHERE a.artist=?1 OR s.artist=?1 OR s.id IN(SELECT song FROM credits WHERE artist=?1)
        ORDER BY a.artist=?1 DESC,a.released DESC,s.album,s.disc,s.track,s.id",
            [id],
        )
    }
    pub fn tracks(&self, ids: impl IntoIterator<Item = impl AsRef<str>>) -> Result<Vec<Record>> {
        let mut out = vec![];
        let mut stmt = self
            .db
            .prepare_cached("SELECT id,data FROM songs WHERE id=?")?;
        for id in ids {
            if let Some(item) = stmt.query_map([id.as_ref()], song)?.next() {
                out.push(item?);
            }
        }
        Ok(out)
    }
    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let mut items: Vec<Playlist> = values(&self.db, "SELECT data FROM playlists")?;
        for edit in self.pending()? {
            items.retain(|p| p.id != edit.id());
            if let Some(p) = edit.local {
                items.push(p)
            }
        }
        items.sort_by_cached_key(|p| sort_key(&p.name));
        Ok(items)
    }
    pub fn pending(&self) -> Result<Vec<Change>> {
        values(&self.db, "SELECT data FROM edits ORDER BY rowid")
    }
    pub fn stage(&self, edit: &Change) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO edits VALUES(?,?)",
            params![edit.id(), serde_json::to_string(edit)?],
        )?;
        Ok(())
    }
    pub fn resolve(&mut self, id: &str, remote: &[Playlist]) -> Result<()> {
        let tx = self.db.transaction()?;
        replace_playlists(&tx, remote)?;
        tx.execute("DELETE FROM edits WHERE id=?", [id])?;
        tx.commit()?;
        Ok(())
    }
    /// Keep folded search keys in memory and hydrate only the rows shown by the picker.
    pub fn search(&mut self, query: &str) -> Result<Vec<Hit>> {
        let needle = sort_key(query);
        if needle.is_empty() {
            return Ok(vec![]);
        }
        if self.search_keys.is_none() {
            let mut keys = vec![];
            for (kind, table) in [
                (Kind::Artist, "artists"),
                (Kind::Album, "albums"),
                (Kind::Song, "songs"),
            ] {
                for row in self
                    .db
                    .prepare(&format!("SELECT id,data FROM {table}"))?
                    .query_map([], song)?
                {
                    let item = row?;
                    keys.push(SearchKey {
                        kind,
                        id: item.id,
                        title: sort_key(&item.title),
                        artist: sort_key(&item.artist),
                    });
                }
            }
            self.search_keys = Some(keys);
        }
        let playlists = self.playlists()?;
        let mut matches = Vec::new();
        for p in &playlists {
            let title = sort_key(&p.name);
            if let Some(score) = rank(&needle, &title, "") {
                matches.push((score, Kind::Playlist, p.id.as_str()));
            }
        }
        for item in self.search_keys.iter().flatten() {
            if let Some(score) = rank(&needle, &item.title, &item.artist) {
                matches.push((score, item.kind, item.id.as_str()));
            }
        }
        matches.sort_by_key(|m| m.0);
        let mut hits = vec![];
        for (_, kind, id) in matches.into_iter().take(20) {
            let table = match kind {
                Kind::Song => "songs",
                Kind::Artist => "artists",
                Kind::Album => "albums",
                Kind::Playlist => {
                    if let Some(p) = playlists.iter().find(|p| p.id == id) {
                        hits.push(Hit {
                            kind,
                            record: Record {
                                id: p.id.clone(),
                                title: p.name.clone(),
                                count: p.songs.len(),
                                ..Default::default()
                            },
                        });
                    }
                    continue;
                }
            };
            let record = self
                .db
                .prepare_cached(&format!("SELECT id,data FROM {table} WHERE id=?"))?
                .query_row([id], song)?;
            hits.push(Hit { kind, record });
        }
        Ok(hits)
    }
}
pub(crate) struct SearchKey {
    kind: Kind,
    id: String,
    title: String,
    artist: String,
}
fn rank(needle: &str, title: &str, artist: &str) -> Option<(u8, usize)> {
    let weight = if title == needle {
        0
    } else if title.starts_with(needle) {
        1
    } else if title.contains(needle) {
        2
    } else if artist.contains(needle) {
        3
    } else if needle
        .split_whitespace()
        .all(|word| title.contains(word) || artist.contains(word))
    {
        4
    } else {
        let mut chars = title.chars();
        if !needle.chars().all(|c| chars.any(|a| a == c)) {
            return None;
        }
        5
    };
    Some((weight, title.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_tracks_atomic_replacement_and_logout() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path(), None)?;
        let song = Record {
            id: "s".into(),
            title: "Élan".into(),
            credits: vec!["guest".into()],
            artist: "First".into(),
            ..Default::default()
        };
        let mut data = Snapshot {
            songs: vec![song.clone()],
            ..Default::default()
        };
        db.replace(&data)?;
        assert_eq!(db.search("FIRST elan")?.len(), 1);
        data.songs.push(song);
        assert!(db.replace(&data).is_err());
        assert_eq!(db.search("eln")?.len(), 1);
        assert_eq!(db.artist("guest")?.len(), 1);
        db.replace(&Snapshot::default())?;
        assert!(db.search("elan")?.is_empty());
        assert!(db.artist("guest")?.is_empty());
        data.songs.pop();
        db.replace(&data)?;
        assert!(!db.search("elan")?.is_empty());
        db.logout()?;
        assert!(db.search("elan")?.is_empty());
        Ok(())
    }
    #[test]
    fn uncertain_playlist_write_survives_sync_and_restart() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path(), None)?;
        let original = Playlist {
            id: "a".into(),
            name: "Before".into(),
            songs: vec!["x".into(), "x".into()],
            ..Default::default()
        };
        let mut local = original.clone();
        local.songs.pop();
        let data = Snapshot {
            playlists: vec![original.clone()],
            ..Default::default()
        };
        db.replace(&data)?;
        db.stage(&Change {
            base: Some(original),
            local: Some(local.clone()),
            attempted: true,
        })?;
        db.replace(&data)?;
        drop(db);
        let mut db = Library::open(root.path(), None)?;
        assert_eq!(db.playlists()?, [local]);
        assert!(db.pending()?[0].attempted);
        db.resolve("a", &data.playlists)?;
        assert!(db.pending()?.is_empty());
        assert_eq!(db.playlists()?, data.playlists);
        Ok(())
    }
}
