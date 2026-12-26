use crate::{Action, Item, Model, Request, View};
use muswag_library::{Hit, Kind};

#[derive(Default)]
pub struct Search {
    pub focused: bool,
    pub text: String,
    pub hits: Vec<(Item, View)>,
    pub cursor: Option<usize>,
    displayed_query: Option<String>,
    pub limit: Option<muswag_library::SearchLimit>,
}
impl Search {
    pub fn visible(&self) -> bool {
        self.focused && self.displayed_query.is_some()
    }
    pub fn current(&self) -> bool {
        self.displayed_query.as_ref() == Some(&self.text)
    }
    pub fn height(&self) -> f32 {
        (self.hits.len().max(1) as f32 * crate::ROW).min(360.) + 10.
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
        self.cursor = None;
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
                    Kind::Song if !item.artist_id.is_empty() => (
                        "Song",
                        View::Artist {
                            id: item.artist_id.clone(),
                            name: item.artist.clone(),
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
                item.artist = if item.artist.is_empty() {
                    kind.into()
                } else {
                    format!("{kind} • {}", item.artist)
                };
                (item, target)
            })
            .collect()
    }
}
impl<I> Model<I> {
    pub fn search_changed(&mut self, text: String) {
        // Keep the last response mounted while the worker handles the next
        // keystroke. Only matching results may be activated.
        if text.is_empty() {
            self.search = Search::default();
        }
        self.search.focused = true;
        self.search.text = text;
        self.search.cursor = None;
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
                if search.current()
                    && let Some((_, target)) = search.hits.get(search.cursor.unwrap_or(0))
                {
                    let target = target.clone();
                    self.act(Action::Open(target))
                }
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
    queries: Option<Sender<Query>>,
}
impl SearchWorker {
    pub fn invalidate(&mut self) {
        self.revision += 1;
        self.queries = None;
    }

    pub fn request(
        &mut self,
        db: &Library,
        replies: &Sender<Request>,
        query: Option<Query>,
    ) -> anyhow::Result<()> {
        if self.queries.is_none() {
            let mut reader = db.search_reader()?;
            let (send, receive) = async_channel::bounded::<Query>(1);
            let revision = self.revision;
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
                    while let Ok((text, playlists)) = receive.recv_blocking() {
                        let result = reader.search_with_playlists(&text, &playlists);
                        if !receive.is_empty() {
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
                .force_send(q)
                .map_err(|_| anyhow::anyhow!("Search stopped"))?;
        }
        Ok(())
    }

    pub fn current(&self, revision: u64) -> bool {
        self.revision == revision
    }
}
