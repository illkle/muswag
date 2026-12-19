use crate::{
    Change, Library, Playlist,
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
// Keep the sortable date at the precision the server actually supplied.
// An original date can refine the release, but must never override a reissue.
fn release_date(v: &Value) -> String {
    fn parts(date: &Value) -> Option<(u64, Option<u64>, Option<u64>)> {
        let year = text(date, "year").parse().ok().filter(|y| *y > 0)?;
        let month = date["month"].as_u64().filter(|m| (1..=12).contains(m));
        let day = month.and_then(|_| date["day"].as_u64().filter(|d| (1..=31).contains(d)));
        Some((year, month, day))
    }
    let release = parts(&v["releaseDate"]);
    let original = parts(&v["originalReleaseDate"]);
    let Some((year, mut month, mut day)) = release.or(original) else {
        let year = text(v, "year");
        return if year == "0" { String::new() } else { year };
    };
    if let Some((y, m, d)) = original
        && year == y
        && (month.is_none() || month == m)
    {
        month = month.or(m);
        day = day.or(d);
    }
    match (month, day) {
        (Some(m), Some(d)) => format!("{year}-{m:02}-{d:02}"),
        (Some(m), None) => format!("{year}-{m:02}"),
        _ => year.to_string(),
    }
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
        let release = release_date(v);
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
pub(crate) fn pending(db: &Connection) -> Result<Vec<Change>> {
    values(db, "SELECT data FROM edits ORDER BY rowid")
}
pub(crate) fn replace_playlists(db: &Connection, playlists: &[Playlist]) -> Result<()> {
    let ids = playlists.iter().map(|p| &p.id).collect::<Vec<_>>();
    db.execute(
        "DELETE FROM playlists WHERE id NOT IN (SELECT value FROM json_each(?))",
        [serde_json::to_string(&ids)?],
    )?;
    let mut add = db.prepare("INSERT INTO playlists VALUES (?,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data WHERE data<>excluded.data")?;
    for p in playlists {
        add.execute(params![p.id, serde_json::to_string(p)?])?;
    }
    Ok(())
}
pub(crate) fn clear_catalog(db: &Connection) -> Result<()> {
    db.execute_batch(
        "DELETE FROM credits; DELETE FROM songs; DELETE FROM albums; DELETE FROM artists;",
    )?;
    Ok(())
}
/// Positions in the original playlist, including repeated occurrences but
/// excluding missing songs. Only the visible page needs full track records.
#[derive(Default)]
pub struct PlaylistLayout {
    pub positions: Vec<usize>,
    pub artwork: Vec<usize>,
    pub seconds: f64,
}

// A server can list guests alongside co-headliners in album credits. Match
// the credited ID *and* its name in the normalized album billing. Avoid
// expanding the JSON of every album when searching for a single artist.
const OWN_ALBUMS: &str = "own(id) AS (
    SELECT id FROM albums WHERE artist=?1
    UNION
    SELECT a.id FROM albums a, json_each(a.data,'$.credits') c
    WHERE instr(a.data,json_quote(?1)) > 0 AND c.value=?1
      AND instr(', ' || json_extract(a.data,'$.artist') || ', ',
                ', ' || json_extract(a.data,'$.credit_names[' || c.key || ']') || ', ') > 0
)";

impl Library {
    pub fn replace_playlists(&mut self, remote: &[Playlist]) -> Result<()> {
        let tx = self.db.transaction()?;
        replace_playlists(&tx, remote)?;
        tx.commit()?;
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
    pub fn artist_info(&self, id: &str) -> Result<Option<Record>> {
        Ok(read(&self.db, "SELECT id,data FROM artists WHERE id=?", [id])?.pop())
    }
    /// Keep direct releases first, then unique albums with credited tracks.
    /// Both sections use the same release order as the artist playback source.
    pub fn artist_albums(&self, id: &str) -> Result<(Vec<Record>, usize)> {
        let mut stmt = self.db.prepare_cached(&format!(
            "WITH {OWN_ALBUMS}, matches(id) AS (
                SELECT id FROM own
                UNION SELECT album FROM songs WHERE artist=?1
                UNION SELECT s.album FROM credits c JOIN songs s ON s.id=c.song WHERE c.artist=?1
            )
            SELECT a.id,a.data,a.id IN own AS primary_release
            FROM matches m JOIN albums a ON a.id=m.id
            ORDER BY primary_release DESC,a.released DESC,a.id"
        ))?;
        let mut rows = stmt.query([id])?;
        let mut albums = vec![];
        let mut own = 0;
        while let Some(row) = rows.next()? {
            albums.push(song(row)?);
            own += usize::from(row.get::<_, bool>(2)?);
        }
        Ok((albums, own))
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
            &format!(
                "WITH {OWN_ALBUMS}, matches(id) AS (
                SELECT s.id FROM own a JOIN songs s ON s.album=a.id
                UNION SELECT id FROM songs WHERE artist=?1
                UNION SELECT song FROM credits WHERE artist=?1
            )
            SELECT s.id,s.data FROM matches m JOIN songs s ON s.id=m.id
            LEFT JOIN albums a ON a.id=s.album
            ORDER BY a.id IN own DESC,a.released DESC,s.album,s.disc,s.track,s.id"
            ),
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
    pub fn playlist_layout(&self, playlist: &Playlist) -> Result<PlaylistLayout> {
        let mut layout = PlaylistLayout::default();
        let mut seen = std::collections::HashSet::new();
        // The primary key is also unique but would read and parse the full
        // JSON track for every entry. This covering index includes duration.
        let mut query = self.db.prepare_cached(
            "SELECT j.key, s.album, json_extract(s.data,'$.duration')
             FROM json_each(?) j JOIN songs s INDEXED BY playlist_info ON s.id=j.value ORDER BY j.key",
        )?;
        let mut rows = query.query([serde_json::to_string(&playlist.songs)?])?;
        while let Some(row) = rows.next()? {
            if seen.len() < 4 {
                let album = row.get_ref(1)?.as_str()?;
                if !album.is_empty() && !seen.contains(album) {
                    seen.insert(album.to_owned());
                    layout.artwork.push(layout.positions.len());
                }
            }
            layout.positions.push(row.get::<_, u32>(0)? as usize);
            layout.seconds += row.get::<_, f64>(2)?;
        }
        Ok(layout)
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
        pending(&self.db)
    }
    #[cfg(test)]
    pub(crate) fn stage(&self, edit: &Change) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO edits VALUES(?,?)",
            params![edit.id(), serde_json::to_string(edit)?],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Snapshot;
    #[test]
    fn release_precision_respects_reissues() {
        use serde_json::json;
        let mut v = json!({"year":2000,"releaseDate":{"year":2002},"originalReleaseDate":{"year":2001,"month":6,"day":3}});
        assert_eq!(release_date(&v), "2002");
        v["releaseDate"]["year"] = json!(2001);
        assert_eq!(release_date(&v), "2001-06-03");
        v["releaseDate"]["month"] = json!(5);
        assert_eq!(release_date(&v), "2001-05");
        assert_eq!(release_date(&json!({"year":1999})), "1999");
    }
    #[test]
    fn artist_combines_album_track_and_guest_matches_once_in_release_order() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path(), None)?;
        let album = |id: &str, artist: &str, year: &str| Record {
            id: id.into(),
            artist_id: artist.into(),
            release: year.into(),
            ..Default::default()
        };
        let track = |id: &str, album: &str, artist: &str, credits: &[&str]| Record {
            id: id.into(),
            album_id: album.into(),
            artist_id: artist.into(),
            credits: credits.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        db.replace(&Snapshot {
            albums: vec![
                album("a", "hero", "2022"),
                album("b", "hero", "2024"),
                Record {
                    artist: "Other, Partner".into(),
                    credits: vec!["other".into(), "partner".into(), "hero".into()],
                    credit_names: vec!["Other".into(), "Partner".into(), "Hero".into()],
                    ..album("c", "other", "2026")
                },
            ],
            songs: vec![
                track("1", "a", "other", &[]),
                track("2", "b", "hero", &["hero"]),
                track("3", "c", "other", &["hero"]),
                track("4", "", "hero", &[]),
                track("5", "c", "other", &[]),
            ],
            ..Default::default()
        })?;
        let songs = db.artist("hero")?;
        let (albums, own) = db.artist_albums("hero")?;
        assert_eq!(own, 2);
        assert_eq!(
            albums.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["b", "a", "c"]
        );
        assert_eq!(db.artist_albums("other")?.0.len(), 2);
        assert_eq!(db.artist_albums("partner")?.1, 1);
        assert_eq!(db.artist("partner")?.len(), 2);
        assert_eq!(
            songs.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["2", "1", "3", "4"]
        );
        Ok(())
    }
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
        db.review_edit(&db.pending()?[0], false)?;
        assert!(db.pending()?.is_empty());
        assert_eq!(db.playlists()?, data.playlists);
        Ok(())
    }
}
