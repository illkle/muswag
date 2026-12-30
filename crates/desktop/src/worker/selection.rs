//! Resolve missing albums using the same bounded reads as page navigation.
//! Capture IDs before waiting, and only edit the queue/playlist once all are ready.
use super::*;
use crate::selection::SelectedRows;
use std::collections::{HashSet, VecDeque};

pub(crate) enum Destination {
    Add(AddTo),
    Create(Playlist),
    Play { name: String, shuffle: bool },
}

pub(super) struct Selection {
    kind: Media,
    ids: VecDeque<String>,
    songs: Vec<String>,
    target: Destination,
    tried: HashSet<Resource>,
}
impl Selection {
    fn collect(&mut self, db: &Library) -> Result<Option<Resource>> {
        while let Some(id) = self.ids.front() {
            let songs = match self.kind {
                Media::Song => {
                    self.songs.extend(self.ids.drain(..));
                    break;
                }
                Media::Album => db.album_song_ids(id)?,
                Media::Artist => {
                    // getArtist may have returned new releases absent from the scan.
                    for a in db.artist_extras(id)? {
                        let r = Resource::Album(a.id.clone());
                        if db.album_song_ids(&a.id)?.is_empty() {
                            if !self.tried.contains(&r) {
                                return Ok(Some(r));
                            }
                            ensure!(a.count == 0, "No tracks available for this release");
                        }
                    }
                    db.artist_song_ids(id)?
                }
            };
            if songs.is_empty() {
                let r = if self.kind == Media::Artist {
                    Resource::Artist(id.clone())
                } else {
                    Resource::Album(id.clone())
                };
                ensure!(
                    !self.tried.contains(&r),
                    "No tracks available for this selection"
                );
                return Ok(Some(r));
            }
            self.songs.extend(songs);
            self.ids.pop_front();
        }
        Ok(None)
    }
}

impl State {
    pub(super) fn playlist_start(&mut self, id: &str, index: usize) -> Result<usize> {
        let (_, layout) = self.playlist_layout(id)?.context("Playlist missing")?;
        // A missing or moved row is only a hint. The snapshot resolves the
        // actual ID and picks the nearest occurrence when a track repeats.
        Ok(layout.positions.partition_point(|&i| i < index))
    }

    pub(super) fn all_playlist_ids(&mut self, id: &str) -> Result<Vec<String>> {
        self.playlist_ids(id, std::iter::once(0..usize::MAX))
    }

    pub(super) fn playlist_ids(
        &mut self,
        id: &str,
        ranges: impl IntoIterator<Item = Range<usize>>,
    ) -> Result<Vec<String>> {
        let (p, layout) = self.playlist_layout(id)?.context("Playlist missing")?;
        let mut ids = Vec::new();
        for r in ranges {
            let start = layout.positions.partition_point(|&i| i < r.start);
            let end = layout.positions.partition_point(|&i| i < r.end);
            ids.extend(
                layout.positions[start..end]
                    .iter()
                    .map(|&i| p.songs[i].clone()),
            );
        }
        Ok(ids)
    }
    pub(super) fn row_revision(&self, view: &View) -> Result<i64> {
        match view {
            _ if view.favorites() => self.db.filtered_revision(),
            View::Songs(_) | View::Albums { .. } => self.db.load("catalog_revision"),
            _ => Ok(0),
        }
    }

    pub(super) fn select_rows(&mut self, rows: SelectedRows, dest: Destination) -> Result<()> {
        let (kind, ids) = match rows {
            SelectedRows::Queued(rows) => {
                let songs = self.queue.queued_ids(&self.db, rows)?;
                if songs.is_empty() {
                    match dest {
                        Destination::Create(_) => bail!("Selected queue items have changed"),
                        Destination::Add(AddTo::Playlist(_)) => return Ok(()),
                        _ => (),
                    }
                }
                return self.deliver(songs, dest);
            }
            SelectedRows::Items(kind, ids) => (kind, ids),
            SelectedRows::Playlist {
                id,
                entries,
                ranges,
            } => {
                let previous = entries
                    .iter()
                    .find(|p| p.id == id)
                    .context("Playlist missing")?;
                let current = self
                    .playlists
                    .iter()
                    .find(|p| p.id == id)
                    .context("Playlist missing")?;
                ensure!(
                    Arc::ptr_eq(&self.playlists, &entries) || previous.songs == current.songs,
                    "Playlist changed. Select the tracks again"
                );
                (Media::Song, self.playlist_ids(&id, ranges)?)
            }
            SelectedRows::Ranges {
                view,
                ranges,
                order,
                revision,
            } => {
                // Both checks are needed: a background writer can commit between
                // two disjoint ranges. Never publish a partial selection.
                let check = |state: &Self| -> Result<()> {
                    ensure!(
                        state.row_revision(&view)? == revision,
                        "The list changed. Select the rows again"
                    );
                    Ok(())
                };
                check(self)?;
                let result = self.selected_groups(&view, ranges, order)?;
                check(self)?;
                result
            }
        };
        self.select_groups(kind, ids, dest)
    }

    pub(super) fn select_groups(
        &mut self,
        kind: Media,
        ids: Vec<String>,
        target: Destination,
    ) -> Result<()> {
        self.resolve_selection(Selection {
            kind,
            ids: ids.into(),
            songs: vec![],
            target,
            tried: HashSet::new(),
        })
    }
    fn resolve_selection(&mut self, mut selection: Selection) -> Result<()> {
        if let Some(r) = selection.collect(&self.db)? {
            ensure!(self.client.is_some(), "Sign in to load the selected tracks");
            selection.tried.insert(r.clone());
            self.read_personal(r.clone(), true)?;
            self.personal.selections.push((r, selection));
            return Ok(());
        }
        let songs = selection.songs;
        ensure!(!songs.is_empty(), "Selected songs have changed");
        self.deliver(songs, selection.target)
    }

    fn deliver(&mut self, songs: Vec<String>, target: Destination) -> Result<()> {
        match target {
            Destination::Add(AddTo::Playlist(id)) => self.handle(Request::Append(id, songs)),
            Destination::Add(AddTo::Queue(gap)) => {
                self.handle(Request::Control(Control::Enqueue(songs, gap)))
            }
            Destination::Create(mut playlist) => {
                playlist.songs = songs;
                self.handle(Request::Change(Change {
                    base: None,
                    local: Some(playlist),
                    attempted: false,
                }))
            }
            Destination::Play { name, shuffle } => self.play_group(songs, name, shuffle),
        }
    }
    pub(super) fn resume_selections(&mut self, r: &Resource, success: bool) {
        for (resource, selection) in std::mem::take(&mut self.personal.selections) {
            if resource != *r {
                self.personal.selections.push((resource, selection));
            } else if !success {
                self.emit(Event::Error(
                    "Could not load all selected tracks. Try again when online.".into(),
                ));
            } else if let Err(e) = self.resolve_selection(selection) {
                self.emit(Event::Error(e.to_string()));
            }
        }
    }
    pub(super) fn selected_groups(
        &mut self,
        view: &View,
        ranges: Vec<Range<usize>>,
        order: AlbumOrder,
    ) -> Result<(Media, Vec<String>)> {
        let size: usize = ranges.iter().map(|r| r.len()).sum();
        if let Some((kind, sort)) = view.favorite_order(order) {
            let index = self.personal.filtered(&self.db, sort)?.ids();
            let mut ids = Vec::with_capacity(size);
            for range in ranges {
                ids.extend_from_slice(
                    index
                        .get(range)
                        .context("The list changed. Select the rows again")?,
                );
            }
            return Ok((kind, ids));
        }
        // The catalog API uses u32 offsets. Reject an unrepresentable
        // selection instead of truncating it to unrelated rows.
        let ranges = ranges
            .into_iter()
            .map(|r| Ok(u32::try_from(r.start)?..u32::try_from(r.end)?))
            .collect::<Result<Vec<_>>>()?;
        let result = match view {
            View::Albums { .. } => (Media::Album, self.db.album_ids(order, ranges)?),
            View::Songs(SongList::All(sort)) => (Media::Song, self.db.song_ids(*sort, ranges)?),
            _ => bail!("The list changed. Select the rows again"),
        };
        ensure!(
            result.1.len() == size,
            "The list changed. Select the rows again"
        );
        Ok(result)
    }
    pub(super) fn cancel_pending_play(&mut self) {
        self.personal
            .selections
            .retain(|(_, s)| !matches!(s.target, Destination::Play { .. }));
    }
}
