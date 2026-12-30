use crate::{Action, Control, Event, Item, Model, Page, PlayFrom, Request, SongList, View};
use muswag_library::{Hit, Kind};

pub struct SearchHit {
    pub item: Item,
    pub target: View,
    pub kind: Kind,
}

impl SearchHit {
    pub fn is_song(&self) -> bool {
        self.kind == Kind::Song
    }

    pub fn height(&self) -> f32 {
        if self.is_song() { 68. } else { crate::ROW }
    }
}

impl Item {
    pub fn hit_subtitle(&self) -> String {
        let kind = match self.search_kind {
            Some(Kind::Song) => {
                let metadata = [
                    self.artist.as_str(),
                    self.album.as_str(),
                    self.year.as_str(),
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" • ");
                return if metadata.is_empty() {
                    "Song".into()
                } else {
                    metadata
                };
            }
            Some(Kind::Album) => "Album",
            Some(Kind::Artist) => "Artist",
            Some(Kind::Playlist) => "Playlist",
            None => return self.artist.clone(),
        };
        if self.artist.is_empty() {
            kind.into()
        } else {
            format!("{kind} • {}", self.artist)
        }
    }

    pub fn hit_media(&self) -> Option<crate::Media> {
        match self.search_kind? {
            Kind::Artist => Some(crate::Media::Artist),
            Kind::Album => Some(crate::Media::Album),
            Kind::Song => Some(crate::Media::Song),
            Kind::Playlist => None,
        }
    }

    pub fn hit_target(&self) -> Option<View> {
        let id = self.id.clone();
        let name = self.title.clone();
        Some(match self.search_kind? {
            Kind::Song if self.album_id.is_empty() => View::songs(),
            Kind::Song => View::Album {
                id: self.album_id.clone(),
                name: self.album.clone(),
            },
            Kind::Album => View::Album { id, name },
            Kind::Artist => View::Artist { id, name },
            Kind::Playlist => View::Playlist { id, name },
        })
    }
}

impl From<Hit> for SearchHit {
    fn from(hit: Hit) -> Self {
        let count = hit.record.count;
        let mut item = Item::from(hit.record);
        item.search_kind = Some(hit.kind);
        item.portrait = hit.kind == Kind::Artist;
        if hit.kind == Kind::Playlist {
            item.artist = crate::item::song_count(count);
        }
        Self {
            target: item.hit_target().unwrap(),
            item,
            kind: hit.kind,
        }
    }
}

// Keep only the query and a stable identity. Results may change while away.
pub(super) struct SearchBookmark {
    query: String,
    selected: Option<(Kind, String)>,
}

#[derive(Default)]
pub struct Search {
    pub focused: bool,
    pub text: String,
    pub hits: Vec<SearchHit>,
    pub cursor: Option<usize>,
    displayed_query: Option<String>,
    restore: Option<(Kind, String)>,
    pub limit: Option<muswag_library::SearchLimit>,
}
impl Search {
    pub(super) fn take_bookmark(&mut self) -> Option<SearchBookmark> {
        let previous = std::mem::take(self);
        if previous.text.is_empty() {
            return None;
        }
        let selected = previous
            .cursor
            .and_then(|i| previous.hits.get(i))
            .map(|hit| (hit.kind, hit.item.id.clone()))
            .or(previous.restore);
        Some(SearchBookmark {
            query: previous.text,
            selected,
        })
    }

    pub fn visible(&self) -> bool {
        self.focused && self.displayed_query.is_some()
    }
    pub fn current(&self) -> bool {
        self.displayed_query.as_ref() == Some(&self.text)
    }
    pub fn height(&self) -> f32 {
        self.hits
            .iter()
            .map(SearchHit::height)
            .sum::<f32>()
            .clamp(crate::ROW, 360.)
            + 10.
            + if self.hits.is_empty() { 0. } else { 36. }
    }
    pub fn set(&mut self, query: String, hits: Vec<Hit>) {
        if query != self.text || query.is_empty() {
            return;
        }
        self.limit = if hits.is_empty() {
            muswag_library::search_limit(&query)
        } else {
            None
        };
        let selected = self.restore.take().or_else(|| {
            let hit = self.hits.get(self.cursor?)?;
            Some((hit.kind, hit.item.id.clone()))
        });
        self.displayed_query = Some(query);
        self.hits = hits.into_iter().map(SearchHit::from).collect();
        self.cursor = selected.and_then(|(kind, id)| {
            self.hits
                .iter()
                .position(|hit| hit.kind == kind && hit.item.id == id)
        });
    }
}
impl<I> Model<I> {
    pub fn add_result(&self, item: &Item, target: crate::AddTo) {
        if let Some(kind) = item.hit_media() {
            self.add_rows(crate::SelectedRows::one(kind, &item.id), target);
        } else if item.search_kind == Some(Kind::Playlist)
            && let crate::AddTo::Queue(gap) = target
        {
            self.enqueue_playlist_before(&item.id, gap);
        }
    }

    pub(super) fn activate_hit(&mut self, index: usize, play: bool) {
        if !self.search.current() {
            return;
        }
        let Some(hit) = self.search.hits.get(index) else {
            return;
        };
        let target = hit.target.clone();
        let song = hit.is_song().then(|| hit.item.id.clone());
        if !play {
            self.search.cursor = Some(index);
        }
        self.open_result(target, song, play);
    }

    pub(super) fn activate_result(&mut self, index: usize, play: bool) {
        let Some(item) = self.item(index) else { return };
        let Some(target) = item.hit_target() else {
            return;
        };
        let song = (item.search_kind == Some(Kind::Song)).then(|| item.id.clone());
        self.selected.select(index, false, false);
        self.open_result(target, song, play);
    }

    fn result_target(&self, target: View) -> View {
        if matches!(target, View::Songs(_)) {
            View::Songs(SongList::All(self.song_order))
        } else {
            target
        }
    }

    pub(super) fn play_media(&mut self, target: View, song: Option<String>) {
        // start_source resolves the recording by ID even if the order changed.
        let from = song.map_or(PlayFrom::First, |id| PlayFrom::Row { index: 0, id });
        self.control(Control::Start(self.result_target(target), from));
    }

    fn open_result(&mut self, target: View, song: Option<String>, play: bool) {
        if play {
            return self.play_media(target, song);
        }
        let target = self.result_target(target);
        if self.view == target {
            // The search overlay is a destination even within the same album.
            self.push_history();
        } else {
            self.navigate(target);
        }
        if let Some(id) = song {
            if let View::Songs(SongList::All(order)) = self.view {
                self.find_id += 1;
                self.send(Request::LocateSong(self.find_id, order, id));
            } else {
                self.reveal_song = Some(id);
                self.reveal_album_song();
            }
        }
    }

    // A server refresh may replace the cached album just after navigation.
    // Only reselect the search hit if the user hasn't moved to another song.
    pub(super) fn keep_search_selection(&mut self) {
        if let Some((Kind::Song, id)) = self
            .back
            .last()
            .and_then(|entry| entry.search.as_ref())
            .and_then(|bookmark| bookmark.selected.as_ref())
            && matches!(self.view, View::Album { .. })
            && self.selected.rows.len() == 1
            && let Some(song) = self.selected.cursor.and_then(|i| self.item(i))
            && song.id == *id
        {
            self.reveal_song = Some(song.id.clone());
        }
    }

    pub(super) fn reveal_album_song(&mut self) {
        if let Some(id) = &self.reveal_song
            && let Some(rows) = self.pages.get(&0)
            && let Some(index) = rows.iter().position(|row| row.id == *id)
        {
            self.selected.select(index, false, false);
            self.scroll = Some(index);
            self.reveal_song = None;
        }
    }

    pub(super) fn restore_search(&mut self, bookmark: SearchBookmark) {
        self.search_changed(bookmark.query);
        self.search.restore = bookmark.selected;
    }

    pub fn search_changed(&mut self, text: String) {
        // Keep the last response mounted while the worker handles the next
        // keystroke. Only matching results may be activated.
        if text.is_empty() {
            self.search = Search::default();
        }
        self.search.focused = true;
        self.search.text = text;
        self.search.cursor = None;
        self.search.restore = None;
        if !self.search.text.is_empty() {
            self.send(Request::Search(self.search.text.clone()));
        }
    }
    pub(crate) fn search_key(&mut self, key: &str) -> bool {
        let search = &mut self.search;
        match key {
            "escape" => *search = Search::default(),
            "up" | "down" if search.current() && !search.hits.is_empty() => {
                let n = search.hits.len();
                search.cursor = Some(match (key, search.cursor) {
                    ("down", Some(i)) => (i + 1) % n,
                    ("down", None) => 0,
                    (_, i) => (i.unwrap_or(0) + n - 1) % n,
                })
            }
            "enter" => {
                if let Some(index) = search.cursor {
                    self.act(Action::OpenHit(index));
                } else if !search.text.trim().is_empty() {
                    let query = search.text.trim().to_owned();
                    self.act(Action::Open(View::Search { query, kind: None }));
                }
            }
            _ => return false,
        }
        true
    }
}

mod worker;
pub(super) use worker::{Query, SearchWorker};
