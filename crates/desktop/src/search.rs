use crate::{Action, Item, Model, Request, View};
use muswag_library::{Hit, Kind};

#[derive(Default)]
pub struct Search {
    pub focused: bool,
    pub text: String,
    pub hits: Vec<(Item, View)>,
    pub cursor: Option<usize>,
    ready: bool,
}
impl Search {
    pub fn visible(&self) -> bool {
        self.focused && !self.text.is_empty() && self.ready
    }
    pub fn height(&self) -> f32 {
        (self.hits.len().max(1) as f32 * crate::ROW).min(360.) + 10.
    }
    pub fn set(&mut self, query: String, hits: Vec<Hit>) {
        if query != self.text || !self.focused {
            return;
        }
        self.ready = true;
        self.cursor = None;
        self.hits = hits
            .into_iter()
            .map(|hit| {
                let r = hit.record;
                let mut item = Item::from(&r);
                let name = r.title;
                let id = r.id;
                let (kind, target) = match hit.kind {
                    Kind::Song if !r.album_id.is_empty() => (
                        "Song",
                        View::Album {
                            id: r.album_id,
                            name: r.album,
                        },
                    ),
                    Kind::Song if !r.artist_id.is_empty() => (
                        "Song",
                        View::Artist {
                            id: r.artist_id,
                            name: r.artist,
                        },
                    ),
                    Kind::Song => ("Song", View::songs()),
                    Kind::Album => ("Album", View::Album { id, name }),
                    Kind::Artist => {
                        item.portrait = true;
                        ("Artist", View::Artist { id, name })
                    }
                    Kind::Playlist => {
                        item.artist = format!("{} songs", r.count);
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
    pub fn search(&self) -> String {
        if self.search.focused {
            format!("{}│", self.search.text)
        } else {
            "Search".into()
        }
    }
    pub(crate) fn search_key(&mut self, key: &str) -> bool {
        let search = &mut self.search;
        match key {
            "escape" => *search = Search::default(),
            "up" | "down" if !search.hits.is_empty() => {
                let n = search.hits.len();
                search.cursor = Some(match (key, search.cursor) {
                    ("down", Some(i)) => (i + 1) % n,
                    ("down", None) => 0,
                    (_, i) => (i.unwrap_or(0) + n - 1) % n,
                })
            }
            "enter" => {
                if let Some((_, target)) = search.hits.get(search.cursor.unwrap_or(0)) {
                    let target = target.clone();
                    self.act(Action::Open(target))
                }
            }
            _ if key == "backspace" || key.chars().count() == 1 => {
                if key == "backspace" {
                    search.text.pop();
                } else {
                    search.text.push_str(key)
                }
                if search.text.is_empty() {
                    search.hits.clear();
                    search.ready = false;
                    search.cursor = None
                } else {
                    let _ = self
                        .worker
                        .requests
                        .try_send(Request::Search(search.text.clone()));
                }
            }
            _ => return false,
        }
        true
    }
}
