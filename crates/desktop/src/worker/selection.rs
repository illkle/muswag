//! Resolve visible row ranges against the full catalog, including unloaded pages.
use super::*;

impl State {
    pub(super) fn playlist_start(
        &mut self,
        id: &str,
        index: Option<usize>,
    ) -> Result<Option<usize>> {
        let (_, layout) = self.playlist_layout(id)?.context("Playlist missing")?;
        index
            .map(|i| {
                layout
                    .positions
                    .binary_search(&i)
                    .ok()
                    .context("This song is unavailable")
            })
            .transpose()
    }
    pub(super) fn playlist_ids(
        &mut self,
        id: &str,
        ranges: Vec<Range<u32>>,
    ) -> Result<Vec<String>> {
        let (p, layout) = self.playlist_layout(id)?.context("Playlist missing")?;
        let mut ids = Vec::new();
        for r in ranges {
            let start = layout.positions.partition_point(|&i| i < r.start as usize);
            let end = layout.positions.partition_point(|&i| i < r.end as usize);
            ids.extend(
                layout.positions[start..end]
                    .iter()
                    .map(|&i| p.songs[i].clone()),
            );
        }
        Ok(ids)
    }
    pub(super) fn artist_selection(
        &self,
        id: &str,
        ranges: Vec<Range<u32>>,
    ) -> Result<Vec<String>> {
        let (albums, _) = self.db.artist_albums(id)?;
        let mut songs = Vec::new();
        for i in ranges.into_iter().flatten() {
            if let Some(album) = albums.get(i as usize) {
                songs.extend(self.db.album_song_ids(&album.id)?);
            }
        }
        Ok(songs)
    }

    pub(super) fn album_selection(
        &self,
        order: AlbumOrder,
        ranges: Vec<Range<u32>>,
    ) -> Result<Vec<String>> {
        let mut ids = Vec::new();
        for range in ranges {
            let albums = self.db.albums(order, range.start as usize, range.len())?.0;
            for album in albums {
                ids.extend(self.db.album_song_ids(&album.id)?);
            }
        }

        Ok(ids)
    }

    pub(super) fn selected_ids(
        &mut self,
        view: View,
        ranges: Vec<Range<u32>>,
        album_order: AlbumOrder,
    ) -> Result<Vec<String>> {
        match view {
            View::Albums => self.album_selection(album_order, ranges),
            View::Songs(sort) => Ok(self.db.song_ids(sort, ranges)?),
            View::Playlist { id, .. } => self.playlist_ids(&id, ranges),
            View::Artist { id, .. } => self.artist_selection(&id, ranges),
            View::Artists | View::Album { .. } | View::Discography { .. } => {
                let page = self.page(&view, 0)?;
                Ok(ranges
                    .into_iter()
                    .flatten()
                    .filter_map(|i| page.rows.get(i as usize).map(|row| row.id.clone()))
                    .collect())
            }
        }
    }

    pub(super) fn add_ids(
        &mut self,
        ids: Vec<String>,
        playlist: Option<String>,
        before: QueueGap,
    ) -> Result<()> {
        if let Some(id) = playlist {
            self.append(id, ids)
        } else {
            self.control(Control::Enqueue(ids, before))
        }
    }

    pub(super) fn create_selected(
        &mut self,
        mut playlist: Playlist,
        view: View,
        ranges: Vec<Range<u32>>,
        album_order: AlbumOrder,
    ) -> Result<()> {
        playlist.songs = self.selected_ids(view, ranges, album_order)?;
        ensure!(!playlist.songs.is_empty(), "Selected songs have changed");
        self.edit(Change {
            base: None,
            local: Some(playlist),
            attempted: false,
        })
    }
}
