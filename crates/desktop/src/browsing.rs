//! View history, page loading and invalidation after catalog changes.
use super::*;

pub(super) struct HistoryEntry {
    view: View,
    pub(super) search: Option<crate::search::SearchBookmark>,
}

// Enough for the top-level views and a few recent details, at most 600 rows.
const RECENT_VIEWS: usize = 6;

/// Date added belongs to a favorite, so it cannot become a catalog sort
/// or be written into a saved all-songs queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SongList {
    All(SongOrder),
    Favorites(SongOrder),
    ByDateAdded { descending: bool },
}

impl SongList {
    pub fn favorites(self) -> bool {
        !matches!(self, Self::All(_))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Home,
    Search {
        query: String,
        kind: Option<muswag_library::Kind>,
    },
    Songs(SongList),
    Albums {
        favorites: bool,
    },
    Artists {
        favorites: bool,
    },
    Discography {
        id: String,
        name: String,
        favorites: bool,
    },
    Artist {
        id: String,
        name: String,
    },
    Playlist {
        id: String,
        name: String,
    },
    Album {
        id: String,
        name: String,
    },
}
impl View {
    pub fn is_search(&self) -> bool {
        matches!(self, Self::Search { .. })
    }
    pub fn songs() -> Self {
        Self::Songs(SongList::All(SongOrder::default()))
    }
    pub fn library_filter(&self) -> Option<(Media, bool)> {
        Some(match *self {
            Self::Songs(list) => (Media::Song, list.favorites()),
            Self::Albums { favorites } => (Media::Album, favorites),
            Self::Artists { favorites } | Self::Discography { favorites, .. } => {
                (Media::Artist, favorites)
            }
            _ => return None,
        })
    }
    pub fn favorites(&self) -> bool {
        self.library_filter().is_some_and(|(_, on)| on)
    }
    pub fn tile_grid(&self) -> bool {
        matches!(self, Self::Albums { .. } | Self::Artist { .. })
    }
    pub fn name(&self) -> &str {
        match self {
            Self::Home => "Home",
            Self::Search { query, .. } => query,
            Self::Songs(SongList::All(_)) => "Songs",
            Self::Songs(_) => "Favorite songs",
            Self::Albums { .. } => "Albums",
            Self::Artists { .. } => "Artists",
            Self::Artist { name, .. }
            | Self::Discography { name, .. }
            | Self::Playlist { name, .. } => name,
            Self::Album { name, .. } => name,
        }
    }
}

impl<I> Model<I> {
    pub fn artist_index(&self, favorites: bool) -> &[Item] {
        if favorites {
            &self.favorite_artists
        } else {
            &self.artists
        }
    }
    pub fn library_view(&self, kind: Media, favorites: bool) -> View {
        match kind {
            Media::Song => View::Songs(if !favorites {
                SongList::All(self.song_order)
            } else if let Some(descending) = self.favorite_date_descending {
                SongList::ByDateAdded { descending }
            } else {
                SongList::Favorites(self.song_order)
            }),
            Media::Album => View::Albums { favorites },
            Media::Artist => match &self.view {
                View::Discography { id, name, .. } => View::Discography {
                    id: id.clone(),
                    name: name.clone(),
                    favorites,
                },
                _ => View::Artists { favorites },
            },
        }
    }

    // Resolve the selection when a view actually opens, not each time the
    // sidebar redraws. Filters and history entries may outlive their artist.
    pub(super) fn resolve_artist(&self, view: &View, favorites: bool) -> View {
        let index = self.artist_index(favorites);
        let current = if let View::Discography { id, .. } = view {
            index.iter().find(|artist| artist.id == *id)
        } else {
            None
        };
        current
            .or_else(|| index.first())
            .map_or(View::Artists { favorites }, |it| it.discography(favorites))
    }
    pub(super) fn load(&self, start: usize) {
        if self.pending.borrow_mut().insert(start) {
            self.send(Request::Page(self.generation, self.view.clone(), start));
        }
    }
    pub fn item(&self, i: usize) -> Option<&Item> {
        if i >= self.total {
            return None;
        }
        let start = match self.view {
            View::Albums { .. } | View::Songs(_) | View::Playlist { .. } | View::Search { .. } => {
                i / PAGE * PAGE
            }
            _ => 0,
        };
        if let Some(page) = self.pages.get(&start) {
            return page.get(i - start);
        }
        self.load(start);
        None
    }
    pub fn previous_view(&self) -> Option<&View> {
        self.back.last().map(|entry| &entry.view)
    }

    pub fn next_view(&self) -> Option<&View> {
        self.forward.last().map(|entry| &entry.view)
    }

    fn history_entry(&mut self) -> HistoryEntry {
        HistoryEntry {
            view: self.view.clone(),
            search: self.search.take_bookmark(),
        }
    }

    pub(super) fn push_history(&mut self) {
        let current = self.history_entry();
        self.back.push(current);
        self.forward.clear();
    }

    fn restore_entry(&mut self, entry: HistoryEntry) {
        self.open(entry.view);
        if let Some(bookmark) = entry.search {
            self.restore_search(bookmark);
        }
    }

    pub(super) fn go_back(&mut self) {
        if let Some(entry) = self.back.pop() {
            let current = self.history_entry();
            self.forward.push(current);
            self.restore_entry(entry);
        }
    }

    pub(super) fn go_forward(&mut self) {
        if let Some(entry) = self.forward.pop() {
            let current = self.history_entry();
            self.back.push(current);
            self.restore_entry(entry);
        }
    }
    pub(super) fn sort_albums(&mut self, order: AlbumOrder) {
        self.dialog = None;
        if self.prefs.album_order != order {
            self.prefs.album_order = order;
            self.save_preferences();
            self.recent
                .retain(|(v, _)| !matches!(v, View::Albums { .. }));
            self.show(self.view.clone())
        }
    }
    fn reorder_songs(&mut self, list: SongList) {
        // Keep the headers and scrollbar in place during the worker round trip.
        // Only the order changes. Rows from the previous sort are no longer valid.
        let total = self.total;
        self.open(View::Songs(list));
        if self.loading {
            self.total = total;
        }
    }
    pub(super) fn sort_songs(&mut self, col: SongField) {
        if let View::Songs(list) = self.view {
            self.reorder_songs(match list {
                SongList::All(order) => SongList::All(order.select(col)),
                SongList::Favorites(order) => SongList::Favorites(order.select(col)),
                SongList::ByDateAdded { .. } => SongList::Favorites(SongOrder {
                    field: col,
                    descending: false,
                }),
            });
        }
    }
    pub(super) fn sort_by_date_added(&mut self) {
        if let View::Songs(list) = self.view
            && list.favorites()
        {
            let descending = !matches!(list, SongList::ByDateAdded { descending: true });
            self.reorder_songs(SongList::ByDateAdded { descending });
        }
    }
    pub(super) fn navigate(&mut self, view: View) {
        if self.view == view {
            self.open_personal(false);
            return;
        }
        // Picking a different artist in the browser replaces its selection.
        // Back leaves the browser instead of replaying every selection.
        if matches!(self.view, View::Discography { .. })
            && self.view.favorites() == view.favorites()
        {
            if matches!(view, View::Artists { .. }) {
                return;
            }
            if matches!(view, View::Discography { .. }) {
                self.open(view);
                return;
            }
        }
        self.push_history();
        self.open(view);
    }
    fn open(&mut self, view: View) {
        // Keep only small first pages. Move their rows instead of cloning tracks
        // or retaining every page from a long scroll session.
        if !self.loading
            && !matches!(self.view, View::Search { .. })
            && let Some(rows) = self.pages.remove(&0)
            && rows.len() <= PAGE
        {
            self.recent.push((
                self.view.clone(),
                Page {
                    revision: self.row_revision,
                    rows,
                    total: self.total,
                    releases: self.releases.drain().collect(),
                    detail: self.detail.take(),
                    metadata: std::mem::take(&mut self.metadata),
                    playlist_art: std::mem::take(&mut self.playlist_art),
                },
            ));
        }
        let cancel = matches!(
            self.view,
            View::Home | View::Album { .. } | View::Artist { .. } | View::Discography { .. }
        );
        self.show(view);
        if cancel {
            self.send(Request::OpenPersonal(self.view.clone(), false));
        } else {
            self.open_personal(false);
        }
        if self.recent.len() > RECENT_VIEWS {
            self.recent.remove(0);
        }
    }
    pub(super) fn invalidate_favorites(&mut self, artists: bool) {
        self.recent.retain(|(v, _)| !v.favorites());
        if artists {
            self.send(Request::FavoriteArtists(self.session));
        }
        if matches!(
            self.view.library_filter(),
            Some((Media::Album | Media::Song, true))
        ) {
            let total = self.total;
            self.show(self.view.clone());
            self.total = total;
            self.scroll = None;
        }
    }
    pub(super) fn open_personal(&self, force: bool) {
        if self.view.favorites()
            || matches!(
                self.view,
                View::Home | View::Album { .. } | View::Artist { .. } | View::Discography { .. }
            )
        {
            self.send(Request::OpenPersonal(self.view.clone(), force))
        }
    }
    pub fn starred(&self, kind: Media, id: &str) -> bool {
        if let Some(&(wanted, _)) = self.star_intents.get(&kind).and_then(|m| m.get(id)) {
            return wanted;
        }
        self.stars.get(&kind).is_some_and(|s| s.contains(id))
    }
    pub fn plays(&self, kind: Media, id: &str) -> Option<i64> {
        self.counts.get(&kind)?.get(id).copied()
    }
    pub fn stale(&self) -> bool {
        self.failures.iter().any(|r| match (r, &self.view) {
            (Resource::Album(k), View::Album { id, .. })
            | (Resource::Artist(k), View::Artist { id, .. } | View::Discography { id, .. }) => {
                id == k
            }
            (Resource::Recent | Resource::Frequent, View::Home) => true,
            (Resource::Favorites, view) => view.favorites(),
            _ => false,
        })
    }
    pub(super) fn show(&mut self, view: View) {
        self.releases.clear();
        self.playlist_art.clear();
        let view = match &view {
            View::Songs(list) => {
                match *list {
                    SongList::All(order) => self.song_order = order,
                    SongList::Favorites(order) => {
                        self.song_order = order;
                        self.favorite_date_descending = None;
                    }
                    SongList::ByDateAdded { descending } => {
                        self.favorite_date_descending = Some(descending);
                    }
                }
                view
            }
            View::Artists { favorites } | View::Discography { favorites, .. } => {
                self.resolve_artist(&view, *favorites)
            }
            _ => view,
        };
        self.detail = None;
        self.metadata.clear();
        self.row_revision = 0;
        if self.view != view {
            self.reveal_song = None;
        }
        self.view = view;
        self.update_playing_row();
        self.generation += 1;
        self.find_id += 1;
        self.worker.navigated(self.generation, self.find_id);
        self.prefix.clear();
        self.pending.get_mut().clear();
        self.pages.clear();
        self.selected = Selection::default();
        self.pending_placement = None;
        self.total = 0;
        self.scroll = Some(0);
        self.loading = true;
        if matches!(self.view, View::Artists { .. }) {
            self.loading = false;
        } else if let Some(i) = self.recent.iter().position(|(v, _)| v == &self.view) {
            let (_, page) = self.recent.remove(i);
            self.set_page(0, page);
        } else {
            // Reserve the full playlist header while the worker computes the
            // duration and chooses covers from the first distinct albums.
            if let Some(playlist) = self.current_playlist() {
                self.metadata = playlist.comment.clone();
                self.detail = Some(Item {
                    title: self.view.name().into(),
                    ..Default::default()
                });
            }
            self.load(0)
        }
    }
    pub(super) fn rename_playlist(&mut self, old: String, new: String) {
        for view in self
            .back
            .iter_mut()
            .chain(&mut self.forward)
            .map(|entry| &mut entry.view)
            .chain([&mut self.view])
        {
            if let View::Playlist { id, .. } = view
                && *id == old
            {
                id.clone_from(&new);
            }
        }
    }
    pub(super) fn update_playlists(
        &mut self,
        playlists: Arc<[Playlist]>,
        edits: Vec<Change>,
        catalog_changed: bool,
    ) {
        if catalog_changed {
            self.recent.clear();
        } else {
            self.recent
                .retain(|(v, _)| !matches!(v, View::Playlist { .. }));
        }
        // Renamed and removed playlists must also update browser-style history.
        for history in [&mut self.back, &mut self.forward] {
            history.retain_mut(|entry| {
                let View::Playlist { id, name } = &mut entry.view else {
                    return true;
                };
                let Some(p) = playlists.iter().find(|p| p.id == *id) else {
                    return false;
                };
                name.clone_from(&p.name);
                true
            });
        }
        let mut reload = catalog_changed || matches!(self.view, View::Search { .. });
        let mut placement = None;
        let mut view = self.view.clone();
        if let View::Playlist { id, name } = &mut view {
            let previous = self.entries.iter().find(|p| p.id == *id);
            let current = playlists.iter().find(|p| p.id == *id);
            reload |= previous != current;
            if let Some(p) = current {
                name.clone_from(&p.name);
                if reload
                    && !catalog_changed
                    && let Some((expected, range)) = self.pending_placement.take()
                    && p.songs == expected
                {
                    placement = Some((p.songs.len(), range));
                }
            } else {
                view = View::songs();
                reload = true;
            }
        }
        // Adding a result to a playlist may change counts, but cannot move a
        // result if the indexed names and their order are unchanged.
        let keep_search = self.view.is_search()
            && !catalog_changed
            && self
                .entries
                .iter()
                .map(|p| (&p.id, &p.name))
                .eq(playlists.iter().map(|p| (&p.id, &p.name)));
        self.entries = playlists;
        if self.search.focused && !self.search.text.is_empty() {
            self.send(Request::Search(self.search.text.clone()));
        }
        self.pending_changes = edits;
        // The initial request is already in flight, with the restored sort order.
        if reload && !(self.generation == 0 && self.pending.get_mut().contains(&0)) {
            // Appending a search hit updates playlist counts. Keep the viewport
            // mounted while the matching results are refreshed.
            let search_total = (view.is_search() && self.total > 0).then_some(self.total);
            let selection = keep_search.then(|| std::mem::take(&mut self.selected));
            self.show(view);
            if let Some(total) = search_total {
                self.total = total;
                self.scroll = None;
            }
            if let Some(selected) = selection {
                self.selected = selected;
            }
            if let Some((len, range)) = placement {
                // Keep the viewport while the reordered pages arrive. A server
                // refresh with a different order must invalidate this selection.
                self.total = len;
                self.scroll = None;
                self.selected.select(range.start, false, false);
                self.selected.select(range.end - 1, true, false);
            }
        }
    }
    pub(super) fn set_page(&mut self, start: usize, data: Page) {
        self.pending.get_mut().remove(&start);
        if start > 0 && data.revision != self.row_revision {
            // A background publication can arrive between two page requests.
            // Never combine indices from different versions of a sorted list.
            self.recent.retain(|(v, _)| v != &self.view);
            self.show(self.view.clone());
            self.scroll = None;
            return;
        }
        if start == 0 {
            self.row_revision = data.revision;
            self.releases = data.releases.into_iter().collect();
            self.playlist_art = data.playlist_art;
            self.show_credits = !matches!(self.view, View::Album { .. })
                || data
                    .detail
                    .as_ref()
                    .is_none_or(|a| data.rows.iter().any(|song| song.artist != a.artist));
            self.detail = data.detail;
            self.metadata = data.metadata;
            // Warm the first viewport even when the OS has suspended presentation.
            let (count, side) = if self.view.tile_grid() {
                (8, self.grid_side.get())
            } else if matches!(self.view, View::Songs(_)) {
                (12, Art::THUMBNAIL)
            } else {
                (0, 0)
            };
            for row in data.rows.iter().take(count) {
                self.artwork(row, side);
            }
        }
        self.total = data.total;
        self.loading = false;
        self.pages.insert(start, data.rows);
        self.reveal_album_song();
        if self.pages.len() > 30
            && let Some(&far) = self.pages.keys().max_by_key(|i| i.abs_diff(start))
        {
            self.pages.remove(&far);
        }
    }
}
