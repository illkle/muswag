//! Build pages and release metadata for the active view.
use super::*;

pub(super) struct Cursor {
    order: SongOrder,
    revision: i64,
    start: usize,
    first: String,
    last: String,
    len: usize,
}

impl State {
    /// Keep a position for each occurrence, including repeated and missing IDs.
    /// The catalog resolves the whole page against one SQLite snapshot.
    pub(super) fn track_rows<'a>(
        &self,
        ids: impl Iterator<Item = &'a String> + Clone,
    ) -> Result<Vec<Item>> {
        let mut available = self.db.tracks(ids.clone())?.into_iter().peekable();
        Ok(ids
            .map(|id| {
                if let Some(record) = available.next_if(|song| song.id == *id) {
                    Item::from(record)
                } else {
                    Item {
                        id: id.clone(),
                        title: "Unavailable song".into(),
                        unavailable: true,
                        ..Default::default()
                    }
                }
            })
            .collect())
    }

    fn songs_page(&mut self, order: SongOrder, start: usize) -> Result<Page> {
        let count = self.song_count.is_none();
        let mut result = None;
        if let Some(cursor) = &self.song_cursor
            && cursor.order == order
        {
            let from = if cursor.start.checked_sub(PAGE) == Some(start) {
                Some(FromSong::Before(&cursor.first))
            } else if cursor.len == PAGE && start.checked_sub(PAGE) == Some(cursor.start) {
                Some(FromSong::After(&cursor.last))
            } else {
                None
            };
            if let Some(from) = from {
                result = self
                    .db
                    .song_page(order, from, PAGE as u32, count)?
                    .filter(|page| page.revision == cursor.revision);
            }
        }
        let page = match result {
            Some(page) => page,
            None => self
                .db
                .song_page(
                    order,
                    FromSong::Offset(start.try_into()?),
                    PAGE as u32,
                    count,
                )?
                .context("Missing song page")?,
        };
        self.song_count = page.total.or(self.song_count);
        self.song_cursor = page
            .songs
            .first()
            .zip(page.songs.last())
            .map(|(first, last)| Cursor {
                order,
                revision: page.revision,
                start,
                first: first.id.clone(),
                last: last.id.clone(),
                len: page.songs.len(),
            });
        Ok(Page {
            revision: page.revision,
            total: self.song_count.unwrap_or_default() as usize,
            rows: page.songs.into_iter().map(Item::from).collect(),
            ..Default::default()
        })
    }

    pub(super) fn playlist_layout(
        &mut self,
        id: &str,
    ) -> Result<Option<(&Playlist, &PlaylistLayout)>> {
        let Some(p) = self.playlists.iter().find(|p| p.id == id) else {
            return Ok(None);
        };
        if !self.layouts.contains_key(id) {
            self.layouts
                .insert(id.to_owned(), self.db.playlist_layout(p)?);
        }
        Ok(Some((p, &self.layouts[id])))
    }
    pub(super) fn page(&mut self, v: &View, start: usize) -> Result<Page> {
        if let View::Songs(SongList::All(order)) = v {
            return self.songs_page(*order, start);
        }
        let mut page = Page {
            revision: self.row_revision(v)?,
            ..Default::default()
        };
        if let Some((kind, order)) = v.favorite_order(self.prefs.album_order) {
            let index = self.personal.filtered(&self.db, order)?;
            let ids = index.ids();
            let start = start.min(ids.len());
            page.total = ids.len();
            page.rows = self
                .db
                .favorite_records(kind, &ids[start..(start + PAGE).min(ids.len())])?
                .into_iter()
                .map(|(record, date)| Item {
                    date_added: date.unwrap_or_default(),
                    ..Item::from(record)
                })
                .collect();
            return Ok(page);
        }
        let data = match v {
            View::Search { .. } => unreachable!("search pages are loaded by the search thread"),
            View::Home => vec![],
            View::Songs(_) => unreachable!("favorite pages loaded above"),
            View::Albums { .. } => {
                let (albums, total) = self.db.albums(self.prefs.album_order, start, PAGE)?;
                page.total = total;
                albums
            }
            View::Artists { .. } => vec![],
            View::Album { id, .. } => {
                let (album, songs) = self.db.album(id)?;
                if let Some(a) = album {
                    page.metadata = metadata(&a, true);
                    page.detail = Some(Item::from(a));
                }
                songs
            }
            View::Artist { id, name } => {
                let (albums, own) = self.db.artist_albums(id)?;
                let mut artist = self.db.artist_info(id)?.unwrap_or_else(|| Record {
                    id: id.clone(),
                    ..Default::default()
                });
                if artist.title.is_empty() {
                    artist.title.clone_from(name);
                }
                page.detail = Some(Item {
                    own_albums: own,
                    ..Item::portrait(artist)
                });
                page.metadata = [(own, "album"), (albums.len() - own, "appearance")]
                    .into_iter()
                    .filter(|(count, _)| *count > 0)
                    .map(|(count, kind)| {
                        format!("{count} {kind}{}", if count == 1 { "" } else { "s" })
                    })
                    .collect::<Vec<_>>()
                    .join(" • ");
                if albums.is_empty() {
                    page.metadata = "No albums in the synced local library.".into();
                }
                albums
            }
            View::Discography { id, .. } => {
                let discography = self.db.discography(id)?;
                for (i, album) in discography.releases {
                    let release_info = metadata(&album, false);
                    let mut item = Item::from(album);
                    item.release_info = release_info;
                    page.releases.push((i, item));
                }
                discography.songs
            }
            View::Playlist { id, .. } => {
                let Some((p, layout)) = self.playlist_layout(id)? else {
                    return Ok(page);
                };
                page.total = p.songs.len();
                if start == 0 {
                    page.playlist_art = layout
                        .artwork
                        .iter()
                        .map(|i| layout.positions[*i])
                        .collect();
                    page.metadata = p.comment.clone();
                    let mut summary = format!(
                        "{} • {}",
                        crate::item::song_count(page.total),
                        time(layout.seconds)
                    );
                    if p.readonly {
                        if !p.owner.is_empty() {
                            summary.push_str(&format!(" • by {}", p.owner));
                        }
                        summary.push_str(" • read-only");
                    }
                    if page.total != layout.positions.len() {
                        summary.push_str(&format!(
                            " • {} unavailable",
                            page.total - layout.positions.len()
                        ));
                    }
                    page.detail = Some(Item {
                        title: p.name.clone(),
                        artist: summary,
                        ..Default::default()
                    });
                }
                let ids: Vec<_> = p.songs.iter().skip(start).take(PAGE).cloned().collect();
                page.rows = self.track_rows(ids.iter())?;
                return Ok(page);
            }
        };
        page.total = page.total.max(data.len());
        page.rows = data.into_iter().map(Item::from).collect();
        for (index, (start, album)) in page.releases.iter().enumerate() {
            let end = page
                .releases
                .get(index + 1)
                .map_or(page.rows.len(), |r| r.0);
            let tracks = &mut page.rows[*start..end];
            if tracks.iter().all(|song| song.artist == album.artist) {
                for song in tracks {
                    song.hide_credit = true;
                }
            }
        }
        Ok(page)
    }
}
fn display_release(date: &str) -> String {
    match crate::item::date_parts(date) {
        (year, Some(month), Some(day)) => format!("{year} {month} {day}"),
        (year, Some(month), None) => format!("{year} {month}"),
        (year, None, _) => year.into(),
    }
}
fn metadata(a: &Record, include_track_count: bool) -> String {
    [
        display_release(&a.release),
        if !include_track_count {
            String::new()
        } else {
            crate::item::song_count(a.count)
        },
        if a.duration > 0. && a.duration.is_finite() {
            time(a.duration)
        } else {
            String::new()
        },
        a.genre.clone(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" • ")
}
