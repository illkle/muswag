use crate::{
    Change, Library, Playlist,
    api::text,
    songs::{song, sort_key},
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, Params, params};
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
    /// Additional album owners named in displayArtist, independent of fallback links.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub album_artist_ids: Vec<String>,
    pub album: String,
    pub album_id: String,
    pub cover: String,
    pub duration: f64,
    /// Original file size reported by the server, independent of transcoding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    pub genre: String,
    pub release: String,
    pub added: String,
    pub track: Option<usize>,
    pub disc: Option<usize>,
    pub count: usize,
    // These are written to play_stats only. They must never change the
    // serialized album baseline used to skip unchanged track lists.
    #[serde(skip)]
    pub plays: Option<i64>,
    #[serde(skip)]
    pub played: Option<String>,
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
    // The display line determines whether the track list needs an artist
    // column. Only albums also use it to select links: song links keep guests.
    pub(crate) fn resolve_credits(&mut self, kind: Kind, display: &str) {
        if self.credit_names.is_empty() {
            if kind != Kind::Artist && self.artist.is_empty() {
                self.artist = "Unknown artist".into();
                self.artist_id.clear();
            }
            return;
        }
        let credits = self.credit_names.iter().zip(&self.credits);
        let names = display.split(" • ");
        if kind == Kind::Album {
            // Navidrome may list track guests on the album. Only explicitly
            // named collaborators are owners, even if a different name fails.
            self.album_artist_ids = credits
                .clone()
                .filter(|&(name, id)| {
                    !id.is_empty()
                        && id != &self.artist_id
                        && names.clone().any(|part| part == name)
                })
                .map(|(_, id)| id.clone())
                .collect();
        }
        // Like the original name-to-ID map, the last matching entry wins.
        let find = |name: &str| {
            credits
                .clone()
                .rfind(|(n, _)| *n == name)
                .map(|(_, id)| id)
                .filter(|id| !id.is_empty())
        };
        if display.is_empty() || !names.clone().all(|name| find(name).is_some()) {
            self.artist = self.credit_names.join(", ");
            return;
        }
        self.artist = display.replace(" • ", ", ");
        if kind == Kind::Album {
            self.credits = names.clone().filter_map(find).cloned().collect();
            self.credit_names = names.map(str::to_owned).collect();
        }
    }

    pub(crate) fn parse(v: &Value, kind: Kind) -> Result<Self> {
        let id = text(v, "id");
        ensure!(!id.is_empty(), "Missing item ID");
        let mut title = text(v, "title");
        if title.is_empty() {
            title = text(v, "name");
        }
        let (credits, credit_names) = v["artists"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| (text(a, "id"), text(a, "name")))
            .unzip();
        let release = release_date(v);
        let number = |k: &str| v[k].as_u64().map(|n| n as usize);
        let mut record = Self {
            id,
            title,
            artist: text(v, "artist"),
            artist_id: text(v, "artistId"),
            credits,
            credit_names,
            album_artist_ids: Vec::new(),
            album: text(v, "album"),
            album_id: text(v, "albumId"),
            cover: text(v, "coverArt"),
            genre: text(v, "genre"),
            duration: v["duration"].as_f64().unwrap_or_default(),
            size: (kind == Kind::Song)
                .then(|| {
                    v["size"]
                        .as_u64()
                        .or_else(|| v["size"].as_str()?.parse().ok())
                })
                .flatten()
                .filter(|&n| n > 0 && n <= i64::MAX as u64),
            track: number("track"),
            disc: number("discNumber"),
            release,
            added: text(v, "created"),
            count: number("songCount").unwrap_or_default(),
            plays: v["playCount"].as_i64(),
            played: v["played"].as_str().map(str::to_owned),
        };
        record.resolve_credits(kind, v["displayArtist"].as_str().unwrap_or_default());
        Ok(record)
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
    let mut statement = db.prepare_cached(sql)?;
    let mut rows = statement.query([])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        result.push(serde_json::from_str(row.get_ref(0)?.as_str()?)?);
    }
    Ok(result)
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

// The primary ID is always an owner. Additional owners come only from
// displayArtist, never from a fallback list that may include track guests.
// Keep the small set of matching IDs on the outside of each CROSS JOIN.
// Otherwise SQLite can scan the entire song index twice for a single artist.
const OWN_ALBUMS: &str = "own(id) AS (
    SELECT id FROM albums WHERE artist=?1
    UNION
    SELECT album FROM album_coowners WHERE artist=?1
)";

fn artist_sql(fields: &str) -> String {
    format!(
        "WITH {OWN_ALBUMS}, matches(id) AS (
            SELECT s.id FROM own a CROSS JOIN songs s ON s.album=a.id
            UNION SELECT id FROM songs WHERE artist=?1
            UNION SELECT song FROM credits WHERE artist=?1
        )
        SELECT {fields} FROM matches m CROSS JOIN songs s ON s.id=m.id
        LEFT JOIN albums a ON a.id=s.album
        ORDER BY a.id IN own DESC,a.released DESC,s.album,s.disc,s.track,s.id"
    )
}

pub struct Discography {
    pub songs: Vec<Record>,
    pub releases: Vec<(usize, Record)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", from = "String")]
pub enum AlbumOrder {
    Year,
    #[default]
    YearDesc,
    Artist,
    ArtistDesc,
    Added,
}

impl From<&str> for AlbumOrder {
    fn from(value: &str) -> Self {
        match value {
            "year" => Self::Year,
            "artist" => Self::Artist,
            "artist-desc" => Self::ArtistDesc,
            "added" => Self::Added,
            _ => Self::YearDesc,
        }
    }
}

impl From<String> for AlbumOrder {
    fn from(value: String) -> Self {
        Self::from(value.as_str())
    }
}

impl AlbumOrder {
    pub(crate) fn sort(self) -> &'static str {
        match self {
            Self::Year => "released='',released",
            Self::Artist => "sort_artist,released DESC",
            Self::ArtistDesc => "sort_artist DESC,released DESC",
            Self::Added => "added DESC",
            Self::YearDesc => "released DESC",
        }
    }

    pub(crate) fn page_sql(self) -> String {
        format!(
            "SELECT id,data FROM albums ORDER BY {},id LIMIT ? OFFSET ?",
            self.sort()
        )
    }

    pub fn reversed(self) -> Self {
        match self {
            Self::Year => Self::YearDesc,
            Self::YearDesc => Self::Year,
            Self::Artist => Self::ArtistDesc,
            Self::ArtistDesc => Self::Artist,
            Self::Added => Self::Added,
        }
    }
}

impl Library {
    pub fn replace_playlists(&mut self, remote: &[Playlist]) -> Result<()> {
        let tx = self.db.transaction()?;
        replace_playlists(&tx, remote)?;
        tx.commit()?;
        Ok(())
    }
    pub fn albums(
        &self,
        order: impl Into<AlbumOrder>,
        offset: usize,
        limit: usize,
    ) -> Result<(Vec<Record>, usize)> {
        let items = read(
            &self.db,
            &order.into().page_sql(),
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
        Ok(read(
            &self.db,
            "SELECT id,data FROM artists WHERE id=?1
             UNION ALL SELECT id,data FROM favorite_info WHERE kind='artist' AND id=?1 LIMIT 1",
            [id],
        )?
        .pop())
    }
    /// Releases discovered by getArtist since the last catalog scan.
    pub fn artist_extras(&self, id: &str) -> Result<Vec<Record>> {
        let data: Option<String> = self
            .db
            .query_row("SELECT extras FROM artist_pages WHERE id=?", [id], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(data
            .map(|s| serde_json::from_str(&s))
            .transpose()?
            .unwrap_or_default())
    }
    /// Keep direct releases first, then unique albums with credited tracks.
    /// Both sections use the same release order as the artist playback source.
    pub fn artist_albums(&self, id: &str) -> Result<(Vec<Record>, usize)> {
        let mut stmt = self.db.prepare_cached(&format!(
            "WITH {OWN_ALBUMS}, matches(id) AS (
                SELECT id FROM own
                UNION SELECT album FROM songs WHERE artist=?1
                UNION SELECT s.album FROM credits c CROSS JOIN songs s ON s.id=c.song WHERE c.artist=?1
            )
            SELECT a.id,a.data,a.id IN own AS primary_release
            FROM matches m CROSS JOIN albums a ON a.id=m.id
            ORDER BY primary_release DESC,a.released DESC,a.id"
        ))?;
        let mut rows = stmt.query([id])?;
        let mut albums = vec![];
        let mut own = 0;
        while let Some(row) = rows.next()? {
            albums.push(song(row)?);
            own += usize::from(row.get::<_, bool>(2)?);
        }
        let mut extra = self.artist_extras(id)?;
        if !extra.is_empty() {
            let known: std::collections::HashSet<_> = albums.iter().map(|a| &a.id).collect();
            extra.retain(|a| !known.contains(&a.id));
            own += extra.len();
            albums.splice(0..0, extra);
        }
        Ok((albums, own))
    }
    pub fn album_info(&self, id: &str) -> Result<Option<Record>> {
        Ok(read(
            &self.db,
            "SELECT id,data FROM albums WHERE id=?1
             UNION ALL SELECT id,data FROM favorite_info WHERE kind='album' AND id=?1 LIMIT 1",
            [id],
        )?
        .pop())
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
        read(&self.db, &artist_sql("s.id,s.data"), [id])
    }

    /// Playback and selection only need the order, never the serialized records.
    pub fn artist_song_ids(&self, id: &str) -> Result<Vec<String>> {
        let mut query = self.db.prepare_cached(&artist_sql("s.id"))?;
        Ok(query
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Resolve headings and tracks from the same catalog revision.
    pub fn discography(&self, id: &str) -> Result<Discography> {
        let tx = self.db.unchecked_transaction()?;
        let songs = self.artist(id)?;
        let mut releases = Vec::new();
        for (i, song) in songs.iter().enumerate() {
            if (i == 0 || song.album_id != songs[i - 1].album_id)
                && let Some(album) = self.album_info(&song.album_id)?
            {
                releases.push((i, album));
            }
        }
        tx.commit()?;
        Ok(Discography { songs, releases })
    }
    pub fn tracks(&self, ids: impl IntoIterator<Item = impl AsRef<str>>) -> Result<Vec<Record>> {
        let ids = ids.into_iter();
        // Keep the entire page in one WAL snapshot, even with repeated tracks.
        let tx = (ids.size_hint().1 != Some(1))
            .then(|| self.db.unchecked_transaction())
            .transpose()?;
        let mut out = Vec::with_capacity(ids.size_hint().0);
        let mut stmt = self.db.prepare_cached(
            "SELECT id,data FROM songs WHERE id=?1
                 UNION ALL SELECT id,data FROM favorite_info WHERE kind='song' AND id=?1 LIMIT 1",
        )?;
        for id in ids {
            if let Some(item) = stmt.query_map([id.as_ref()], song)?.next() {
                out.push(item?);
            }
        }
        if let Some(tx) = tx {
            tx.commit()?;
        }
        Ok(out)
    }
    pub fn playlist_layout(&self, playlist: &Playlist) -> Result<PlaylistLayout> {
        let mut layout = PlaylistLayout::default();
        let mut seen = std::collections::HashSet::new();
        // The primary key is also unique but would read and parse the full
        // JSON track for every entry. This covering index includes duration.
        let mut query = self.db.prepare_cached(
            "SELECT j.key,coalesce(s.album,json_extract(f.data,'$.album_id'),''),
                    coalesce(json_extract(s.data,'$.duration'),json_extract(f.data,'$.duration'),0)
             FROM json_each(?) j LEFT JOIN songs s INDEXED BY playlist_info ON s.id=j.value
             LEFT JOIN favorite_info f ON s.id IS NULL AND f.kind='song' AND f.id=j.value
             WHERE s.id IS NOT NULL OR f.id IS NOT NULL ORDER BY j.key",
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
    fn unedited_playlists(&self) -> Result<Vec<Playlist>> {
        // Exclude overwritten or deleted rows before decoding their song lists.
        values(
            &self.db,
            "SELECT data FROM playlists p WHERE NOT EXISTS
            (SELECT 1 FROM edits e WHERE e.id=p.id) ORDER BY p.rowid",
        )
    }

    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let mut items = self.unedited_playlists()?;
        items.extend(self.pending()?.into_iter().filter_map(|edit| edit.local));
        items.sort_by_cached_key(|p| sort_key(&p.name));
        Ok(items)
    }

    /// The sidebar and pending-change UI share one read of the edit journal.
    pub fn playlist_view(&self) -> Result<(Vec<Playlist>, Vec<Change>)> {
        let mut items = self.unedited_playlists()?;
        let edits = self.pending()?;
        items.extend(edits.iter().filter_map(|edit| edit.local.clone()));
        items.sort_by_cached_key(|p| sort_key(&p.name));
        Ok((items, edits))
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
    use serde_json::json;

    #[test]
    fn source_size_is_optional_and_only_belongs_to_recordings() -> Result<()> {
        for value in [json!(123456), json!("123456")] {
            let v = json!({"id":"track", "size":value});
            assert_eq!(Record::parse(&v, Kind::Song)?.size, Some(123456));
            let album = Record::parse(&v, Kind::Album)?;
            assert!(serde_json::to_value(album)?.get("size").is_none());
        }
        for value in [
            json!(null),
            json!(0),
            json!(-5),
            json!("unknown"),
            json!(u64::MAX),
        ] {
            let v = json!({"id":"track", "size":value});
            assert_eq!(Record::parse(&v, Kind::Song)?.size, None);
        }
        Ok(())
    }

    #[test]
    fn album_orders_keep_release_ties_and_missing_dates() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Library::open(root.path(), None)?;
        let albums = [
            ("a", "Z", "2020", "3"),
            ("b", "A", "2023", "1"),
            ("c", "Z", "2022", "2"),
            ("d", "B", "", "4"),
        ]
        .map(|(id, artist, release, added)| Record {
            id: id.into(),
            artist: artist.into(),
            release: release.into(),
            added: added.into(),
            ..Default::default()
        })
        .to_vec();
        db.replace(&Snapshot {
            albums,
            ..Default::default()
        })?;
        for (order, expected) in [
            (AlbumOrder::Year, "acbd"),
            (AlbumOrder::YearDesc, "bcad"),
            (AlbumOrder::Artist, "bdca"),
            (AlbumOrder::ArtistDesc, "cadb"),
            (AlbumOrder::Added, "dacb"),
        ] {
            let (rows, total) = db.albums(order, 0, 4)?;
            assert_eq!(total, 4);
            assert_eq!(
                db.album_ids(order, vec![0..1, 2..4])?,
                [&rows[0].id, &rows[2].id, &rows[3].id].map(String::as_str)
            );
            assert_eq!(rows.into_iter().map(|r| r.id).collect::<String>(), expected);
            assert_eq!(order.reversed().reversed(), order);
        }
        Ok(())
    }

    #[test]
    fn album_links_follow_exact_display_names_while_songs_keep_guests() -> Result<()> {
        let v = json!({
            "id": "block", "artistId": "y", "displayArtist": "Yanix",
            "artists": [{"id": "y", "name": "Yanix"}, {"id": "l", "name": "ЛСП"}]
        });
        let album = Record::parse(&v, Kind::Album)?;
        assert_eq!(album.artist, "Yanix");
        assert_eq!(album.credits, ["y"]);
        assert_eq!(album.credit_names, ["Yanix"]);
        let song = Record::parse(&v, Kind::Song)?;
        assert_eq!(song.artist, album.artist);
        assert_eq!(song.credits, ["y", "l"]);
        assert_eq!(song.credit_names, ["Yanix", "ЛСП"]);

        let comma = Record::parse(
            &json!({
                "id": "a", "displayArtist": "A, B • C",
                "artists": [{"id":"c","name":"C"}, {"id":"b","name":"B"}, {"id":"ab","name":"A, B"}]
            }),
            Kind::Album,
        )?;
        assert_eq!(comma.credit_names, ["A, B", "C"]);
        assert_eq!(comma.credits, ["ab", "c"]);
        assert!(!comma.album_artist_ids.iter().any(|id| id == "b"));
        Ok(())
    }

    #[test]
    fn unresolved_album_links_fall_back_together_without_promoting_guests() -> Result<()> {
        let mut v = json!({
            "id":"a", "artistId":"first", "artist":"First",
            "artists":[{"id":"guest","name":"Toxi"}, {"id":"second","name":"Toxi$"}],
            "displayArtist":"Toxi$ • Missing"
        });
        let album = Record::parse(&v, Kind::Album)?;
        assert_eq!(album.artist, "Toxi, Toxi$");
        assert_eq!(album.credits, ["guest", "second"]);
        assert_eq!(album.album_artist_ids, ["second"]);
        v["displayArtist"] = Value::Null;
        let absent = Record::parse(&v, Kind::Album)?;
        assert_eq!(absent.credits, album.credits);
        assert!(absent.album_artist_ids.is_empty());
        v["artists"] = json!([]);
        v["displayArtist"] = json!("No matching ID");
        let primary = Record::parse(&v, Kind::Album)?;
        assert_eq!(primary.artist, "First");
        assert_eq!(primary.artist_id, "first");
        v["artistId"] = Value::Null;
        assert_eq!(Record::parse(&v, Kind::Album)?.artist, "First");
        v["artist"] = Value::Null;
        assert_eq!(Record::parse(&v, Kind::Album)?.artist, "Unknown artist");
        Ok(())
    }

    #[test]
    fn release_precision_respects_reissues() {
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
                Record::parse(
                    &json!({
                        "id": "c", "artistId": "other", "year": 2026,
                        "displayArtist": "Partner • Other",
                        "artists": [
                            {"id": "other", "name": "Other"},
                            {"id": "partner", "name": "Partner"},
                            {"id": "hero", "name": "Hero"}
                        ]
                    }),
                    Kind::Album,
                )?,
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
        let Discography { songs, releases } = db.discography("hero")?;
        assert_eq!(db.artist_song_ids("hero")?, ["2", "1", "3", "4"]);
        assert_eq!(db.artist_song_ids("partner")?, ["3", "5"]);
        assert_eq!(
            releases
                .iter()
                .map(|(i, a)| (*i, a.id.as_str()))
                .collect::<Vec<_>>(),
            [(0, "b"), (1, "a"), (2, "c")]
        );
        assert_eq!(
            db.tracks(["3", "missing", "1", "3"])?
                .into_iter()
                .map(|s| s.id)
                .collect::<Vec<_>>(),
            ["3", "1", "3"]
        );
        let (albums, own) = db.artist_albums("hero")?;
        assert_eq!(own, 2);
        assert_eq!(
            albums.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["b", "a", "c"]
        );
        assert_eq!(albums[2].credits, ["partner", "other"]);
        assert_eq!(albums[2].credit_names, ["Partner", "Other"]);
        assert_eq!(albums[2].artist, "Partner, Other");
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
