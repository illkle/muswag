//! Build pages and release metadata for the active view.
use super::*;

impl State {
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
                .map(Item::from)
                .collect();
            return Ok(page);
        }
        let data = match v {
            View::Home => vec![],
            View::Songs { order: sort, .. } => {
                let songs = self
                    .db
                    .song_page(
                        *sort,
                        FromSong::Offset(start as u32),
                        PAGE as u32,
                        self.song_count.is_none(),
                    )?
                    .unwrap();
                self.song_count = songs.total.or(self.song_count);
                page.total = self.song_count.unwrap_or_default() as usize;
                songs.songs
            }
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
                let songs = self.db.artist(id)?;
                for (i, s) in songs.iter().enumerate() {
                    if (i == 0 || s.album_id != songs[i - 1].album_id)
                        && let Some(a) = self.db.album_info(&s.album_id)?
                    {
                        let release_info = metadata(&a, false);
                        let mut item = Item::from(a);
                        item.release_info = release_info;
                        page.releases.push((i, item));
                    }
                }
                songs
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
                        "{} {} • {}",
                        page.total,
                        if page.total == 1 { "song" } else { "songs" },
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
                let mut available = self.db.tracks(&ids)?.into_iter().peekable();
                page.rows = ids
                    .into_iter()
                    .map(|id| {
                        if let Some(row) = available.next_if(|song| song.id == id) {
                            Item::from(row)
                        } else {
                            Item {
                                id,
                                title: "Unavailable song".into(),
                                unavailable: true,
                                ..Default::default()
                            }
                        }
                    })
                    .collect();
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
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let mut parts = date.split('-');
    let year = parts.next().unwrap_or_default();
    let Some(month) = parts
        .next()
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|m| m.checked_sub(1))
        .and_then(|i| MONTHS.get(i))
    else {
        return year.into();
    };
    match parts.next().and_then(|d| d.parse::<u8>().ok()) {
        Some(day) => format!("{year} {month} {day}"),
        None => format!("{year} {month}"),
    }
}
fn metadata(a: &Record, include_track_count: bool) -> String {
    [
        display_release(&a.release),
        if !include_track_count {
            String::new()
        } else if a.count == 1 {
            "1 song".into()
        } else {
            format!("{} songs", a.count)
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
