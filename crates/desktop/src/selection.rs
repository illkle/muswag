//! Capture visible IDs at the time of the action. Virtual ranges require the same row order.
use super::*;
use std::collections::BTreeSet;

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
        ranges: Vec<Range<u32>>,
        revision: i64,
    },
    Playlist {
        id: String,
        entries: Arc<[Playlist]>,
        ranges: Vec<Range<u32>>,
    },
}

impl SelectedRows {
    pub fn one(kind: Media, id: &str) -> Self {
        Self::Items(kind, vec![id.to_owned()])
    }
}

/// A selection is keyed by row number in the library and by occurrence in
/// playback. The latter must survive reordering and repeated song IDs.
#[derive(Default)]
pub struct Selection<K = usize> {
    pub rows: BTreeSet<K>,
    pub cursor: Option<K>,
    anchor: Option<K>,
}

impl<K: Ord + Copy> Selection<K> {
    pub fn select_all(&mut self, keys: impl IntoIterator<Item = K>) {
        let mut keys = keys.into_iter();
        self.anchor = keys.next();
        self.cursor = self.anchor;
        self.rows = self.anchor.into_iter().chain(keys).collect();
    }

    fn select_with(&mut self, key: K, shift: bool, toggle: bool, range: impl FnOnce(&mut Self, K)) {
        if shift {
            let a = *self.anchor.get_or_insert(key);
            range(self, a);
        } else {
            self.anchor = Some(key);
            if !toggle {
                self.rows.clear();
            }
            if !self.rows.insert(key) {
                self.rows.remove(&key);
            }
        }
        self.cursor = Some(key);
    }
}

impl Selection<u64> {
    pub fn select_ordered(&mut self, order: &[u64], key: u64, shift: bool, toggle: bool) {
        self.select_with(key, shift, toggle, |s, anchor| {
            if let Some(a) = order.iter().position(|k| *k == anchor)
                && let Some(b) = order.iter().position(|k| *k == key)
            {
                s.rows = order[a.min(b)..=a.max(b)].iter().copied().collect();
            } else {
                s.select_all([key]);
            }
        });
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
impl Selection {
    fn contiguous(&self) -> Option<(usize, usize)> {
        let first = *self.rows.first()?;
        let last = *self.rows.last()?;
        (last - first == self.rows.len() - 1).then_some((first, last))
    }

    pub fn select(&mut self, i: usize, shift: bool, toggle: bool) {
        self.select_with(i, shift, toggle, |s, a| {
            let (start, end) = (a.min(i), a.max(i));
            // Shift + arrows and page keys usually change only one edge.
            // Rebuild for a long jump or after toggling disjoint rows.
            if let Some((first, last)) = s.contiguous()
                && (first..=last).contains(&a)
                && first.abs_diff(start) <= PAGE
                && last.abs_diff(end) <= PAGE
            {
                for _ in first..start {
                    s.rows.pop_first();
                }
                for _ in end..last {
                    s.rows.pop_last();
                }
                s.rows.extend(start..first);
                s.rows.extend((last..end).map(|i| i + 1));
            } else {
                s.rows = (start..=end).collect();
            }
        });
    }
    pub(super) fn ranges(&self) -> Vec<Range<u32>> {
        if let Some((first, last)) = self.contiguous() {
            return std::iter::once(first as u32..(last + 1) as u32).collect();
        }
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
        } else if !self.selected.rows.is_empty() {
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

#[test]
fn extending_a_selection_matches_a_fresh_range_after_toggles_and_direction_changes() {
    let mut selected = Selection::default();
    selected.select(500, false, false);
    for i in [
        502, 595, 501, 500, 499, 504, 500, 0, 1, 0, 20_000, 19_999, 20_000,
    ] {
        selected.select(i, true, false);
        assert_eq!(selected.cursor, Some(i));
        assert!(selected.rows.iter().copied().eq(500.min(i)..=500.max(i)));
        let range = 500.min(i) as u32..(500.max(i) + 1) as u32;
        assert!(selected.ranges().into_iter().eq(std::iter::once(range)));
    }
    selected.select(502, false, true);
    assert_eq!(selected.ranges(), [500..502, 503..20_001]);
    selected.select(505, true, false);
    assert_eq!(selected.rows, [502, 503, 504, 505].into());
    // A toggle can remove the anchor from an otherwise contiguous selection.
    selected.select(502, false, true);
    selected.cursor = Some(507);
    selected.select(501, true, false);
    assert_eq!(selected.rows, [501, 502].into());
}
