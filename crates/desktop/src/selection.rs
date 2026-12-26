//! Capture visible IDs at the time of the action. Virtual ranges require the same row order.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone)]
pub enum SelectedRows {
    Items(Media, Vec<String>),
    Ranges {
        view: View,
        order: AlbumOrder,
        ranges: Vec<Range<u32>>,
        revision: i64,
    },
    Playlist {
        id: String,
        entries: Arc<[Playlist]>,
        ranges: Vec<Range<u32>>,
    },
}

#[derive(Default)]
pub struct Selection {
    pub rows: BTreeSet<usize>,
    pub cursor: Option<usize>,
    anchor: Option<usize>,
}
impl Selection {
    pub fn select(&mut self, i: usize, shift: bool, toggle: bool) {
        if shift {
            let a = *self.anchor.get_or_insert(i);
            self.rows = (a.min(i)..=a.max(i)).collect();
        } else {
            self.anchor = Some(i);
            if !toggle {
                self.rows.clear();
            }
            if !self.rows.insert(i) {
                self.rows.remove(&i);
            }
        }
        self.cursor = Some(i);
    }
    pub(super) fn ranges(&self) -> Vec<Range<u32>> {
        let mut spans = Vec::new();
        let mut it = self.rows.iter().copied().peekable();
        while let Some(start) = it.next() {
            let mut end = start + 1;
            while it.next_if_eq(&end).is_some() {
                end += 1
            }
            spans.push(start as u32..end as u32);
        }
        spans
    }
}

impl<I> Model<I> {
    // A delayed type-ahead match or album page must not reselect a row
    // after the user has switched to the queue.
    pub fn clear_library_selection(&mut self) {
        self.selected = Selection::default();
        self.find_id += 1;
        self.prefix.clear();
        self.reveal_song = None;
    }

    pub(super) fn select_row(&mut self, i: usize, shift: bool, toggle: bool) {
        if self.view.tile_grid() && !shift && !toggle {
            self.act(Action::Activate(i))
        } else if i < self.total {
            self.find_id += 1;
            self.selected.select(i, shift, toggle)
        }
    }
    pub(super) fn activate(&mut self, i: usize) {
        if let Some(row) = self.item(i) {
            if row.unavailable {
                self.error = "This song is unavailable".into();
                return;
            }
            if self.view.tile_grid() {
                self.navigate(View::Album {
                    id: row.id.clone(),
                    name: row.title.clone(),
                })
            } else {
                self.control(Control::Start(
                    self.view.clone(),
                    PlayFrom::Row {
                        index: i,
                        id: row.id.clone(),
                    },
                ))
            }
        }
    }
    pub fn enqueue_before(&self, before: QueueGap) {
        self.add(None, before)
    }
    pub(super) fn add(&self, playlist: Option<String>, before: QueueGap) {
        if self.selected.rows.is_empty() {
            return;
        }
        self.send(Request::Selection(self.selected_rows(), playlist, before));
    }

    pub(super) fn selected_rows(&self) -> SelectedRows {
        // Playlist IDs are already in memory, even when their rows aren't.
        if let View::Playlist { id, .. } = &self.view {
            return SelectedRows::Playlist {
                id: id.clone(),
                entries: self.entries.clone(),
                ranges: self.selected.ranges(),
            };
        }
        let kind = match self.view {
            View::Albums { .. } | View::Artist { .. } => Media::Album,
            _ => Media::Song,
        };
        let mut ids = Vec::new();
        for &i in &self.selected.rows {
            let start = match self.view {
                View::Songs(_) | View::Albums { .. } => i / PAGE * PAGE,
                _ => 0,
            };
            let Some(row) = self.pages.get(&start).and_then(|page| page.get(i - start)) else {
                return SelectedRows::Ranges {
                    view: self.view.clone(),
                    order: self.prefs.album_order,
                    ranges: self.selected.ranges(),
                    revision: self.row_revision,
                };
            };
            ids.push(row.id.clone());
        }
        SelectedRows::Items(kind, ids)
    }
}
