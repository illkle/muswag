//! Keep selections independent of the loaded pages and send contiguous ranges to the worker.
use super::*;
use std::collections::BTreeSet;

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
    pub(super) fn select_row(&mut self, i: usize, shift: bool, toggle: bool) {
        if self.view == View::Artists || (self.view.album_grid() && !shift && !toggle) {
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
            if self.view.album_grid() {
                self.navigate(View::Album {
                    id: row.id.clone(),
                    name: row.title.clone(),
                })
            } else {
                self.control(Control::Start(self.view.clone(), Some(i)))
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
        if matches!(
            self.view,
            View::Albums | View::Playlist { .. } | View::Songs(_) | View::Artist { .. }
        ) {
            self.send(Request::Selection(
                self.view.clone(),
                self.selected.ranges(),
                self.prefs.album_order,
                playlist,
                before,
            ));
        } else {
            let ids = self
                .selected
                .rows
                .iter()
                .filter_map(|&i| self.item(i).map(|row| row.id.clone()))
                .collect();
            if let Some(id) = playlist {
                self.send(Request::Append(id, ids))
            } else {
                self.control(Control::Enqueue(ids, before))
            }
        }
    }
}
