//! Per-account annotations have a different lifetime from the scanned catalog.
use crate::{Client, Kind, Library, Record, Snapshot, api::text};
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

mod diagnostics;
pub(crate) use diagnostics::trim_log;
pub use diagnostics::{
    Diagnostic, DiagnosticStats, ListenFailure, ListenFailureKind, ListenStatus,
};
mod filtered;
mod outbox;
pub use filtered::{FavoriteIndex, FavoriteOrder};
mod refresh;
#[cfg(test)]
mod tests;

pub(crate) use outbox::pending;
pub use outbox::{Edit, Issue, Listen, ListenRefused, Pending, StarRefused, not_sent};
pub use refresh::Applied;
pub(crate) use refresh::{catalog_counts, prune_info};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Media {
    Song,
    Album,
    Artist,
}
impl Media {
    fn key(self) -> &'static str {
        match self {
            Self::Song => "song",
            Self::Album => "album",
            Self::Artist => "artist",
        }
    }
    fn table(self) -> &'static str {
        match self {
            Self::Song => "songs",
            Self::Album => "albums",
            Self::Artist => "artists",
        }
    }
    fn parse(s: &str) -> Result<Self> {
        match s {
            "song" => Ok(Self::Song),
            "album" => Ok(Self::Album),
            "artist" => Ok(Self::Artist),
            _ => anyhow::bail!("Unknown favorite type"),
        }
    }
}
pub type Stars = HashMap<Media, HashSet<String>>;
pub type Counts = HashMap<Media, HashMap<String, i64>>;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum Resource {
    Favorites,
    Recent,
    Frequent,
    Album(String),
    Artist(String),
}
impl Resource {
    fn key(&self) -> String {
        match self {
            Self::Favorites => "favorites".into(),
            Self::Recent => "recent".into(),
            Self::Frequent => "frequent".into(),
            Self::Album(id) => format!("album/{id}"),
            Self::Artist(id) => format!("artist/{id}"),
        }
    }
}

#[derive(Deserialize)]
struct Annotation {
    #[serde(deserialize_with = "read_id")]
    id: String,
    #[serde(default)]
    starred: Option<String>,
    #[serde(rename = "playCount", default)]
    plays: Option<i64>,
    #[serde(default)]
    played: Option<String>,
}
fn read_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) if !s.is_empty() => Ok(s),
        Value::Number(n) => Ok(n.to_string()),
        _ => Err(serde::de::Error::custom("Missing media ID")),
    }
}
// Decode one object at a time so nested credits and artwork do not accumulate.
struct FavoriteRow<const TYPE: u8>(Annotation, String);
impl<'de, const TYPE: u8> Deserialize<'de> for FavoriteRow<TYPE> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let row = Value::deserialize(d)?;
        let kind = [Kind::Song, Kind::Album, Kind::Artist][TYPE as usize];
        let record = Record::parse(&row, kind).map_err(D::Error::custom)?;
        Ok(Self(
            Annotation::deserialize(&row).map_err(D::Error::custom)?,
            serde_json::to_string(&record).map_err(D::Error::custom)?,
        ))
    }
}
#[derive(Default, Deserialize)]
struct Starred {
    #[serde(default)]
    song: Vec<FavoriteRow<0>>,
    #[serde(default)]
    album: Vec<FavoriteRow<1>>,
    #[serde(default)]
    artist: Vec<FavoriteRow<2>>,
}
#[derive(Default)]
pub struct Update {
    // A read that overlapped a submission may carry an older play count.
    pub preserve_local_counts: bool,
    pub(crate) requested_at: i64,
    items: Vec<(Media, Annotation)>,
    metadata: Vec<String>,
    pub expected_version: Option<i64>,
    albums: Vec<Record>,
    songs: Vec<Record>,
}
impl Update {
    pub(crate) fn album(&mut self, id: &str, row: &Value) -> Result<()> {
        let songs = crate::api::album_tracks(row, id)?;
        let mut album = Record::parse(row, Kind::Album)?;
        let mut seen = HashSet::new();
        self.add(Media::Album, row)?;
        album.count = songs.len();
        for s in songs {
            self.add(Media::Song, s)?;
            let mut song = Record::parse(s, Kind::Song)?;
            ensure!(seen.insert(song.id.clone()), "Invalid album tracks");
            song.album_id.clone_from(&album.id);
            if song.cover.is_empty() {
                song.cover.clone_from(&album.cover);
            }
            self.songs.push(song);
        }
        self.albums.push(album);
        Ok(())
    }

    pub(crate) fn artist(&mut self, id: &str, row: &Value) -> Result<()> {
        ensure!(!id.is_empty() && text(row, "id") == id, "Unexpected artist");
        self.add(Media::Artist, row)?;
        let mut seen = HashSet::new();
        for a in crate::api::list(row, "album")? {
            let album = Record::parse(a, Kind::Album)?;
            if seen.insert(album.id.clone()) {
                self.add(Media::Album, a)?;
                self.albums.push(album);
            }
        }
        Ok(())
    }

    fn favorites<const TYPE: u8>(&mut self, kind: Media, rows: Vec<FavoriteRow<TYPE>>) {
        for FavoriteRow(annotation, json) in rows {
            self.items.push((kind, annotation));
            self.metadata.push(json);
        }
    }
    fn add(&mut self, kind: Media, row: &Value) -> Result<()> {
        self.items.push((kind, Annotation::deserialize(row)?));
        Ok(())
    }
}
impl Client {
    pub fn personal(&self, resource: &Resource) -> Result<Update> {
        let mut data = Update::default();
        match resource {
            Resource::Favorites => {
                #[derive(Deserialize)]
                struct Envelope {
                    #[serde(rename = "subsonic-response")]
                    body: Body,
                }
                #[derive(Deserialize)]
                struct Body {
                    status: String,
                    starred2: Option<Starred>,
                }
                let mut response = self.post("getStarred2", &[("f", "json")])?;
                let reader = response.with_config().limit(512 * 1024 * 1024).reader();
                let body =
                    serde_json::from_reader::<_, Envelope>(std::io::BufReader::new(reader))?.body;
                ensure!(body.status == "ok", "Could not refresh favorites");
                let stars = body.starred2.context("Missing favorites list")?;
                data.favorites(Media::Song, stars.song);
                data.favorites(Media::Album, stars.album);
                data.favorites(Media::Artist, stars.artist);
            }
            Resource::Recent | Resource::Frequent => {
                let body = self.json(
                    "getAlbumList2",
                    &[("type", &resource.key()), ("size", "20")],
                )?;
                ensure!(body["albumList2"].is_object(), "Missing album list");
                for row in crate::api::list(&body["albumList2"], "album")? {
                    data.add(Media::Album, row)?;
                    data.albums.push(Record::parse(row, Kind::Album)?);
                }
            }
            Resource::Album(id) => {
                data.requested_at = crate::sync::request_time();
                let body = self.json("getAlbum", &[("id", id)])?;
                data.album(id, &body["album"])?;
            }
            Resource::Artist(id) => {
                data.requested_at = crate::sync::request_time();
                let body = self.json("getArtist", &[("id", id)])?;
                data.artist(id, &body["artist"])?;
            }
        }
        Ok(data)
    }
}

fn favorite_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<Record> {
    if row.get_ref(1)? == rusqlite::types::ValueRef::Null {
        return Ok(Record {
            id: row.get(0)?,
            title: "Unavailable".into(),
            ..Default::default()
        });
    }
    crate::songs::song(row)
}

impl Library {
    pub fn stars(&self) -> Result<Stars> {
        let mut out = Stars::new();
        let mut stmt = self.db.prepare("SELECT kind,id FROM favorite_order")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            out.entry(Media::parse(row.get_ref(0)?.as_str()?)?)
                .or_default()
                .insert(row.get(1)?);
        }
        Ok(out)
    }
    pub fn favorite_page(
        &self,
        kind: Media,
        offset: usize,
        limit: usize,
    ) -> Result<(Vec<Record>, usize)> {
        let total = self
            .db
            .query_row(
                "SELECT total FROM favorite_totals WHERE kind=?",
                [kind.key()],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or_default() as usize;
        let sql = format!(
            "SELECT f.id,coalesce(
                (SELECT data FROM {} WHERE id=f.id),
                (SELECT data FROM favorite_info WHERE kind=f.kind AND id=f.id))
            FROM favorite_order f
            WHERE f.kind=? ORDER BY f.starred DESC,f.id LIMIT ? OFFSET ?",
            kind.table()
        );
        let rows = self
            .db
            .prepare_cached(&sql)?
            .query_map(
                params![kind.key(), limit as i64, offset as i64],
                favorite_record,
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok((rows, total))
    }
    pub fn favorite_range(
        &self,
        kind: Media,
        range: std::ops::Range<usize>,
    ) -> Result<Vec<String>> {
        let mut query = self.db.prepare_cached(
            "SELECT id FROM favorite_order WHERE kind=?
             ORDER BY starred DESC,id LIMIT ? OFFSET ?",
        )?;
        let args = params![kind.key(), range.len() as i64, range.start as i64];
        Ok(query
            .query_map(args, |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn is_starred(&self, kind: Media, id: &str) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM favorite_order WHERE kind=? AND id=?")?
            .exists(params![kind.key(), id])?)
    }
    pub fn counts(&self) -> Result<Counts> {
        let mut out = Counts::new();
        let mut stmt = self
            .db
            .prepare("SELECT kind,id,plays FROM play_stats WHERE plays IS NOT NULL")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            out.entry(Media::parse(row.get_ref(0)?.as_str()?)?)
                .or_default()
                .insert(row.get(1)?, row.get(2)?);
        }
        Ok(out)
    }
}
