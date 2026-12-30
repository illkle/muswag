//! Capture visible IDs at the time of the action. Virtual ranges require the same row order.
use super::*;
use range_set_blaze::RangeSetBlaze;

/// Appending to a playlist and choosing a gap in playback are mutually exclusive.
#[derive(Clone)]
pub enum AddTo {
    Queue(QueueGap),
    Playlist(String),
}

#[derive(Clone)]
pub enum SelectedRows {
    Queued(QueueRows),
    Items(Media, Vec<String>),
    Ranges {
        view: View,
        order: AlbumOrder,
        ranges: Vec<Range<usize>>,
        revision: i64,
    },
    Playlist {
        id: String,
        entries: Arc<[Playlist]>,
        ranges: Vec<Range<usize>>,
    },
}

impl SelectedRows {
    pub fn one(kind: Media, id: &str) -> Self {
        Self::Items(kind, vec![id.to_owned()])
    }
}

/// Library indices stay in display order. Store whole spans, even when
/// the selected rows have never been loaded.
#[derive(Default)]
pub struct Selection {
    rows: RangeSetBlaze<usize>,
    pub cursor: Option<usize>,
    anchor: Option<usize>,
}

impl Selection {
    pub fn len(&self) -> usize {
        // Row indices are always below the view's usize row count.
        self.rows.len() as usize
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn contains(&self, index: usize) -> bool {
        self.rows.contains(index)
    }

    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows.iter()
    }

    pub(super) fn select_range(&mut self, range: Range<usize>) {
        if range.is_empty() {
            *self = Self::default();
            return;
        }
        let last = range.end - 1;
        self.anchor = Some(range.start);
        self.cursor = Some(last);
        self.rows = RangeSetBlaze::from(range.start..=last);
    }

    pub fn select(&mut self, i: usize, shift: bool, toggle: bool) {
        if shift {
            let a = *self.anchor.get_or_insert(i);
            self.rows = RangeSetBlaze::from(a.min(i)..=a.max(i));
        } else {
            self.anchor = Some(i);
            if !toggle {
                self.rows.clear();
            }
            if !self.rows.insert(i) {
                self.rows.remove(i);
            }
        }
        self.cursor = Some(i);
    }

    pub(super) fn ranges(&self) -> Vec<Range<usize>> {
        self.rows
            .ranges()
            .map(|r| *r.start()..*r.end() + 1)
            .collect()
    }
}

/// The number of occurrences still in the source snapshot, outside the UI.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct QueueTail {
    pub snapshot: i64,
    pub count: usize,
}

impl QueueTail {
    pub fn follows(self, before: Self, loaded: usize) -> bool {
        self.snapshot == before.snapshot && self.count + loaded == before.count
    }
}

/// A Ctrl+A action covers the rest of the paged playback source as well.
/// Keep its loaded prefix so an in-flight page can be included without
/// applying the action to an unrelated order.
#[derive(Clone, Default)]
pub struct QueueRows {
    pub keys: Vec<u64>,
    pub remaining: Option<(Arc<[u64]>, QueueTail)>,
}

impl From<Vec<u64>> for QueueRows {
    fn from(keys: Vec<u64>) -> Self {
        Self {
            keys,
            remaining: None,
        }
    }
}

impl QueueRows {
    pub fn all(upcoming: &Arc<[u64]>, tail: QueueTail) -> Self {
        Self {
            keys: upcoming.to_vec(),
            remaining: (tail.count > 0).then(|| (upcoming.clone(), tail)),
        }
    }

    pub fn len(&self) -> usize {
        self.keys.len() + self.remaining.as_ref().map_or(0, |(_, tail)| tail.count)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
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
        if self.view.is_search() {
            return self.activate_result(i, false);
        }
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
    pub fn add_rows(&self, rows: SelectedRows, target: AddTo) {
        self.send(Request::Selection(rows, worker::Destination::Add(target)));
    }

    pub(super) fn add_selection(&self, target: AddTo) {
        if self.view.is_search() {
            if let Some(item) = self.selected.cursor.and_then(|i| self.item(i)) {
                self.add_result(item, target);
            }
        } else if !self.selected.is_empty() {
            self.add_rows(self.selected_rows(), target);
        }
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
        // Avoid cloning thousands of cached IDs only to discover an unloaded
        // page. Never trigger a page request while capturing a selection.
        if self.selected.len() <= self.pages.loaded_len() {
            let ids = self
                .selected
                .iter()
                .map(|i| {
                    let start = self.view.page_start(i);
                    Some(self.pages.get(start)?.get(i - start)?.id.clone())
                })
                .collect::<Option<Vec<_>>>();
            if let Some(ids) = ids {
                return SelectedRows::Items(kind, ids);
            }
        }
        SelectedRows::Ranges {
            view: self.view.clone(),
            order: self.prefs.album_order,
            ranges: self.selected.ranges(),
            revision: self.row_revision,
        }
    }
}

#[test]
fn extending_a_selection_matches_a_fresh_range_after_toggles_and_direction_changes() {
    let mut selected = Selection::default();
    selected.select(500, false, false);
    for i in [
        502, 595, 501, 500, 499, 504, 500, 0, 1, 0, 20_000, 19_999, 20_000,
    ] {
        selected.select(i, true, false);
        assert_eq!(selected.cursor, Some(i));
        assert!(selected.iter().eq(500.min(i)..=500.max(i)));
        let range = 500.min(i)..500.max(i) + 1;
        assert!(selected.ranges().into_iter().eq(std::iter::once(range)));
    }
    selected.select(502, false, true);
    assert_eq!(selected.ranges(), [500..502, 503..20_001]);
    selected.select(505, true, false);
    assert_eq!(selected.iter().collect::<Vec<_>>(), [502, 503, 504, 505]);
    // A toggle can remove the anchor from an otherwise contiguous selection.
    selected.select(502, false, true);
    selected.cursor = Some(507);
    selected.select(501, true, false);
    assert_eq!(selected.iter().collect::<Vec<_>>(), [501, 502]);
}
