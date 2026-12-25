//! Keep just the ordered favorite IDs and song lookup keys for one sort per list,
//! even for a very large library.
use super::{Library, Media, Record, Result};
use crate::{AlbumOrder, SongField, SongOrder, songs::sort_key};
use std::cmp::Ordering;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FavoriteOrder {
    Albums(AlbumOrder),
    Songs(SongOrder),
    SongsByDate { descending: bool },
}

pub struct FavoriteIndex {
    order: FavoriteOrder,
    revision: i64,
    ids: Vec<String>,
    keys: Vec<String>,
}

impl FavoriteIndex {
    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    pub fn position(&self, prefix: &str) -> usize {
        let mut key = sort_key(prefix);
        if matches!(self.order, FavoriteOrder::SongsByDate { .. }) {
            // In chronological order the matching titles need not be adjacent.
            return self
                .keys
                .iter()
                .position(|k| k.starts_with(&key))
                .unwrap_or(self.ids.len());
        }
        if matches!(self.order, FavoriteOrder::Songs(song) if song.descending) {
            key.push(char::MAX);
            self.keys.partition_point(|k| k > &key)
        } else {
            self.keys.partition_point(|k| k < &key)
        }
    }

    pub fn matches(&self, order: FavoriteOrder, revision: i64) -> bool {
        self.order == order && self.revision == revision
    }
}

impl Library {
    pub fn filtered_revision(&self) -> Result<i64> {
        // Both counters increase monotonically within a profile. Renaming a
        // song can change a filtered selection even when no heart changed.
        Ok(self.db.query_row(
            "SELECT coalesce(sum(CAST(value AS INTEGER)),0) FROM state
             WHERE key IN ('favorite_rows_revision','catalog_revision')",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn favorite_artists(&self) -> Result<Vec<Record>> {
        let (mut artists, _) = self.favorite_page(Media::Artist, 0, i64::MAX as usize)?;
        artists.sort_by_cached_key(|a| (sort_key(&a.title), a.id.clone()));
        Ok(artists)
    }

    pub fn favorite_index(&self, order: FavoriteOrder, revision: i64) -> Result<FavoriteIndex> {
        let mut index = FavoriteIndex {
            order,
            revision,
            ids: vec![],
            keys: vec![],
        };
        match order {
            FavoriteOrder::SongsByDate { descending } => {
                // The effective star includes offline edits. Compare instants,
                // including fractional seconds and server offsets. Unknown
                // dates go last in either direction, with a stable tie break.
                let direction = if descending { "DESC" } else { "ASC" };
                let mut stmt = self.db.prepare_cached(&format!(
                    "SELECT f.id,s.title_key,i.data FROM favorite_order f
                     LEFT JOIN songs s ON s.id=f.id
                     LEFT JOIN favorite_info i ON s.id IS NULL AND i.kind=f.kind AND i.id=f.id
                     WHERE f.kind='song'
                     ORDER BY CASE WHEN f.starred GLOB '????-??-??*' THEN julianday(f.starred) END
                         {direction} NULLS LAST,f.id"
                ))?;
                let mut rows = stmt.query([])?;
                while let Some(row) = rows.next()? {
                    index.ids.push(row.get(0)?);
                    index
                        .keys
                        .push(song_key(row, SongField::Title)?.unwrap_or_default());
                }
            }
            FavoriteOrder::Songs(sort) => {
                // A server can return a favorite before its next catalog scan.
                // Recreate the same key from its saved record in that case.
                let mut stmt = self.db.prepare_cached(&format!(
                    "SELECT f.id,s.{},i.data FROM favorite_order f
                     LEFT JOIN songs s ON s.id=f.id
                     LEFT JOIN favorite_info i ON s.id IS NULL AND i.kind=f.kind AND i.id=f.id
                     WHERE f.kind='song' ORDER BY f.starred DESC,f.id",
                    sort.column()
                ))?;
                let mut rows = stmt.query([])?;
                let mut songs = vec![];
                let mut missing = vec![];
                while let Some(row) = rows.next()? {
                    let id = row.get::<_, String>(0)?;
                    let Some(key) = song_key(row, sort.field)? else {
                        missing.push(id);
                        continue;
                    };
                    songs.push((key, id));
                }
                songs.sort_unstable();
                if sort.descending {
                    songs.reverse();
                }
                (index.keys, index.ids) = songs.into_iter().unzip();
                index.ids.extend(missing);
            }
            FavoriteOrder::Albums(sort) => {
                let mut stmt = self.db.prepare_cached(
                    "SELECT f.id,a.sort_artist,a.released,a.added,i.data FROM favorite_order f
                     LEFT JOIN albums a ON a.id=f.id
                     LEFT JOIN favorite_info i ON a.id IS NULL AND i.kind=f.kind AND i.id=f.id
                     WHERE f.kind='album' ORDER BY f.starred DESC,f.id",
                )?;
                let mut rows = stmt.query([])?;
                let mut albums = vec![];
                let mut missing = vec![];
                while let Some(row) = rows.next()? {
                    let id = row.get::<_, String>(0)?;
                    let (artist, released, added) =
                        if let Some(k) = row.get::<_, Option<String>>(1)? {
                            (k, row.get(2)?, row.get(3)?)
                        } else if let Some(data) = row.get::<_, Option<String>>(4)? {
                            let album: Record = serde_json::from_str(&data)?;
                            (sort_key(&album.artist), album.release, album.added)
                        } else {
                            missing.push(id);
                            continue;
                        };
                    albums.push((id, artist, released, added));
                }
                albums.sort_unstable_by(|a, b| {
                    let cmp = match sort {
                        AlbumOrder::Artist => a.1.cmp(&b.1),
                        AlbumOrder::ArtistDesc => b.1.cmp(&a.1),
                        AlbumOrder::Year => (a.2.is_empty(), &a.2).cmp(&(b.2.is_empty(), &b.2)),
                        AlbumOrder::YearDesc => b.2.cmp(&a.2),
                        AlbumOrder::Added => b.3.cmp(&a.3),
                    };
                    let by_year = if matches!(sort, AlbumOrder::Artist | AlbumOrder::ArtistDesc) {
                        b.2.cmp(&a.2)
                    } else {
                        Ordering::Equal
                    };
                    cmp.then(by_year).then_with(|| a.0.cmp(&b.0))
                });
                index.ids.extend(albums.into_iter().map(|a| a.0));
                index.ids.extend(missing);
            }
        }
        Ok(index)
    }

    pub fn favorite_records(
        &self,
        kind: Media,
        ids: &[String],
    ) -> Result<Vec<(Record, Option<String>)>> {
        let mut query = self.db.prepare_cached(&format!(
            "SELECT ?1,coalesce((SELECT data FROM {} WHERE id=?1),
             (SELECT data FROM favorite_info WHERE kind=?2 AND id=?1)),
             (SELECT CASE WHEN length(starred)=10 THEN date(starred) ELSE date(starred,'localtime') END
              FROM favorite_order WHERE ?2='song' AND kind=?2 AND id=?1 AND starred GLOB '????-??-??*')",
            kind.table()
        ))?;
        let mut records = Vec::with_capacity(ids.len());
        for id in ids {
            records.push(query.query_row([id.as_str(), kind.key()], |row| {
                Ok((super::favorite_record(row)?, row.get(2)?))
            })?);
        }
        Ok(records)
    }
}

fn song_key(row: &rusqlite::Row<'_>, field: SongField) -> Result<Option<String>> {
    if let Some(key) = row.get::<_, Option<String>>(1)? {
        return Ok(Some(key));
    }
    let Some(data) = row.get::<_, Option<String>>(2)? else {
        return Ok(None);
    };
    let song: Record = serde_json::from_str(&data)?;
    Ok(Some(song.song_sort_key(field)))
}
