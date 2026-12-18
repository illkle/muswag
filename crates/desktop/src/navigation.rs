use super::*;

// Store offsets independently of loaded pages. Navigation may briefly render
// zero rows while the database is loading the destination.
#[derive(Default)]
pub(super) struct History {
    active: Option<PageKey>,
    positions: Vec<(PageKey, Position)>,
    pending: Option<Position>,
    pub songs: Option<View>,
}
#[derive(PartialEq)]
struct PageKey {
    view: View,
    order: Option<String>,
}
enum Position {
    List(f32),
    Grid { first: usize, fraction: f32 },
    Artist(gpui::ListOffset),
}
impl History {
    fn switch(&mut self, view: &View, order: &str, position: impl FnOnce(&View) -> Position) {
        if self
            .active
            .as_ref()
            .is_some_and(|p| &p.view == view && p.order.as_deref().is_none_or(|v| v == order))
        {
            return;
        }
        if let Some(old) = self.active.take() {
            let at = self.pending.take().unwrap_or_else(|| position(&old.view));
            self.positions.push((old, at));
        }
        let next = PageKey {
            view: view.clone(),
            order: (*view == View::Albums).then(|| order.into()),
        };
        if matches!(view, View::Songs(_)) {
            self.songs = Some(view.clone())
        }
        self.pending = self
            .positions
            .iter()
            .position(|(key, _)| *key == next)
            .map(|i| self.positions.remove(i).1);
        if self.positions.len() > 32 {
            self.positions.remove(0);
        }
        self.active = Some(next);
    }
}
impl Music {
    pub(super) fn restore_navigation(&mut self, l: Layout) {
        let handle = &self.scroll.0.borrow().base_handle;
        let y = logical(-handle.offset().y);
        let old_grid = self.grid;
        self.history
            .switch(&self.m.view, &self.m.prefs.album_order, |view| match view {
                View::Artist { .. } => Position::Artist(self.discography_list.logical_scroll_top()),
                View::Albums => {
                    let row = y / old_grid.1;
                    Position::Grid {
                        first: row.floor() as usize * old_grid.0,
                        fraction: row.fract(),
                    }
                }
                _ => Position::List(y),
            });
        self.grid = (l.cols, l.tile + 44.);
    }
    pub(super) fn apply_navigation(&mut self) {
        if self.m.loading {
            return;
        }
        if let Some(saved) = self.history.pending.take()
            && self.m.scroll == Some(0)
            && self.m.total > 0
        {
            self.m.scroll = None;
            let y = match saved {
                Position::List(y) => y,
                Position::Grid { first, fraction } => {
                    ((first / self.grid.0) as f32 + fraction) * self.grid.1
                }
                Position::Artist(top) => {
                    self.discography_list.scroll_to(top);
                    return;
                }
            };
            let mut list = self.scroll.0.borrow_mut();
            list.deferred_scroll_to_item = None;
            list.base_handle.set_offset(gpui::point(px(0.), px(-y)));
        }
    }
}

impl Music {
    pub(super) fn album_key(&mut self, key: &str, shift: bool, cmd: bool) -> bool {
        if self.m.view != View::Albums || self.m.search.focused || self.m.total == 0 {
            return false;
        }
        let last = self.m.total - 1;
        let (cols, height) = self.grid;
        let at = self.m.selected.cursor.unwrap_or(0);
        let page =
            ((logical(self.scroll.0.borrow().base_handle.bounds().size.height) - TOP - PLAYER)
                / height)
                .floor()
                .max(1.) as usize
                * cols;
        let target = match key {
            "home" => 0,
            "end" => last,
            "left" => at.saturating_sub(1),
            "right" => at + 1,
            "up" => at.saturating_sub(cols),
            "down" => at + cols,
            "pageup" => at.saturating_sub(page),
            "pagedown" => at + page,
            _ => return false,
        };
        let i = if self.m.selected.cursor.is_none() && !matches!(key, "home" | "end") {
            self.first_visible()
        } else {
            target.min(last)
        };
        if cmd {
            self.m.selected.cursor = Some(i);
        } else {
            self.m.selected.select(i, shift, false);
        }
        self.m.scroll = Some(i);
        true
    }
    pub(super) fn first_visible(&self) -> usize {
        let y = logical(-self.scroll.0.borrow().base_handle.offset().y);
        let i = match self.m.view {
            View::Albums => (y / self.grid.1) as usize * self.grid.0,
            View::Artist { .. } => self
                .discography_list
                .logical_scroll_top()
                .item_ix
                .saturating_sub(1),
            View::Album { .. } | View::Playlist { .. } => ((y - DETAIL_HEADER) / ROW) as usize,
            _ => ((y - 40. - COLUMN_HEADER) / ROW) as usize,
        };
        i.min(self.m.total.saturating_sub(1))
    }

    pub(super) fn keyboard_menu(&mut self, w: &mut Window, cx: &mut Ctx) {
        let (target, x) = if self.m.prefs.queue_open
            && let Some(key) = self.queue_selection.cursor()
        {
            (
                Target::Queued(key),
                logical(w.viewport_size().width) - QUEUE + 32.,
            )
        } else if self.m.total > 0 {
            let i = self
                .m
                .selected
                .cursor
                .unwrap_or_else(|| self.first_visible());
            if !self.m.selected.rows.contains(&i) {
                self.m.selected.select(i, false, false);
            }
            self.m.scroll = Some(i);
            (Target::Library, NAV + 64.)
        } else {
            return;
        };
        self.menu_target = target;
        self.m.dialog = Some(Dialog::TrackMenu(x as i32, (TOP + ROW) as i32));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fast_navigation_preserves_offsets_and_song_sort() {
        let mut h = History::default();
        let songs = View::Songs("artist-desc".into());
        h.switch(&songs, "year", |_| unreachable!());
        h.switch(&View::Albums, "year", |_| Position::List(123.));
        h.switch(&songs, "year", |_| Position::Grid {
            first: 18,
            fraction: 0.,
        });
        assert!(matches!(h.pending, Some(Position::List(123.))));
        h.switch(&View::Albums, "year", |_| unreachable!());
        assert!(matches!(h.pending, Some(Position::Grid { first: 18, .. })));
        assert_eq!(h.songs, Some(songs));
        h.switch(&View::Albums, "artist", |_| unreachable!());
        assert!(h.pending.is_none());
    }
}
