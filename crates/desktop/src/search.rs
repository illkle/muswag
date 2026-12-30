use crate::{Action, Control, Item, Model, PlayFrom, Request, SongList, View};
use muswag_library::{Hit, Kind};

pub struct SearchHit {
    pub item: Item,
    pub target: View,
    kind: Kind,
}

impl SearchHit {
    pub fn is_song(&self) -> bool {
        self.kind == Kind::Song
    }

    pub fn height(&self) -> f32 {
        if self.is_song() { 68. } else { crate::ROW }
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
        self.displayed_query = Some(query);
        self.hits = hits
            .into_iter()
            .map(|hit| {
                let count = hit.record.count;
                let mut item = Item::from(hit.record);
                let name = item.title.clone();
                let id = item.id.clone();
                let (kind, target) = match hit.kind {
                    Kind::Song if !item.album_id.is_empty() => (
                        "Song",
                        View::Album {
                            id: item.album_id.clone(),
                            name: item.album.clone(),
                        },
                    ),
                    Kind::Song => ("Song", View::songs()),
                    Kind::Album => ("Album", View::Album { id, name }),
                    Kind::Artist => {
                        item.portrait = true;
                        ("Artist", View::Artist { id, name })
                    }
                    Kind::Playlist => {
                        item.artist = crate::item::song_count(count);
                        ("Playlist", View::Playlist { id, name })
                    }
                };
                item.artist = if hit.kind == Kind::Song {
                    let metadata = [
                        item.artist.as_str(),
                        item.album.as_str(),
                        item.year.as_str(),
                    ]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" • ");
                    if metadata.is_empty() {
                        kind.into()
                    } else {
                        metadata
                    }
                } else if item.artist.is_empty() {
                    kind.into()
                } else {
                    format!("{kind} • {}", item.artist)
                };
                SearchHit {
                    item,
                    target,
                    kind: hit.kind,
                }
            })
            .collect();
        self.cursor = self.restore.take().and_then(|(kind, id)| {
            self.hits
                .iter()
                .position(|hit| hit.kind == kind && hit.item.id == id)
        });
    }
}
impl<I> Model<I> {
    pub(super) fn activate_hit(&mut self, index: usize, play: bool) {
        if !self.search.current() {
            return;
        }
        let Some(hit) = self.search.hits.get(index) else {
            return;
        };
        let target = if matches!(hit.target, View::Songs(_)) {
            View::Songs(SongList::All(self.song_order))
        } else {
            hit.target.clone()
        };
        let song = hit.is_song().then(|| hit.item.id.clone());
        if play {
            if let Some(id) = song {
                // start_source resolves the recording by ID even if the order changed.
                self.control(Control::Start(target, PlayFrom::Row { index: 0, id }));
            }
            return;
        }
        self.search.cursor = Some(index);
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
                let index = search.cursor.unwrap_or(0);
                self.act(Action::OpenHit(index));
            }
            _ => return false,
        }
        true
    }
}

// The search thread owns its connection and index. Only the newest pending
// query matters when a fast typist gets ahead of a large catalog scan.
use async_channel::Sender;
use muswag_library::{Library, Playlist};
use std::sync::Arc;

type Query = (String, Arc<[Playlist]>);

#[derive(Default)]
pub(super) struct SearchWorker {
    revision: u64,
    generation: Option<i64>,
    queries: Option<Sender<(u64, Query)>>,
}
impl SearchWorker {
    fn generation(db: &Library) -> Option<i64> {
        db.load("search_generation").ok().flatten()
    }

    pub fn invalidate(&mut self, db: &Library) {
        self.revision += 1;
        // Even a display-only change retires in-flight results. Keep the
        // reader warm if the underlying Tantivy generation is still current.
        if self.queries.is_some()
            && (self.generation.is_none() || self.generation != Self::generation(db))
        {
            self.queries = None;
        }
    }

    pub fn request(
        &mut self,
        db: &Library,
        replies: &Sender<Request>,
        query: Option<Query>,
    ) -> anyhow::Result<()> {
        if self.queries.as_ref().is_none_or(Sender::is_closed) {
            let mut reader = db.search_reader()?;
            let (send, receive) = async_channel::bounded::<(u64, Query)>(1);
            self.generation = Self::generation(db);
            let tx = replies.downgrade();
            std::thread::Builder::new()
                .name("library-search".into())
                .spawn(move || {
                    reader.prepare_search_with(|db| {
                        // The OS releases the writer's memory when the child
                        // exits. A failed launch falls back to this thread.
                        if !cfg!(test)
                            && let Ok(exe) = std::env::current_exe()
                        {
                            let _ = std::process::Command::new(exe)
                                .arg("--build-search-index")
                                .arg(db)
                                .stdin(std::process::Stdio::null())
                                .status();
                        }
                    });
                    while let Ok((revision, (text, playlists))) = receive.recv_blocking() {
                        if receive.is_closed() {
                            break;
                        }
                        let result = reader.search_with_playlists(&text, &playlists);
                        if receive.is_closed() || !receive.is_empty() {
                            continue;
                        }
                        let Some(tx) = tx.upgrade() else { break };
                        let _ = tx.try_send(Request::Searched(revision, text, playlists, result));
                    }
                })?;
            self.queries = Some(send);
        }
        if let Some(q) = query {
            self.queries
                .as_ref()
                .unwrap()
                .force_send((self.revision, q))
                .map_err(|_| anyhow::anyhow!("Search stopped"))?;
        }
        Ok(())
    }

    pub fn current(&self, revision: u64) -> bool {
        self.revision == revision
    }
}

#[test]
fn display_changes_reuse_search_reader_but_retire_the_previous_query() -> anyhow::Result<()> {
    use muswag_library::{Record, Snapshot};
    let dir = tempfile::tempdir()?;
    let mut db = Library::open(dir.path(), None)?;
    let mut data = Snapshot {
        songs: vec![Record {
            id: "s".into(),
            title: "Winter".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    db.replace(&data)?;
    let (send, receive) = async_channel::bounded(1);
    let mut worker = SearchWorker {
        revision: 1,
        generation: db.load("search_generation")?,
        queries: Some(send),
    };
    data.songs[0].cover = "new".into();
    db.replace(&data)?;
    worker.invalidate(&db);
    assert!(!worker.current(1));
    let (replies, _events) = async_channel::unbounded();
    for text in ["Win", "Winter"] {
        worker.request(&db, &replies, Some((text.into(), Arc::default())))?;
    }
    let (revision, (text, _)) = receive.try_recv()?;
    assert!(worker.current(revision));
    assert_eq!(text, "Winter");
    data.songs[0].title = "Spring".into();
    db.replace(&data)?;
    worker.invalidate(&db);
    assert!(receive.is_closed());
    assert!(!worker.current(revision));
    Ok(())
}
